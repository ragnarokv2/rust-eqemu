//! `eq.active_speak_task` and `eq.active_speak_activity` against `QuestManager::activespeaktask` /
//! `activespeakactivity` and `ClientTaskState::ActiveSpeakTask` / `ActiveSpeakActivity` (zone/questmgr.cpp,
//! task_client_state.cpp): the initiator's first active task with an active "speak with" activity for the NPC that
//! runs the script (the quest goal method counts, its NPC match list takes the NPC's name or type id), and the activity
//! of a given task for it; -1 for a task that is not one of those (and for 0 or below), 0 for no task. Runs a real
//! stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use crate::npc_harness::npc_type_sql;
use mysql_async::prelude::Queryable;

const TALKED: u32 = 1900291;
const OTHER: u32 = 1900292;

const NPC: &str = "function event_say(e)\n\
  if e.message == 'oe-t' then\n\
    local t = e.self:GetNPCTypeID()\n\
    local p = 'oe:' .. t .. ':'\n\
    local task = eq.active_speak_task()\n\
    eq.set_data(p .. 'task', tostring(task))\n\
    eq.set_data(p .. 'act', tostring(eq.active_speak_activity(9401)))\n\
    eq.set_data(p .. 'act2', tostring(eq.active_speak_activity(9402)))\n\
    eq.set_data(p .. 'act0', tostring(eq.active_speak_activity(0)))\n\
    eq.set_data(p .. 'actn', tostring(eq.active_speak_activity(9999)))\n\
  end\n\
end\n";

const PLAYER: &str =
    "function event_connect(e)\n  eq.assign_task(9401)\n  eq.assign_task(9402)\nend\n";

async fn get(c: &mut mysql_async::Conn, p: &str, key: &str) -> String {
    c.query_first::<String, _>(format!(
        "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:{key}'"
    ))
    .await
    .unwrap()
    .unwrap_or_default()
}

#[test]
fn active_speak_task_and_activity() {
    let task = |id: u32, title: &str| {
        format!(
            "INSERT INTO {{p}}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
             VALUES ({id}, 2, 0, 0, '{title}', 'One', 'Thanks', '', 0, 0, 0, 0, 0, 1, 1, 1, 1)"
        )
    };
    let tweaks = vec![
        npc_type_sql(TALKED, "Oetalked", "", ""),
        npc_type_sql(OTHER, "Oeother", "", ""),
        task(9401, "Oe Speak One"),
        task(9402, "Oe Speak Two"),
        // task 9401: speak with the NPC of type TALKED (the quest goal method, 2); task 9402: with one that is not here
        format!(
            "INSERT INTO {{p}}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
             (9401, 0, -1, 0, 4, 'talked', 2, 1, '{TALKED}', '', 0, 0, 0, 0, 0, 0, 0), \
             (9402, 0, -1, 0, 4, 'nobody', 2, 1, '99999', '', 0, 0, 0, 0, 0, 0, 0)"
        ),
    ];
    let files = [
        ("global/global_npc.lua", NPC.to_string()),
        ("global/global_player.lua", PLAYER.to_string()),
    ];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut gm = st.new_gm("speakgm", "Speakgm").await;
        st.enter(&mut gm, "Speakgm").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        for t in [TALKED, OTHER] {
            gm.say(&format!("#npctypespawn {t}"));
            eq_bot::time::sleep(Duration::from_millis(1200)).await;
            let name = if t == TALKED { "Oetalked" } else { "Oeother" };
            for _ in 0..20 {
                if gm.target_name(name) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(500)).await;
            }
            gm.say("oe-t");
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        // the NPC the task names
        assert_eq!(get(&mut c, &p, &format!("{TALKED}:task")).await, "9401");
        assert_eq!(get(&mut c, &p, &format!("{TALKED}:act")).await, "0");
        // a task that names another NPC, no task at all, a task the player has not
        assert_eq!(get(&mut c, &p, &format!("{TALKED}:act2")).await, "-1");
        assert_eq!(get(&mut c, &p, &format!("{TALKED}:act0")).await, "-1");
        assert_eq!(get(&mut c, &p, &format!("{TALKED}:actn")).await, "-1");
        // an NPC no task speaks with
        assert_eq!(get(&mut c, &p, &format!("{OTHER}:task")).await, "0");
        assert_eq!(get(&mut c, &p, &format!("{OTHER}:act")).await, "-1");
    });
}
