//! Quest events of a door click and of zoning: a bot clicks an ordinary door (EVENT_CLICK_DOOR of the player
//! script and of the zone script) and a teleport door (EVENT_CLICK_DOOR, then EVENT_ZONE with the zone it
//! leaves and the zone it enters). Global scripts record the arguments upstream passes
//! (zone/lua_parser_events.cpp: handle_player_click_door, handle_player_zone) in data buckets. Runs a real
//! stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_click_door(e) eq.set_data("g7d:click_door:" .. e.door:GetDoorID(), "1") end
function event_zone(e)
  eq.set_data("g7d:zone", e.from_zone_id .. " " .. e.zone_id)
end
"#;

const ZONE: &str = r#"
function event_click_door(e) eq.set_data("g7d:zone_click_door:" .. e.door:GetDoorID(), e.other:GetName()) end
"#;

#[test]
fn group7_door_click_and_zone_events() {
    // door 201 opens for anyone; door 204 teleports to zone 3
    let door = |row: u32, doorid: u32, dx: i32, opentype: u32, dest: &str| {
        format!(
            "INSERT INTO {{p}}doors (id, doorid, zone, version, name, pos_y, pos_x, pos_z, heading, opentype, keyitem, \
             dest_zone, dest_x, dest_y, dest_z, dest_heading, size, client_version_mask) \
             SELECT {row}, {doorid}, '{{short}}', 0, 'G7DOOR{doorid}', y, x + {dx}, z, 0, {opentype}, 0, \
             {dest}, 0, 0, 0, 0, 100, 4294967295 FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
        )
    };
    let tweaks = vec![
        "DELETE FROM {p}doors WHERE zone = '{short}'".to_string(),
        door(990011, 201, 2, 5, "''"),
        door(
            990012,
            204,
            5,
            58,
            "(SELECT short_name FROM {p}zone WHERE zoneidnumber = 3 AND version = 0)",
        ),
        "UPDATE {p}doors SET dest_x = 10, dest_y = 10, dest_z = 3 WHERE id = 990012".to_string(),
    ];
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 collides with the teleport target");
            return;
        }
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        std::fs::write(global.join("global_zone.lua"), ZONE).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Doorevbot";
        let mut bot = st.new_character("doorevbot", name).await;
        st.enter(&mut bot, name).await;
        bot.wait_until(|m| m.doors.len() == 2, Duration::from_secs(10))
            .await
            .expect("two doors sent");
        bot.click_door(201);
        let since = bot.op_count(ops::OP_RequestClientZoneChange);
        bot.click_door(204);
        assert!(
            bot.wait_op(
                ops::OP_RequestClientZoneChange,
                since,
                Duration::from_secs(5)
            )
            .await,
            "the teleport door sends the client to its destination"
        );

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        for (key, want) in [
            ("g7d:click_door:201", "1".to_string()),
            ("g7d:click_door:204", "1".to_string()),
            ("g7d:zone_click_door:201", name.to_string()),
            ("g7d:zone", format!("{} 3", st.zid)),
        ] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            assert_eq!(v.as_deref(), Some(want.as_str()), "{key}");
        }
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_zone.lua"));
    });
}
