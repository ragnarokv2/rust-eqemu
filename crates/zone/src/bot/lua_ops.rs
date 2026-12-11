//! `Bot::Escape` (bot.cpp:6870) and `Bot::Fling` (bot.cpp:6879): what `Lua_Bot::Escape` and `Lua_Bot::Fling` call.
//! The Lua `Bot` class (`bot_api.rs` of eq-quest-lua) calls these two.

use crate::Server;

/// `Bot::IsValidSubType(sub_type)` (bot.cpp:12972): `CommandedSubTypes::START..=END`, SingleTarget to Selo.
#[allow(dead_code)] // upstream has no caller either
pub(crate) fn is_valid_sub_type(sub_type: u16) -> bool {
    (1..=10).contains(&sub_type)
}

impl Server {
    /// `Bot::SendSpellAnim(target_id, spell_id)` (bot.cpp:8699): an OP_Action of type 231 for the spell, from the bot
    /// to the target, to the clients within `Range:SpellParticles`.
    pub(crate) fn bot_send_spell_anim(&mut self, id: u16, target: u16, spell: u16) {
        if target == 0 || self.spells.get(spell).is_none() {
            return;
        }
        let Some(heading) = self.entity.npcs.get(&id).map(|n| n.position[3]) else {
            return;
        };
        let mut a: eq_rof2::structs::emu::Action_Struct = eq_rof2::pod::zeroed();
        a.target = target;
        a.source = id;
        a.r#type = 231;
        a.spell = spell;
        a.hit_heading = heading;
        let range = self.rules.i("Range:SpellParticles") as f32;
        self.entity.queue_close_clients(
            id,
            false,
            range,
            eq_rof2::ops::OP_Action,
            eq_rof2::pod::bytes(&a),
        );
    }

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
