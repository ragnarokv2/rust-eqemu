//! Quest events of looting and considering: a GM bot summons a rat that carries a ration, considers it
//! (OP_Consider, EVENT_CONSIDER), kills it with `#damage`, considers the corpse (EVENT_CONSIDER_CORPSE) and
//! loots the ration (EVENT_LOOT of the player, EVENT_LOOT_ZONE of the zone script). Global scripts record the
//! arguments upstream passes (zone/lua_parser_events.cpp) in data buckets. Runs a real stack (scratch
//! tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_consider(e) eq.set_data("g7l:consider", e.entity_id .. " " .. e.other:GetName()) end
function event_consider_corpse(e) eq.set_data("g7l:consider_corpse", e.self:GetCleanName()) end
function event_loot(e) eq.set_data("g7l:loot", e.item:GetID() .. " " .. e.corpse:GetCleanName()) end
"#;

const ZONE: &str = r#"
function event_loot_zone(e) eq.set_data("g7l:loot_zone", e.item:GetID() .. " " .. e.other:GetName()) end
"#;

/// OP_Consider / OP_ConsiderCorpse of target `t` (Consider_Struct, 20 bytes: player and target ids).
fn consider(me: u32, t: u32) -> Vec<u8> {
    let mut b = vec![0u8; 20];
    b[0..4].copy_from_slice(&me.to_le_bytes());
    b[4..8].copy_from_slice(&t.to_le_bytes());
    b
}

#[test]
fn group7_consider_and_loot_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id = 1425"),
        "INSERT INTO {p}loottable (id, name, mincash, maxcash, avgcoin) VALUES (1900031, 'g7l', 0, 0, 0)".to_string(),
        "INSERT INTO {p}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900031, 1900031, 1, 0, 0, 100)".to_string(),
        "INSERT INTO {p}lootdrop (id, name) VALUES (1900031, 'g7l drop')".to_string(),
        "INSERT INTO {p}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900031, 1425, 1, 0, 100, 1)".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES (1900031, 'Looter_Gl', 2, 1, 1, 3, 0, 1, 1900031)".to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900031, 'g7l1900031')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900031, 1900031, 100)".to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900031, 1900031, '{short}', 0, x + 2, y, z, 0, 600, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        std::fs::write(global.join("global_zone.lua"), ZONE).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("quibblegm", "Quibblegm").await;
        st.enter(&mut gm, "Quibblegm").await;
        gm.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("Looter")),
            Duration::from_secs(15),
        )
        .await
        .expect("the looter spawns");
        let npc = gm
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.is_npc && s.info.name.contains("Looter"))
                    .map(|s| s.info.id)
            })
            .unwrap();
        let me = gm.with_model(|m| m.me.id as u32);
        gm.target_id(npc as u16);
        gm.send_raw(ops::OP_Consider, consider(me, npc));
        gm.say("#summon");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("#damage 99999");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.send_raw(ops::OP_ConsiderCorpse, consider(me, npc));
        let items0 = gm.op_count(ops::OP_ItemPacket);
        gm.loot_request(npc);
        assert!(
            gm.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await
        );
        gm.loot_item(npc, 23);
        gm.end_loot(npc);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // the NPC's wire name carries a numeric suffix; GetCleanName has spaces for underscores
        for (ev, want) in [
            ("consider", "Looter_Gl"),
            ("consider_corpse", "Quibblegm"),
            ("loot", "1425 Looter Gl"),
            ("loot_zone", "1425 Quibblegm"),
        ] {
            let q = format!(
                "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7l:{ev}%' LIMIT 1"
            );
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            let v = v.unwrap_or_else(|| panic!("no bucket g7l:{ev}"));
            assert!(v.contains(want), "{ev}: {v}");
        }
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_zone.lua"));
    });
}
