//! `content-audit` against a small scratch database: temporary tables, which hide the real tables of
//! the config's database from this one connection, so nothing is written there. Needs
//! EQEMU_SERVER_DIR (MariaDB); skips without it, fails without it when EQEMU_REQUIRE_SERVER is set.

use eq_devtools::{content_audit, spells};
use mysql_async::Conn;
use mysql_async::prelude::Queryable;

/// Only the columns the audit reads: a database with more of them is the same to it.
const TABLES: &[(&str, &str)] = &[
    (
        "zone",
        "short_name text, map_file_name text, zoneidnumber int, version int",
    ),
    (
        "npc_types",
        "id int, name text, loottable_id int, npc_spells_id int, npc_spells_effects_id int, merchant_id int, flymode int, underwater int, race int, a_custom_column int",
    ),
    ("loottable", "id int"),
    (
        "loottable_entries",
        "loottable_id int, lootdrop_id int, probability float, multiplier int, droplimit int, mindrop int",
    ),
    ("lootdrop", "id int"),
    (
        "lootdrop_entries",
        "lootdrop_id int, item_id int, chance float, disabled_chance float, npc_min_level int, npc_max_level int, multiplier int",
    ),
    ("global_loot", "loottable_id int, enabled int"),
    (
        "items",
        "id int, clickeffect int, proceffect int, worneffect int, focuseffect int, scrolleffect int, bardeffect int",
    ),
    ("spells_new", "id int"),
    (
        "npc_spells",
        "id int, parent_list int, attack_proc int, range_proc int, defensive_proc int",
    ),
    (
        "npc_spells_entries",
        "id int, npc_spells_id int, spellid int",
    ),
    ("npc_spells_effects", "id int"),
    ("merchantlist", "merchantid int, slot int, item int"),
    ("tradeskill_recipe", "id int, name text, enabled int"),
    (
        "tradeskill_recipe_entries",
        "id int, recipe_id int, item_id int, iscontainer int",
    ),
    (
        "tasks",
        "id int, title text, reward_method int, reward_id_list text",
    ),
    (
        "task_activities",
        "taskid int, activityid int, item_id_list text",
    ),
    ("tasksets", "id int, taskid int"),
    (
        "doors",
        "id int, doorid int, zone text, version int, opentype int, dest_zone text, keyitem int, lockpick int, triggerdoor int, pos_x float, pos_y float, pos_z float",
    ),
    (
        "spawn2",
        "id int, spawngroupID int, zone text, version int, pathgrid int, x float, y float, z float",
    ),
    ("spawngroup", "id int, name text"),
    ("spawnentry", "spawngroupID int, npcID int, chance int"),
    ("grid", "id int, zoneid int, type2 int"),
    (
        "grid_entries",
        "gridid int, zoneid int, number int, x float, y float, z float",
    ),
    (
        "zone_points",
        "id int, number int, zone text, version int, target_zone_id int, x float, y float, z float, target_x float, target_y float, target_z float",
    ),
    ("ground_spawns", "id int, zoneid int, item int"),
    ("forage", "id int, zoneid int, Itemid int"),
    ("fishing", "id int, zoneid int, Itemid int"),
    ("starting_items", "id int, item_id int"),
];

/// Content with nothing wrong in it, edge values included: probability 100, a world container type, a
/// switched-off drop, a target-0 zone point, a quest reward.
const GOOD: &[&str] = &[
    "zone VALUES ('qa', NULL, 1, 0)",
    "npc_types VALUES (1, 'guard', 1, 1, 1, 1, 0, 0, 1, 0)",
    "loottable VALUES (1)",
    "loottable_entries VALUES (1, 1, 100, 1, 0, 0)",
    "lootdrop VALUES (1)",
    "lootdrop_entries VALUES (1, 1000, 50, 0, 0, 0, 1), (1, 1001, 0, 25, 0, 0, 1)",
    "items VALUES (1000, 1, 0, -1, 65535, 0, 0), (1001, 0, 0, 0, 0, 0, 0)",
    "spells_new VALUES (1)",
    "npc_spells VALUES (1, 0, -1, 1, 0)",
    "npc_spells_entries VALUES (1, 1, 1)",
    "npc_spells_effects VALUES (1)",
    "merchantlist VALUES (1, 1, 1000)",
    "tradeskill_recipe VALUES (1, 'bread', 1), (2, 'off', 0)",
    "tradeskill_recipe_entries VALUES (1, 1, 1000, 0), (2, 1, 17, 1), (9, 2, 999, 0)",
    "tasks VALUES (1, 'errand', 0, '1000|1001,5'), (2, 'quest', 2, '5')",
    "task_activities VALUES (1, 0, '1000'), (2, 0, '')",
    "tasksets VALUES (1, 1)",
    "doors VALUES (1, 1, 'qa', 0, 58, 'qa', 1000, 0, 1, 0, 0, 1)",
    "spawngroup VALUES (1, 'guards')",
    "spawnentry VALUES (1, 1, 100)",
    "spawn2 VALUES (1, 1, 'qa', 0, 1, 0, 0, 1)",
    "grid VALUES (1, 1, 0)",
    "grid_entries VALUES (1, 1, 1, 0, 0, 1)",
    "zone_points VALUES (1, 1, 'qa', 0, 1, 0, 1, 1, 2, 2, 1), (2, 2, 'qa', 0, 0, 0, 0, 0, 0, 0, 0)",
    "ground_spawns VALUES (1, 1, 1000)",
    "forage VALUES (1, 1, 1000)",
    "fishing VALUES (1, 1, 1000)",
    "starting_items VALUES (1, 1000)",
];

/// One broken row (or more) per check, and what each gives.
const BAD: &[&str] = &[
    "npc_types VALUES (2, 'a', 90, 91, 92, 93, 0, 0, 1, 0)",
    "loottable VALUES (2), (3)",
    "global_loot VALUES (3, 1), (2, 0)",
    "loottable_entries VALUES (1, 80, 100, 1, 0, 0), (2, 81, 100, 1, 0, 0), (70, 1, 100, 1, 0, 0), \
     (1, 2, 0, 1, 0, 0), (3, 82, 100, 1, 0, 0), (2, 4, 100, 1, 1, 0)",
    "lootdrop VALUES (2), (4), (5)",
    "lootdrop_entries VALUES (71, 1000, 1, 0, 0, 0, 1), (1, 999, 1, 0, 0, 0, 1), (1, 1002, 0, 0, 0, 0, 1), \
     (1, 1003, 1, 0, 9, 3, 1), (1, 1004, 1, 0, 0, 0, 0), (5, 999, 1, 0, 0, 0, 1), (4, 1000, 1, 0, 0, 0, 0)",
    "items VALUES (1002, 50, 0, 0, 0, 0, 0), (1003, 0, 0, 0, 0, 0, 51), (1004, 50, 0, 0, 0, 0, 0), \
     (1005, 0, 52, 0, 0, 0, 0), (1006, 0, 0, 53, 0, 0, 0), (1007, 0, 0, 0, 54, 0, 0), (1008, 0, 0, 0, 0, 59, 0)",
    "merchantlist VALUES (1, 2, 999)",
    "tradeskill_recipe_entries VALUES (3, 1, 999, 0), (4, 60, 1000, 0)",
    "tasks VALUES (3, 'empty', 0, '999')",
    "task_activities VALUES (1, 1, '999'), (1, 2, '1000|998'), (44, 0, '')",
    "tasksets VALUES (1, 45)",
    "doors VALUES (2, 2, 'qa', 0, 58, 'nowhere', 999, 0, 50, 0, 0, 1), (3, 3, 'gone', 0, 0, 'NONE', 0, 0, 0, 0, 0, 0)",
    "spawngroup VALUES (2, 'no entries'), (3, 'zero'), (4, 'unused'), (5, 'ghost'), (6, 'half'), \
     (7, 'filled, unused'), (8, 'ghost, unused')",
    "spawnentry VALUES (3, 1, 0), (5, 77, 100), (6, 1, 100), (6, 78, 100), (88, 1, 100), (7, 1, 100), (8, 79, 100)",
    "spawn2 VALUES (2, 2, 'qa', 0, 0, 0, 0, 1), (3, 3, 'qa', 0, 0, 0, 0, 1), (4, 89, 'qa', 0, 0, 0, 0, 1), \
     (5, 5, 'qa', 0, 9, 0, 0, 1), (6, 1, 'gone', 0, 0, 0, 0, 1), (7, 6, 'qa', 0, 0, 0, 0, 1)",
    "grid VALUES (2, 1, 0)",
    "grid_entries VALUES (3, 1, 1, 0, 0, 1), (3, 1, 2, 0, 0, 1)",
    "zone_points VALUES (3, 3, 'qa', 0, 999, 0, 1, 1, 0, 0, 0), (4, 4, 'gone', 0, 1, 0, 0, 1, 0, 0, 1)",
    "npc_spells VALUES (2, 55, 0, 0, 0), (3, 0, 56, 0, 0), (4, 0, 0, 57, 0), (5, 0, 0, 0, 58)",
    "npc_spells_entries VALUES (2, 1, 57), (3, 58, 1)",
    "ground_spawns VALUES (2, 1, 999)",
    "forage VALUES (2, 1, 999)",
    "fishing VALUES (2, 1, 999)",
    "starting_items VALUES (2, 999)",
];

const WANT: &[&str] = &[
    "error door-ref doors 2",
    "error door-ref doors 2",
    "error loot-item lootdrop_entries 1/999",
    "error loot-lootdrop loottable_entries 1/80",
    "error loot-lootdrop loottable_entries 3/82",
    "error npc-spell npc_spells 4",
    "error npc-spell npc_spells 5",
    "error merchant-item merchantlist 1/2",
    "error npc-loottable npc_types 2",
    "error npc-merchant npc_types 2",
    "error npc-spell npc_spells 2",
    "error npc-spell npc_spells 3",
    "error npc-spell npc_spells_entries 2",
    "error npc-spell-effects npc_types 2",
    "error npc-spell-list npc_types 2",
    "error other-item fishing 2",
    "error other-item forage 2",
    "error other-item ground_spawns 2",
    "error other-item starting_items 2",
    "error spawn-group spawn2 2",
    "error spawn-group spawn2 3",
    "error spawn-group spawn2 4",
    "error spawn-npc spawnentry 5/77",
    "error spawn-zone spawn2 6",
    "error task-item task_activities 1/1",
    "error task-item tasks 3",
    "error task-ref tasksets 1/45",
    "error tradeskill-item tradeskill_recipe_entries 3",
    "error zonepoint-zone zone_points 3",
    "warning door-ref doors 2",
    "warning door-ref doors 3",
    "warning grid-missing spawn2 5",
    "warning grid-points grid 2",
    "warning grid-points grid_entries 3",
    "warning item-spell items 1002",
    "warning item-spell items 1003",
    "warning item-spell items 1005",
    "warning item-spell items 1006",
    "warning item-spell items 1007",
    "warning item-spell items 1008",
    "warning loot-item lootdrop_entries 5/999",
    "warning loot-never lootdrop_entries 1/1004",
    "warning spawn-npc spawnentry 8/79",
    "warning spawn-unused spawngroup 7",
    "warning spawn-unused spawngroup 8",
    "warning loot-empty loottable_entries 1/2",
    "warning loot-lootdrop loottable_entries 2/81",
    "warning loot-never loottable_entries 1/2",
    "warning loot-never lootdrop_entries 1/1002",
    "warning loot-never lootdrop_entries 1/1003",
    "warning loot-orphan loottable_entries 70/1",
    "warning loot-orphan lootdrop_entries 71/1000",
    "warning npc-spell-orphan npc_spells_entries 3",
    "warning spawn-npc spawnentry 6/78",
    "warning spawn-unused spawnentry 88/1",
    "warning spawn-unused spawngroup 4",
    "warning task-item task_activities 1/2",
    "warning task-ref task_activities 44/0",
    "warning task-ref tasks 3",
    "warning tradeskill-orphan tradeskill_recipe_entries 4",
    "warning zonepoint-zone zone_points 4",
];

async fn scratch() -> Option<Conn> {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        assert!(
            std::env::var_os("EQEMU_REQUIRE_SERVER").is_none(),
            "EQEMU_REQUIRE_SERVER is set and EQEMU_SERVER_DIR is not"
        );
        eprintln!("skipped: EQEMU_SERVER_DIR not set");
        return None;
    };
    let conf = std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap();
    let mut conn = spells::connect(&spells::database(&conf).unwrap())
        .await
        .unwrap();
    for (name, columns) in TABLES {
        conn.query_drop(format!("CREATE TEMPORARY TABLE `{name}` ({columns})"))
            .await
            .unwrap();
    }
    insert(&mut conn, GOOD).await;
    Some(conn)
}

async fn insert(conn: &mut Conn, rows: &[&str]) {
    for r in rows {
        conn.query_drop(format!("INSERT INTO {r}")).await.unwrap();
    }
}

fn keys(r: &content_audit::Report) -> Vec<String> {
    let mut k: Vec<String> = r
        .findings
        .iter()
        .map(|f| format!("{} {} {} {}", f.severity.name(), f.check, f.table, f.id))
        .collect();
    k.sort();
    k
}

#[tokio::test]
async fn every_check_finds_its_broken_row_and_nothing_else() {
    let Some(mut conn) = scratch().await else {
        return;
    };
    let clean = content_audit::audit(&mut conn, None).await;
    assert_eq!(clean.findings, []);
    assert_eq!(clean.skipped, ["geometry: no maps folder"]);

    insert(&mut conn, BAD).await;
    let r = content_audit::audit(&mut conn, None).await;
    let mut want: Vec<&str> = WANT.to_vec();
    want.sort();
    assert_eq!(keys(&r), want);
    let zone = |id: &str| {
        let f = r
            .findings
            .iter()
            .find(|f| f.table == "forage" && f.id == id);
        f.map(|f| f.zone.clone())
    };
    assert_eq!(zone("2").as_deref(), Some("qa"));
    // 1002 and 1004 name the same missing spell: one line, with the count
    let click = r.findings.iter().find(|f| f.id == "1002").unwrap();
    assert!(click.why.contains("(2 items"), "{}", click.why);
}

/// A V2 water map: one box of water, 10 to each side of (x, y, z). The lookup swaps x and y.
fn pond(x: f32, y: f32, z: f32) -> Vec<u8> {
    let mut m = b"EQEMUWATER".to_vec();
    m.extend(2u32.to_le_bytes()); // version
    m.extend(1u32.to_le_bytes()); // regions
    m.extend(1u32.to_le_bytes()); // water
    // position, rotation, scale, extents
    for v in [y, x, z, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 10.0, 10.0, 10.0] {
        m.extend(v.to_le_bytes());
    }
    m
}

/// A V1 map: one floor, 100 to each side of (east, 0), at z 0.
fn floor_map(east: f32) -> Vec<u8> {
    let mut m = 0x0100_0000u32.to_le_bytes().to_vec();
    m.extend(2u32.to_le_bytes()); // faces
    m.extend(0u16.to_le_bytes());
    m.extend(0u32.to_le_bytes());
    for face in [
        [
            -100.0f32, -100.0, 0.0, 100.0, -100.0, 0.0, 100.0, 100.0, 0.0,
        ],
        [-100.0, -100.0, 0.0, 100.0, 100.0, 0.0, -100.0, 100.0, 0.0],
    ] {
        for (i, v) in face.iter().enumerate() {
            let v = if i % 3 == 0 { v + east } else { *v };
            m.extend(v.to_le_bytes());
        }
        m.extend([0u8; 16]);
    }
    m
}

#[tokio::test]
async fn points_under_above_and_outside_the_map_are_found() {
    let Some(mut conn) = scratch().await else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("content-audit-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("base")).unwrap();
    std::fs::write(dir.join("base/qa.map"), floor_map(0.0)).unwrap();
    std::fs::write(dir.join("base/qb.map"), floor_map(1000.0)).unwrap();
    std::fs::create_dir_all(dir.join("water")).unwrap();
    std::fs::write(dir.join("water/qa.wtr"), pond(40.0, -60.0, -40.0)).unwrap();

    let clean = content_audit::audit(&mut conn, Some(&dir)).await;
    assert_eq!(clean.findings, []);
    assert!(clean.skipped.is_empty(), "{:?}", clean.skipped);

    insert(
        &mut conn,
        &[
            // 7 is high, 8 under, 9 outside, 10 a flyer, 11 and 12 high together (a platform)
            "npc_types VALUES (3, 'bat', 1, 1, 1, 1, 1, 0, 1, 0)",
            "spawngroup VALUES (7, 'bats')",
            "spawnentry VALUES (7, 3, 100)",
            "spawn2 VALUES (7, 1, 'qa', 0, 0, 50, 50, 500), (8, 1, 'qa', 0, 0, 0, 0, -40), \
             (9, 1, 'qa', 0, 0, 5000, 0, 0), (10, 7, 'qa', 0, 0, -50, -50, 800), \
             (11, 1, 'qa', 0, 0, -80, 0, 300), (12, 1, 'qa', 0, 0, -60, 0, 300), (13, 1, 'qa', 0, 0, 0, 0, -5)",
            // in the water of the .wtr file, and with a coordinate that means \"keep\"
            "spawn2 VALUES (14, 1, 'qa', 0, 0, 40, -60, -40), (15, 1, 'qa', 0, 0, 999999, 0, 0)",
            // a teleport door, a zone line and its arrival point, all under the floor
            "doors VALUES (5, 5, 'qa', 0, 58, 'qa', 0, 0, 0, 20, 20, -40)",
            "zone_points VALUES (5, 5, 'qa', 0, 1, 30, 30, -40, 2, 2, 1), (6, 6, 'qa', 0, 1, 1, 1, 1, 30, -30, -40)",
            // version 1 of the zone has a map of its own, with its floor 1000 further east
            "zone VALUES ('qa', 'qb', 1, 1)",
            "spawn2 VALUES (16, 1, 'qa', 1, 0, 1000, 0, 1), (17, 1, 'qa', 1, 0, 0, 0, 1)",
            // two points of one grid under the floor: one finding
            "grid_entries VALUES (1, 1, 2, 0, 0, -40), (1, 1, 3, 1, 0, -40)",
        ],
    )
    .await;
    let r = content_audit::audit(&mut conn, Some(&dir)).await;
    assert_eq!(
        keys(&r),
        [
            "warning geo-high spawn2 7",
            "warning geo-under doors 5",
            "warning geo-under grid_entries 1",
            "warning geo-under spawn2 8",
            "warning geo-under zone_points 5",
            "warning geo-under zone_points 6",
            "warning geo-void spawn2 17",
            "warning geo-void spawn2 9",
        ]
    );

    // when most points miss the map, the map is the finding
    for i in 100..140 {
        let row = format!("spawn2 VALUES ({i}, 1, 'qa', 0, 0, {}, 0, 0)", 2000 + i);
        insert(&mut conn, &[&row]).await;
    }
    let r = content_audit::audit(&mut conn, Some(&dir)).await;
    assert_eq!(
        keys(&r),
        ["warning geo-map zone qa", "warning geo-void spawn2 17"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_table_without_a_column_skips_its_check_only() {
    let Some(mut conn) = scratch().await else {
        return;
    };
    conn.query_drop("ALTER TABLE forage DROP COLUMN Itemid")
        .await
        .unwrap();
    let r = content_audit::audit(&mut conn, None).await;
    assert_eq!(r.findings, []);
    assert!(
        r.skipped
            .iter()
            .any(|s| s.starts_with("other-item on forage")),
        "{:?}",
        r.skipped
    );
}

#[tokio::test]
async fn a_null_or_negative_value_is_a_skip_not_a_panic() {
    let Some(mut conn) = scratch().await else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("content-audit-null-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("base")).unwrap();
    std::fs::write(dir.join("base/qa.map"), floor_map(0.0)).unwrap();
    insert(
        &mut conn,
        &[
            "spawn2 VALUES (2, 1, 'qa', 0, 0, NULL, 0, 1), (3, 1, 'qa', 0, 0, 0, 0, -40)",
            "items VALUES (-5, 0, 0, 0, 0, 0, 0)",
            "tasks VALUES (-1, 'odd', 0, '-7')",
            "task_activities VALUES (-1, 0, '')",
        ],
    )
    .await;
    let r = content_audit::audit(&mut conn, Some(&dir)).await;
    assert_eq!(
        r.skipped,
        ["geometry of spawn points: 1 rows with a value that cannot be read"]
    );
    assert_eq!(
        keys(&r),
        ["error task-item tasks -1", "warning geo-under spawn2 3"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
