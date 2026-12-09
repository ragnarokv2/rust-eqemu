//! `eq.unique_spawn`, `eq.count_spawned_npcs`, `eq.depop` and `eq.depop_all` / `eq.depop_zone` against
//! `QuestManager::unique_spawn`, `depop`, `depopall` and `depopzone` (zone/questmgr.cpp): a unique spawn makes one
//! NPC of the type and answers the one that exists on the next call, `count_spawned_npcs` counts the NPCs of a list
//! of types, `eq.depop(type)` does nothing when the owner is not an NPC (a player event's owner is the player),
//! `depop_all(type)` removes every NPC of a type and `depop_zone` removes them all. The calls run in the connect
//! event and the reads in a later one. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

const TYPE: u32 = 1900031;

fn tweaks() -> Vec<String> {
    vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES ({TYPE}, 'Oespawn_One', 5, 1, 1, 10, 0, 1)"
    )]
}

const POS: &str = "local x, y, z = e.self:GetX(), e.self:GetY(), e.self:GetZ()";

#[test]
fn unique_spawn_count_and_a_depop_that_does_nothing() {
    run_with(tweaks(), |st| async move {
        let spawn = format!(
            "eq.set_data('oe:u1', tostring(eq.unique_spawn({TYPE}, 0, 0, x + 5, y, z, 0):GetID()))"
        );
        let again = format!(
            "eq.set_data('oe:u2', tostring(eq.unique_spawn({TYPE}, 0, 0, x + 9, y, z, 0):GetID()))"
        );
        let setup = [POS, spawn.as_str(), again.as_str()];
        let cases: Vec<(String, String)> = [
            (format!("eq.count_spawned_npcs({{{TYPE}}})"), "1"),
            (format!("eq.count_spawned_npcs({{{TYPE}, 4242}})"), "1"),
            ("eq.count_spawned_npcs({4242})".to_string(), "0"),
            // the second unique spawn answered the NPC the first one made (a Mob; compared by entity id)
            ("tostring(eq.get_data('oe:u1') == eq.get_data('oe:u2') and eq.get_data('oe:u1') ~= '0')".to_string(), "true"),
            // the owner of a player event is no NPC
            (format!("(function() eq.depop({TYPE}) return eq.count_spawned_npcs({{{TYPE}}}) end)()"), "1"),
        ]
        .into_iter()
        .map(|(e, w)| (e, w.to_string()))
        .collect();
        run_phased(&st, "Spawnone", "", &setup, &cases).await;
    });
}

#[test]
fn depop_all_of_a_type() {
    run_with(tweaks(), |st| async move {
        let a = format!("eq.spawn2({TYPE}, 0, 0, x + 5, y, z, 0)");
        let b = format!("eq.spawn2({TYPE}, 0, 0, x + 9, y, z, 0)");
        let d = format!("eq.depop_all({TYPE})");
        let setup = [POS, a.as_str(), b.as_str(), d.as_str()];
        let cases: Vec<(String, String)> = vec![(
            format!("eq.count_spawned_npcs({{{TYPE}}})"),
            "0".to_string(),
        )];
        run_phased(&st, "Spawntwo", "", &setup, &cases).await;
    });
}

#[test]
fn depop_zone_removes_every_npc() {
    run_with(tweaks(), |st| async move {
        let a = format!("eq.spawn2({TYPE}, 0, 0, x + 5, y, z, 0)");
        let setup = [POS, a.as_str(), "eq.depop_zone(false)"];
        let cases: Vec<(String, String)> = vec![
            (
                format!("eq.count_spawned_npcs({{{TYPE}}})"),
                "0".to_string(),
            ),
            (
                "#eq.get_entity_list():GetNPCList().entries".to_string(),
                "0".to_string(),
            ),
        ];
        run_phased(&st, "Spawnthree", "", &setup, &cases).await;
    });
}
