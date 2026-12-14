//! `Bot::SetLevel`, `Bot::CalcBotStats` and `Bot::LevelBotWithClient` (zone/bot.cpp:3811, 7355, 4002): a bot that
//! takes its owner's level, and the bots of a client that levels with it (`Bots:BotLevelsWithOwner`, from
//! `Client::SetEXP`).
//!
//! shortcuts: the `statsupdate` option is read from what the owner set in this zone (a value saved
//! earlier is not read here: the caller is not async); `AI_AddBotSpells` runs at the bot's next `Process`; the
//! taunt and monk attack timers of `CalcBotStats` are the AI's.

use crate::Server;

/// `Chat::Yellow`
const YELLOW: u32 = 15;
/// `Client::booStatsUpdate`
const OPTION_STATS_UPDATE: u16 = 1;

impl Server {
    /// `Bot::SetLevel(level)`: a level of 0 is ignored.
    pub(crate) fn bot_set_level(&mut self, bot: u16, level: u8) {
        if level > 0
            && let Some(n) = self.entity.npcs.get_mut(&bot)
        {
            n.level = level;
        }
    }

    /// `Bot::GenerateSpecialAttacks` (bot.cpp:6183): a monk, warrior, ranger or berserker of level 60 or more
    /// has the triple attack special ability.
    pub(crate) fn bot_generate_special_attacks(&mut self, bot: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&bot)
            && matches!(n.class_, 1 | 4 | 7 | 16)
            && n.level >= 60
        {
            n.ai.special[crate::special_attacks::spec::TRIPLE_ATTACK] = 1;
        }
    }

    /// `Bot::CalcBotStats(showtext)`: the bot takes its owner's level, its skills are the caps of the level (read
    /// from the caps where they are used), and the stats, resists and hit points are calculated again.
    pub(crate) fn bot_calc_bot_stats(&mut self, bot: u16, showtext: bool) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let name = self.bot_clean_name(bot);
        if showtext {
            self.bot_msg(owner, YELLOW, &format!("Updating {name}..."));
        }
        let owner_level = self.entity.clients.get(&owner).map_or(0, |c| c.level);
        if owner_level != 0
            && self
                .entity
                .npcs
                .get(&bot)
                .is_some_and(|n| n.level != owner_level)
        {
            self.bot_set_level(bot, owner_level);
        }
        // taunt_timer.Start(1000) and, for a monk of level 10 or more, monkattack_timer.Start(1000)
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            let (monk, lv) = (n.class_ == 7, n.level);
            if let Some(b) = n.bot.as_deref_mut() {
                b.process.taunt.start(1000);
                if monk && lv >= 10 {
                    b.process.monk_attack.start(1000);
                }
            }
        }
        // LoadAAs, GenerateSpecialAttacks
        self.bot_generate_special_attacks(bot);
        // CalcBonuses
        self.bot_calc_vitals(bot);
        if showtext {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return;
            };
            let c = n.bot.as_deref().map(|b| b.calc.clone()).unwrap_or_default();
            let line1 = format!(
                "Level: {} HP: {} AC: {} Mana: {} STR: {} STA: {} DEX: {} AGI: {} INT: {} WIS: {} CHA: {}",
                n.level,
                n.mob.max_hp,
                n.npc_type.combat.ac,
                n.mob.max_mana,
                c.stats[0],
                c.stats[1],
                c.stats[3],
                c.stats[2],
                c.stats[4],
                c.stats[5],
                c.stats[6]
            );
            // MR, FR, DR, PR, CR, Corrup are stored in that order
            let r = c.resists;
            let line2 = format!(
                "Resists-- Magic: {}, Poison: {}, Fire: {}, Cold: {}, Disease: {}, Corruption: {}.",
                r[0], r[3], r[1], r[4], r[2], r[5]
            );
            self.bot_msg(owner, YELLOW, &format!("{name} has been updated."));
            self.bot_msg(owner, YELLOW, &line1);
            self.bot_msg(owner, YELLOW, &line2);
        }
    }

    /// `Bot::LevelBotWithClient(c, new_level, send_appearance)`: every spawned bot of the client that is not at
    /// the client's level is brought to it with `CalcBotStats`, healed or capped, and told to the zone.
    pub(crate) fn bot_level_with_client(
        &mut self,
        client: u16,
        new_level: u8,
        send_appearance: bool,
    ) {
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        let (cid, c_level) = (c.character_id, c.level);
        let stats_update = self
            .bot_commands
            .owner_opts
            .get(&(cid, OPTION_STATS_UPDATE))
            .copied()
            .unwrap_or(false);
        let bots = self.spawned_bots_of(client);
        for b in bots {
            if self.entity.npcs.get(&b).is_none_or(|n| n.level == c_level) {
                continue;
            }
            // EVENT_LEVEL_DOWN / EVENT_LEVEL_UP with the size of the change
            let change =
                i32::from(new_level) - self.entity.npcs.get(&b).map_or(0, |n| i32::from(n.level));
            let event = if change < 0 {
                crate::quest::Event::LevelDown
            } else {
                crate::quest::Event::LevelUp
            };
            self.quest_event_npc(event, b, None, &change.abs().to_string(), 0, &[]);
            self.bot_calc_bot_stats(b, stats_update);
            if send_appearance {
                // SendLevelAppearance
                self.npc_level_glow(b);
            }
            if !self.rules.b("Bots:BotHealOnLevel") {
                // `if (GetHP() > CalcMaxHP()) SetHP(CalcMaxHP())`: bot_calc_vitals did the cap
            } else if let Some(n) = self.entity.npcs.get_mut(&b) {
                n.mob.current_hp = n.mob.max_hp;
                n.mob.mana = n.mob.max_mana;
            }
            self.bot_send_hp_update(b);
            // SendAppearancePacket(WhoLevel, new_level, true, true)
            self.send_appearance(b, 1, u32::from(new_level), false);
            // AI_AddBotSpells(GetBotSpellID()) at the next Process
            if let Some(p) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                p.process.reload_spells = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;

    /// bot.cpp:6183 `Bot::GenerateSpecialAttacks`: triple attack for a monk, warrior, ranger or berserker of level 60+.
    #[tokio::test]
    async fn a_bot_of_level_60_gets_triple_attack_by_class() {
        use crate::special_attacks::spec::TRIPLE_ATTACK;
        let (mut s, bot, _npc, _owner) = world().await;
        let set = |s: &mut crate::Server, class: u8, level: u8| {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.ai.special[TRIPLE_ATTACK] = 0;
            n.class_ = class;
            n.level = level;
            s.bot_generate_special_attacks(bot);
            s.entity.npcs[&bot].ai.special[TRIPLE_ATTACK]
        };
        assert_eq!(set(&mut s, 7, 59), 0);
        assert_eq!(set(&mut s, 2, 60), 0, "a cleric never");
        for class in [1, 4, 7, 16] {
            assert_eq!(set(&mut s, class, 60), 1);
        }
    }

    /// bot.cpp:3811, 4002, 7355, exp.cpp:827: a level of 0 is ignored; a client that levels takes its spawned bots with
    /// it (with `Bots:BotLevelsWithOwner`): the level, the maximum hit points, the heal rule, the who-level
    /// appearance, the spells list again at the next Process; a bot at the client's level is left alone.
    #[tokio::test]
    async fn the_bots_level_with_their_owner() {
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.rules.set("Bots:BotLevelsWithOwner", "true");
        s.bot_set_level(bot, 0);
        assert_eq!(s.entity.npcs[&bot].level, 20);
        s.bot_calc_vitals(bot);
        let (hp20, level) = (s.entity.npcs[&bot].mob.max_hp, 20u8);
        s.entity.npcs.get_mut(&bot).unwrap().mob.current_hp = 1;
        // the client goes from level 24 to 25
        s.entity.clients.get_mut(&owner).unwrap().level = 25;
        s.entity.clients.get_mut(&owner).unwrap().pp.level = 25;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.client_exp_changed(owner, 24, 0).await;
        let n = &s.entity.npcs[&bot];
        assert_eq!(n.level, 25);
        assert!(n.mob.max_hp > hp20 && level < n.level);
        // BotHealOnLevel is off: the hit points are not filled
        assert_eq!(n.mob.current_hp, 1);
        assert!(n.bot.as_deref().unwrap().process.reload_spells);
        // the next Process loads the spells again
        s.bot_process(bot).await;
        assert!(
            !s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .process
                .reload_spells
        );

        // healed on level, and a bot already at the level is not touched
        s.rules.set("Bots:BotHealOnLevel", "true");
        s.entity.clients.get_mut(&owner).unwrap().level = 26;
        s.bot_level_with_client(owner, 26, false);
        let n = &s.entity.npcs[&bot];
        assert_eq!((n.level, n.mob.current_hp), (26, n.mob.max_hp));
        s.entity.npcs.get_mut(&bot).unwrap().mob.current_hp = 5;
        s.bot_level_with_client(owner, 26, false);
        assert_eq!(s.entity.npcs[&bot].mob.current_hp, 5);
    }

    /// bot.cpp:7355: `CalcBotStats` with the text tells the owner what it did.
    #[tokio::test]
    async fn calc_bot_stats_tells_the_owner() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().level = 30;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.bot_calc_bot_stats(bot, true);
        assert_eq!(s.entity.npcs[&bot].level, 30);
        let said = |s: &crate::Server, t: &[u8]| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(t.len()).any(|w| w == t))
        };
        assert!(said(&s, b"Updating "));
        assert!(said(&s, b"has been updated."));
        assert!(said(&s, b"Resists-- Magic:"));
    }
}
