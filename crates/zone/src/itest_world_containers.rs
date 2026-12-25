//! World tradeskill containers end to end: a fake world and a fake RoF2 client zone a character into
//! rust-zone (scratch `zz_rustwc_*` copies of the tables, a forge row in the object table, synthetic
//! items and a recipe). The client clicks the forge, moves flour and water into it, combines
//! (OP_TradeSkillCombine against the container), gets the result on the cursor, and a second visit
//! shows that closing returns what is left. The tradeskill rolls come from a scripted generator.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eq_rof2::ops;
use eq_rof2::slots::server_to_rof2_slot;
use eq_rof2::structs::rof2;
use mysql_async::prelude::Queryable;
use tokio::net::TcpListener;

use crate::db::Db;
use crate::itest::*;
use crate::itest_client::FakeClient;
use crate::pod;
use crate::random::{Scripted, ZoneRandom};
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::*;

const P: Scratch = Scratch("zz_rusttrade_wc_");
const OBJECT_ID: u32 = 900_001;

#[derive(Clone)]
struct Shared(Arc<Mutex<Scripted>>);
impl ZoneRandom for Shared {
    fn int(&mut self, low: i32, high: i32) -> i32 {
        self.0.lock().unwrap().int(low, high)
    }
    fn real(&mut self, low: f64, high: f64) -> f64 {
        self.0.lock().unwrap().real(low, high)
    }
}

/// (id, Name, columns)
const ITEMS: &[(u32, &str, &str)] = &[
    (2002, "Test Flour", "size=1"),
    (2003, "Test Water", "size=1"),
    (2004, "Test Bread", "size=1"),
    (2005, "Test Doughball", "size=1"),
];

/// (slot, item): the loose components
const START: &[(i32, u32)] = &[(27, 2002), (28, 2003), (29, 2002)];

async fn rows(db: &Db, cid: u32) -> Vec<(i32, u32)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT slot_id, item_id FROM {P}inventory WHERE character_id = {cid} ORDER BY slot_id"
    ))
    .await
    .unwrap()
}

async fn contents(db: &Db) -> Vec<(u32, u32)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT bagidx, itemid FROM {P}object_contents WHERE parentid = {OBJECT_ID} ORDER BY bagidx"
    ))
    .await
    .unwrap()
}

async fn wait_rows(db: &Db, cid: u32, c: &mut FakeClient, want: &[(i32, u32)], what: &str) {
    let t0 = eq_clock::real::now();
    loop {
        let got = rows(db, cid).await;
        if got == want {
            return;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "{what}: rows {got:?}, want {want:?}"
        );
        c.pump(50).await;
    }
}

async fn wait_contents(db: &Db, c: &mut FakeClient, want: &[(u32, u32)], what: &str) {
    let t0 = eq_clock::real::now();
    loop {
        let got = contents(db).await;
        if got == want {
            return;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "{what}: object_contents {got:?}, want {want:?}"
        );
        c.pump(50).await;
    }
}

fn mv(from: u32, to: u32) -> Vec<u8> {
    let m = rof2::MoveItem_Struct {
        from_slot: server_to_rof2_slot(from),
        to_slot: server_to_rof2_slot(to),
        number_in_stack: 0,
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

fn combine_in_world() -> Vec<u8> {
    let m = rof2::NewCombine_Struct {
        container_slot: server_to_rof2_slot(1000),
        guildtribute_slot: server_to_rof2_slot(u32::MAX),
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

#[tokio::test]
async fn combine_in_a_world_forge() {
    let Some(pool) = db_pool().await else { return };
    let ch: Option<(u32, String, u32)> = {
        let mut c = pool.get_conn().await.unwrap();
        c.query_first(
            "SELECT id, name, account_id FROM character_data WHERE deleted_at IS NULL ORDER BY id LIMIT 1",
        )
        .await
        .unwrap()
    };
    pool.disconnect().await.ok();
    let Some((cid, name, aid)) = ch else {
        eprintln!("no character in character_data, skipping");
        return;
    };
    let w = format!("id = {cid}");
    let tables: Vec<(&str, String)> = vec![
        ("account", format!("id = {aid}")),
        ("character_data", w.clone()),
        ("guild_members", format!("char_id = {cid}")),
        ("character_currency", w.clone()),
        ("character_bind", w.clone()),
        ("character_skills", String::new()),
        ("character_spells", String::new()),
        ("character_memmed_spells", String::new()),
        ("character_languages", w.clone()),
        ("character_material", w.clone()),
        ("character_bandolier", String::new()),
        ("character_potionbelt", String::new()),
        ("character_leadership_abilities", w.clone()),
        ("zone_flags", format!("charID = {cid}")),
        ("data_buckets", format!("character_id = {cid}")),
        ("trader", String::new()),
        ("spells_new", String::new()),
        ("items", String::new()),
        ("inventory", String::new()),
        ("sharedbank", String::new()),
        ("character_item_recast", String::new()),
        ("character_evolving_items", String::new()),
        ("inventory_snapshots", String::new()),
        ("skill_caps", String::new()),
        ("tradeskill_recipe", String::new()),
        ("tradeskill_recipe_entries", String::new()),
        ("char_recipe_list", String::new()),
        ("object", "zoneid = 0".to_string()),
        ("object_contents", String::new()),
    ];
    let mut all: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    all.extend(tables.iter().map(|(t, w)| (*t, w.as_str())));
    with_scratch_at(P, &all, move |db| async move {
        run(db, name, cid, aid).await;
    })
    .await;
}

async fn run(db: Db, name: String, cid: u32, aid: u32) {
    {
        let mut c = db.conn().await.unwrap();
        for (id, n, cols) in ITEMS {
            let (k, v): (Vec<&str>, Vec<&str>) = cols
                .split(", ")
                .map(|kv| kv.split_once('=').unwrap())
                .unzip();
            c.query_drop(format!(
                "INSERT INTO {P}items (id, Name, idfile, nodrop, norent, {}) VALUES ({id}, '{n}', 'IT63', 1, 1, {})",
                k.join(", "),
                v.join(", ")
            ))
            .await
            .unwrap();
        }
        for (s, i) in START {
            c.query_drop(format!(
                "INSERT INTO {P}inventory (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({cid}, {s}, {i}, 0, '', 0)"
            ))
            .await
            .unwrap();
        }
        let (class, level): (u32, u32) = c
            .query_first(format!("SELECT class, level FROM {P}character_data"))
            .await
            .unwrap()
            .unwrap();
        c.query_drop(format!(
            "UPDATE {P}character_data SET gm = 0, x = 1, y = 2, z = 3, heading = 0"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {P}character_skills WHERE id = {cid} AND skill_id = 60"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {P}character_skills (id, skill_id, value) VALUES ({cid}, 60, 10)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {P}skill_caps (skill_id, class_id, level, cap, class_) VALUES (60, {class}, {level}, 250, {class})"
        ))
        .await
        .unwrap();
        // recipe 9001: flour + water in an oven (container type 15) = bread, a doughball on failure
        c.query_drop(format!(
            "INSERT INTO {P}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (9001, 'Test Bread', 60, 0, 30, 1)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {P}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
             (9001, 15, 0, 0, 0, 0, 1), (9001, 2004, 1, 0, 0, 0, 0), (9001, 2005, 0, 1, 0, 0, 0), (9001, 2002, 0, 0, 1, 0, 0), (9001, 2003, 0, 0, 1, 0, 0)"
        ))
        .await
        .unwrap();
        // the world oven in the zone the test boots (zone 151), right where the character stands
        c.query_drop(format!(
            "INSERT INTO {P}object (id, zoneid, version, xpos, ypos, zpos, heading, itemid, charges, objectname, type, icon, size, solid_type, incline, display_name) \
             VALUES ({OBJECT_ID}, 151, 0, 1, 2, 3, 0, 0, 0, 'IT66_ACTORDEF', 15, 0, 100, 0, 0, 'Test Oven')"
        ))
        .await
        .unwrap();
    }
    let rng = Shared(Arc::new(Mutex::new(Scripted::new(&[0.0, 1.0, 50.0]))));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let wport = l.local_addr().unwrap().port();
    let (mut s, rx) = server(wport, db.clone(), vec![]);
    s.tradeskills.rng = Some(Box::new(rng.clone()));
    assert!(s.startup().await);
    let zone_id = 151u32;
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
    inc.zoneid = zone_id;
    inc.accid = aid;
    inc.charid = cid;
    inc.lsid = 2000;
    inc.wid = 70;
    pod::strn0cpy(&mut inc.charname, name.as_bytes());
    pod::strn0cpy(&mut inc.lskey, b"lskey");
    w.send(OP_ZONE_INC_CLIENT, &pod::to_vec(&inc)).await;
    loop {
        let (op, d) = w.msg().await;
        if op == OP_SET_ZONE && d[2] != 0 {
            break;
        }
    }
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    let mut a = FakeClient::connect(port).await;
    a.zone_entry(name.as_bytes());
    a.wait_for(ops::OP_CharInventory).await;
    a.wait_for(ops::OP_NewZone).await;
    a.send(ops::OP_ReqClientSpawn, &[]);
    // the zone's objects: the oven (the RoF2 object packet starts with the drop id)
    let (_, obj) = a.wait_for(ops::OP_GroundSpawn).await;
    let drop_id = u32::from_le_bytes(obj[0..4].try_into().unwrap());
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(300).await;
    let mut now: Vec<(i32, u32)> = START.to_vec();
    now.sort();
    assert_eq!(rows(&db, cid).await, now);

    // ---- click the oven: the action packet opens it (type 15) and the client is told it is ready
    a.got.clear();
    let mut click = drop_id.to_le_bytes().to_vec();
    click.extend(0u32.to_le_bytes());
    a.send(ops::OP_ClickObject, &click);
    let (_, act) = a.wait_for(ops::OP_ClickObjectAction).await;
    assert_eq!(
        act[..4],
        drop_id.to_le_bytes(),
        "the object the client clicked (RoF2 has no open flag)"
    );
    assert_eq!(act[12..16], 15u32.to_le_bytes(), "type");
    assert!(act[28..].starts_with(b"Test Oven\0"));
    a.wait_for(ops::OP_ClientReady).await;

    // ---- flour and water go into the oven (slots 4000 and 4001), saved in object_contents
    a.send(ops::OP_MoveItem, &mv(27, 4000));
    a.send(ops::OP_MoveItem, &mv(28, 4001));
    now.retain(|r| r.0 != 27 && r.0 != 28);
    wait_rows(&db, cid, &mut a, &now, "the components left the inventory").await;
    wait_contents(&db, &mut a, &[(0, 2002), (1, 2003)], "in the oven").await;

    // ---- combine against the world container: the success roll, then the skill-up rolls
    a.got.clear();
    a.send(ops::OP_TradeSkillCombine, &combine_in_world());
    a.wait_for(ops::OP_TradeSkillCombine).await;
    let (_, up) = a.wait_for(ops::OP_SkillUpdate).await;
    assert_eq!(
        (
            u32::from_le_bytes(up[0..4].try_into().unwrap()),
            u32::from_le_bytes(up[4..8].try_into().unwrap())
        ),
        (60, 11),
        "baking 10 -> 11"
    );
    now.push((33, 2004));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "bread on the cursor").await;
    wait_contents(&db, &mut a, &[], "the oven is empty").await;

    // ---- the bread goes into the oven by mistake, the window closes: it comes back
    a.send(ops::OP_MoveItem, &mv(33, 4003));
    now.retain(|r| r.0 != 33);
    wait_rows(&db, cid, &mut a, &now, "the bread is in the oven").await;
    wait_contents(&db, &mut a, &[(3, 2004)], "bread saved").await;
    a.got.clear();
    a.send(ops::OP_ClickObjectAction, &[]);
    a.wait_for(ops::OP_ClearObject).await;
    // the bread goes back into the inventory
    let t0 = eq_clock::real::now();
    loop {
        let got = rows(&db, cid).await;
        if got.iter().filter(|r| r.1 == 2004).count() == 1 && !got.iter().any(|r| r.0 == 4003) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "bread back: {got:?}");
        a.pump(50).await;
    }
    wait_contents(&db, &mut a, &[], "closing saves the empty oven").await;
    assert!(rng_left(&rng).is_empty(), "all three rolls were used");

    drop(a);
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
}

fn rng_left(r: &Shared) -> std::collections::VecDeque<f64> {
    r.0.lock().unwrap().values.clone()
}
