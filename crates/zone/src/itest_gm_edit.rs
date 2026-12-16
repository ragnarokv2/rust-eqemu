//! Integration test of the SQL of #spawnfix, #wp, #wpadd, #grid, #npcspawn and #npcedit on zz_
//! scratch copies of npc_types, spawn2, spawngroup, spawnentry, grid and grid_entries.

use std::sync::Arc;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::db::{Db, cell};
use crate::itest::with_scratch;
use crate::npc::Npc;
use crate::npc_types::NpcType;

/// zone 2 (qeynos2): its npc_types ids are 2000..2999
const ZONE: u32 = 2;
const TYPE_ID: u32 = 2000;

async fn one(db: &Db, sql: &str) -> Vec<Option<String>> {
    db.raw(sql)
        .await
        .first()
        .map(|r| (0..r.len()).map(|i| cell(r, i)).collect())
        .unwrap_or_default()
}

fn said(s: &mut Server, id: u16) -> Vec<String> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.outbox
        .drain(..)
        .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
        .map(|(_, d)| {
            let text = &d[d.len().min(24)..];
            String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
        })
        .collect()
}

/// A server on the scratch database with a GM at (10, 20, 30, 128) and a targeted NPC of type 2000
/// standing on spawn2 500 / spawn group 77.
fn fixture(db: Db) -> (Server, u16, u16) {
    let (mut s, _) = crate::itest::server(0, db, vec![]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, ZONE, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Admin".to_vec();
    c.admin = 255;
    c.position = [10.0, 20.0, 30.0, 128.0];
    let id = s.entity.add_client(c);
    let t = NpcType {
        npc_id: TYPE_ID,
        name: "Guard_Test".into(),
        level: 12,
        race: 1,
        ..Default::default()
    };
    let mut n = Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 4.0], None);
    n.spawn2_id = 500;
    n.spawn_group_id = 77;
    let nid = s.add_npc(n);
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(nid);
    (s, id, nid)
}

#[tokio::test]
async fn the_spawn_and_grid_editors_write_the_right_rows() {
    let tables = [
        // one real npc_types row is the template; it becomes id 2000
        ("npc_types", "id = (SELECT MIN(id) FROM npc_types)"),
        ("spawn2", ""),
        ("spawngroup", ""),
        ("spawnentry", ""),
        ("grid", ""),
        ("grid_entries", ""),
    ];
    with_scratch(&tables, |db| async move {
        let nt = db.t("npc_types");
        let (s2, sg, se) = (db.t("spawn2"), db.t("spawngroup"), db.t("spawnentry"));
        let (grid, ge) = (db.t("grid"), db.t("grid_entries"));
        db.raw(&format!("UPDATE {nt} SET id = {TYPE_ID}, name = 'Guard_Test'")).await;
        db.raw(&format!(
            "INSERT INTO {s2} (id, zone, version, x, y, z, heading, respawntime, spawngroupID) VALUES (500, 'qeynos2', 0, 1, 2, 3, 4, 600, 77)"
        ))
        .await;
        db.raw(&format!("INSERT INTO {sg} (id, name) VALUES (77, 'qeynos2_guard_1')")).await;
        db.raw(&format!(
            "INSERT INTO {se} (spawngroupID, npcID, chance) VALUES (77, {TYPE_ID}, 100)"
        ))
        .await;
        let (mut s, id, nid) = fixture(db.clone());
        let run = async |s: &mut Server, cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(s, id)
        };

        // ---- #grid
        assert_eq!(run(&mut s, "#grid add 5 2 1").await, [format!("Grid 5 added to zone ID {ZONE} with wander type 2 and pause type 1.")]);
        assert_eq!(
            one(&db, &format!("SELECT id, zoneid, type, type2 FROM {grid}")).await,
            [Some("5".into()), Some(ZONE.to_string()), Some("2".into()), Some("1".into())]
        );
        assert_eq!(run(&mut s, "#grid add 5").await, [format!("Grid 5 already exists in zone ID {ZONE}.")]);
        assert_eq!(run(&mut s, "#grid max").await, ["Highest grid ID in this zone is 5."]);

        // ---- #wp: the next waypoint of the grid, the position (heading -1 without -h)
        assert_eq!(run(&mut s, "#wp add 5 3").await, ["Waypoint 1 added to grid 5 with a pause of 3 seconds."]);
        assert_eq!(run(&mut s, "#wp add 5 1 0 -h").await, ["Waypoint 2 added to grid 5 with a pause of 1 second."]);
        let rows = db
            .raw(&format!("SELECT `number`, x, y, z, heading, pause FROM {ge} ORDER BY `number`"))
            .await;
        let f = |r: &Vec<Option<Vec<u8>>>, i| cell(r, i).unwrap().parse::<f32>().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((f(&rows[0], 1), f(&rows[0], 2), f(&rows[0], 3), f(&rows[0], 4), f(&rows[0], 5)), (10.0, 20.0, 30.0, -1.0, 3.0));
        assert_eq!(f(&rows[1], 4), 128.0);
        assert_eq!(run(&mut s, "#wp delete 5 0 1").await, ["Waypoint 1 deleted from grid 5."]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {ge}")).await, [Some("1".into())]);
        assert_eq!(run(&mut s, "#grid delete 5").await, [format!("Grid 5 deleted from zone ID {ZONE}.")]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {grid}")).await, [Some("0".into())]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {ge}")).await, [Some("0".into())]);

        // ---- #wpadd: the spawn has no grid: a new one (id 1) is made and given to the spawn
        let m = run(&mut s, "#wpadd 4 -h").await;
        assert!(m[0].starts_with("Waypoint added to grid 1 in zone ID 2."), "{m:?}");
        assert_eq!(one(&db, &format!("SELECT pathgrid FROM {s2} WHERE id = 500")).await, [Some("1".into())]);
        assert_eq!(one(&db, &format!("SELECT id, zoneid FROM {grid}")).await, [Some("1".into()), Some(ZONE.to_string())]);
        let w = one(&db, &format!("SELECT gridid, `number`, heading, pause FROM {ge}")).await;
        assert_eq!(w, [Some("1".into()), Some("1".into()), Some("128".into()), Some("4".into())]);
        // a second one takes the next number on the same grid
        run(&mut s, "#wpadd").await;
        assert_eq!(one(&db, &format!("SELECT MAX(`number`) FROM {ge}")).await, [Some("2".into())]);

        // ---- #spawnfix: the spawn2 row moves to the GM and the NPC goes
        let m = run(&mut s, "#spawnfix").await;
        assert_eq!(m[0], "Updated Spawn | NPC: Guard Test", "{m:?}");
        assert_eq!(m[1], format!("Updated Spawn | NPC ID: {TYPE_ID} Spawn2 ID: 500"));
        assert!(m[2].starts_with("Updated Spawn | Coordinates: 10.00, 20.00, "), "{m:?}");
        let r = one(&db, &format!("SELECT x, y, heading FROM {s2} WHERE id = 500")).await;
        let p = |i: usize| r[i].as_deref().unwrap().parse::<f32>().unwrap();
        assert_eq!((p(0), p(1), p(2)), (10.0, 20.0, 128.0));
        // (the NPC is depopped: target a fresh one for the rest)
        let (mut s, id, nid2) = {
            let _ = (nid, &s);
            fixture(db.clone())
        };
        let run = async |s: &mut Server, cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(s, id)
        };
        let _ = nid2;

        // ---- #npcspawn add: a new group and spawn2 for the same type
        assert_eq!(run(&mut s, "#npcspawn add 900").await.len(), 1);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {sg}")).await, [Some("2".into())]);
        let r = one(
            &db,
            &format!("SELECT s.respawntime, s.zone, e.npcID, e.chance FROM {s2} s JOIN {se} e ON e.spawngroupID = s.spawngroupID WHERE s.id <> 500"),
        )
        .await;
        assert_eq!(r, [Some("900".into()), Some("qeynos2".into()), Some(TYPE_ID.to_string()), Some("100".into())]);
        // clone: a spawn2 of group 77 where the GM stands
        run(&mut s, "#npcspawn clone").await;
        let r = one(&db, &format!("SELECT x, respawntime FROM {s2} WHERE spawngroupID = 77 AND id <> 500")).await;
        assert_eq!(r, [Some("10.000000".into()), Some("1200".into())]);
        // create: a new npc_types row in the zone's range, copying the stats, with its own group
        run(&mut s, "#npcspawn create 300").await;
        let new_id = TYPE_ID + 1;
        let r = one(&db, &format!("SELECT name, level, race FROM {nt} WHERE id = {new_id}")).await;
        assert_eq!(r, [Some("Guard_Test".into()), Some("12".into()), Some("1".into())]);
        assert_eq!(
            one(&db, &format!("SELECT COUNT(*) FROM {se} WHERE npcID = {new_id}")).await,
            [Some("1".into())]
        );
        // update: the type takes the live NPC's level (create gave the NPC the new type: SetNPCTypeID(e.id))
        s.entity.npcs.get_mut(&s.entity.clients[&id].combat.target.unwrap()).unwrap().level = 33;
        run(&mut s, "#npcspawn update").await;
        assert_eq!(one(&db, &format!("SELECT level FROM {nt} WHERE id = {new_id}")).await, [Some("33".into())]);
        // (create gave the NPC its new group and type: put the old ones back)
        let live = s.entity.npcs.get_mut(&s.entity.clients[&id].combat.target.unwrap()).unwrap();
        live.spawn_group_id = 77;
        std::sync::Arc::make_mut(&mut live.npc_type).npc_id = TYPE_ID;
        // remove: only the spawn2 row; remove 1 also the group and its entries
        run(&mut s, "#npcspawn remove").await;
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {s2} WHERE id = 500")).await, [Some("0".into())]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {sg} WHERE id = 77")).await, [Some("1".into())]);

        // ---- #npcedit: a column, a pair of columns, text, the spawn2 ones
        assert_eq!(run(&mut s, "#npcedit level 40").await, [format!("NPC ID {TYPE_ID} is now level 40.")]);
        assert_eq!(one(&db, &format!("SELECT level FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("40".into())]);
        assert_eq!(run(&mut s, "#npcedit damage 5 50").await, [format!("NPC ID {TYPE_ID} now hits from 5 to 50 damage.")]);
        assert_eq!(one(&db, &format!("SELECT mindmg, maxdmg FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("5".into()), Some("50".into())]);
        assert_eq!(run(&mut s, "#npcedit name Bob's Guard").await, [format!("NPC ID {TYPE_ID} is now named 'Bob's Guard'.")]);
        assert_eq!(one(&db, &format!("SELECT name FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("Bob's Guard".into())]);
        assert_eq!(run(&mut s, "#npcedit spellscale 150").await, [format!("NPC ID {TYPE_ID} now has a Spell Scaling Rate of 150%.")]);
        assert_eq!(one(&db, &format!("SELECT spellscale FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("150".into())]);
        assert_eq!(run(&mut s, "#npcedit size 7.5").await, [format!("NPC ID {TYPE_ID} is now Size 7.50.")]);
        assert_eq!(run(&mut s, "#npcedit class 5").await, [format!("NPC ID {TYPE_ID} is now a(n) Shadowknight (5).")]);
        assert_eq!(one(&db, &format!("SELECT class, size FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("5".into()), Some("7.5".into())]);
        assert_eq!(run(&mut s, "#npcedit color 10 20 30").await.len(), 1);
        assert_eq!(one(&db, &format!("SELECT armortint_red, armortint_green, armortint_blue FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("10".into()), Some("20".into()), Some("30".into())]);
        assert_eq!(run(&mut s, "#npcedit level x").await, ["Usage: #npcedit level [Level] - Sets an NPC's Level"]);
        run(&mut s, "#npcedit respawntime 1234").await;
        run(&mut s, "#npcedit set_grid 9").await;
        let r = one(&db, &format!("SELECT respawntime, pathgrid FROM {s2} WHERE spawngroupID = 77")).await;
        assert_eq!(r, [Some("1234".into()), Some("9".into())]);
        // delete: the spawn2 of the group, the group, its entries and the type
        run(&mut s, "#npcspawn delete").await;
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {sg} WHERE id = 77")).await, [Some("0".into())]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("0".into())]);
    })
    .await;
}

/// Two npc_types rows of the real table renamed to ids 2000 ("Guard_Test") and 2001 ("Rat_Test"), both level 10.
async fn two_types(db: &Db) -> bool {
    let nt = db.t("npc_types");
    let ids: Vec<String> = db
        .raw(&format!("SELECT id FROM {nt} ORDER BY id"))
        .await
        .iter()
        .filter_map(|r| cell(r, 0))
        .collect();
    if ids.len() < 2 {
        eprintln!("npc_types has fewer than two rows, skipping");
        return false;
    }
    db.raw(&format!("UPDATE {nt} SET id = id + 9000000")).await;
    for (old, new, name) in [(&ids[0], 2000, "Guard_Test"), (&ids[1], 2001, "Rat_Test")] {
        let old: i64 = old.parse().unwrap();
        db.raw(&format!(
            "UPDATE {nt} SET id = {new}, name = '{name}', level = 10 WHERE id = {}",
            old + 9_000_000
        ))
        .await;
    }
    true
}

#[tokio::test]
async fn the_mass_edit_and_spawn_builders_write_the_right_rows() {
    let tables = [
        (
            "npc_types",
            "id IN (SELECT id FROM (SELECT id FROM npc_types ORDER BY id LIMIT 2) t)",
        ),
        ("spawn2", ""),
        ("spawngroup", ""),
        ("spawnentry", ""),
    ];
    with_scratch(&tables, |db| async move {
        if !two_types(&db).await {
            return;
        }
        let nt = db.t("npc_types");
        let (s2, sg, se) = (db.t("spawn2"), db.t("spawngroup"), db.t("spawnentry"));
        for stmt in [
            format!("INSERT INTO {s2} (id, zone, version, x, y, z, heading, respawntime, spawngroupID) VALUES (500, 'qeynos2', 0, 1, 2, 3, 4, 600, 77), (501, 'qeynos2', 0, 5, 6, 7, 8, 600, 78)"),
            format!("INSERT INTO {sg} (id, name) VALUES (77, 'guards'), (78, 'rats')"),
            format!("INSERT INTO {se} (spawngroupID, npcID, chance) VALUES (77, {TYPE_ID}, 100), (78, 2001, 100)"),
        ] {
            db.raw(&stmt).await;
        }
        let (mut s, id, _nid) = fixture(db.clone());
        let run = async |s: &mut Server, cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(s, id)
        };
        let level = |t: u32| format!("SELECT level FROM {nt} WHERE id = {t}");
        let respawn = |i: u32| format!("SELECT respawntime FROM {s2} WHERE id = {i}");

        // ---- #npceditmass: the preview changes nothing, apply changes only the match (kept C++ quirk: the
        // column value is lower cased, the search value is not, so a capital in the search never matches)
        let m = run(&mut s, "#npceditmass name Guard level 33").await;
        assert_eq!(m, ["No NPCs match your search."]);
        let m = run(&mut s, "#npceditmass name guard level 33").await;
        assert!(m.iter().any(|l| l.contains("1 NPC match your search.")), "{m:?}");
        assert_eq!(one(&db, &level(TYPE_ID)).await, [Some("10".into())]);
        let m = run(&mut s, "#npceditmass name guard level 33 apply").await;
        assert!(m.iter().any(|l| l == "Changes applied to 1 NPC."), "{m:?}");
        assert_eq!(one(&db, &level(TYPE_ID)).await, [Some("33".into())]);
        assert_eq!(one(&db, &level(2001)).await, [Some("10".into())]);
        let m = run(&mut s, "#npceditmass nosuchcolumn x level 1").await;
        assert!(m[0].contains("You must specify a valid search column"), "{m:?}");
        // a quote in the value stays a value
        run(&mut s, "#npceditmass name =rat_test lastname it's apply").await;
        assert_eq!(one(&db, &format!("SELECT lastname FROM {nt} WHERE id = 2001")).await, [Some("it's".into())]);

        // ---- #editmassrespawn
        let m = run(&mut s, "#editmassrespawn Guard 120").await;
        assert!(m.iter().any(|l| l.contains("(s2id:500) [Guard_Test] Respawn: Current [600] New [120] (Searching)")), "{m:?}");
        assert_eq!(one(&db, &respawn(500)).await, [Some("600".into())]);
        run(&mut s, "#editmassrespawn Guard 120 apply").await;
        assert_eq!(one(&db, &respawn(500)).await, [Some("120".into())]);
        assert_eq!(one(&db, &respawn(501)).await, [Some("600".into())]);
        run(&mut s, "#editmassrespawn =Rat_Test 45 apply").await;
        assert_eq!(one(&db, &respawn(501)).await, [Some("45".into())]);

        // ---- #spawneditmass
        let m = run(&mut s, "#spawneditmass Guard respawn_time 90").await;
        assert!(m.iter().any(|l| l.starts_with("Spawn2 ID: 500 NPC ID: 2000 Name: Guard_Test")), "{m:?}");
        assert_eq!(one(&db, &respawn(500)).await, [Some("120".into())]);
        run(&mut s, "#spawneditmass Guard respawn_time 90 apply").await;
        assert_eq!(one(&db, &respawn(500)).await, [Some("90".into())]);
        assert_eq!(one(&db, &respawn(501)).await, [Some("45".into())]);

        // ---- #dbspawn2: a spawn2 row of group 77 where the GM stands, with a spawn condition
        let m = run(&mut s, "#dbspawn2 77 300 10 5 2").await;
        assert!(!m.is_empty(), "{m:?}");
        let r = one(&db, &format!("SELECT zone, x, y, z, heading, respawntime, variance, _condition, cond_value FROM {s2} WHERE spawngroupID = 77 AND id <> 500")).await;
        assert_eq!(r[0].as_deref(), Some("qeynos2"), "{r:?}");
        let f = |i: usize| r[i].as_deref().unwrap().parse::<f32>().unwrap();
        assert_eq!((f(1), f(2), f(3), f(4)), (10.0, 20.0, 30.0, 128.0));
        assert_eq!((&r[5], &r[6], &r[7], &r[8]), (&Some("300".into()), &Some("10".into()), &Some("5".into()), &Some("2".into())));

        // ---- #advnpcspawn
        run(&mut s, "#advnpcspawn addentry 77 2001 50").await;
        assert_eq!(
            one(&db, &format!("SELECT chance FROM {se} WHERE spawngroupID = 77 AND npcID = 2001")).await,
            [Some("50".into())]
        );
        // kept C++ bug: the usage says editbox, the code looks for editgroup (editbox only prints the usage)
        assert_eq!(run(&mut s, "#advnpcspawn editbox 77 100 -10 10 -20 20 30").await.len(), 10);
        run(&mut s, "#advnpcspawn editgroup 77 100 -10 10 -20 20 30").await;
        let r = one(&db, &format!("SELECT dist, min_x, max_x, min_y, max_y, delay FROM {sg} WHERE id = 77")).await;
        assert_eq!(r.iter().map(|c| c.as_deref().unwrap().parse::<f32>().unwrap()).collect::<Vec<_>>(), [100.0, -10.0, 10.0, -20.0, 20.0, 30.0]);
        run(&mut s, "#advnpcspawn clearbox 77").await;
        let r = one(&db, &format!("SELECT dist, max_x, delay FROM {sg} WHERE id = 77")).await;
        assert_eq!(r.iter().map(|c| c.as_deref().unwrap().parse::<f32>().unwrap()).collect::<Vec<_>>(), [0.0, 0.0, 0.0]);
        run(&mut s, "#advnpcspawn addspawn 78").await;
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {s2} WHERE spawngroupID = 78")).await, [Some("2".into())]);
        run(&mut s, "#advnpcspawn deletespawn").await;
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {s2} WHERE id = 500")).await, [Some("0".into())]);
    })
    .await;
}

#[tokio::test]
async fn npcedit_alt_currency_featuresave_and_setanimation_write_their_rows() {
    let tables = [
        (
            "npc_types",
            "id IN (SELECT id FROM (SELECT id FROM npc_types ORDER BY id LIMIT 2) t)",
        ),
        ("spawn2", ""),
        ("alternate_currency", ""),
    ];
    with_scratch(&tables, |db| async move {
        if !two_types(&db).await {
            return;
        }
        let (nt, s2) = (db.t("npc_types"), db.t("spawn2"));
        db.raw(&format!("INSERT INTO {s2} (id, zone, version, x, y, z, heading, respawntime, spawngroupID) VALUES (500, 'qeynos2', 0, 1, 2, 3, 4, 600, 77), (501, 'qeynos2', 0, 5, 6, 7, 8, 600, 77)")).await;
        let (mut s, id, nid) = fixture(db.clone());
        let run = async |s: &mut Server, cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(s, id)
        };
        assert_eq!(
            run(&mut s, "#npcedit alt_currency_id 7").await,
            [format!("NPC ID {TYPE_ID} is now using Alternate Currency 7.")]
        );
        assert_eq!(one(&db, &format!("SELECT alt_currency_id FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("7".into())]);
        assert_eq!(
            run(&mut s, "#npcedit alt_currency_id x").await,
            ["Usage: #npcedit alt_currency_id [Alternate Currency ID] - Sets an NPC's Alternate Currency ID"]
        );
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.gender = 1;
            n.texture = 9;
            n.helmtexture = 3;
            n.size = 7.0;
        }
        assert_eq!(
            run(&mut s, "#npcedit featuresave").await,
            [format!("{TYPE_ID} saved with all current body and facial feature settings.")]
        );
        assert_eq!(
            one(&db, &format!("SELECT gender, texture, helmtexture, size FROM {nt} WHERE id = {TYPE_ID}")).await,
            [Some("1".into()), Some("9".into()), Some("3".into()), Some("7".into())]
        );
        // every spawn2 of the NPC's group takes the animation; a too big id is Looting (4)
        let m = run(&mut s, "#npcedit setanimation 9").await;
        assert_eq!(m, [format!("NPC ID {TYPE_ID} is now using Spawn Animation Looting (4) on Spawn Group ID 77.")]);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {s2} WHERE animation = 4")).await, [Some("2".into())]);
    })
    .await;
}

#[tokio::test]
async fn door_and_object_saves_write_the_doors_and_object_rows() {
    let tables = [
        ("doors", ""),
        ("object", ""),
        ("zone", "zoneidnumber = 2 AND version = 0"),
    ];
    with_scratch(&tables, |db| async move {
        // the model table the door tool reads (an empty one is enough here)
        let tool = db.t("tool_game_objects");
        db.raw(&format!("DROP TABLE IF EXISTS {tool}")).await;
        db.raw(&format!("CREATE TABLE {tool} (id INT PRIMARY KEY, zoneid INT, object_name VARCHAR(64), file_from VARCHAR(64))")).await;
        let (doors, object) = (db.t("doors"), db.t("object"));
        let (mut s, id, _nid) = fixture(db.clone());
        let run = async |s: &mut Server, cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(s, id)
        };
        let m = run(&mut s, "#door create it1").await;
        assert!(m.iter().any(|l| l.contains("with model [IT1]")), "{m:?}");
        assert_eq!(run(&mut s, "#door save").await, ["Door saved"]);
        let r = one(&db, &format!("SELECT zone, name, version FROM {doors}")).await;
        assert_eq!(r, [Some("qeynos2".into()), Some("IT1".into()), Some("0".into())]);
        // a second save of the same door updates the row
        run(&mut s, "#door opentype 5").await;
        run(&mut s, "#door save").await;
        assert_eq!(one(&db, &format!("SELECT COUNT(*), MAX(opentype) FROM {doors}")).await, [Some("1".into()), Some("5".into())]);

        let m = run(&mut s, "#object add 0 IT63 0 100 0 0").await;
        assert!(m.iter().any(|l| l.starts_with("Spawned object ID 1 at 10.00, 20.00, 30.00, 128.00")), "{m:?}");
        run(&mut s, "#object rotate 64").await;
        let m = run(&mut s, "#object save").await;
        // a new object with a free id is the "saved" case of the C++ (the "created" one is a row without an id)
        assert!(m.iter().any(|l| l == "Object ID 1 has been saved."), "{m:?}");
        let r = one(&db, &format!("SELECT zoneid, version, objectname, type, heading FROM {object}")).await;
        assert_eq!(&r[..4], [Some("2".into()), Some("0".into()), Some("IT63".into()), Some("0".into())]);
        assert_eq!(r[4].as_deref().unwrap().parse::<f32>().unwrap(), 64.0);
        assert_eq!(one(&db, &format!("SELECT COUNT(*) FROM {object}")).await, [Some("1".into())]);
        db.raw(&format!("DROP TABLE IF EXISTS {tool}")).await;
    })
    .await;
}

#[tokio::test]
async fn copycharacter_copies_a_real_character_into_the_scratch_tables() {
    use mysql_async::prelude::Queryable;
    let Some(pool) = crate::itest::db_pool().await else {
        return;
    };
    let mut c = pool.get_conn().await.unwrap();
    let row: Option<(u32, String, u32, String)> = c
        .query_first("SELECT c.id, c.name, a.id, a.name FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' ORDER BY c.id LIMIT 1")
        .await
        .unwrap();
    let mut specs: Vec<(&'static str, &'static str)> = vec![];
    let mut missing = vec![];
    if let Some((cid, _, aid, _)) = &row {
        for (t, col) in crate::gmcmd_rest26::CHARACTER_TABLES {
            let exists: Option<String> = c
                .query_first(format!("SHOW TABLES LIKE '{t}'"))
                .await
                .unwrap();
            if exists.is_none() {
                missing.push(*t);
                continue;
            }
            let filter: &'static str = Box::leak(format!("`{col}` = {cid}").into_boxed_str());
            specs.push((t, filter));
        }
        let acct: &'static str = Box::leak(format!("id = {aid}").into_boxed_str());
        specs.push(("account", acct));
    }
    drop(c);
    pool.disconnect().await.ok();
    let Some((cid, name, _, account)) = row else {
        eprintln!("no character to copy, skipping");
        return;
    };
    eprintln!("character tables missing from this database: {missing:?}");
    with_scratch(&specs, move |db| async move {
        let ch = db.t("character_data");
        let (mut s, id, _nid) = fixture(db.clone());
        let count = |t: &str, col: &str, v: &str| {
            format!("SELECT COUNT(*) FROM {} WHERE `{col}` = {v}", db.t(t))
        };
        let line = format!("#copycharacter {name} Zzcopy {account}");
        s.command_dispatch(id, line.as_bytes(), false).await;
        let m = said(&mut s, id);
        if !missing.is_empty() {
            // upstream fails the whole copy when a table of its list is not there (a database that is not migrated)
            assert_eq!(
                m,
                [format!(
                    "Character Copy [{name}] to [Zzcopy] via account [{account}] [Failed]"
                )]
            );
            assert_eq!(
                one(
                    &db,
                    &format!("SELECT COUNT(*) FROM {ch} WHERE name = 'Zzcopy'")
                )
                .await,
                [Some("0".into())]
            );
            return;
        }
        assert_eq!(
            m,
            [format!(
                "Character Copy [{name}] to [Zzcopy] via account [{account}] [Success]"
            )]
        );
        let new_id = one(&db, &format!("SELECT id FROM {ch} WHERE name = 'Zzcopy'")).await[0]
            .clone()
            .unwrap();
        assert_eq!(new_id.parse::<u32>().unwrap(), cid + 1);
        for (t, col) in crate::gmcmd_rest26::CHARACTER_TABLES {
            if *t == "character_data" {
                continue;
            }
            let old = one(&db, &count(t, col, &cid.to_string())).await;
            let new = one(&db, &count(t, col, &new_id)).await;
            assert_eq!(old, new, "rows of {t}");
        }
        // a second copy to the same name is refused, the source stays
        s.command_dispatch(id, line.as_bytes(), false).await;
        assert_eq!(
            said(&mut s, id),
            [format!(
                "Character Copy [{name}] to [Zzcopy] via account [{account}] [Failed]"
            )]
        );
    })
    .await;
}
