//! Quest events of an NPC's life that a GM bot raises: the GM spawns an NPC with `#npctypespawn`, fights it
//! with auto attack until it dies, and a second NPC kills the GM (`#attack`). Global scripts written into the
//! stack's quest directory (the zone's watcher loads them) record each event in a data bucket with the
//! arguments the C++ passes (zone/lua_parser_events.cpp: `e.other` is the mob across, `e.self` the NPC,
//! `e.killed` of the zone's death event). Runs a real stack (scratch tables) with a bot speaking the RoF2
//! wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

/// Every handler leaves `g7n:<event>` = a short description of what it was given.
const NPC: &str = r#"
local function rec(name, v) eq.set_data("g7n:" .. name, tostring(v)) end
function event_spawn_zone(e) rec("spawn_zone", e.self:GetName()) end
function event_attack(e) rec("attack", e.other:GetName()) end
function event_combat(e) if e.joined then rec("combat", e.other:GetName()) end end
function event_aggro(e) rec("aggro", e.other:GetName()) end
function event_death(e) rec("death", e.other:GetName()) end
function event_cast_on(e) rec("cast_on", "x") end
function event_tick(e) rec("tick", e.self:GetName()) end
function event_slay(e) rec("slay", e.other:GetName()) end
function event_npc_slay(e) rec("npc_slay", e.other:GetName()) end
"#;

const ZONE: &str = r#"
function event_death_zone(e) eq.set_data("g7n:death_zone", e.killed:GetName()) end
"#;

/// The bucket `g7n:<name>` once it is written ("<none>" after 10 s).
async fn bucket(st: &Stack, name: &str) -> String {
    let p = &st.prefix;
    let mut c = st.conn().await;
    for _ in 0..50 {
        let v: Option<String> = c
            .query_first(format!(
                "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7n:{name}' LIMIT 1"
            ))
            .await
            .unwrap();
        if let Some(v) = v {
            return v;
        }
        eq_bot::time::sleep(Duration::from_millis(200)).await;
    }
    "<none>".to_string()
}

fn write_scripts() -> std::path::PathBuf {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
    std::fs::write(global.join("global_zone.lua"), ZONE).unwrap();
    global
}

/// Spawns an NPC of the zone at the GM and returns its spawn id, targeted.
async fn spawn_target(st: &Stack, gm: &eq_bot::Bot) -> u16 {
    let p = &st.prefix;
    let ty: u32 = st
        .conn()
        .await
        .query_first(format!(
            "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY race = 36 DESC, id LIMIT 1"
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
    let npc = gm
        .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
        .unwrap();
    gm.target_id(npc);
    eq_bot::time::sleep(Duration::from_millis(800)).await;
    npc
}

/// Spawn, wait, fight, kill: EVENT_SPAWN_ZONE (zone controller), EVENT_TICK, EVENT_COMBAT, EVENT_DEATH and
/// EVENT_DEATH_ZONE run their handlers; EVENT_AGGRO and EVENT_ATTACK run none (`ConvertLuaEvent`,
/// lua_parser.cpp:1599-1601). Before, `event_aggro` and `event_attack` ran.
#[test]
fn group7_npc_life_events() {
    run_with(
        // harmless NPCs: the GM must live for the swings to kill the NPC
        vec![
            "UPDATE {p}npc_types SET mindmg = 0, maxdmg = 0, level = 1, AC = 0".to_string(),
            // Flame Lick, cast on a second NPC (EVENT_CAST_ON)
            "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 239".to_string(),
            // (not resistable: a resisted spell raises no EVENT_CAST_ON)
            "UPDATE {p}spells_new SET resisttype = 0 WHERE id = 239".to_string(),
        ],
        |st| async move {
            let global = write_scripts();
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            let mut gm = st.new_gm("npclifegm", "Npclifegm").await;
            st.enter(&mut gm, "Npclifegm").await;
            let npc = spawn_target(&st, &gm).await;
            let (nx, ny, nz) = gm.with_model(|m| {
                let s = m.spawns.get(&npc).unwrap();
                (s.info.x, s.info.y, s.info.z)
            });
            gm.move_to_and_wait(nx - 1.0, ny, nz, Duration::from_secs(10))
                .await
                .expect("walk next to it");
            gm.face(nx, ny);
            // one EVENT_TICK (6 s), and the 12 s that NPC::Damage's attacked timer needs before EVENT_ATTACK
            eq_bot::time::sleep(Duration::from_secs(14)).await;
            gm.auto_attack(true);
            gm.wait_until(|m| m.dead.contains_key(&npc), Duration::from_secs(60))
                .await
                .expect("the swings kill the NPC");
            // a second NPC takes a spell
            let _second = spawn_target(&st, &gm).await;
            gm.say("#castspell 239");
            for ev in ["spawn_zone", "tick", "cast_on"] {
                assert_ne!(bucket(&st, ev).await, "<none>", "{ev}");
            }
            for ev in ["combat", "death", "death_zone"] {
                let want = if ev == "death_zone" {
                    "a_sewer_rat"
                } else {
                    "Npclifegm"
                };
                assert!(bucket(&st, ev).await.starts_with(want), "{ev}");
            }
            // the death came after them, so a handler that was going to run has run
            for ev in ["attack", "aggro"] {
                assert_eq!(bucket(&st, ev).await, "<none>", "{ev}");
            }
            gm.camp(Duration::from_millis(500)).await.expect("camp");
            let _ = std::fs::remove_file(global.join("global_npc.lua"));
            let _ = std::fs::remove_file(global.join("global_zone.lua"));
        },
    );
}

/// An NPC that hits hard kills the GM: EVENT_SLAY of the NPC's script, and no EVENT_NPC_SLAY (attack.cpp:1918
/// raises the first alone for a player). Before, `event_npc_slay` ran as well.
#[test]
fn group7_npc_slays_a_player() {
    run_with(
        vec!["UPDATE {p}npc_types SET mindmg = 5000, maxdmg = 5000, hp = 100000".to_string()],
        |st| async move {
            let global = write_scripts();
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            let mut gm = st.new_gm("npcslaygm", "Npcslaygm").await;
            st.enter(&mut gm, "Npcslaygm").await;
            let npc = spawn_target(&st, &gm).await;
            let (nx, ny, nz) = gm.with_model(|m| {
                let s = m.spawns.get(&npc).unwrap();
                (s.info.x, s.info.y, s.info.z)
            });
            gm.move_to_and_wait(nx - 1.0, ny, nz, Duration::from_secs(10))
                .await
                .expect("walk next to it");
            gm.face(nx, ny);
            // a swing at it: it hits back, hard
            gm.auto_attack(true);
            gm.wait_until(|m| !m.dead.is_empty(), Duration::from_secs(60))
                .await
                .expect("the NPC kills the GM");
            assert_eq!(bucket(&st, "slay").await, "Npcslaygm");
            assert_eq!(bucket(&st, "npc_slay").await, "<none>");
            let _ = std::fs::remove_file(global.join("global_npc.lua"));
            let _ = std::fs::remove_file(global.join("global_zone.lua"));
        },
    );
}
