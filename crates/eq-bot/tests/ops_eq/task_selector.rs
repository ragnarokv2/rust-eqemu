//! `eq.task_selector(tasks)` and `eq.task_set_selector(set)` against `QuestManager::taskselector` / `tasksetselector`
//! and `TaskManager::TaskQuestSetSelector` / `TaskSetSelector` / `SendTaskSelector` (zone/questmgr.cpp, task_manager.cpp):
//! the player gets a task selection window (OP_TaskSelectWindow, type 2, the NPC as the giver) with the tasks of the
//! list that its level allows, that it is not on and that it could take again; a quest list does not check that a task is
//! enabled, a task set is an `enable` list unless its first entry is 0 (every task of the set is enabled for all); nothing
//! to offer is the message NO_TASK_OFFERS (6009). Task 9501 is offered, 9502 the player has, 9503 needs level 60, 9504 is
//! no task; a task set id is below 1000 (`MAXTASKSETS`). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use crate::npc_harness::npc_type_sql;

const GIVER: u32 = 1900301;

const NPC: &str = "function event_say(e)\n\
  if e.message == 'oe-sel' then eq.task_selector({9501, 9502, 9503, 9504})\n\
  elseif e.message == 'oe-set' then eq.task_set_selector(701)\n\
  elseif e.message == 'oe-none' then eq.task_selector({9502, 9503})\n\
  end\n\
end\n";

const PLAYER: &str = "function event_connect(e)\n  eq.assign_task(9502)\nend\n";

#[test]
fn task_selector_and_task_set_selector() {
    let task = |id: u32, min_level: u32, title: &str| {
        format!(
            "INSERT INTO {{p}}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
             VALUES ({id}, 2, 0, 0, '{title}', 'One', 'Thanks', '', 0, 0, 0, {min_level}, 0, 1, 1, 1, 1)"
        )
    };
    let tweaks = vec![
        npc_type_sql(GIVER, "Oeselect", "", ""),
        task(9501, 0, "Oe Select One"),
        task(9502, 0, "Oe Select Two"),
        task(9503, 60, "Oe Select Three"),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9501, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9502, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9503, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
        // a set whose first entry is 0: every task of it is enabled for all
        "INSERT INTO {p}tasksets (id, taskid) VALUES (701, 0), (701, 9501), (701, 9503)"
            .to_string(),
    ];
    let files = [
        ("global/global_npc.lua", NPC.to_string()),
        ("global/global_player.lua", PLAYER.to_string()),
    ];
    run_with_quests(tweaks, &files, |st| async move {
        let mut gm = st.new_gm("selgm", "Selgm").await;
        st.enter(&mut gm, "Selgm").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        gm.say(&format!("#npctypespawn {GIVER}"));
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        for _ in 0..20 {
            if gm.target_name("Oeselect") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let giver = gm
            .model()
            .spawn_by_name("Oeselect")
            .map(|s| u32::from(s.info.id as u16))
            .expect("the giver");
        for line in ["oe-sel", "oe-set", "oe-none"] {
            gm.say(line);
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        let m = gm.model();
        // the quest list and the task set both offer 9501 only; the list that has nothing to offer is the message
        let one = eq_bot::wire::TaskOffer {
            kind: 2,
            giver,
            tasks: vec![(9501, "Oe Select One".to_string())],
        };
        assert_eq!(m.task_offers, vec![one.clone(), one], "windows");
        assert!(
            m.formatted
                .contains(&(6009, vec![".".into(), ".".into(), "Selgm".into()])),
            "NO_TASK_OFFERS: {:?}",
            m.formatted
        );
    });
}
