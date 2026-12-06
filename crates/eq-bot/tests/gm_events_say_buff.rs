//! Quest events of an NPC's proximity and of /testbuff: a spawned NPC's script sets a proximity that hears
//! talk (`eq.set_proximity(.., true)`), the GM bot says a line next to it (EVENT_PROXIMITY_SAY: `e.message`,
//! `e.other` the speaker; zone/lua_parser_events.cpp handle_npc_event_say) and sends OP_TestBuff with
//! `Character:EnableTestBuff` on (EVENT_TEST_BUFF of the player). Runs a real stack (scratch tables); skips
//! without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const NPC: &str = r#"
function event_spawn(e)
  local x, y, z = e.self:GetX(), e.self:GetY(), e.self:GetZ()
  eq.set_proximity(x - 30, x + 30, y - 30, y + 30, z - 30, z + 30, true)
end
function event_proximity_say(e)
  eq.set_data("g7x:proximity_say", e.other:GetName() .. ": " .. e.message)
end
"#;

const PLAYER: &str = r#"
function event_test_buff(e) eq.set_data("g7x:test_buff", e.self:GetName()) end
"#;

#[test]
fn group7_proximity_say_and_test_buff_events() {
    let tweaks = vec![
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:EnableTestBuff', 'true')"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("saybuffgm", "Saybuffgm").await;
        st.enter(&mut gm, "Saybuffgm").await;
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
        tokio::time::sleep(Duration::from_millis(1000)).await;
        gm.say("good morning");
        gm.send_raw(ops::OP_TestBuff, vec![]);

        for (key, want) in [
            ("g7x:proximity_say", "Saybuffgm: good morning"),
            ("g7x:test_buff", "Saybuffgm"),
        ] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            assert_eq!(v.as_deref(), Some(want), "{key}");
        }
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
