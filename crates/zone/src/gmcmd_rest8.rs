//! #show spells, #show keyring and #set ooc_mute (zone/gm_commands/show and set, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::Sep;
use crate::gmcmd_cmds::Tgt;
use crate::item_data::ItemDataExt;

/// Chat::LightBlue
const LIGHT_BLUE: u32 = 4;

impl Server {
    pub(crate) async fn run_sub_rest8(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowSpells" => self.show_spells(id, sep),
            "ShowKeyring" => self.show_keyring(id).await,
            "SetOOCMute" => self.set_ooc_mute(id, sep),
            _ => return Box::pin(self.run_sub_rest10(id, func, sep)).await,
        }
        true
    }

    fn sub_client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    fn show_spells(&mut self, id: u16, sep: &Sep) {
        let t = self.sub_client_target(id);
        let which = sep.a(2).to_lowercase();
        let disciplines = which == "disciplines";
        if !disciplines && which != "spells" {
            self.gm_msg(
                id,
                "Usages: #show spells disciplines - Show your or your target's learned disciplines",
            );
            self.gm_msg(
                id,
                "Usages: #show spells spells - Show your or your target's memorized spells",
            );
            return;
        }
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let ids: Vec<u32> = if disciplines {
            let v = c.pp.disciplines.values;
            v.to_vec()
        } else {
            let v = c.pp.mem_spells;
            v.to_vec()
        };
        let found: Vec<(usize, u16, String)> = ids
            .iter()
            .enumerate()
            .filter(|(_, s)| self.spells.is_valid(**s))
            .map(|(i, s)| {
                let n = self
                    .spells
                    .get(*s as u16)
                    .map(|x| x.name.clone())
                    .unwrap_or_default();
                (i, *s as u16, n)
            })
            .collect();
        let word = if disciplines { "Discipline" } else { "Spell" };
        if found.is_empty() {
            let you = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!(
                    "{you} {} not have any {}s {}.",
                    if id == t { "do" } else { "does" },
                    word.to_lowercase(),
                    if disciplines { "learned" } else { "memorized" }
                ),
            );
            return;
        }
        let mut rows = vec![vec![
            "Slot".to_string(),
            word.to_string(),
            "Spell ID".to_string(),
        ]];
        for (i, s, n) in &found {
            rows.push(vec![
                i.to_string(),
                n.clone(),
                crate::gmcmd::commify(i64::from(*s)),
            ]);
        }
        let table = Self::table(&rows);
        if table.len() >= 4096 {
            for (i, s, n) in &found {
                self.gm_msg(id, &format!("{i}. {n} ({s})"));
            }
            return;
        }
        let who = if id == t {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        };
        self.send_popup(id, &format!("{word}s for {who}"), &table);
    }

    async fn show_keyring(&mut self, id: u16) {
        let t = self.sub_client_target(id);
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let (cid, own) = (
            c.character_id,
            String::from_utf8_lossy(&c.name).into_owned(),
        );
        let message = if id != t {
            format!("Keys on Keyring for {own}:")
        } else {
            "Keys on Keyring:".to_string()
        };
        if let Some(c) = self.cl(id) {
            c.message(LIGHT_BLUE, &message);
        }
        let sql = format!(
            "SELECT item_id FROM `{}` WHERE char_id = {cid}",
            self.db.t("keyring")
        );
        let ids: Vec<u32> = self
            .db
            .raw(&sql)
            .await
            .iter()
            .filter_map(|r| r[0].as_deref())
            .map(|v| crate::strings::to_unsigned_int(&String::from_utf8_lossy(v)))
            .collect();
        self.load_items(ids.clone()).await;
        for item_id in ids {
            // the item link is plain text here
            if let Some(item) = self.get_item(item_id) {
                let name = ItemDataExt::name(&*item);
                if let Some(c) = self.cl(id) {
                    c.message(LIGHT_BLUE, &name);
                }
            }
        }
    }

    /// ServerOOCMute_Struct { is_muted bool }
    fn set_ooc_mute(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set ooc_mute [on|off]");
            return;
        }
        let muted = crate::gmcmd::to_bool(&sep.a(2));
        self.world
            .send(crate::worldops::OP_OOC_MUTE, &[u8::from(muted)]);
        self.gm_msg(
            id,
            &format!(
                "Server OOC is {} muted.",
                if muted { "now" } else { "no longer" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn show_spells_keyring_and_ooc_mute() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#show spells").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#show spells disciplines").await,
            ["You do not have any disciplines learned."]
        );
        assert_eq!(
            run(&mut s, a, "#show spells spells").await,
            ["You do not have any spells memorized."]
        );
        assert_eq!(
            run(&mut s, a, "#set ooc_mute").await,
            ["Usage: #set ooc_mute [on|off]"]
        );
        assert_eq!(
            run(&mut s, a, "#set ooc_mute on").await,
            ["Server OOC is now muted."]
        );
    }
}
