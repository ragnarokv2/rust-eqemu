//! Tasks and shared tasks: an NPC offers them (`eq.task_selector`), accept, an activity updates, the reward, abandon;
//! a shared task: request, invite, leader, remove, quit (DIFF_SOCIAL.md, area 3).

use super::*;

/// The task giver's script, in `quests/<zone>/Taskgiver.lua` of both stacks.
pub const QUESTS: &[(&str, &str)] = &[(
    "Taskgiver.lua",
    r#"function event_say(e)
  if e.message:findi("quests") then
    eq.task_selector({99990101, 99990102})
  elseif e.message:findi("shared") then
    eq.task_selector({99990103})
  elseif e.message:findi("assign") then
    e.other:AssignTask(99990101)
  end
end
"#,
)];

const GIVER: u32 = 99_990_201;

/// The tasks: a quest task (speak with the giver, then explore a box 40 units east, cash and experience), a task
/// (one activity, to abandon) and a shared task (speak with the giver).
fn setup() -> Vec<String> {
    let task = |id: u32, ty: u32, title: &str, players: (u32, u32)| {
        format!(
            "INSERT INTO tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, \
             reward_method, reward_points, reward_point_type, min_level, max_level, level_spread, min_players, max_players, repeatable, \
             faction_reward, completion_emote, replay_timer_group, replay_timer_seconds, request_timer_group, request_timer_seconds, \
             dz_template_id, lock_activity_id, faction_amount, enabled) \
             VALUES ({id}, {ty}, 0, 0, '{title}', 'Social task {id}', 'a reward', '', 1234, 77, 0, 0, 0, 0, 0, 0, {}, {}, 1, 0, 'done', 0, 0, 0, 0, 0, -1, 0, 1)",
            players.0, players.1
        )
    };
    let act = |task: u32, id: u32, step: u32, ty: u32, extra: &str| {
        format!(
            "INSERT INTO task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, \
             description_override, npc_match_list, item_id_list, item_list, dz_switch_id, min_x, min_y, min_z, max_x, max_y, max_z, \
             skill_list, spell_list, zones, zone_version, optional, list_group) \
             VALUES ({task}, {id}, -1, {step}, {ty}, 'Taskgiver', 0, 1, 'activity {id}', 'Taskgiver', '', '', 0, {extra}, '-1', '0', '', -1, 0, 0)"
        )
    };
    vec![
        "DELETE FROM tasks WHERE id >= 99990101".into(),
        "DELETE FROM task_activities WHERE taskid >= 99990101".into(),
        task(99_990_101, 2, "Social quest", (0, 0)),
        // speak with the giver, then explore (a box 30 to 50 units east of the start point: `{BOX}` is filled in by the
        // script's own SQL through `explore_box`)
        act(99_990_101, 0, 0, 4, "0, 0, 0, 0, 0, 0"),
        act(99_990_101, 1, 1, 5, "0, 0, 0, 0, 0, 0"),
        task(99_990_102, 0, "Social task", (0, 0)),
        act(99_990_102, 0, 0, 4, "0, 0, 0, 0, 0, 0"),
        task(
            99_990_103,
            1,
            "Social shared task",
            ", min_players = 1, max_players = 6",
        ),
        act(99_990_103, 0, 0, 4, "0, 0, 0, 0, 0, 0"),
    ]
}

fn accept_new(task: u32, master: u32) -> Vec<u8> {
    let mut b = vec![0u8; 4];
    b.extend(task.to_le_bytes());
    b.extend(master.to_le_bytes());
    b
}

/// SharedTaskAddPlayer / MakeLeader / RemovePlayer_Struct: two ints and a name.
fn shared_player(name: &str) -> Vec<u8> {
    body(72, &[(8, name)])
}

fn script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let n: Vec<String> = c.names.clone();
        let giver = c.bots[0]
            .with_model(|m| m.spawn_by_name("Taskgiver").map(|s| s.info.id))
            .ok_or("the task giver did not spawn")?;
        let giver = u32::from(giver);
        c.bots[0].target_id(giver as u16);
        tokio::time::sleep(Duration::from_millis(400)).await;
        // the offer, and an accept of something nobody offered
        c.bots[0].send_raw(
            eq_rof2::ops::OP_AcceptNewTask,
            accept_new(99_990_102, giver),
        );
        c.step("accept_unoffered").await;
        c.bots[0].say("quests");
        c.step("offer").await;
        c.bots[0].send_raw(
            eq_rof2::ops::OP_AcceptNewTask,
            accept_new(99_990_101, giver),
        );
        c.step("accept_quest").await;
        c.bots[0].say("quests");
        c.step("offer_again").await;
        c.bots[0].send_raw(
            eq_rof2::ops::OP_AcceptNewTask,
            accept_new(99_990_101, giver),
        );
        c.step("accept_quest_again").await;
        // the first activity: speak with the giver
        c.bots[0].say("hail Taskgiver");
        c.step("speak_with_giver").await;
        // the task window
        c.bots[0].send_raw(eq_rof2::ops::OP_TaskHistoryRequest, vec![0, 0, 0, 0]);
        c.step("task_history").await;
        // abandon the quest task (slot 0 of the quest tasks)
        c.bots[0].send_raw(eq_rof2::ops::OP_CancelTask, vec![0, 0, 0, 0, 2, 0, 0, 0]);
        c.step("abandon").await;
        c.bots[0].say("assign");
        c.step("assign_task").await;
        c.bots[0].say("hail Taskgiver");
        c.step("speak_again").await;
        // a task of the other kind
        c.bots[0].say("quests");
        c.bots[0].send_raw(
            eq_rof2::ops::OP_AcceptNewTask,
            accept_new(99_990_102, giver),
        );
        c.step("accept_task").await;
        c.bots[0].say("hail Taskgiver");
        c.step("complete_task").await;
        // the shared task: bot 0 asks, invites bot 1, which accepts; bot 1 makes itself leader (refused), bot 0 hands over
        c.bots[0].say("shared");
        c.step("offer_shared").await;
        c.bots[0].accept_shared_task(99_990_103, giver);
        c.step("accept_shared").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_SharedTaskAddPlayer, shared_player(&n[1]));
        c.step("invite_shared").await;
        let invite = c.last_body(1, "OP_SharedTaskInvite");
        let id = invite
            .as_ref()
            .and_then(|b| b.get(4..8))
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        c.note("shared invite arrived", invite.is_some().to_string());
        let mut resp = vec![0u8; 4];
        resp.extend(id.to_le_bytes());
        resp.extend([1, 0, 0, 0]);
        c.bots[1].send_raw(eq_rof2::ops::OP_SharedTaskInviteResponse, resp);
        c.step("accept_invite").await;
        c.bots[1].send_raw(eq_rof2::ops::OP_SharedTaskMakeLeader, shared_player(&n[1]));
        c.step("makeleader_by_member").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_SharedTaskMakeLeader, shared_player(&n[1]));
        c.step("makeleader_b").await;
        c.bots[1].send_raw(eq_rof2::ops::OP_SharedTaskPlayerList, vec![]);
        c.step("player_list").await;
        c.bots[1].target_id(giver as u16);
        c.bots[1].say("hail Taskgiver");
        c.step("shared_speak").await;
        c.bots[1].send_raw(
            eq_rof2::ops::OP_SharedTaskRemovePlayer,
            shared_player(&n[0]),
        );
        c.step("remove_a").await;
        c.bots[1].send_raw(eq_rof2::ops::OP_SharedTaskQuit, vec![]);
        c.step("quit_shared").await;
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_tasks() {
    let mut sc = Scenario::new("sk", 2, script);
    sc.setup = setup();
    sc.npcs = vec![NpcRow::new(GIVER, "Taskgiver", (12.0, 0.0), "")];
    sc.dump = &[
        "character_tasks",
        "character_activities",
        "completed_tasks",
        "shared_tasks",
        "shared_task_members",
        "shared_task_activity_state",
    ];
    agree(sc);
}
