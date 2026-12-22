//! `^timer` (zone/bot_commands/bot_timer.cpp): clears, reads or sets a bot's discipline, item or spell timer
//! (`Bot::{Clear,Set,Check,Get}{DisciplineReuse,ItemReuse,SpellRecast}Timer`, bot.cpp:8896-9350, over
//! `bot/spells/timers.rs`).

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::strings::seconds_to_time;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Timer {
    Disc,
    Item,
    Spell,
}

impl Server {
    /// (timer id, recast time, recovery time) of a spell, None when invalid (`IsValidSpell`)
    fn bot_timer_spell(&self, spell_id: u16) -> Option<(u32, u32, u32)> {
        if spell_id == 0 {
            return None;
        }
        let s = self.spells.get(spell_id)?;
        Some((
            s.extra.ints.endur_timer_index as u32,
            s.formula.recast_time,
            s.formula.recovery_time,
        ))
    }

    /// `Clear{Discipline,Item,Spell}...Timer(id)`
    fn bot_clear_timer(&mut self, bot: u16, kind: Timer, id: u32) {
        let now = crate::timer::current_time64();
        match kind {
            Timer::Item => {
                let item = self.get_item(id);
                if id != 0 && item.is_none() {
                    self.bot_owner_message(bot, &format!("{id} is not a valid item ID."));
                    return;
                }
                let rt = item.as_ref().map_or(0, |i| i.RecastType);
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.spell_ai.timers.clear_item_reuse_timer(id, rt, now);
                }
            }
            Timer::Disc | Timer::Spell => {
                let sp = self.bot_timer_spell(id as u16);
                if id != 0 && sp.is_none() {
                    let tail = if kind == Timer::Disc { "'" } else { "" };
                    self.bot_owner_message(bot, &format!("{id} is not a valid spell ID.{tail}"));
                    return;
                }
                let tid = sp.map_or(0, |s| s.0);
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    if kind == Timer::Disc {
                        b.spell_ai
                            .timers
                            .clear_disc_reuse_timer(id as u16, tid, now);
                    } else {
                        b.spell_ai
                            .timers
                            .clear_spell_recast_timer(id as u16, tid, now);
                    }
                }
            }
        }
    }

    /// `Set...Timer(id, value)`
    fn bot_set_timer(&mut self, bot: u16, kind: Timer, id: u32, value: u32) {
        let now = crate::timer::current_time64();
        match kind {
            Timer::Item => {
                let Some(item) = self.get_item(id) else {
                    self.bot_owner_message(bot, "Failed to set item reuse timer.");
                    return;
                };
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.spell_ai.timers.set_item_reuse_timer(
                        id,
                        item.RecastDelay as i32,
                        item.RecastType,
                        value,
                        now,
                    );
                }
            }
            Timer::Disc | Timer::Spell => {
                let Some((tid, recast, recovery)) = self.bot_timer_spell(id as u16) else {
                    let what = if kind == Timer::Disc {
                        "discipline reuse"
                    } else {
                        "spell recast"
                    };
                    self.bot_owner_message(bot, &format!("Failed to set {what} timer."));
                    return;
                };
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    if kind == Timer::Disc {
                        b.spell_ai
                            .timers
                            .set_disc_reuse_timer(id as u16, tid, recast, recovery, value, now);
                    } else {
                        b.spell_ai
                            .timers
                            .set_spell_recast_timer(id as u16, tid, recast, recovery, value, now);
                    }
                }
            }
        }
    }

    /// `Check...Timer` false and `Get...RemainingTime` in ms: Some(remaining) when the timer is running
    fn bot_timer_remaining(&mut self, bot: u16, kind: Timer, id: u32) -> Option<u32> {
        let now = crate::timer::current_time64();
        match kind {
            Timer::Item => {
                let item = self.get_item(id);
                if id != 0 && item.is_none() {
                    self.bot_owner_message(bot, "Failed to get item reuse timer.");
                    // GetItemReuseTimer gives 0: the check passes
                    return None;
                }
                let rt = item.as_ref().map_or(0, |i| i.RecastType);
                let t = &mut self
                    .entity
                    .npcs
                    .get_mut(&bot)?
                    .bot
                    .as_deref_mut()?
                    .spell_ai
                    .timers;
                (!t.check_item_reuse_timer(id, rt, now))
                    .then(|| t.get_item_reuse_remaining_time(id, rt, now))
            }
            Timer::Disc => {
                let tid = self.bot_timer_spell(id as u16).map_or(0, |s| s.0);
                let t = &mut self
                    .entity
                    .npcs
                    .get_mut(&bot)?
                    .bot
                    .as_deref_mut()?
                    .spell_ai
                    .timers;
                (!t.check_disc_reuse_timer(id as u16, tid, now))
                    .then(|| t.get_disc_reuse_remaining_time(id as u16, tid, now))
            }
            Timer::Spell => {
                if id != 0 && self.bot_timer_spell(id as u16).is_none() {
                    self.bot_owner_message(bot, "Failed to check spell recast timer.");
                    return None;
                }
                let tid = self.bot_timer_spell(id as u16).map_or(0, |s| s.0);
                let t = &mut self
                    .entity
                    .npcs
                    .get_mut(&bot)?
                    .bot
                    .as_deref_mut()?
                    .spell_ai
                    .timers;
                (!t.check_spell_recast_timer(id as u16, tid, now))
                    .then(|| t.get_spell_recast_remaining_time(id as u16, tid, now))
            }
        }
    }

    /// `bot_command_timer` (bot_timer.cpp:20)
    pub(super) fn bot_command_timer(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_timer", &sep.a(0), "timer") {
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {arg0} [clear | has | set] [disc | item | spell] [timer ID | item ID | spell ID | all] [optional ms for set] ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))."));
            self.bot_msg(id, chat::WHITE, "When setting, you can leave the value blank to use the default for the item or specify a value in ms to set the timer to.");
            self.bot_msg(id, chat::WHITE, "Returns or sets the provided timer(s) for the selected bot(s) or clears the selected timer(s) for the selected bot(s).");
            return;
        }
        let (arg1, arg2, arg3) = (sep.a(1), sep.a(2), sep.a(3));
        let mut ab_arg = 4;
        let (clear, has, set) = (arg1 == "clear", arg1 == "has", arg1 == "set");
        if !clear && !has && !set {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Incorrect argument, use {arg0} help for a list of options."),
            );
            return;
        }
        let kind = match arg2.as_str() {
            "disc" => Timer::Disc,
            "item" => Timer::Item,
            "spell" => Timer::Spell,
            _ => {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Incorrect timer type, use {arg0} help for a list of options."),
                );
                return;
            }
        };
        let (mut timer_id, mut timer_value, mut all) = (0u32, 0u32, false);
        if sep.is_number(3) {
            timer_id = to_int(&arg3) as u32;
        } else if arg3 == "all" {
            if has || set {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    "You can only use 'all' for clearing timers.",
                );
                return;
            }
            all = true;
        } else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Incorrect ID option, use {arg0} help for a list of options."),
            );
            return;
        }
        if set && sep.is_number(4) {
            ab_arg = 5;
            timer_value = to_int(&sep.a(4)) as u32;
            if timer_value == 0 {
                self.bot_msg(id, chat::WHITE, "You cannot use 0 or negative numbers.");
                return;
            }
        }
        let actionable = sep.a(ab_arg);
        let class_race = actionable == "byclass" || actionable == "byrace";
        let next = sep.a(ab_arg + 1);
        let (ty, sbl) = self.bot_populate_sbl(
            id,
            &actionable,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if ty == AbType::None {
            return;
        }
        let what = match kind {
            Timer::Disc => "Discipline",
            Timer::Item => "Item",
            Timer::Spell => "Spell",
        };
        for &bot in &sbl {
            let name = self.bot_name_of(bot);
            if clear {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!(
                        "{name} says, 'Clearing {what} timer{}'",
                        if all { "s." } else { "." }
                    ),
                );
                self.bot_clear_timer(bot, kind, timer_id);
            } else if has {
                let remaining = self.bot_timer_remaining(bot, kind, timer_id);
                let text = match remaining {
                    Some(ms) => format!(
                        "{name} says, 'I have {} remaining.'",
                        seconds_to_time(i64::from(ms / 1000))
                    ),
                    None => format!("{name} says, 'I do not have that timer currently.'"),
                };
                self.bot_msg(id, chat::WHITE, &text);
            } else if set {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!(
                        "{name} says, 'Setting {what} timer{} for {timer_id} to {}.'",
                        if all { "s" } else { "" },
                        if timer_value != 0 {
                            timer_value.to_string()
                        } else {
                            "the default value".to_string()
                        }
                    ),
                );
                self.bot_clear_timer(bot, kind, timer_id);
                self.bot_set_timer(bot, kind, timer_id, timer_value);
            }
        }
    }
}
