//! Quest events that no scenario raised yet, raised by what a GM bot does: a spell cast on an NPC, a fight
//! (the GM is invulnerable and attacks), `#kill`, looting the corpse, an unknown `#command`, moving a
//! summoned item to a worn slot and back, destroying one. Global player and NPC scripts and an encounter
//! written into the stack's quest directory (the zone's watcher loads them) leave a data bucket behind for
//! each event; the scenario waits for every bucket. Runs a real stack (scratch tables) with a bot speaking
//! the RoF2 wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// Events of the player.
const PLAYER: &str = r#"
function event_cast(e) eq.set_data("g7b:p:cast", "1") end
function event_damage_given(e) eq.set_data("g7b:p:damage_given", "1") end
function event_command(e)
  eq.set_data("g7b:p:command", "1")
  eq.signal(__TY__, 7)
end
function event_equip_item_client(e)
  eq.set_data("g7b:p:equip_item_client", "1")
  eq.load_encounter("g7benc")
end
function event_unequip_item_client(e)
  eq.set_data("g7b:p:unequip_item_client", "1")
  eq.unload_encounter("g7benc")
end
function event_destroy_item_client(e) eq.set_data("g7b:p:destroy_item_client", "1") end
function event_consider(e) eq.set_data("g7b:p:consider", "1") end
function event_consider_corpse(e) eq.set_data("g7b:p:consider_corpse", "1") end
"#;

/// Events of every NPC.
const NPC: &str = r#"
function event_aggro(e) eq.set_data("g7b:n:aggro", "1") end -- never runs: ConvertLuaEvent
function event_cast_on(e) eq.set_data("g7b:n:cast_on", "1") end
function event_combat(e)
  eq.set_data("g7b:n:combat", "1")
  eq.set_next_hp_event(99)
end
function event_hp(e) eq.set_data("g7b:n:hp", "1") end
function event_damage_taken(e) eq.set_data("g7b:n:damage_taken", "1") end
function event_death(e) eq.set_data("g7b:n:death", "1") end
function event_hate_list(e) eq.set_data("g7b:n:hate_list", "1") end
function event_killed_merit(e) eq.set_data("g7b:n:killed_merit", "1") end
function event_loot_added(e) eq.set_data("g7b:n:loot_added", "1") end
function event_signal(e) eq.set_data("g7b:n:signal", "1") end
function event_tick(e) eq.set_data("g7b:n:tick", "1") end
function event_waypoint_arrive(e) eq.set_data("g7b:n:waypoint_arrive", "1") end
function event_waypoint_depart(e) eq.set_data("g7b:n:waypoint_depart", "1") end
"#;

/// The encounter the player script loads when an item is worn and unloads when it comes off.
const ENCOUNTER: &str = r#"
function event_encounter_load(e) eq.set_data("g7b:e:load", "1") end
function event_encounter_unload(e) eq.set_data("g7b:e:unload", "1") end
"#;

const EXPECTED: &[&str] = &[
    "g7b:p:cast",
    "g7b:p:damage_given",
    "g7b:p:command",
    "g7b:p:equip_item_client",
    "g7b:p:unequip_item_client",
    "g7b:p:destroy_item_client",
    "g7b:p:consider",
    "g7b:p:consider_corpse",
    "g7b:n:hp",
    "g7b:e:load",
    "g7b:e:unload",
    "g7b:n:cast_on",
    "g7b:n:combat",
    "g7b:n:damage_taken",
    "g7b:n:death",
    "g7b:n:hate_list",
    "g7b:n:killed_merit",
    "g7b:n:loot_added",
    "g7b:n:signal",
    "g7b:n:tick",
    "g7b:n:waypoint_arrive",
    "g7b:n:waypoint_depart",
];

/// Spawn an NPC of the type, wait for it and target it; returns its entity id.
async fn spawn_and_target(gm: &eq_bot::Bot, ty: u32) -> u16 {
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    gm.say(&format!("#npctypespawn {ty}"));
    gm.wait_until(
        |m| m.spawns.keys().any(|k| !known.contains(k)),
        Duration::from_secs(10),
    )
    .await
    .expect("the NPC spawns");
    let id = gm.with_model(|m| {
        m.spawns
            .keys()
            .copied()
            .find(|k| !known.contains(k))
            .unwrap()
    });
    gm.target_id(id);
    eq_bot::time::sleep(Duration::from_millis(800)).await;
    id
}

/// Cast, fight, kill, loot, a command nobody knows, wear and take off, destroy.
#[test]
fn group7b_quest_events_of_a_gm_session() {
    // Courage (202), Flame Lick (239)
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (202, 239)"
            .to_string(),
        // not resistable: a resisted spell raises no EVENT_CAST_ON
        "UPDATE {p}spells_new SET resisttype = 0 WHERE id IN (202, 239)".to_string(),
        // a black ooze with 2000 hit points
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE id = 48215".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let ty: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY race = 36 DESC, id LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("an npc type");
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(global.join("encounters")).unwrap();
        std::fs::write(
            global.join("global_player.lua"),
            PLAYER.replace("__TY__", &ty.to_string()),
        )
        .unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        std::fs::write(global.join("encounters").join("g7benc.lua"), ENCOUNTER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("questgmb", "Questgmb").await;
        st.enter(&mut gm, "Questgmb").await;
        let pause = |ms| eq_bot::time::sleep(Duration::from_millis(ms));

        // NPC A: spells, a fight (the GM cannot be hurt), then `#kill` and its corpse
        let a = spawn_and_target(&gm, ty).await;
        gm.say("#set invulnerable on");
        pause(500).await;
        // `#castspell 202 0` is a cast (the spell's own cast time): only a cast raises EVENT_CAST, a direct SpellFinished (the instant
        // form, the default) never does (spells.cpp:1781, :2395)
        for (cmd, wait) in [("#castspell 202 0", 5000), ("#castspell 239", 2500)] {
            gm.say(cmd);
            pause(wait).await;
        }
        gm.auto_attack(true);
        pause(6000).await;
        gm.auto_attack(false);
        gm.target_id(a);
        pause(500).await;
        gm.say("#kill");
        gm.wait_until(|m| m.dead.contains_key(&a), Duration::from_secs(10))
            .await
            .expect("the NPC is dead");
        // NPC A's corpse keeps its entity id (`dead` holds every death of the zone, in no order)
        let corpse = a;
        // /consider of the corpse, then of a live NPC (RoF2 Consider_Struct: 20 bytes)
        let me = u32::from(gm.with_model(|m| m.me.id));
        let consider = |op, target: u32| {
            let mut b = Vec::new();
            for v in [me, target, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            gm.send_raw(op, b);
        };
        // before the loot: a looted, empty NPC corpse decays within seconds, and the consider is of a corpse that
        // is there (before, it came after the loot and raced that decay)
        consider(ops::OP_ConsiderCorpse, u32::from(corpse));
        pause(700).await;

        gm.loot_request(u32::from(corpse));
        pause(1000).await;
        gm.end_loot(u32::from(corpse));
        pause(500).await;

        // an NPC with hit points to spare: the hit points event comes when a hit takes it under the mark
        let tough: u32 = 48215;
        let hp_npc = spawn_and_target(&gm, tough).await;
        gm.say("#damage 1");
        pause(1500).await;
        gm.say("#damage 300");
        pause(1500).await;
        gm.say("#damage 300");
        pause(1500).await;
        gm.say("#kill");
        pause(1500).await;
        let _ = hp_npc;

        // NPC B stays alive for the signal the unknown command sends
        let b = spawn_and_target(&gm, ty).await;
        let since = gm.op_count(ops::OP_Consider);
        consider(ops::OP_Consider, u32::from(b));
        assert!(
            gm.wait_op(ops::OP_Consider, since, Duration::from_secs(5))
                .await,
            "the zone answers a consider"
        );
        gm.say("#summonitem 1001");
        pause(1500).await;
        gm.say("#g7bnosuchcommand");
        pause(1500).await;
        // the summoned cap goes to the head and back to the cursor, where it is destroyed
        gm.move_item((0, 33), (0, 2), 0);
        pause(1000).await;
        gm.move_item((0, 2), (0, 33), 0);
        pause(1000).await;
        // dropped on the ground (slot -1), then another one is summoned and destroyed
        gm.move_item((0, 33), (0, -1), 0);
        pause(1000).await;
        gm.say("#summonitem 1001");
        pause(1000).await;
        gm.destroy_cursor();

        // every bucket (the NPCs tick and walk on their own: the wait is long)
        let mut missing: Vec<&str> = EXPECTED.to_vec();
        let mut c = st.conn().await;
        for _ in 0..100 {
            let have: Vec<String> = c
                .query(format!(
                    "SELECT `key` FROM {p}data_buckets WHERE `key` LIKE '%g7b:%'"
                ))
                .await
                .unwrap();
            missing = EXPECTED
                .iter()
                .copied()
                .filter(|e| !have.iter().any(|k| k.contains(e)))
                .collect();
            if missing.is_empty() {
                break;
            }
            pause(300).await;
        }
        assert!(missing.is_empty(), "events never raised: {missing:?}");
        // `event_aggro` is written too and never runs (`ConvertLuaEvent`); the NPCs above have been fought by now
        let aggro: Option<String> = c
            .query_first(format!(
                "SELECT `key` FROM {p}data_buckets WHERE `key` LIKE '%g7b:n:aggro%'"
            ))
            .await
            .unwrap();
        assert_eq!(aggro, None, "event_aggro ran");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("encounters").join("g7benc.lua"));
    });
}
