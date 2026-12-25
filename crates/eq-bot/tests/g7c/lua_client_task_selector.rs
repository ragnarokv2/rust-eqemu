//! `Client:TaskSelector(tasks[, ignore_cooldown])` (lua_client.cpp:2580, `TaskManager::TaskQuestSetSelector`): the
//! client itself offers a window of tasks (OP_TaskSelectWindow, type 2) with the tasks of the list that its level
//! allows, that it is not on and that it could take again; a task that does not exist is left out, and a list with
//! nothing to offer is the message NO_TASK_OFFERS (6009). Task 9601 is offered, 9602 the player has, 9603 needs level
//! 60, 9604 is no task. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;

// the task assigned at connect starts the task request cooldown: a selector without `ignore_cooldown` is the cooldown
// message (6011) until it ends, one with it is not held back
const PLAYER: &str = "function event_connect(e)\n  eq.assign_task(9602)\nend\n\
function event_command(e)\n\
  if e.command == 'g7ct1' then e.self:TaskSelector({9601, 9602, 9603, 9604})\n\
  elseif e.command == 'g7ct2' then e.self:TaskSelector({9601, 9602, 9603, 9604}, true)\n\
  elseif e.command == 'g7ct3' then e.self:TaskSelector({9602, 9603}, true)\n\
  elseif e.command == 'g7ct4' then e.self:TaskSelector(5, true)\n\
  elseif e.command == 'g7ct5' then e.self:TaskSelector({9601})\n\
  end\n\
end\n";

#[test]
fn group7c_client_task_selector() {
    let task = |id: u32, min_level: u32, title: &str| {
        format!(
            "INSERT INTO {{p}}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
             VALUES ({id}, 2, 0, 0, '{title}', 'One', 'Thanks', '', 0, 0, 0, {min_level}, 0, 1, 1, 1, 1)"
        )
    };
    let tweaks = vec![
        task(9601, 0, "G7c Select One"),
        task(9602, 0, "G7c Select Two"),
        task(9603, 60, "G7c Select Three"),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9601, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9602, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9603, 0, -1, 0, 100, 'only', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ];
    let files = [("global/global_player.lua", PLAYER.to_string())];
    run_with_quests(tweaks, &files, |st| async move {
        let mut bot = st.new_character("selbot", "Selbot").await;
        st.enter(&mut bot, "Selbot").await;
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        for cmd in ["#g7ct1", "#g7ct2", "#g7ct3", "#g7ct4", "#g7ct5"] {
            bot.say(cmd);
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        let m = bot.model();
        let me = u32::from(m.me.id as u16);
        // one window, of 9601 only: 9602 the client has, 9603 needs level 60, 9604 is no task
        let windows: Vec<(u32, Vec<(u32, String)>)> = m
            .task_offers
            .iter()
            .map(|w| (w.kind, w.tasks.clone()))
            .collect();
        assert_eq!(
            windows,
            vec![(2, vec![(9601, "G7c Select One".to_string())])],
            "windows {:?} {:?}",
            m.task_offers,
            m.formatted
        );
        assert!(
            m.task_offers.iter().all(|w| w.giver == me),
            "the client is the giver: {:?}",
            m.task_offers
        );
        // a list with nothing to offer is the message, and the two selectors held back by the cooldown are its message
        assert!(
            m.formatted
                .contains(&(6009, vec![".".into(), ".".into(), "Selbot".into()])),
            "NO_TASK_OFFERS: {:?}",
            m.formatted
        );
        let cooling = m.formatted.iter().filter(|f| f.0 == 6011).count();
        assert_eq!(cooling, 2, "the cooldown messages: {:?}", m.formatted);
    });
}
