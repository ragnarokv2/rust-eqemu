//! EVENT_RESPAWN: a GM bot kills itself with `#damage` and, in the hover window (`Character:RespawnFromHover`),
//! answers with the first option, its bind point (OP_RespawnWindow, the number of the choice). The player script
//! records `e.option` and `e.resurrect` (zone/lua_parser_events.cpp: handle_player_respawn). Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_respawn(e) eq.set_data("g7z:respawn", e.option .. " " .. tostring(e.resurrect)) end
"#;

#[test]
fn group7_respawn_event() {
    let tweaks = vec![
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHover', 'true')"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        // the victim dies to a GM's #damage (a GM cannot hurt itself)
        let mut victim = st.new_character("respawnvic", "Respawnvic").await;
        st.enter(&mut victim, "Respawnvic").await;
        let mut gm = st.new_gm("respawngm", "Respawngm").await;
        st.enter(&mut gm, "Respawngm").await;
        gm.wait_until(
            |m| m.spawns.values().any(|s| s.info.name == "Respawnvic"),
            Duration::from_secs(10),
        )
        .await
        .expect("the GM sees the victim");
        let vid = gm
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.name == "Respawnvic")
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        gm.target_id(vid);
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        let since = victim.op_count(ops::OP_RespawnWindow);
        gm.say("#damage 99999");
        assert!(
            victim
                .wait_op(ops::OP_RespawnWindow, since, Duration::from_secs(10))
                .await,
            "the hover window opens"
        );
        victim.send_raw(ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let q =
            format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7z:respawn' LIMIT 1");
        let mut v: Option<String> = None;
        for _ in 0..75 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v.as_deref(), Some("0 false"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
