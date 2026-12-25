//! #set crystals and #show quest_globals (zone/gm_commands, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, commify, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_sub_rest17(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetCrystals" => self.set_crystals(id, sep).await,
            "ShowQuestGlobals" => self.show_quest_globals(id).await,
            _ => return false,
        }
        true
    }

    async fn set_crystals(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(3) {
            self.gm_msg(id, "Usage: #setcrystals [ebon|radiant] [Amount]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let kind = sep.a(2).to_lowercase();
        let amount = to_int(&sep.a(3)) as u32;
        let (ebon, radiant) = (kind == "ebon", kind == "radiant");
        if !ebon && !radiant {
            self.gm_msg(id, "Usage: #setcrystals [ebon|radiant] [Amount]");
            return;
        }
        let item_id = self.rules.i(if ebon {
            "Zone:EbonCrystalItemID"
        } else {
            "Zone:RadiantCrystalItemID"
        }) as u32;
        if let Some(c) = self.cl(t) {
            if radiant {
                c.pp.currentRadCrystals = amount;
            } else {
                c.pp.currentEbonCrystals = amount;
            }
        }
        // Client::SaveCurrency, SendCrystalCounts
        self.save_client_currency(t).await;
        self.send_crystal_counts(t);
        self.load_items(vec![item_id]).await;
        let name = self
            .get_item(item_id)
            .map(|i| crate::item_data::ItemDataExt::name(&*i))
            .unwrap_or_default();
        let you = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{you} now {} {} {name}.",
                if id == t { "have" } else { "has" },
                commify(i64::from(amount))
            ),
        );
    }

    /// The quest globals of the target NPC, the caller and the zone (QGlobalCache::Combine), names once
    async fn show_quest_globals(&mut self, id: u16) {
        let target = self.gm_target(id);
        let (char_id, zone_id) = (
            self.entity.clients.get(&id).map_or(0, |c| c.character_id),
            self.zone.as_ref().map_or(0, |z| z.zone_id),
        );
        let npc_id = match target {
            Some(Tgt::Npc(n)) => self.entity.npcs.get(&n).map_or(0, |x| x.npc_type.npc_id),
            _ => 0,
        };
        let sql = format!(
            "SELECT name, `value` FROM {} WHERE (npcid = 0 OR npcid = {npc_id}) AND (charid = 0 OR charid = {char_id}) \
             AND (zoneid = 0 OR zoneid = {zone_id}) AND (expdate IS NULL OR expdate > {sql_unix}) \
             ORDER BY npcid DESC, charid DESC, zoneid DESC, name",
            self.db.t("quest_globals"),
            sql_unix = eq_clock::sql_unix_time()
        );
        let rows = self.db.raw(&sql).await;
        let mut seen: Vec<String> = vec![];
        let mut n = 0;
        for r in &rows {
            let t = |i: usize| String::from_utf8_lossy(r[i].as_deref().unwrap_or(b"")).into_owned();
            let name = t(0);
            if seen.contains(&name) {
                continue;
            }
            n += 1;
            self.gm_msg(
                id,
                &format!("Quest Global {n} | Name: {name} Value: {}", t(1)),
            );
            seen.push(name);
        }
        self.gm_msg(
            id,
            &format!("{n} Quest Global{} found.", if n != 1 { "s" } else { "" }),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn crystals_and_quest_globals() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#set crystals").await,
            ["Usage: #setcrystals [ebon|radiant] [Amount]"]
        );
        let r = run(&mut s, a, "#set crystals ebon 5").await;
        assert!(r[0].starts_with("You now have 5 "), "{r:?}");
        let cur = s.entity.clients[&a].pp.currentEbonCrystals;
        assert_eq!(cur, 5);
        assert_eq!(
            run(&mut s, a, "#show quest_globals").await,
            ["0 Quest Globals found."]
        );
    }
}
