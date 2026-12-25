//! EVENT_WEAPON_PROC: a GM bot fights an NPC with the Herbalist's Spade (item 5818, a proc spell 133) in its hand,
//! `Combat:AvgProcsPerMinute` raised so that every swing procs. The item's script
//! (`global/items/5818.lua`) records the owner, the target and the spell (zone/lua_parser_events.cpp:
//! handle_item_proc: `e.owner`, `e.target`, `e.spell`). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const ITEM: &str = r#"
function event_weapon_proc(e)
  eq.set_data("g7p2:weapon_proc", e.owner:GetName() .. " " .. e.spell:ID())
end
"#;

#[test]
fn group7_weapon_proc_event() {
    let tweaks = vec![
        "UPDATE {p}npc_types SET hp = 100000, mindmg = 0, maxdmg = 0, level = 1, AC = 0".to_string(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 5818".to_string(),
        // the proc works at level 1 (the real one wants 49)
        "UPDATE {p}items SET proclevel2 = 0 WHERE id = 5818".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 133".to_string(),
        // every swing procs
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Combat:AvgProcsPerMinute', '1000000')".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let items = qdir.join("quests").join("global").join("items");
        std::fs::create_dir_all(&items).unwrap();
        std::fs::write(items.join("5818.lua"), ITEM).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("procgm", "Procgm").await;
        give(&st, "Procgm", 13, 5818, 1).await;
        st.enter(&mut gm, "Procgm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY race = 36 DESC, id LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("an npc type");
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());
        gm.say(&format!("#npctypespawn {ty}"));
        gm.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        gm.target_id(npc);
        let (nx, ny, nz) = gm.with_model(|m| {
            let s = m.spawns.get(&npc).unwrap();
            (s.info.x, s.info.y, s.info.z)
        });
        gm.move_to_and_wait(nx - 1.0, ny, nz, Duration::from_secs(10))
            .await
            .expect("walk next to it");
        gm.face(nx, ny);
        gm.auto_attack(true);

        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7p2:weapon_proc' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..100 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v.as_deref(), Some("Procgm 133"));
        let _ = std::fs::remove_file(items.join("5818.lua"));
    });
}
