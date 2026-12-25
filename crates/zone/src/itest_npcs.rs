//! NPCs in a real zone's data: a fake world boots Felwithe B (felwitheb, zone 62) from scratch
//! copies of its spawn tables, and a fake RoF2 client zones in and sees the NPC spawns
//! (OP_ZoneSpawns), a despawn (OP_DeleteSpawn) with its respawn_times row, the respawn
//! (OP_NewSpawn) and NPC movement updates (OP_ClientUpdate) from a roambox and a grid.
//! Three scratch rows are changed to make that happen within seconds (see `run`).

use std::time::Duration;

use eq_rof2::ops;
use tokio::net::TcpListener;

use crate::db::Db;
use crate::itest::*;
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::*;

const ZONE: u32 = 62;

/// The RoF2 spawn (OP_ZoneSpawns / OP_NewSpawn are both RoF2 OP_ZoneEntry): name, NUL, spawn id.
fn rof2_spawn(b: &[u8]) -> Option<(Vec<u8>, u32)> {
    let n = b.iter().position(|&c| c == 0)?;
    let id = b.get(n + 1..n + 5)?;
    Some((
        b[..n].to_vec(),
        u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
    ))
}

#[tokio::test]
async fn felwitheb_npcs_spawn_despawn_respawn_and_move() {
    // the roambox NPC and the grid NPC walk on the zone's map
    if !crate::itest::has_map("felwitheb") {
        return;
    }
    let Some(pool) = db_pool().await else { return };
    let chars: Vec<(u32, String, u32)> = {
        use mysql_async::prelude::Queryable;
        let mut c = pool.get_conn().await.unwrap();
        c.query("SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND a.status < 80 ORDER BY c.id LIMIT 1")
            .await
            .unwrap()
    };
    pool.disconnect().await.ok();
    let Some(ch) = chars.first().cloned() else {
        eprintln!("need a character in character_data, skipping");
        return;
    };
    let w_char = format!("id = {}", ch.0);
    let groups = "SELECT spawngroupID FROM spawn2 WHERE zone = 'felwitheb'".to_string();
    let tables: Vec<(&str, String)> = vec![
        ("account", format!("id = {}", ch.2)),
        ("character_data", w_char.clone()),
        ("guild_members", format!("char_id = {}", ch.0)),
        ("character_currency", w_char.clone()),
        ("character_bind", w_char.clone()),
        ("character_skills", w_char.clone()),
        ("character_spells", ".".into()),
        ("character_memmed_spells", ".".into()),
        ("character_languages", w_char.clone()),
        ("character_material", w_char.clone()),
        ("character_bandolier", ".".into()),
        ("character_potionbelt", ".".into()),
        ("character_leadership_abilities", w_char.clone()),
        ("zone_flags", format!("charID = {}", ch.0)),
        ("data_buckets", format!("character_id = {}", ch.0)),
        ("trader", String::new()),
        ("spawn2", "zone = 'felwitheb'".into()),
        ("spawngroup", format!("id IN ({groups})")),
        ("spawnentry", format!("spawngroupID IN ({groups})")),
        (
            "npc_types",
            format!("id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))"),
        ),
        ("npc_types_tint", "*".into()),
        (
            "spawn2_disabled",
            "spawn2_id IN (SELECT id FROM spawn2 WHERE zone = 'felwitheb')".into(),
        ),
        ("spawn_conditions", "zone = 'felwitheb'".into()),
        ("spawn_condition_values", "zone = 'felwitheb'".into()),
        ("spawn_events", "zone = 'felwitheb'".into()),
        ("grid", format!("zoneid = {ZONE}")),
        ("grid_entries", format!("zoneid = {ZONE}")),
    ];
    let mut all: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    // "." = an empty copy too (the character's spell/bandolier rows are not needed here)
    all.extend(
        tables
            .iter()
            .map(|(t, w)| (*t, if w == "." { "" } else { w.as_str() })),
    );
    with_scratch(&all, move |db| async move { run(db, ch).await }).await;
}

async fn run(db: Db, ch: (u32, String, u32)) {
    use mysql_async::prelude::Queryable;
    let mut c = db.conn().await.unwrap();
    // the client stands among the guards near the bank
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET zone_id = {ZONE}, x = -800, y = 450, z = -4, heading = 0"
    ))
    .await
    .unwrap();
    // spawn 8820 (Merchant_Tyslin): despawn 3 with a 2 s respawn -> despawn, DeathReset, respawn
    c.query_drop(format!(
        "UPDATE {PREFIX}spawn2 SET respawntime = 2, variance = 0 WHERE id = 8820"
    ))
    .await
    .unwrap();
    c.query_drop(format!(
        "UPDATE {PREFIX}spawngroup SET despawn = 3 WHERE id = 7213"
    ))
    .await
    .unwrap();
    // spawn 8810 (Srell_Tumblebrook): a 30 unit roambox
    c.query_drop(format!(
        "UPDATE {PREFIX}spawngroup SET dist = 30, max_x = -781, min_x = -841, max_y = 478, min_y = 418, delay = 1000, mindelay = 500 WHERE id = 1304"
    ))
    .await
    .unwrap();
    // grid 9 (Guard_Tistan, spawn 8827): no pause at the first two waypoints
    c.query_drop(format!(
        "UPDATE {PREFIX}grid_entries SET pause = 0 WHERE zoneid = {ZONE} AND gridid = 9 AND number IN (1, 2)"
    ))
    .await
    .unwrap();

    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let wport = l.local_addr().unwrap().port();
    let (mut s, rx) = server(wport, db.clone(), vec![]);
    s.cfg.dir = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").unwrap());
    s.cfg.map_dir = "maps".into();
    let startup_began = eq_clock::real::now();
    assert!(s.startup().await);
    let task = tokio::spawn(serve(s, rx, ".".into(), 0));
    let mut w = FakeWorld::accept(&l).await;
    w.frame().await;
    while w.msg().await.0 != OP_LS_ZONE_BOOT {}
    let port = {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        u.local_addr().unwrap().port()
    };
    let mut sci: ServerConnectInfo = pod::zeroed();
    sci.port = port;
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&sci)).await;
    let mut inc: ServerZoneIncomingClient_Struct = pod::zeroed();
    inc.zoneid = ZONE;
    inc.accid = ch.2;
    inc.charid = ch.0;
    inc.lsid = 1000;
    inc.wid = 50;
    pod::strn0cpy(&mut inc.charname, ch.1.as_bytes());
    pod::strn0cpy(&mut inc.lskey, b"lskey");
    w.send(OP_ZONE_INC_CLIENT, pod::bytes(&inc)).await;
    loop {
        let (op, d) = w.msg().await;
        if op == OP_SET_ZONE && d[2] != 0 {
            break;
        }
    }
    let booted = eq_clock::real::now();
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    // ---- zone-in: our spawn, then the NPCs within 600 units in OP_ZoneSpawns, before NewZone
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(ch.1.as_bytes());
    a.wait_for(ops::OP_ZoneEntry).await;
    let mut nz_before = vec![];
    loop {
        let (_, (o, b)) = a.wait_for_any(&[ops::OP_ZoneEntry, ops::OP_NewZone]).await;
        if o == ops::OP_NewZone {
            break;
        }
        nz_before.push(rof2_spawn(&b).unwrap());
    }
    let id_of = |list: &[(Vec<u8>, u32)], prefix: &[u8]| {
        list.iter()
            .find(|(n, _)| n.starts_with(prefix))
            .map(|(n, id)| (n.clone(), *id as u16))
    };
    a.send(ops::OP_ReqClientSpawn, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(200).await;
    // The zone fills its spawn points on its own timers: on a loaded machine a name can arrive after the zone-in
    // snapshot, as a new spawn (OP_ZoneEntry). Wait for the three NPCs the test follows instead of assuming that
    // the snapshot, taken 200 ms after SetZone, has them.
    let names: [&[u8]; 3] = [b"Merchant_Tyslin", b"Srell_Tumblebrook", b"Guard_Tistan"];
    let waited = eq_clock::real::now();
    while names.iter().any(|n| id_of(&nz_before, n).is_none()) {
        assert!(
            waited.elapsed() < Duration::from_secs(20),
            "the zone never spawned all of {:?}; it sent {} spawns",
            names.map(String::from_utf8_lossy),
            nz_before.len()
        );
        a.pump(100).await;
        let mut rest = vec![];
        for (op, body) in std::mem::take(&mut a.got) {
            match (op == ops::OP_ZoneEntry)
                .then(|| rof2_spawn(&body))
                .flatten()
            {
                Some(spawn) => nz_before.push(spawn),
                None => rest.push((op, body)),
            }
        }
        a.got = rest;
    }
    // MakeNameUnique: the npc_types name plus a 3-digit suffix
    let (tyslin_name, tyslin) =
        id_of(&nz_before, names[0]).expect("Merchant_Tyslin in the zone spawns");
    assert_eq!(&tyslin_name[15..], b"000");
    let (_, srell) = id_of(&nz_before, names[1]).expect("the roambox NPC spawned");
    let (_, tistan) = id_of(&nz_before, names[2]).expect("the grid NPC spawned");
    assert!(
        nz_before.len() > 10,
        "most of felwitheb's 38 spawns are within 600 units: {}",
        nz_before.len()
    );

    // ---- movement: the roambox NPC walks (OP_ClientUpdate, animation = its walk speed 18)
    let mut srell_moves = vec![];
    let mut tistan_moves = vec![];
    let mut deleted: Option<u16> = None;
    let mut respawned: Option<(Vec<u8>, u32)> = None;
    let mut seen_row = false;
    let mut tistan_walk_at = None;
    let t0 = eq_clock::real::now();
    while t0.elapsed() < Duration::from_secs(25)
        && !(deleted.is_some()
            && respawned.is_some()
            && srell_moves.iter().any(|m: &(i32, i32, i32)| m.2 == 18)
            && tistan_walk_at.is_some()
            && seen_row)
    {
        a.pump(100).await;
        for (op, b) in std::mem::take(&mut a.got) {
            if op == ops::OP_ClientUpdate {
                let u: PlayerPositionUpdateServer_Struct = pod::read(&b).unwrap();
                if u.spawn_id == srell {
                    srell_moves.push((u.x_pos(), u.y_pos(), u.animation()));
                }
                if u.spawn_id == tistan {
                    if u.animation() != 0 && tistan_walk_at.is_none() {
                        tistan_walk_at = Some(eq_clock::real::now());
                    }
                    tistan_moves.push((u.x_pos(), u.y_pos(), u.animation()));
                }
            } else if op == ops::OP_DeleteSpawn {
                let id = u16::from_le_bytes([b[0], b[1]]);
                if id == tyslin {
                    deleted = Some(id);
                }
            } else if op == ops::OP_ZoneEntry
                && let Some(sp) = rof2_spawn(&b)
                && sp.0.starts_with(b"Merchant_Tyslin")
            {
                respawned = Some(sp);
            }
        }
        if deleted.is_some() && !seen_row {
            let r: Option<(i32, i32)> = c
                .query_first(format!(
                    "SELECT duration, instance_id FROM {PREFIX}respawn_times WHERE id = 8820"
                ))
                .await
                .unwrap();
            seen_row = r == Some((2, 0));
        }
    }
    assert!(
        deleted.is_some(),
        "Merchant_Tyslin despawned (ForceDespawn, despawn 3)"
    );
    assert!(
        seen_row,
        "DeathReset stored the 2 s respawn in respawn_times"
    );
    let (name, new_id) = respawned.expect("Merchant_Tyslin respawned");
    assert_ne!(
        new_id as u16, tyslin,
        "a new entity id (the freed one goes to the back of the pool)"
    );
    assert_eq!(
        &name[15..],
        b"000",
        "the old one is gone, so the suffix is free again"
    );
    assert!(
        srell_moves.iter().any(|m| m.2 == 18),
        "roambox walk updates (walkspeed 18): {srell_moves:?}"
    );
    assert!(
        tistan_moves.iter().any(|m| m.2 == 18),
        "grid walk updates after the 10 s delayed grid load: {tistan_moves:?}"
    );
    // The grids load on a 10 s timer that starts at Zone::Zone, inside startup: the first walk update cannot come
    // before 10 s after startup began, and has to come within a few seconds of the 10 s after SetZone (the zone
    // booted before world heard SetZone; a loaded machine adds its delays on top, so the upper bound is loose).
    let at = tistan_walk_at.unwrap();
    let (since_startup, since_set_zone) =
        (at.duration_since(startup_began), at.duration_since(booted));
    assert!(
        since_startup >= Duration::from_millis(9800) && since_set_zone < Duration::from_secs(16),
        "grids load on the 10 s initgrids timer: {since_startup:?} after startup began, {since_set_zone:?} after SetZone"
    );
    // Guard_Tistan starts at waypoint 1 (spawn point = waypoint 1): turn (delta heading,
    // animation 0) then walk to waypoint 2 at x -894
    assert_eq!(tistan_moves[0].0, (-891.88f32 * 8.0) as i32);
    drop(c);
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
}
