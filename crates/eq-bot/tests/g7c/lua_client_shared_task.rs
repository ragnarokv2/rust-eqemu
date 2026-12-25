//! `Client:LockSharedTask(lock)` and `Client:EndSharedTask([send_fail])` (lua_client.cpp:1435-1448,
//! `ClientTaskState::LockSharedTask` / `EndSharedTask`): a GM stands by an NPC that offers the shared task 9001 (the stack's
//! "Shared Wander"; world reads its shared tasks at boot, so a task a scenario adds would not be there), accepts it (the zone asks world, which makes the `shared_tasks` row), locks it (world sets
//! `is_locked`) and ends it (the task goes, as does its row). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const GIVER: u32 = 1900311;

const NPC: &str = "function event_say(e)\n\
  if e.message == 'g7st-offer' then eq.task_selector({9001}) end\n\
end\n";

const PLAYER: &str = "function event_command(e)\n\
  if e.command == 'g7st2' then e.self:LockSharedTask(true)\n\
  elseif e.command == 'g7st3' then e.self:LockSharedTask(false)\n\
  elseif e.command == 'g7st4' then e.self:EndSharedTask()\n\
  end\n\
end\n";

#[test]
fn group7c_client_shared_task() {
    let tweaks = vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) VALUES ({GIVER}, 'Sharedgiver', 5, 1, 1, 100000, 1, 1, 0, 1)"
    )];
    let files = [
        ("global/global_player.lua", PLAYER.to_string()),
        ("global/global_npc.lua", NPC.to_string()),
    ];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut bot = st.new_gm("sharedbot", "Sharedbot").await;
        st.enter(&mut bot, "Sharedbot").await;
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        let mut c = st.conn().await;
        let rows = |q: String| q;
        let state = |p: String| {
            rows(format!(
                "SELECT COALESCE(MAX(is_locked), -1) FROM {p}shared_tasks WHERE task_id = 9001"
            ))
        };
        bot.say(&format!("#npctypespawn {GIVER}"));
        for _ in 0..20 {
            if bot.target_name("Sharedgiver") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let giver = bot
            .model()
            .spawn_by_name("Sharedgiver")
            .map(|s| u32::from(s.info.id as u16))
            .expect("the giver");
        bot.say("g7st-offer");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        bot.accept_shared_task(9001, giver);
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut got: Vec<i64> = vec![];
        for _ in 0..30 {
            got = c.query(state(p.clone())).await.unwrap();
            if got != vec![-1] {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        assert_eq!(got, vec![0], "the shared task exists, unlocked");
        bot.say("#g7st2");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        let got: Vec<i64> = c.query(state(p.clone())).await.unwrap();
        assert_eq!(got, vec![1], "LockSharedTask(true)");
        bot.say("#g7st3");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        let got: Vec<i64> = c.query(state(p.clone())).await.unwrap();
        assert_eq!(got, vec![0], "LockSharedTask(false)");
        bot.say("#g7st4");
        let mut got: Vec<i64> = vec![0];
        for _ in 0..30 {
            eq_bot::time::sleep(Duration::from_millis(500)).await;
            got = c.query(state(p.clone())).await.unwrap();
            if got == vec![-1] {
                break;
            }
        }
        assert_eq!(got, vec![-1], "EndSharedTask removes the task");
    });
}
