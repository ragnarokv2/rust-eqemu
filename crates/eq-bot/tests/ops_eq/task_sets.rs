//! The task-set functions of `eq` against `TaskManager::FirstTaskInSet` / `LastTaskInSet` / `NextTaskInSet`
//! (zone/task_manager.cpp: ids ascending, 0 for a set that does not exist or an id outside 1..999) and
//! `ClientTaskState::EnabledTaskCount` / `ActiveTasksInSet` / `CompletedTasksInSet` (zone/task_client_state.cpp:
//! -1 for a set id outside 1..999, else a count of the character's tasks in the set). Task set 77 is seeded with
//! tasks 9, 3 and 5; the character has none of them. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

#[test]
fn task_sets_first_last_next_and_counts() {
    let tweaks = vec![
        "INSERT INTO {p}tasksets (id, taskid) VALUES (77, 9), (77, 3), (77, 5), (78, 4)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let cases: Vec<(String, String)> = [
            ("eq.first_task_in_set(77)", "3"),
            ("eq.last_task_in_set(77)", "9"),
            ("eq.next_task_in_set(77, 3)", "5"),
            ("eq.next_task_in_set(77, 5)", "9"),
            ("eq.next_task_in_set(77, 9)", "0"),
            ("eq.next_task_in_set(77, 0)", "3"),
            ("eq.first_task_in_set(78)", "4"),
            ("eq.last_task_in_set(78)", "4"),
            ("eq.first_task_in_set(79)", "0"),
            ("eq.last_task_in_set(79)", "0"),
            ("eq.next_task_in_set(79, 1)", "0"),
            ("eq.first_task_in_set(0)", "0"),
            ("eq.last_task_in_set(1000)", "0"),
            ("eq.next_task_in_set(-1, 1)", "0"),
            ("eq.enabled_task_count(77)", "0"),
            ("eq.active_tasks_in_set(77)", "0"),
            ("eq.completed_tasks_in_set(77)", "0"),
            ("eq.enabled_task_count(0)", "-1"),
            ("eq.active_tasks_in_set(0)", "-1"),
            ("eq.completed_tasks_in_set(1000)", "-1"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_cases(&st, "Tasksetone", "", &cases).await;
    });
}
