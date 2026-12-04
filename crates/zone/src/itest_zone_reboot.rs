//! A zone process that sleeps and boots another zone (`Zone:KillProcessOnDynamicShutdown` off)
//! shows only the new zone: the NPCs of the first (real spawn rows of two zones, copied into
//! `zz_<pid>_` scratch tables) are gone, and the second zone has exactly what it has when it is
//! the first one booted.

use std::collections::BTreeSet;

use crate::itest::{BOOT_TABLES, Scratch, db_pool, server, with_scratch_at};
use crate::{Server, db::Db};

/// qeytoqrg and sleeper (zoneidnumber), both with spawn rows
const A: (u32, &str) = (4, "qeytoqrg");
const B: (u32, &str) = (128, "sleeper");

fn npc_names(s: &Server) -> BTreeSet<String> {
    s.entity
        .npcs
        .values()
        .map(|n| n.npc_type.name.clone())
        .collect()
}

async fn booted(db: &Db, zones: &[(u32, &str)]) -> Vec<(BTreeSet<String>, usize)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut s, _rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(s.startup().await);
    let mut seen = vec![];
    for (id, name) in zones {
        assert!(s.zone_bootup(*id, 0, false).await, "boot {name}");
        seen.push((npc_names(&s), s.entity.npcs.len()));
        // the zone sleeps: the process stays
        s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
        s.zone_shutdown(false).await;
        assert!(s.zone.is_none());
        assert!(s.entity.npcs.is_empty(), "no NPC outlives its zone");
        assert!(s.entity.doors.is_empty() && s.entity.objects.is_empty());
    }
    seen
}

#[tokio::test]
async fn boot_a_sleep_boot_b_shows_only_b() {
    if db_pool().await.is_none() {
        return;
    }
    let zones = format!("zone IN ('{}', '{}')", A.1, B.1);
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE {zones}");
    let groups_f = format!("id IN ({groups})");
    let entries_f = format!("spawngroupID IN ({groups})");
    let types_f = format!("id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))");
    let mut tables: Vec<(&str, &str)> = BOOT_TABLES
        .iter()
        .filter(|(t, _)| {
            ![
                "spawn2",
                "spawngroup",
                "spawnentry",
                "npc_types",
                "spawn_conditions",
                "spawn_condition_values",
            ]
            .contains(t)
        })
        .copied()
        .collect();
    tables.extend([
        ("spawn2", zones.as_str()),
        ("spawngroup", groups_f.as_str()),
        ("spawnentry", entries_f.as_str()),
        ("npc_types", types_f.as_str()),
        // every spawn point of sleeper has a spawn condition
        ("spawn_conditions", zones.as_str()),
        ("spawn_condition_values", zones.as_str()),
        ("base_data", "level = 60 AND class = 1"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("skill_caps", ""),
        ("loottable", ""),
        ("loottable_entries", ""),
        ("lootdrop", ""),
        ("lootdrop_entries", ""),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        // B booted first in a process of its own, then A -> sleep -> B in one process
        let alone = booted(&db, &[B]).await;
        let both = booted(&db, &[A, B]).await;
        let (a, b_after_a) = (&both[0], &both[1]);
        assert!(
            !a.0.is_empty() && !alone[0].0.is_empty(),
            "the zones have NPCs (A {}, B alone {})",
            a.1,
            alone[0].1
        );
        // a spawn group picks one of its NPCs at random: the two boots of B have as many NPCs, each
        // one of the NPCs a spawn group of B can give
        assert_eq!(
            b_after_a.1, alone[0].1,
            "B booted after A has as many NPCs as B booted alone"
        );
        let of_b: BTreeSet<String> = db
            .raw(&format!(
                "SELECT name FROM {} WHERE id IN (SELECT npcID FROM {} WHERE spawngroupID IN \
                 (SELECT spawngroupID FROM {} WHERE zone = '{}'))",
                db.t("npc_types"),
                db.t("spawnentry"),
                db.t("spawn2"),
                B.1
            ))
            .await
            .iter()
            .filter_map(|r| crate::db::cell(r, 0))
            .collect();
        for names in [&b_after_a.0, &alone[0].0] {
            // the zone controller is an NPC of every zone and of no spawn group
            let other: Vec<&String> = names
                .difference(&of_b)
                .filter(|n| n.as_str() != "zone_controller")
                .collect();
            assert!(other.is_empty(), "NPCs in B that are not of B: {other:?}");
        }
        assert!(
            a.0.iter().any(|n| !of_b.contains(n)),
            "A has NPCs that B does not have"
        );
    })
    .await;
}
