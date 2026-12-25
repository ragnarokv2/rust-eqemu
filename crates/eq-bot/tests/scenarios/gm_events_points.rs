//! Quest events of points a script changes: a player script answers a line the bot says by giving and taking
//! LDoN points, alternate currency and AA points (`Client:UpdateLDoNPoints`, `AddAlternateCurrencyValue`,
//! `RemoveAlternateCurrencyValue`, `SetAAPoints`), and records what each event is given
//! (zone/lua_parser_events.cpp: handle_player_ldon_points_gain/_loss, handle_player_alt_currency_loss,
//! handle_player_aa_gain, handle_player_aa_loss). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_say(e)
  if e.message == "g7 points" then
    e.self:UpdateLDoNPoints(1, 10)
    e.self:UpdateLDoNPoints(1, -4)
    e.self:AddAlternateCurrencyValue(1, 5)
    e.self:SetAAPoints(7)
    e.self:SetAAPoints(3)
    e.self:AddCrystals(5, 0)
    e.self:SendPayload(7, "ping")
    e.self:SetEXP(100, 3000)
  elseif e.message == "g7 task" then
    e.self:AssignTask(9102)
  elseif e.message == "g7 task fail" then
    e.self:FailTask(9102)
  elseif e.message == "g7 remove" then
    -- a second script run: the first one's additions are applied by now
    e.self:RemoveAlternateCurrencyValue(1, 2)
    e.self:RemoveEbonCrystals(2)
  end
end
function event_ldon_points_gain(e) eq.set_data("g7p:ldon_gain", e.theme_id .. " " .. e.points) end
function event_ldon_points_loss(e) eq.set_data("g7p:ldon_loss", e.theme_id .. " " .. e.points) end
function event_alt_currency_loss(e) eq.set_data("g7p:alt_loss", e.currency_id .. " " .. e.amount .. " " .. e.total) end
function event_task_fail(e) eq.set_data("g7p:task_fail", e.task_id) end
function event_payload(e) eq.set_data("g7p:payload", e.payload_id .. " " .. e.payload_value) end
function event_crystal_loss(e) eq.set_data("g7p:crystal_loss", e.ebon_amount .. " " .. e.radiant_amount .. " " .. tostring(e.is_reclaim)) end
function event_aa_exp_gain(e) eq.set_data("g7p:aa_exp_gain", e.aa_exp_gained) end
function event_aa_gain(e) eq.set_data("g7p:aa_gain", e.aa_gained) end
function event_aa_loss(e) eq.set_data("g7p:aa_loss", e.aa_lost) end
"#;

#[test]
fn group7_points_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "INSERT INTO {p}alternate_currency (id, item_id) VALUES (1, 1425)".to_string(),
        // a one step task that the script gives and then fails
        "INSERT INTO {p}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
         VALUES (9102, 2, 0, 0, 'G7p Errand', 'One step', 'Thanks', '', 0, 0, 0, 0, 0, 1, 1, 1, 1)"
            .to_string(),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9102, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("pointsgm", "Pointsgm").await;
        st.enter(&mut gm, "Pointsgm").await;
        gm.say("g7 points");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("g7 remove");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("g7 task");
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        gm.say("g7 task fail");

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        for (key, want) in [
            ("g7p:ldon_gain", "1 10"),
            ("g7p:ldon_loss", "1 4"),
            ("g7p:alt_loss", "1 2 3"),
            ("g7p:aa_gain", "7"),
            ("g7p:aa_loss", "4"),
            ("g7p:crystal_loss", "2 0 false"),
            ("g7p:aa_exp_gain", "3000"),
            ("g7p:payload", "7 ping"),
            ("g7p:task_fail", "9102"),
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
            assert_eq!(v.as_deref(), Some(want), "{key}");
        }
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
