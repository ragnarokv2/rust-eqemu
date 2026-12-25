//! The task functions of the `eq` table (gate G7): a player script assigns tasks to the character that says a
//! command, updates and completes them over three rounds, and answers `is_task_active`, `is_task_activity_active`,
//! `get_task_activity_done_count`, `is_task_completed` ... in data buckets; the scenario compares each answer
//! with what the task rules give (a step opens when the one before it is done, a failed task is gone, a
//! completed task is completed and no longer active). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (round, statements, check, expected): the statements of round N run on `#g7ctsN`, the checks on `#g7ctgN`
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        1,
        "eq.assign_task(9101); eq.assign_task(9102); eq.assign_task(9103)",
        "tostring(eq.is_task_active(9101)) .. ',' .. tostring(eq.is_task_active(9102)) .. ',' .. tostring(eq.is_task_active(9104))",
        "true,true,false",
    ),
    (
        1,
        "",
        "tostring(eq.is_task_activity_active(9101, 0)) .. ',' .. tostring(eq.is_task_activity_active(9101, 1))",
        "true,false",
    ),
    (1, "", "eq.get_task_name(9101)", "G7c Errand"),
    (
        1,
        "",
        "tostring(eq.is_task_enabled(9101)) .. ',' .. tostring(eq.is_task_appropriate(9101))",
        "false,true",
    ),
    (
        1,
        "",
        "eq.is_task_completed(9101) .. ',' .. eq.get_task_activity_done_count(9101, 0)",
        "0,0",
    ),
    (
        2,
        "eq.update_task_activity(9101, 0, 1); eq.fail_task(9102); eq.complete_task(9103)",
        "tostring(eq.is_task_activity_active(9101, 1)) .. ',' .. eq.get_task_activity_done_count(9101, 0)",
        "true,1",
    ),
    (
        2,
        "",
        "tostring(eq.is_task_active(9102)) .. ',' .. eq.is_task_completed(9102)",
        "false,0",
    ),
    (
        2,
        "",
        "eq.is_task_completed(9103) .. ',' .. tostring(eq.is_task_active(9103))",
        "1,false",
    ),
    (
        3,
        "eq.update_task_activity(9101, 1, 1); eq.uncomplete_task(9103)",
        "eq.is_task_completed(9101) .. ',' .. tostring(eq.is_task_active(9101))",
        "1,false",
    ),
    (3, "", "eq.is_task_completed(9103)", "0"),
    (
        2,
        "eq.enable_task({9101})",
        "tostring(eq.is_task_enabled(9101))",
        "true",
    ),
    (
        3,
        "eq.disable_task({9101})",
        "tostring(eq.is_task_enabled(9101))",
        "false",
    ),
];

#[test]
fn group7c_eq_task_functions() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let task = |id: u32, title: &str| {
        format!(
            "INSERT INTO {{p}}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
             VALUES ({id}, 2, 0, 0, '{title}', 'One', 'Thanks', '', 0, 0, 0, 0, 0, 1, 1, 1, 1)"
        )
    };
    let tweaks = vec![
        task(9101, "G7c Errand"),
        task(9102, "G7c Fail"),
        task(9103, "G7c Done"),
        task(9104, "G7c Idle"),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9101, 0, -1, 0, 100, 'first', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9101, 1, 0, 1, 100, 'second', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9102, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9103, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9104, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:t' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nlocal function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:te' .. k, tostring(v)) end\nend\nfunction event_command(e)\n",
        );
        for n in 1..=3u8 {
            script += &format!("  if e.command == 'g7cts{n}' then\n");
            for (i, (round, setup, _, _)) in CASES.iter().enumerate() {
                if *round == n && !setup.is_empty() {
                    script += &format!("    r('{i}', function() {setup} end)\n");
                }
            }
            script += &format!("  elseif e.command == 'g7ctg{n}' then\n");
            for (i, (round, _, check, _)) in CASES.iter().enumerate() {
                if *round == n {
                    script += &format!("    g('{i}', function() return {check} end)\n");
                }
            }
            script += &format!("    eq.set_data('g7c:done{n}', '1')\n  end\n");
        }
        script += "end\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("taskbot", "Taskbot").await;
        st.enter(&mut bot, "Taskbot").await;
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for n in 1..=3 {
            bot.say(&format!("#g7cts{n}"));
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            bot.say(&format!("#g7ctg{n}"));
            for _ in 0..100 {
                let rows: Vec<(String, String)> = c
                    .query(format!(
                        "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                    ))
                    .await
                    .unwrap();
                have.extend(
                    rows.into_iter()
                        .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v)),
                );
                if have.contains_key(&format!("done{n}")) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(
                have.contains_key(&format!("done{n}")),
                "round {n} never answered"
            );
        }
        let mut bad = Vec::new();
        for (i, (_, setup, check, want)) in CASES.iter().enumerate() {
            let got = have.get(&format!("t{i}")).cloned().unwrap_or_default();
            if got != *want {
                let err = have.get(&format!("te{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {check}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
