//! Quest events of a tradeskill combine in a world container (a forge of the zone): the bot puts the two
//! ingredients into the forge and combines. The player script records EVENT_COMBINE (the container slot),
//! EVENT_COMBINE_VALIDATE (`validate_type`, `recipe_id`, the zone) and the result, EVENT_COMBINE_SUCCESS or
//! EVENT_COMBINE_FAILURE (`recipe_id`, `recipe_name`; zone/lua_parser_events.cpp: handle_player_combine_*), and the
//! trade's EVENT_SKILL_UP (a sure one with `Character:TradeskillUpMinChance` 100: `skill_id`, `skill_value`, `is_tradeskill`).
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_combine(e) eq.set_data("g7t:combine", "1") end
function event_combine_validate(e)
  if e.validate_type == "check_zone" then eq.set_data("g7t:validate", e.recipe_id .. " " .. e.zone_id) end
end
function event_combine_success(e) eq.set_data("g7t:result", "success " .. e.recipe_id .. " " .. e.recipe_name) end
function event_skill_up(e) eq.set_data("g7t:skill_up", e.skill_id .. " " .. e.skill_value .. " " .. e.is_tradeskill) end
function event_combine_failure(e) eq.set_data("g7t:result", "failure " .. e.recipe_id .. " " .. e.recipe_name) end
"#;

#[test]
fn group7_combine_events() {
    let mut tweaks: Vec<String> = [
        (1900401, "WT Ore"),
        (1900402, "WT Flux"),
        (1900403, "WT Bar"),
        (1900404, "WT Slag"),
    ]
    .iter()
    .map(|(id, name)| {
        format!(
            "INSERT INTO {{p}}items (id, Name, idfile, nodrop, norent, size) VALUES ({id}, '{name}', 'IT63', 1, 1, 1)"
        )
    })
    .collect();
    tweaks.push(
        "INSERT INTO {p}object (id, zoneid, version, xpos, ypos, zpos, heading, itemid, charges, objectname, type, icon, size) \
         SELECT 1900401, {zid}, 0, x + 3, y, z, 0, 0, 0, 'IT66_ACTORDEF', 17, 0, 100 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    // a sure skill up of the trade (Client::CheckIncreaseTradeskill rolls against this minimum)
    tweaks.push("REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:TradeskillUpMinChance', '100')".to_string());
    tweaks.push(
        "INSERT INTO {p}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (1900401, 'WT Bar', 63, 0, 5, 1)"
            .to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
         (1900401, 17, 0, 0, 0, 0, 1), (1900401, 1900403, 1, 0, 0, 0, 0), (1900401, 1900404, 0, 1, 0, 0, 0), \
         (1900401, 1900401, 0, 0, 1, 0, 0), (1900401, 1900402, 0, 0, 1, 0, 0)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Combevbot";
        let mut bot = st.new_character("combevbot", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        give(&st, name, 23, 1900401, 1).await;
        give(&st, name, 24, 1900402, 1).await;
        st.enter(&mut bot, name).await;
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
        .expect("the scenario's forge is in the zone");
        let (forge, fx, fy, fz) = bot
            .with_model(|m| {
                m.objects
                    .values()
                    .find(|o| ours(o))
                    .map(|o| (o.drop_id, o.x, o.y, o.z))
            })
            .unwrap();
        bot.move_to_and_wait(fx, fy, fz, Duration::from_secs(20))
            .await
            .expect("walk to the forge");
        let ready = bot.op_count(ops::OP_ClickObjectAction);
        bot.click_object(forge);
        assert!(
            bot.wait_op(ops::OP_ClickObjectAction, ready, Duration::from_secs(5))
                .await,
            "the click opens the container"
        );
        for (from, to) in [(23u32, 4000u32), (24, 4001)] {
            bot.move_item_slot(from, 33, 0);
            bot.move_item_slot(33, to, 0);
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        let combine = bot.op_count(ops::OP_TradeSkillCombine);
        bot.combine_world();
        assert!(
            bot.wait_op(ops::OP_TradeSkillCombine, combine, Duration::from_secs(5))
                .await,
            "the combine is answered"
        );

        let zone = st.zid;
        for (key, want) in [
            ("g7t:combine", "1".to_string()),
            ("g7t:validate", format!("1900401 {zone}")),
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
        let q =
            format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7t:skill_up' LIMIT 1");
        let mut up: Option<String> = None;
        for _ in 0..50 {
            up = c.query_first(q.clone()).await.unwrap();
            if up.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            up.as_deref(),
            Some("63 1 1"),
            "the trade went up by one: EVENT_SKILL_UP of a tradeskill"
        );
        // the roll decides the result: either way the script is given the recipe
        let q =
            format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7t:result' LIMIT 1");
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        let v = v.expect("a result event");
        assert!(
            v == "success 1900401 WT Bar" || v == "failure 1900401 WT Bar",
            "{v}"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
