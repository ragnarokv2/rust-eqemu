//! Quest events of an NPC's life that a GM bot raises: the GM spawns an NPC with `#npctypespawn`, fights it
//! with auto attack and kills it with `#damage`. Global scripts written into the stack's quest directory (the
//! zone's watcher loads them) record each event in a data bucket with the arguments the C++ passes
//! (zone/lua_parser_events.cpp: `e.other` is the mob across, `e.self` the NPC). Runs a real stack (scratch
//! tables) with a bot speaking the RoF2 wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

/// Every handler leaves `g7n:<event>` = a short description of what it was given.
const NPC: &str = r#"
local function rec(name, v) eq.set_data("g7n:" .. name, tostring(v)) end
function event_spawn_zone(e) rec("spawn_zone", e.self:GetName()) end
function event_attack(e) rec("attack", e.other:GetName()) end
function event_combat(e) rec("combat", e.joined and e.other:GetName() or "left") end
function event_aggro(e) rec("aggro", e.other:GetName()) end
function event_death(e) rec("death", e.other:GetName()) end
function event_death_zone(e) rec("death_zone", e.self:GetName()) end
function event_tick(e) rec("tick", e.self:GetName()) end
"#;

const PLAYER: &str = r#"
function event_slay(e) eq.set_data("g7n:slay", e.other:GetName()) end
"#;

/// Spawn, fight, kill.
#[test]
fn group7_npc_life_events() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("npclifegm", "Npclifegm").await;
        st.enter(&mut gm, "Npclifegm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 AND level BETWEEN 1 AND 10 ORDER BY id LIMIT 1"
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
        gm.auto_attack(true);
        tokio::time::sleep(Duration::from_secs(8)).await; // a swing, and one EVENT_TICK (6 s)
        gm.auto_attack(false);
        gm.say("#damage 99999");

        let bucket = |name: &'static str| {
            let p = p.clone();
            let pool = st.pool.clone();
            async move {
                let mut c = pool.get_conn().await.unwrap();
                for _ in 0..50 {
                    let v: Option<String> = c
                        .query_first(format!(
                            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7n:{name}%' LIMIT 1"
                        ))
                        .await
                        .unwrap();
                    if let Some(v) = v {
                        return v;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                panic!("no bucket g7n:{name}");
            }
        };
        // upstream: e.self of the zone events is the NPC, e.other of the fight events is the GM
        for ev in ["spawn_zone", "death_zone", "tick"] {
            assert!(!bucket(ev).await.is_empty(), "{ev}");
        }
        for ev in ["attack", "combat", "aggro", "death", "slay"] {
            assert_eq!(bucket(ev).await, "Npclifegm", "{ev}");
        }
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
