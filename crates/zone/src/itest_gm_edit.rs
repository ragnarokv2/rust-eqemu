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
        let mut run = async |s: &mut Server, cmd: &str| {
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
        let mut run = async |s: &mut Server, cmd: &str| {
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
        // update: the type takes the live NPC's level
        s.entity.npcs.get_mut(&s.entity.clients[&id].combat.target.unwrap()).unwrap().level = 33;
        run(&mut s, "#npcspawn update").await;
        assert_eq!(one(&db, &format!("SELECT level FROM {nt} WHERE id = {TYPE_ID}")).await, [Some("33".into())]);
        // (create gave the NPC its new group: put the old one back)
        s.entity.npcs.get_mut(&s.entity.clients[&id].combat.target.unwrap()).unwrap().spawn_group_id = 77;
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
