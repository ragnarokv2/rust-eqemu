//! `character_exp_modifiers`: the per-character experience modifiers (`Zone::exp_modifiers`,
//! `ZoneDatabase::LoadCharacterEXPModifier` / `SaveCharacterEXPModifier`, `Get/SetEXPModifierByCharID`).
//!
//! The values of the characters in the zone are on their `Client` (`exp_mod`: AA, exp), read at zone-in and
//! saved when the client is destroyed; `Character:EnableCharacterEXPMods` makes the kill experience use them
//! (`death::apply_exp`). Kept as upstream: the row lookup orders by `zone_id` ascending (a zone 0 row wins over
//! the zone's own), the save writes the loaded values for this zone and instance version, and
//! `Lua_Zone::SetEXPModifier(client, v)` sets the AA modifier.

use crate::Server;
use crate::db::{Db, cell};

/// `CharacterExpModifiersRepository::GetEXPModifier`: (aa, exp), 1.0 for both without a row
pub(crate) async fn read_row(db: &Db, character: u32, zone: u32, version: i32) -> (f32, f32) {
    let rows = db
        .raw(&format!(
            "SELECT aa_modifier, exp_modifier FROM {} WHERE `character_id` = {character} AND \
             (`zone_id` = {zone} OR `zone_id` = 0) AND (`instance_version` = {version} OR `instance_version` = -1) \
             ORDER BY `zone_id`, `instance_version` DESC LIMIT 1",
            db.t("character_exp_modifiers")
        ))
        .await;
    let Some(r) = rows.first() else {
        return (1.0, 1.0);
    };
    let f = |i| cell(r, i).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    (f(0), f(1))
}

/// `CharacterExpModifiersRepository::SetEXPModifier` (a REPLACE keyed by the character's row)
fn replace_sql(db: &Db, character: u32, zone: u32, version: i32, m: (f32, f32)) -> String {
    format!(
        "REPLACE INTO {} (`character_id`, `zone_id`, `instance_version`, `aa_modifier`, `exp_modifier`) \
         VALUES ({character}, {zone}, {version}, {}, {})",
        db.t("character_exp_modifiers"),
        m.0,
        m.1
    )
}

use eq_quest_lua::ExpModScope;

impl Server {
    fn zone_here(&self) -> Option<(u32, i32)> {
        self.zone
            .as_ref()
            .map(|z| (z.zone_id, i32::from(z.instance_version)))
    }

    fn client_by_character(&self, character: u32) -> Option<u16> {
        self.entity
            .clients
            .iter()
            .find(|(_, c)| c.character_id == character)
            .map(|(&id, _)| id)
    }

    /// `ZoneDatabase::LoadCharacterEXPModifier`
    pub(crate) async fn load_exp_modifier(&mut self, id: u16) {
        let (Some((zone, version)), Some(cid)) =
            (self.zone_here(), self.cl(id).map(|c| c.character_id))
        else {
            return;
        };
        let m = read_row(&self.db, cid, zone, version).await;
        if let Some(c) = self.cl(id) {
            c.exp_mod = m;
        }
    }

    /// `ZoneDatabase::SaveCharacterEXPModifier` (the client is leaving)
    pub(crate) async fn save_exp_modifier(&mut self, id: u16) {
        let (Some((zone, version)), Some((cid, m))) = (
            self.zone_here(),
            self.cl(id)
                .filter(|c| c.data_loaded)
                .map(|c| (c.character_id, c.exp_mod)),
        ) else {
            return;
        };
        let sql = replace_sql(&self.db, cid, zone, version, m);
        self.queue_sql(cid, sql).await;
    }

    /// `QuestHost::mob_get` keys of the loaded values: `MemEXPModifier` / `MemAAEXPModifier` of the client `id`,
    /// `MemEXPModifierByChar` / `MemAAEXPModifierByChar` of the character in `args[0]` (1.0 when it is not here)
    pub(crate) fn quest_exp_mod_get(&self, id: u16, key: &str, args: [f64; 2]) -> f64 {
        let by_char = key.ends_with("ByChar");
        let c = if by_char {
            self.client_by_character(args[0] as u32)
                .and_then(|i| self.entity.clients.get(&i))
        } else {
            self.entity.clients.get(&id)
        };
        let m = c.map_or((1.0, 1.0), |c| c.exp_mod);
        f64::from(if key.contains("AA") { m.0 } else { m.1 })
    }

    /// A script's write of one modifier (`aa`: the AA one, else the exp one) for `character`
    pub(crate) async fn set_exp_modifier(
        &mut self,
        character: u32,
        zone: u32,
        version: i32,
        value: f32,
        aa: bool,
        scope: ExpModScope,
    ) {
        let Some((here, here_version)) = self.zone_here() else {
            return;
        };
        let client = self.client_by_character(character);
        // the loaded pair of the character: 1.0 for one that is not in the zone
        let loaded = client.and_then(|i| self.cl(i).map(|c| c.exp_mod));
        if scope == ExpModScope::Loaded {
            // Zone::Set*: nothing for a character the zone has no entry for
            let (Some(i), Some(mut m)) = (client, loaded) else {
                return;
            };
            if aa {
                m.0 = value;
            } else {
                m.1 = value;
            }
            if let Some(c) = self.cl(i) {
                c.exp_mod = m;
            }
            let sql = replace_sql(&self.db, character, here, here_version, m);
            self.queue_sql(character, sql).await;
            return;
        }
        let mut m = loaded.unwrap_or((1.0, 1.0));
        if aa {
            m.0 = value;
        } else {
            m.1 = value;
        }
        self.db
            .raw(&replace_sql(&self.db, character, zone, version, m))
            .await;
        if scope == ExpModScope::Client
            && let Some(i) = client
        {
            self.load_exp_modifier(i).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_loaded_modifiers_are_set_and_read_per_character() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 41;
        c.data_loaded = true;
        let id = s.entity.add_client(c);
        assert_eq!(s.quest_exp_mod_get(id, "MemEXPModifier", [0.0; 2]), 1.0);
        s.set_exp_modifier(41, 0, -1, 1.5, false, ExpModScope::Loaded)
            .await;
        s.set_exp_modifier(41, 0, -1, 0.5, true, ExpModScope::Loaded)
            .await;
        assert_eq!(s.quest_exp_mod_get(id, "MemEXPModifier", [0.0; 2]), 1.5);
        assert_eq!(
            s.quest_exp_mod_get(0, "MemAAEXPModifierByChar", [41.0, 0.0]),
            0.5
        );
        // a character that is not here has 1.0, and a write for it changes nothing loaded
        assert_eq!(
            s.quest_exp_mod_get(0, "MemEXPModifierByChar", [99.0, 0.0]),
            1.0
        );
        s.set_exp_modifier(99, 0, -1, 3.0, false, ExpModScope::Loaded)
            .await;
        assert_eq!(
            s.quest_exp_mod_get(0, "MemEXPModifierByChar", [99.0, 0.0]),
            1.0
        );
    }

    #[tokio::test]
    async fn the_row_lookup_orders_by_zone_and_defaults_to_one() {
        crate::itest::with_scratch(&[("character_exp_modifiers", "")], |db| async move {
            assert_eq!(read_row(&db, 7, 10, -1).await, (1.0, 1.0));
            db.raw(&replace_sql(&db, 7, 10, -1, (2.0, 3.0))).await;
            assert_eq!(read_row(&db, 7, 10, 0).await, (2.0, 3.0));
            assert_eq!(read_row(&db, 7, 11, -1).await, (1.0, 1.0), "another zone");
            // a zone 0 row wins over the zone's own (ORDER BY zone_id ascending)
            db.raw(&replace_sql(&db, 7, 0, -1, (4.0, 5.0))).await;
            assert_eq!(read_row(&db, 7, 10, -1).await, (4.0, 5.0));
        })
        .await;
    }
}
