//! EVENT_CLICK_OBJECT: a bot walks to a forge of the zone and clicks it. The player script records the
//! object it is given (zone/lua_parser_events.cpp: handle_player_click_object, `e.object`: its database id,
//! type and model). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_click_object(e)
  eq.set_data("g7o:click_object", e.object:GetDBID() .. " " .. e.object:GetType() .. " " .. e.object:GetModelName())
end
"#;

#[test]
fn group7_click_object_event() {
    let tweaks = vec![
        "INSERT INTO {p}object (id, zoneid, version, xpos, ypos, zpos, heading, itemid, charges, objectname, type, icon, size) \
         SELECT 1900301, {zid}, 0, x + 3, y, z, 0, 0, 0, 'IT66_ACTORDEF', 17, 0, 100 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Objevbot";
        let mut bot = st.new_character("objevbot", name).await;
        st.enter(&mut bot, name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let (sx, sy): (f32, f32) = c
            .query_first(format!(
                "SELECT x + 3, y FROM {p}start_zones WHERE zone_id = {} LIMIT 1",
                st.zid
            ))
            .await
            .unwrap()
            .expect("the start point");
        let ours = move |o: &eq_bot::wire::ObjectInfo| o.kind == 17 && o.x == sx && o.y == sy;
        bot.wait_until(
            move |m| m.objects.values().any(ours),
            Duration::from_secs(10),
        )
        .await
        .expect("the scenario's object is in the zone");
        let (drop_id, x, y, z) = bot
            .with_model(|m| {
                m.objects
                    .values()
                    .find(|o| ours(o))
                    .map(|o| (o.drop_id, o.x, o.y, o.z))
            })
            .unwrap();
        bot.move_to_and_wait(x, y, z, Duration::from_secs(20))
            .await
            .expect("walk to the object");
        let since = bot.op_count(ops::OP_ClickObjectAction);
        bot.click_object(drop_id);
        assert!(
            bot.wait_op(ops::OP_ClickObjectAction, since, Duration::from_secs(5))
                .await,
            "the click opens the container"
        );
        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7o:click_object' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v.as_deref(), Some("1900301 17 IT66_ACTORDEF"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
