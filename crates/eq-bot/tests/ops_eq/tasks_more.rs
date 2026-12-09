//! `eq.task_time_left`, `eq.reset_task_activity` and `eq.are_tasks_completed` against
//! `ClientTaskState::TaskTimeLeft` / `ResetTaskActivity` and `QuestManager::aretaskscompleted` (zone/task_*.cpp):
//! the seconds left of a task with a duration (-1 for one without or one the player does not have), an activity
//! reset to 0 after it was counted, and a list of tasks reads as not completed until each of them is (0 for an empty
//! list or something that is not a table). Tasks 9301 (a task of an hour), 9302 and 9303 are seeded. Runs a real
//! stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn task_time_left_reset_activity_and_completed_list() {
    let task = |id: u32, kind: u32, duration: u32, title: &str| {
        format!(
            "INSERT INTO {{p}}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
             VALUES ({id}, {kind}, {duration}, 0, '{title}', 'One', 'Thanks', '', 0, 0, 0, 0, 0, 1, 1, 1, 1)"
        )
    };
    let tweaks = vec![
        task(9301, 0, 3600, "Oe Timed"),
        task(9302, 2, 0, "Oe Untimed"),
        task(9303, 2, 0, "Oe Counted"),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9301, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9302, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9303, 0, -1, 0, 100, 'count', 0, 5, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let setup = [
            "eq.assign_task(9301) eq.assign_task(9302) eq.assign_task(9303)",
            "eq.update_task_activity(9303, 0, 3) eq.reset_task_activity(9303, 0)",
        ];
        let cases: Vec<(String, String)> = [
            ("(function() local t = eq.task_time_left(9301) return t > 3400 and t <= 3600 end)()", "true"),
            ("eq.task_time_left(9302)", "-1"),
            ("eq.task_time_left(9999)", "-1"),
            ("eq.get_task_activity_done_count(9303, 0)", "0"),
            ("eq.are_tasks_completed({})", "0"),
            ("eq.are_tasks_completed(5)", "0"),
            ("eq.are_tasks_completed({9301, 9302})", "0"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Taskmoreone", "", &setup, &cases).await;
    });
}
