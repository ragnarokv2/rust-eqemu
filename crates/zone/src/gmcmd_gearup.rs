//! `#gearup [expansion]` (zone/gm_commands/gearup.cpp): the best armor set rows of `tool_gearup_armor_sets` for
//! the class and level are summoned into their worn slots. Not ported: downloading and sourcing the table's SQL
//! from GitHub when it is missing (a zone does not run SQL fetched at run time; the message names the file).

use crate::Server;
use crate::db::cell;
use crate::gmcmd::Sep;
use crate::gmcmd_cmds::Tgt;
use crate::inventory_profile::INV_WHERE_WORN;

const TABLE: &str = "tool_gearup_armor_sets";

impl Server {
    /// gearup.cpp:26-35: a targeted bot, a targeted player for a GM, else the caller; true for a bot.
    fn gearup_target(&self, id: u16) -> (u16, bool) {
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0);
        match self.gm_target(id) {
            Some(Tgt::Client(t)) if gm => (t, false),
            Some(Tgt::Npc(n)) if self.entity.npcs.get(&n).is_some_and(|n| n.bot.is_some()) => {
                (n, true)
            }
            _ => (id, false),
        }
    }

    /// gearup.cpp:151-156: `CanClassEquipItem` and `CanRaceEquipItem`; a bot's race is waived by
    /// Bots:AllowBotEquipAnyRaceGear.
    fn gearup_usable(&self, t: u16, is_bot: bool, item_id: u32) -> bool {
        let can = |key| self.quest_mob_reads(t, key, [f64::from(item_id), 0.0]) == Some(1.0);
        can("CanClassEquipItem")
            && (can("CanRaceEquipItem")
                || (is_bot && self.rules.b("Bots:AllowBotEquipAnyRaceGear")))
    }

    pub(crate) async fn cmd_gearup(&mut self, id: u16, sep: &Sep) {
        let (t, is_bot) = self.gearup_target(id);
        let table = self.db.t(TABLE);
        if self
            .db
            .raw(&format!("SHOW TABLES LIKE '{table}'"))
            .await
            .is_empty()
        {
            self.gm_msg(
                id,
                &format!(
                    "Table [{TABLE}] does not exist. Source utils/sql/git/optional/2020_07_20_tool_gearup_armor_sets.sql to install it."
                ),
            );
            return;
        }
        let Some((class, level)) = self.entity.mob_ref(t).map(|m| (m.class_, m.level)) else {
            return;
        };
        let expansion = sep.a(1);
        // upstream puts the argument into the query as it is; only a number is taken here
        let filter = if expansion.is_empty() {
            String::new()
        } else if crate::gmcmd::is_number(&expansion) {
            format!(" AND `expansion` = {}", crate::gmcmd::to_int(&expansion))
        } else {
            self.gm_msg(id, "Usage: #gearup [expansion number]");
            return;
        };
        let rows = self
            .db
            .raw(&format!(
                "SELECT item_id, slot FROM {table} WHERE `class` = {class} AND `level` = {level}{filter} \
                 ORDER BY score DESC, expansion DESC"
            ))
            .await;
        let (mut equipped, mut already) = (0, 0);
        let mut taken: Vec<u16> = vec![];
        for r in &rows {
            let num = |i| cell(r, i).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let item_id = num(0);
            let mut slot = num(1) as u16;
            if taken.contains(&slot) {
                // the second ear, finger and wrist (EQ::invslot slotEar1 1, slotFinger1 15, slotWrist1 9)
                slot = match slot {
                    1 => 4,
                    15 => 16,
                    9 => 10,
                    _ => slot,
                };
            }
            if taken.contains(&slot) {
                continue;
            }
            self.load_items(vec![item_id]).await;
            let Some(item) = self.get_item(item_id) else {
                continue;
            };
            let can_wear = if is_bot {
                self.bot_has_item(t, item_id) == -1 && !self.bot_check_lore_conflict(t, &item)
            } else {
                let Some(c) = self.entity.clients.get(&t) else {
                    return;
                };
                c.items.inv.has_item(item_id, 1, INV_WHERE_WORN) == -1
                    && !crate::inventory::check_lore_conflict(&c.items.inv, &item)
            };
            if !can_wear {
                already += 1;
            }
            if can_wear && self.gearup_usable(t, is_bot, item_id) {
                taken.push(slot);
                if is_bot {
                    self.bot_add_item(t, slot as i16, item_id, -1, false, [0; 6])
                        .await;
                } else {
                    self.summon_item(t, item_id, 0, [0; 6], false, slot, (0, 0, 0))
                        .await;
                }
                equipped += 1;
            }
        }
        self.gm_msg(
            id,
            &format!("Equipped items [{equipped}] already had [{already}] items equipped"),
        );
        if !expansion.is_empty() {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT expansion FROM {table} WHERE class = {class} AND level = {level} GROUP BY expansion"
            ))
            .await;
        self.gm_msg(id, "Choose Armor by Expansion:");
        let mut message = String::new();
        for r in &rows {
            let e = cell(r, 0)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let name = crate::gmcmd_rest26::EXPANSION_NAMES
                .get(e)
                .copied()
                .unwrap_or("");
            let link = self.shard_link(&format!("#gearup {e}"), name).await;
            message += &format!("[{link}] ");
            if message.len() > 2000 {
                self.gm_msg(id, &message);
                message.clear();
            }
        }
        if !message.is_empty() {
            self.gm_msg(id, &message);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::spell_effects::tests::zone_fixture;

    /// gearup.cpp:26-35 and :151-156: a targeted bot is geared, and Bots:AllowBotEquipAnyRaceGear lets it wear
    /// another race's gear. Before, a targeted bot was passed over and the caller was geared instead.
    #[tokio::test]
    async fn gearup_gears_a_targeted_bot_under_the_race_rule() {
        let (mut s, me, npc) = zone_fixture();
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(npc);
        assert_eq!(s.gearup_target(me), (me, false), "a plain NPC");
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 1,
            class_: 1,
            race: 1,
            level: 10,
            hp: 100,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(bot);
        assert_eq!(s.gearup_target(me), (bot, true));
        // a warrior's item for barbarians only, on a human bot
        let mut item: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        item.ID = 9001;
        item.Classes = 1;
        item.Races = 2;
        let mut items = crate::item_data::DbItems::default();
        items.insert(item);
        s.items.source = Box::new(items);
        assert!(!s.gearup_usable(bot, true, 9001));
        // GetBaseRace: an illusion does not change what it may wear
        s.entity.npcs.get_mut(&bot).unwrap().race = 2;
        assert!(!s.gearup_usable(bot, true, 9001));
        s.rules.set("Bots:AllowBotEquipAnyRaceGear", "true");
        assert!(s.gearup_usable(bot, true, 9001));
        assert!(!s.gearup_usable(bot, false, 9001), "the rule is the bot's");
    }

    /// gearup.cpp:71-190: `#gearup` on a bot puts the best rows of the bot's class and level on the bot and into
    /// `bot_inventories`, replaces what it wore there and gives the caller nothing.
    /// (A second run puts the next best chest on, as upstream: a slot counts as filled only by what this run equips.)
    #[tokio::test]
    async fn gearup_puts_the_rows_on_the_bot_and_into_the_database() {
        crate::itest::with_scratch(&[], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            let table = db.t(super::TABLE);
            let mut sql = eq_db_repos::bot_scratch::statements(&prefix);
            sql.push(format!("DROP TABLE IF EXISTS `{table}`"));
            sql.push(format!(
                "CREATE TABLE `{table}` (`class` INT, `level` INT, `slot` INT, `item_id` INT, `score` INT, `expansion` INT)"
            ));
            // the bot is a level 10 warrior: two chests (the better one is worn), a pair of wrists, another class
            sql.push(format!(
                "INSERT INTO `{table}` VALUES (1,10,17,9001,5,0), (1,10,17,9002,9,0), (1,10,9,9003,5,0), \
                 (1,10,9,9004,4,0), (2,10,13,9005,9,0), (1,11,13,9005,9,0)"
            ));
            for q in &sql {
                assert!(db.raw_ok(q).await.is_some(), "{q}");
            }
            let (mut s, me, _) = zone_fixture();
            s.db = db.clone();
            let mut items = crate::item_data::DbItems::default();
            for id in 9001..=9005 {
                let mut item: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
                item.ID = id;
                item.Classes = 65535;
                item.Races = 65535;
                item.Slots = 0x7f_ffff;
                items.insert(item);
            }
            s.items.source = Box::new(items);
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 1,
                class_: 1,
                race: 1,
                level: 10,
                hp: 100,
                ..Default::default()
            };
            let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
            s.entity.clients.get_mut(&me).unwrap().combat.target = Some(bot);
            s.bot_add_item(bot, 17, 9001, -1, false, [0; 6]).await;
            s.cmd_gearup(me, &crate::gmcmd::Sep::new(b"#gearup")).await;
            let mut worn = vec![];
            for r in db
                .raw(&format!(
                    "SELECT slot_id, item_id FROM `{prefix}bot_inventories` WHERE bot_id = 1 ORDER BY slot_id"
                ))
                .await
            {
                let n = |i| crate::db::cell(&r, i).unwrap().parse::<u32>().unwrap();
                worn.push((n(0), n(1)));
            }
            assert_eq!(worn, [(9, 9003), (10, 9004), (17, 9002)]);
            assert!(s.bot_has_item(bot, 9002) == 17 && s.bot_has_item(bot, 9001) == -1);
            let inv = &s.entity.clients[&me].items.inv;
            assert_eq!(inv.has_item(9002, 1, 0xff), -1, "not the caller's");
        })
        .await;
    }
}
