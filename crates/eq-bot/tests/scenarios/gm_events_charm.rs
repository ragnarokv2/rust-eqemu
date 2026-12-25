//! EVENT_CHARM_START and EVENT_CHARM_END: a GM bot charms an NPC with Charm (spell 300, cut to two ticks, not
//! resistable) and the charm runs out. The NPC's script records `e.other`, the charmer
//! (zone/lua_parser_events.cpp: handle_npc_event_...: `e.other`). Runs a real stack (scratch tables); skips
//! without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const NPC: &str = r#"
function event_charm_start(e) eq.set_data("g7m:charm_start", e.other:GetName()) end
function event_charm_end(e) eq.set_data("g7m:charm_end", e.other:GetName()) end
"#;

#[test]
fn group7_charm_events() {
    let tweaks = vec![
        "UPDATE {p}npc_types SET level = 1, AC = 0, mindmg = 0, maxdmg = 0".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 300".to_string(),
        "UPDATE {p}spells_new SET resisttype = 0, buffdurationformula = 3, buffduration = 2 WHERE id = 300".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("charmevgm", "Charmevgm").await;
        st.enter(&mut gm, "Charmevgm").await;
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
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        gm.say("#castspell 300");

        for key in ["g7m:charm_start", "g7m:charm_end"] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..150 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            assert_eq!(v.as_deref(), Some("Charmevgm"), "{key}");
        }
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
