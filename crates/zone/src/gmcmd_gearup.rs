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
    pub(crate) async fn cmd_gearup(&mut self, id: u16, sep: &Sep) {
        // a GM may gear up a targeted player (bots are not ported)
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0);
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) if gm => t,
            _ => id,
        };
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
        let Some((class, level)) = self.entity.clients.get(&t).map(|c| (c.class_, c.level)) else {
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
            let Some(c) = self.entity.clients.get(&t) else {
                return;
            };
            let has = c.items.inv.has_item(item_id, 1, INV_WHERE_WORN) != -1;
            let can_wear = !crate::inventory::check_lore_conflict(&c.items.inv, &item) && !has;
            if !can_wear {
                already += 1;
            }
            let usable = |key| self.quest_mob_reads(t, key, [f64::from(item_id), 0.0]) == Some(1.0);
            if can_wear && usable("CanClassEquipItem") && usable("CanRaceEquipItem") {
                taken.push(slot);
                self.summon_item(t, item_id, 0, [0; 6], false, slot, (0, 0, 0))
                    .await;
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
