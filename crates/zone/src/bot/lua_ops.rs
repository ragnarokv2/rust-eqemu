//! `Bot::Escape` (bot.cpp:6870) and `Bot::Fling` (bot.cpp:6879): what `Lua_Bot::Escape` and `Lua_Bot::Fling` call.
//! The Lua `Bot` class itself (B8) calls these two.

use crate::Server;

impl Server {
    /// `Bot::Escape`: the bot drops out of every hate list and goes invisible (no message, unlike a client's).
    // shortcut: no caller until the Lua `Bot` class (B8) binds it
    #[allow(dead_code)]
    pub(crate) fn bot_escape(&mut self, id: u16) {
        self.remove_from_targets(id, 0, false);
        self.set_invisible_plain(id);
    }

    /// `Bot::Fling(value, x, y, z, ignore_los, clip_through_walls, calculate_speed)`: levitation ends, then with the
    /// spot in sight (6 high) or `ignore_los` the bot's owner is sent the fling packet (a bot has no client of its own,
    /// the owner's client throws the bot; `GetBotOwner()->CastToClient()->FastQueuePacket`).
    // shortcut: no caller until the Lua `Bot` class (B8) binds it
    #[allow(dead_code)]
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
}
