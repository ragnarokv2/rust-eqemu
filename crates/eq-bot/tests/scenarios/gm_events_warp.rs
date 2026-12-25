//! EVENT_WARP: a bot sends a position update, waits past the 2.5 s of `Client::MovementCheck` and then a position
//! 5000 units away (OP_ClientUpdate): far faster than a run. The player script records the location the cheat
//! manager reports (zone/lua_parser_events.cpp: handle_player_warp: `e.warp_x`..). Runs a real stack (scratch
//! tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::wire;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_warp(e) eq.set_data("g7w:warp", "1") end
"#;

#[test]
fn group7_warp_event() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut bot = st.new_character("warpevbot", "Warpevbot").await;
        st.enter(&mut bot, "Warpevbot").await;
        let (id, x, y, z) = bot.with_model(|m| (m.me.id, m.me.x, m.me.y, m.me.z));
        let update = |dx: f32, seq: u16| {
            bot.send_raw(
                ops::OP_ClientUpdate,
                wire::client_update(seq, id, x + dx, y, z, 0.0, (0.0, 0.0, 0.0)),
            );
        };
        update(1.0, 1000);
        eq_bot::time::sleep(Duration::from_millis(3200)).await;
        update(5000.0, 1001);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let q = format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7w:warp' LIMIT 1");
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v.as_deref(), Some("1"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
