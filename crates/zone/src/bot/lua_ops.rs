//! `Bot::Escape` (bot.cpp:6870) and `Bot::Fling` (bot.cpp:6879): what `Lua_Bot::Escape` and `Lua_Bot::Fling` call.
//! The Lua `Bot` class (`bot_api.rs` of eq-quest-lua) calls these two.

use crate::Server;

/// `Bot::IsValidSubType(sub_type)` (bot.cpp:12972): `CommandedSubTypes::START..=END`, SingleTarget to Selo.
#[allow(dead_code)] // upstream has no caller either
pub(crate) fn is_valid_sub_type(sub_type: u16) -> bool {
    (1..=10).contains(&sub_type)
}

impl Server {
    /// `Bot::Escape`: the bot drops out of every hate list and goes invisible (no message, unlike a client's).
    pub(crate) fn bot_escape(&mut self, id: u16) {
        self.remove_from_targets(id, 0, false);
        self.set_invisible_plain(id);
    }

    /// `Bot::Fling(value, x, y, z, ignore_los, clip_through_walls, calculate_speed)`: levitation ends, then with the
    /// spot in sight (6 high) or `ignore_los` the bot's owner is sent the fling packet (a bot has no client of its own,
    /// the owner's client throws the bot; `GetBotOwner()->CastToClient()->FastQueuePacket`).
    pub(crate) fn bot_fling(
        &mut self,
        id: u16,
        value: f32,
        pos: [f32; 3],
        ignore_los: bool,
        clip_through_walls: bool,
        calculate_speed: bool,
    ) {
        // SpellEffect::Levitate
        self.buff_fade_by_effect(id, 57, None);
        let to = eq_quest_lua::LosTarget::Loc { pos, size: 6.0 };
        if !ignore_los && !self.quest_check_los(id, to) {
            return;
        }
        let Some((from, owner)) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| Some((n.position, n.bot.as_deref()?.owner?)))
        else {
            return;
        };
        let b = crate::quest_mob_ops::fling_packet(
            from,
            value,
            pos,
            clip_through_walls,
            calculate_speed,
        );
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.queue(eq_rof2::ops::OP_Fling, b);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;

    /// bot.cpp:6870-6905: a bot's escape clears it from every hate list; its fling goes to its owner's client
    /// with the speed worked out from the distance.
    #[tokio::test]
    async fn a_bot_escapes_and_is_flung_by_its_owners_client() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let row = BotData {
            bot_id: 8,
            owner_id: 42,
            name: "Flingbot".into(),
            class_: 1,
            race: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let bot = s.bot_spawn(bot_from_data(&row, None), owner).await.unwrap();
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(bot, 1, 1);
        s.bot_escape(bot);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(bot));
        let before = s.entity.clients[&owner].outbox.len();
        s.bot_fling(bot, 0.0, [100.0, 0.0, 0.0], true, false, true);
        let c = &s.entity.clients[&owner];
        assert!(c.outbox.len() > before, "the owner's client got the fling");
    }

    /// bot.cpp:12972 `IsValidSubType`: the commanded sub types 1..=10 only.
    #[test]
    fn only_the_commanded_sub_types_are_valid() {
        use super::is_valid_sub_type;
        assert!(!is_valid_sub_type(0));
        assert!((1..=10).all(is_valid_sub_type));
        assert!(!is_valid_sub_type(11));
    }

    /// bot.cpp:8699 `SendSpellAnim`: a spell that exists and a target make an OP_Action of type 231 for the clients
    /// close by; no target or no spell sends nothing.
    #[tokio::test]
    async fn a_bot_sends_a_spell_animation() {
        let (mut s, bot, npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(356, 0, 40, 0, false));
        s.cl(owner).unwrap().client_state = crate::client::ClientState::Connected;
        let actions = |s: &mut crate::Server| {
            let n = s
                .cl(owner)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_Action)
                .count();
            s.cl(owner).unwrap().outbox.clear();
            n
        };
        actions(&mut s);
        s.bot_send_spell_anim(bot, 0, 356);
        s.bot_send_spell_anim(bot, npc, 999);
        assert_eq!(actions(&mut s), 0);
        s.bot_send_spell_anim(bot, npc, 356);
        assert_eq!(actions(&mut s), 1);
    }
}

/// Which of a bot's three timer lists a Lua call names (`BotTimer::is_spell`, `is_disc`, `is_item`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimerKind {
    Spell,
    Disc,
    Item,
}

impl TimerKind {
    pub(crate) fn from_code(k: u8) -> TimerKind {
        match k {
            0 => TimerKind::Spell,
            1 => TimerKind::Disc,
            _ => TimerKind::Item,
        }
    }
}

impl Server {
    /// `Bot::GetSpellRecastRemainingTime(spell_id)`, `GetDisciplineReuseRemainingTime(spell_id)` and
    /// `GetItemReuseRemainingTime(item_id)`: what is left of the timer in ms (0 for none; 0 as the id is the first
    /// timer of the kind). An id that names no spell or item is 0 here (and says so to the owner: `bot_timer_op`).
    pub(crate) fn lua_timer_remaining(&self, bot: u16, kind: TimerKind, id: u32) -> u32 {
        let now = crate::timer::current_time64();
        let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) else {
            return 0;
        };
        let mut timers = b.spell_ai.timers.clone();
        match kind {
            TimerKind::Spell | TimerKind::Disc => {
                let spell_id = id as u16;
                let Some(timer_id) = self.lua_timer_spell(id) else {
                    return 0;
                };
                if kind == TimerKind::Spell {
                    timers.get_spell_recast_remaining_time(spell_id, timer_id, now)
                } else {
                    timers.get_disc_reuse_remaining_time(spell_id, timer_id, now)
                }
            }
            TimerKind::Item => {
                if id != 0 && self.get_item(id).is_none() {
                    return 0;
                }
                let recast_type = self.get_item(id).map_or(0, |i| i.RecastType);
                timers.get_item_reuse_remaining_time(id, recast_type, now)
            }
        }
    }

    /// The spell timer id of `spells[spell_id].timer_id`; `Some(0)` for spell 0, None for an id that is no spell.
    fn lua_timer_spell(&self, spell_id: u32) -> Option<u32> {
        if spell_id == 0 {
            return Some(0);
        }
        let id = u16::try_from(spell_id).ok()?;
        if !self.spells.is_valid(spell_id) {
            return None;
        }
        self.spells
            .get(id)
            .map(|s| s.extra.ints.endur_timer_index as u32)
    }

    /// The `Lua_Bot` timer calls that write or complain (`Bot::SetSpellRecastTimer`, `SetDisciplineReuseTimer`,
    /// `SetItemReuseTimer`, the three `Clear...Timer`, and the validity messages of the three gets). `op` 0 is a get
    /// (only the message of a bad id), 1 a set, 2 a clear; `value` is the recast delay or reuse time in ms (0 for the
    /// spell's or item's own).
    pub(crate) fn bot_timer_op(&mut self, bot: u16, op: u8, kind: TimerKind, id: u32, value: u32) {
        let now = crate::timer::current_time64();
        let spell = self.lua_timer_spell(id);
        let item = (kind == TimerKind::Item && id != 0).then(|| self.get_item(id));
        let (msg, bad) = match (op, kind) {
            (0, TimerKind::Spell) => (
                "Failed to get spell recast timer.".to_string(),
                spell.is_none(),
            ),
            (0, TimerKind::Disc) => (String::new(), false),
            (0, TimerKind::Item) => (
                "Failed to get item reuse timer.".to_string(),
                item.as_ref().is_some_and(|i| i.is_none()),
            ),
            (1, TimerKind::Spell) => (
                "Failed to set spell recast timer.".to_string(),
                spell.is_none() || id == 0,
            ),
            (1, TimerKind::Disc) => (
                "Failed to set discipline reuse timer.".to_string(),
                spell.is_none() || id == 0,
            ),
            (1, TimerKind::Item) => (
                "Failed to set item reuse timer.".to_string(),
                item.as_ref().is_none_or(|i| i.is_none()),
            ),
            (_, TimerKind::Spell) => (format!("{id} is not a valid spell ID."), spell.is_none()),
            // (upstream's message has a stray quote after the period)
            (_, TimerKind::Disc) => (format!("{id} is not a valid spell ID.'"), spell.is_none()),
            (_, TimerKind::Item) => (
                format!("{id} is not a valid item ID."),
                item.as_ref().is_some_and(|i| i.is_none()),
            ),
        };
        if bad {
            if !msg.is_empty() {
                self.bot_owner_message(bot, &msg);
            }
            return;
        }
        let recast = |s: &Self, spell_id: u32| {
            s.spells.get(spell_id as u16).map_or((0, 0), |sp| {
                (sp.formula.recast_time, sp.formula.recovery_time)
            })
        };
        let (recast_time, recovery_time) = recast(self, id);
        let item_data = item.flatten();
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        let t = &mut b.spell_ai.timers;
        let timer_id = spell.unwrap_or(0);
        match (op, kind) {
            (1, TimerKind::Spell) => t.set_spell_recast_timer(
                id as u16,
                timer_id,
                recast_time,
                recovery_time,
                value,
                now,
            ),
            (1, TimerKind::Disc) => {
                t.set_disc_reuse_timer(id as u16, timer_id, recast_time, recovery_time, value, now)
            }
            (1, TimerKind::Item) => {
                if let Some(i) = item_data {
                    t.set_item_reuse_timer(i.ID, i.RecastDelay as i32, i.RecastType, value, now);
                }
            }
            (2, TimerKind::Spell) => t.clear_spell_recast_timer(id as u16, timer_id, now),
            (2, TimerKind::Disc) => t.clear_disc_reuse_timer(id as u16, timer_id, now),
            (2, TimerKind::Item) => {
                t.clear_item_reuse_timer(id, item_data.map_or(0, |i| i.RecastType), now)
            }
            _ => {}
        }
    }
}
