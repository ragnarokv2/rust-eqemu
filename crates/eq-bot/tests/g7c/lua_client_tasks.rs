//! The task calls of `Client` (gate G7): a player script assigns tasks to the character that says a command
//! (`AssignTask`), updates and completes them over four rounds, and answers `IsTaskActive`, `IsTaskActivityActive`,
//! `IsTaskCompleted`, `AreTasksCompleted` ... in data buckets; the scenario compares each answer with what the task
//! rules give (a step opens when the one before it is done, a completed task is completed and no longer active, an
//! uncompleted one is neither). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (round, statements, check, expected): the statements of round N run on `#g7cts{N}`, the checks on `#g7ctg{N}`
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        1,
        "e.self:AssignTask(9201); e.self:AssignTask(9202)",
        "tostring(e.self:IsTaskActive(9201)) .. ',' .. tostring(e.self:IsTaskActive(9202)) .. ',' .. tostring(e.self:IsTaskActive(9204)) .. ',' .. tostring(e.self:IsTaskActive(0))",
        "true,true,false,false",
    ),
    (
        1,
        "",
        "tostring(e.self:IsTaskActivityActive(9201, 0)) .. ',' .. tostring(e.self:IsTaskActivityActive(9201, 1))",
        "true,false",
    ),
    (
        1,
        "",
        "tostring(e.self:IsTaskCompleted(9201)) .. ',' .. tostring(e.self:AreTasksCompleted({9201, 9202}))",
        "false,false",
    ),
    // an activity done opens the next; CompleteTask finishes a whole task (and frees its slot)
    (
        2,
        "e.self:UpdateTaskActivity(9201, 0, 1); e.self:CompleteTask(9202)",
        "tostring(e.self:IsTaskActivityActive(9201, 1)) .. ',' .. tostring(e.self:IsTaskCompleted(9202)) .. ',' .. tostring(e.self:IsTaskActive(9202))",
        "true,true,false",
    ),
    (
        3,
        "e.self:UpdateTaskActivity(9201, 1, 1)",
        "tostring(e.self:IsTaskCompleted(9201)) .. ',' .. tostring(e.self:IsTaskActive(9201)) .. ',' .. tostring(e.self:AreTasksCompleted({9201, 9202})) .. ',' .. tostring(e.self:AreTasksCompleted({9201, 9204}))",
        "true,false,true,false",
    ),
    (
        4,
        "e.self:UncompleteTask(9201)",
        "tostring(e.self:IsTaskCompleted(9201)) .. ',' .. tostring(e.self:AreTasksCompleted({9201, 9202}))",
        "false,false",
    ),
];

#[test]
fn group7c_client_task_calls() {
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
        task(9201, "G7c Errand"),
        task(9202, "G7c Fail"),
        task(9203, "G7c Done"),
        task(9204, "G7c Idle"),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9201, 0, -1, 0, 100, 'first', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9201, 1, 0, 1, 100, 'second', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9202, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9203, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9204, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:t' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nlocal function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:te' .. k, tostring(v)) end\nend\nfunction event_command(e)\n",
        );
        for n in 1..=4u8 {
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
        let mut bot = st.new_character("ctaskbot", "Ctaskbot").await;
        st.enter(&mut bot, "Ctaskbot").await;
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for n in 1..=4 {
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
