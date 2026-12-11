//! `^discipline` (zone/bot_commands/bot_discipline.cpp): bots use an aggressive or defensive discipline, or a given
//! discipline by spell id.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::types as t;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;
use crate::strings::seconds_to_time;

impl Server {
    /// `Bot::CanUseBotSpell` (botspellsai.cpp:2723)
    fn bot_can_use_bot_spell(&self, bot: u16, spell_id: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(lists) = n.bot.as_deref().and_then(|b| b.spell_ai.lists.as_ref()) else {
            return false;
        };
        for s in &lists.spells {
            if !self.spells.is_valid(u32::from(s.spellid)) {
                return false;
            }
            if s.spellid != spell_id {
                continue;
            }
            return s.minlevel <= n.level;
        }
        false
    }

    /// The checks both ways share: the reuse timer (with its owner message), endurance and the divine aura.
    /// `this_kind` is the word of the message ("discipline" or "item").
    fn bot_disc_ready(&mut self, bot: u16, spell_id: u16, this_kind: &str) -> bool {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let now = crate::timer::current_time();
        let tid = spell.extra.ints.endur_timer_index as u32;
        let remaining = {
            let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            else {
                return false;
            };
            let t = &mut b.spell_ai.timers;
            (!t.check_disc_reuse_timer(spell_id, tid, now))
                .then(|| t.get_disc_reuse_remaining_time(spell_id, tid, now))
        };
        if let Some(ms) = remaining {
            self.bot_owner_message(
                bot,
                &format!(
                    "I can use this {this_kind} in {}.",
                    seconds_to_time(i64::from(ms / 1000))
                ),
            );
            return false;
        }
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        if n.mob.endurance < i64::from(spell.formula.endurance_cost) {
            return false;
        }
        !(n.mob.buffs.divine_aura && !spell.cast_not_standing)
    }

    /// `bot_command_discipline` (bot_discipline.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_discipline(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_discipline", &sep.a(0), "discipline") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Tells applicable bots to use the specified disciplines.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Tells applicable bots to use the specified disciplines.".into()];
            p.notes = vec!["Aside from Lay On Hands and Harm Touch, you will need to know the spell ID of the discipline to tell a bot to attempt to use it.".into()];
            p.example_format = vec![format!(
                "{arg0} [aggressive | defensive | spell ID]  [actionable, default: spawned]"
            )];
            p.examples_one = vec![
                "To tell all bots to use an aggressive discipline:".into(),
                format!("{arg0} aggressive spawned"),
            ];
            p.examples_two = vec![
                "To tell Warrior bots to use a defensive discipline:".into(),
                format!("{arg0} defensive byclass {}", 1),
            ];
            p.examples_three = vec![
                "To tell all bots to use their Fearless discipline:".into(),
                format!("{arg0} 4587 spawned"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.bot_class_race_hint(id).await;
            return;
        }
        let arg1 = sep.a(1);
        let (mut aggressive, mut defensive) = (false, false);
        let mut spell_id = u16::MAX;
        let mut tar = self.cmd_target(id);
        if arg1 == "aggressive" {
            aggressive = true;
        } else if arg1 == "defensive" {
            defensive = true;
        } else if sep.is_number(1) {
            let v = to_int(&arg1);
            if !u32::try_from(v).is_ok_and(|v| self.spells.is_valid(v)) {
                self.bot_msg(id, chat::YELLOW, "You must enter a valid spell ID.");
                return;
            }
            spell_id = v as u16;
        } else {
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("{arg0} help"),
                true,
                &format!("{arg0} help"),
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Incorrect argument, use {link} for information regarding this command."),
            );
            return;
        }
        let mut actionable = sep.a(2);
        let class_race = actionable == "byclass" || actionable == "byrace";
        if actionable.is_empty() {
            actionable = "spawned".into();
        }
        let next = sep.a(3);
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
        let (mut success, mut first_found) = (0u32, None);
        for &bot in &sbl {
            if !self.bot_valid_state(bot, id) {
                continue;
            }
            if spell_id == u16::MAX {
                let list: Vec<u16> = self.entity.npcs[&bot]
                    .bot
                    .as_deref()
                    .map(|b| {
                        b.spell_ai
                            .spells_of_type(if aggressive {
                                t::DISC_AGGRESSIVE
                            } else {
                                t::DISC_DEFENSIVE
                            })
                            .iter()
                            .rev()
                            .map(|e| e.spell.spellid)
                            .collect()
                    })
                    .unwrap_or_default();
                for sid in list {
                    let Some(spell) = self.spells.get(sid).cloned() else {
                        continue;
                    };
                    if !self.bot_disc_ready(bot, sid, "discipline") {
                        continue;
                    }
                    let has_disc_buff = self.entity.npcs.get(&bot).is_some_and(|n| {
                        n.buffs
                            .slots
                            .get(crate::buffs::DISC_SLOT)
                            .is_some_and(Option::is_some)
                    });
                    // ST_Self is 6
                    if spell.formula.buff_duration_formula != 0
                        && spell.formula.target_type == 6
                        && has_disc_buff
                    {
                        continue;
                    }
                    if tar.is_none() || (spell.formula.target_type == 6 && tar != Some(bot)) {
                        tar = Some(bot);
                    }
                    if self.bot_attempt_forced_cast_spell(bot, tar, sid, true) {
                        first_found.get_or_insert(bot);
                        success += 1;
                        spell_id = sid;
                    }
                }
            } else {
                let Some(spell) = self.spells.get(spell_id).cloned() else {
                    continue;
                };
                if !self.bot_can_use_bot_spell(bot, spell_id)
                    || !self.bot_disc_ready(bot, spell_id, "item")
                {
                    continue;
                }
                if tar.is_none() || (spell.formula.target_type == 6 && tar != Some(bot)) {
                    tar = Some(bot);
                }
                if self.bot_attempt_forced_cast_spell(bot, tar, spell_id, true) {
                    first_found.get_or_insert(bot);
                    success += 1;
                }
            }
        }
        if success == 0 {
            self.bot_msg(id, chat::YELLOW, "No bots were capable of doing that. This could be because they don't have the ability or things like Line of Sight, range, endurance, etc.");
            return;
        }
        let who = match (success, first_found) {
            (1, Some(f)) => self.bot_name_of(f),
            _ => success.to_string(),
        };
        let used = if success == 1 && first_found.is_some() {
            "used"
        } else {
            "of your bots used"
        };
        let text = if aggressive || defensive {
            format!(
                "{who} {used} {} {} discipline.",
                if aggressive { "an" } else { "a" },
                if aggressive {
                    "aggressive"
                } else {
                    "defensive"
                }
            )
        } else {
            format!(
                "{who} {used} their {} [#{spell_id}] discipline.",
                self.bot_spell_name(spell_id)
            )
        };
        self.bot_msg(id, chat::YELLOW, &text);
    }
}
