//! GM commands that change the whole zone or world: each scenario starts its own stack, says the command last
//! and asserts on the answer and the effect, so nothing else shares that server (see `gm_commands.rs` for the
//! harmless ones).

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Bot;
use eq_bot::scenario::gm_say;
use mysql_async::prelude::Queryable;

async fn answers(gm: &Bot, cmd: &str, expect: &str) {
    gm_say(gm, cmd, expect)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

/// Spawn a warrior NPC next to the GM (`#npctypespawn`) and return its entity id.
async fn spawn_npc(st: &Stack, gm: &Bot) -> u16 {
    let p = st.prefix.clone();
    let ty: u32 = st
        .conn()
        .await
        .query_first(format!(
            "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY id LIMIT 1"
        ))
        .await
        .unwrap()
        .expect("an npc type");
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    gm.say(&format!("#npctypespawn {ty}"));
    gm.wait_until(
        |m| m.spawns.keys().any(|k| !known.contains(k)),
        Duration::from_secs(10),
    )
    .await
    .expect("the NPC spawns");
    gm.with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
        .unwrap()
}

/// `#size` is `#feature size` (zone/gm_commands/feature.cpp): the alias says the usage line first, then the
/// change. Before, the usage line was missing.
#[test]
fn group7_size_alias_says_the_feature_usage_then_the_change() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("sizegm", "Sizegm").await;
        st.enter(&mut gm, "Sizegm").await;
        answers(
            &gm,
            "#size 5",
            "Usage: #feature size [Size] - Change your or your target's Size temporarily",
        )
        .await;
        answers(&gm, "#size 5", "Size set for yourself to 5.00.").await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#killallnpcs` (zone/gm_commands/killallnpcs.cpp): a name nobody has, then the spawned NPC by its name; the
/// kill raises OP_Death.
#[test]
fn group7_killallnpcs_kills_the_npcs_that_match() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("killallgm", "Killallgm").await;
        st.enter(&mut gm, "Killallgm").await;
        answers(
            &gm,
            "#killallnpcs zznomatchzz",
            "There were no NPCs to kill that matched 'zznomatchzz'.",
        )
        .await;
        let npc = spawn_npc(&st, &gm).await;
        let name = gm
            .with_model(|m| m.spawns.get(&npc).map(|s| s.info.name.clone()))
            .unwrap()
            .to_lowercase();
        let since = gm.op_count(eq_rof2::ops::OP_Death);
        answers(
            &gm,
            &format!("#killallnpcs {name}"),
            &format!("that matched '{name}'."),
        )
        .await;
        assert!(
            gm.wait_op(eq_rof2::ops::OP_Death, since, Duration::from_secs(10))
                .await,
            "the NPC dies"
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#depopzone` (zone/gm_commands/depopzone.cpp): "Zone depopped." and the NPCs leave the GM's view.
#[test]
fn group7_depopzone_removes_the_npcs() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("depopgm", "Depopgm").await;
        st.enter(&mut gm, "Depopgm").await;
        let npc = spawn_npc(&st, &gm).await;
        answers(&gm, "#depopzone", "Zone depopped.").await;
        gm.wait_until(|m| !m.spawns.contains_key(&npc), Duration::from_secs(10))
            .await
            .expect("the NPC is gone");
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#aggrozone` (zone/gm_commands/aggrozone.cpp) on a targeted NPC answers "Aggroing zone on ...".
#[test]
fn group7_aggrozone_answers_the_target() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("aggrogm", "Aggrogm").await;
        st.enter(&mut gm, "Aggrogm").await;
        let npc = spawn_npc(&st, &gm).await;
        gm.target_id(npc);
        gm.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target the NPC");
        answers(&gm, "#aggrozone", "Aggroing zone on ").await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#hotfix` (command.cpp command_hotfix): the answer is the same. C++ runs the shared_memory program on the
/// host and sets the `hotfix_name` variable; this server keeps no shared memory, so it reloads the items and
/// spells in every zone instead (a known difference).
#[test]
fn group7_hotfix_says_it_is_applying() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("hotfixgm", "Hotfixgm").await;
        st.enter(&mut gm, "Hotfixgm").await;
        answers(&gm, "#hotfix", "Creating and applying hotfix").await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#shutdown` (zone/gm_commands/shutdown.cpp): without an argument it asks to confirm, `confirm` ends this zone (C++: CatchSignal(2)).
#[test]
fn group7_shutdown_confirm_ends_the_zone() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("shutdowngm", "Shutdowngm").await;
        st.enter(&mut gm, "Shutdowngm").await;
        answers(
            &gm,
            "#shutdown",
            "Using this command will shut down your current zone.",
        )
        .await;
        // the zone ends with the command, so its own answer may never leave the socket: the effect is that the
        // zone no longer answers
        gm.say("#shutdown confirm");
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        assert!(
            gm_say(&gm, "#loc", "Location for Yourself").await.is_err(),
            "the zone is down"
        );
    });
}

/// `#worldshutdown` (zone/gm_commands/worldshutdown.cpp): a timed shutdown is announced and aborted again, then
/// `now` ends the world.
#[test]
fn group7_worldshutdown_announces_aborts_and_ends() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("worldgm", "Worldgm").await;
        st.enter(&mut gm, "Worldgm").await;
        answers(
            &gm,
            "#worldshutdown 7200 600",
            "World will be shutting down in 120 minutes, notifying every 600 seconds",
        )
        .await;
        answers(
            &gm,
            "#worldshutdown disable",
            "World shutdown has been aborted.",
        )
        .await;
        answers(&gm, "#worldshutdown now", "World is shutting down now.").await;
    });
}
