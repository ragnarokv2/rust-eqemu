//! The tradeskills integration test: a fake world and a fake RoF2 client zone a character into
//! rust-zone (scratch `zz_rusttrade_<pid>_*` copies of the tables, synthetic items and recipes),
//! then combine in three inventory containers (a success with a skill-up, a failure, an unknown
//! combination), search recipes, ask for a recipe's details and auto-combine from the general
//! inventory. The tradeskill rolls come from a scripted generator.

use std::collections::VecDeque;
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

const P: Scratch = Scratch("zz_rusttrade_");

/// A scripted generator the test can keep feeding after the server owns it.
#[derive(Clone)]
struct Shared(Arc<Mutex<Scripted>>);
impl Shared {
    fn push(&self, v: &[f64]) {
        self.0.lock().unwrap().values.extend(v.iter().copied());
    }
    fn left(&self) -> VecDeque<f64> {
        self.0.lock().unwrap().values.clone()
    }
}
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
    (
        2001,
        "Test Oven",
        "itemclass=1, bagslots=10, bagtype=15, bagsize=4, size=3",
    ),
    (2002, "Test Flour", "size=1"),
    (2003, "Test Water", "size=1"),
    (2004, "Test Bread", "size=1"),
    (2005, "Test Doughball", "size=1"),
    (2006, "Test Salt", "size=1"),
    (22292, "Copper Coin", "size=1"),
    (
        2007,
        "Test Baking Trophy",
        "skillmodtype=60, skillmodvalue=100, slots=8192, races=65535, classes=65535",
    ),
];

/// (slot, item): three ovens with their contents and the loose components of the auto-combine
const START: &[(i32, u32)] = &[
    // wielded: +100% Baking
    (13, 2007),
    (23, 2001),
    (4010, 2002),
    (4011, 2003),
    (24, 2001),
    (4210, 2002),
    (4211, 2002),
    (25, 2001),
    (4410, 2006),
    (4411, 2006),
    (27, 2002),
    (28, 2003),
];

async fn rows(db: &Db, cid: u32) -> Vec<(i32, u32)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT slot_id, item_id FROM {P}inventory WHERE character_id = {cid} ORDER BY slot_id"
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

async fn skill(db: &Db, cid: u32, id: u32) -> Option<u32> {
    let mut c = db.conn().await.unwrap();
    c.query_first(format!(
        "SELECT value FROM {P}character_skills WHERE id = {cid} AND skill_id = {id}"
    ))
    .await
    .unwrap()
}

async fn recipes_made(db: &Db, cid: u32) -> Vec<(u32, u32)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT recipe_id, madecount FROM {P}char_recipe_list WHERE char_id = {cid} ORDER BY recipe_id"
    ))
    .await
    .unwrap()
}

fn combine(slot: u32) -> Vec<u8> {
    let m = rof2::NewCombine_Struct {
        container_slot: server_to_rof2_slot(slot),
        guildtribute_slot: server_to_rof2_slot(u32::MAX),
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

fn mv(from: u32, to: u32) -> Vec<u8> {
    let m = rof2::MoveItem_Struct {
        from_slot: server_to_rof2_slot(from),
        to_slot: server_to_rof2_slot(to),
        number_in_stack: 0,
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

fn search(object_type: u32, some_id: u32, min: u32, max: u32, query: &str) -> Vec<u8> {
    let mut b = vec![];
    for v in [object_type, some_id, min, max] {
        b.extend(v.to_le_bytes());
    }
    let mut q = query.as_bytes().to_vec();
    q.resize(56, 0);
    b.extend(q);
    b.extend([0u8; 8]);
    b
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

#[tokio::test]
async fn combine_skillup_fail_search_details_and_auto_combine() {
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
        // a baker at skill 10, not a GM, with room to grow (a cap of 250 at the character's level)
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
        // recipe 9001: flour + water in an oven (type 15) = bread, a doughball on failure
        // recipe 9002: two flour in an oven = bread, a doughball on failure
        for (rid, rname) in [(9001, "Test Bread"), (9002, "Test Flatbread")] {
            // the flatbread needs more than the trained skill: only `GetSkill`, with the trophy, reaches it
            let needed = if rid == 9002 { 20 } else { 0 };
            c.query_drop(format!(
                "INSERT INTO {P}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES ({rid}, '{rname}', 60, {needed}, 30, 1)"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "INSERT INTO {P}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
                 ({rid}, 15, 0, 0, 0, 0, 1), ({rid}, 2004, 1, 0, 0, 0, 0), ({rid}, 2005, 0, 1, 0, 0, 0)"
            ))
            .await
            .unwrap();
        }
        c.query_drop(format!(
            "INSERT INTO {P}tradeskill_recipe_entries (recipe_id, item_id, componentcount) VALUES (9001, 2002, 1), (9001, 2003, 1), (9002, 2002, 2)"
        ))
        .await
        .unwrap();
    }
    let rng = Shared(Arc::new(Mutex::new(Scripted::new(&[]))));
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
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(300).await;
    let mut now: Vec<(i32, u32)> = START.to_vec();
    now.sort();
    assert_eq!(rows(&db, cid).await, now);

    // ---- a success in the first oven: flour + water = bread. Rolls: the success roll (chance 46
    // against 0), then stage 1 of the skill-up (2.5 or more against 1) and stage 2 (100 against 50)
    rng.push(&[0.0, 1.0, 50.0]);
    a.got.clear();
    a.send(ops::OP_TradeSkillCombine, &combine(23));
    let (_, up) = a.wait_for(ops::OP_SkillUpdate).await;
    assert_eq!(
        (u32_at(&up, 0), u32_at(&up, 4)),
        (60, 11),
        "baking 10 -> 11"
    );
    a.wait_for(ops::OP_FormattedMessage).await;
    now.retain(|r| r.0 != 4010 && r.0 != 4011);
    now.push((33, 2004));
    now.sort();
    wait_rows(
        &db,
        cid,
        &mut a,
        &now,
        "bread on the cursor, components gone",
    )
    .await;
    assert_eq!(skill(&db, cid, 60).await, Some(11), "SaveCharacterSkill");
    assert_eq!(
        recipes_made(&db, cid).await,
        vec![(9001, 1)],
        "learned, made once"
    );
    assert!(rng.left().is_empty(), "all three rolls were used");

    // the bread goes into a free general slot
    a.send(ops::OP_MoveItem, &mv(33, 26));
    now.retain(|r| r.0 != 33);
    now.push((26, 2004));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "bread stored").await;

    // ---- a failure in the second oven: two flour. Rolls: the success roll (47 against 100), the
    // Roll(aa_chance) draw, stage 1 (against 99) and stage 2: no skill-up
    rng.push(&[100.0, 50.0, 100.0, 100.0]);
    a.got.clear();
    a.send(ops::OP_TradeSkillCombine, &combine(24));
    a.wait_for(ops::OP_TradeSkillCombine).await;
    now.retain(|r| r.0 != 4210 && r.0 != 4211);
    now.push((33, 2005));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "doughball on the cursor").await;
    assert_eq!(skill(&db, cid, 60).await, Some(11), "no skill-up");
    assert_eq!(
        recipes_made(&db, cid).await,
        vec![(9001, 1)],
        "a failure is not counted"
    );
    assert!(rng.left().is_empty(), "all four rolls were used");
    a.send(ops::OP_MoveItem, &mv(33, 29));
    now.retain(|r| r.0 != 33);
    now.push((29, 2005));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "doughball stored").await;

    // ---- no recipe for two salt: TRADESKILL_NOCOMBINE (334), nothing is consumed
    a.got.clear();
    a.send(ops::OP_TradeSkillCombine, &combine(25));
    loop {
        let (_, m) = a.wait_for(ops::OP_SimpleMessage).await;
        if u32_at(&m, 0) == 334 {
            break;
        }
    }
    a.wait_for(ops::OP_TradeSkillCombine).await;
    assert_eq!(rows(&db, cid).await, now);

    // ---- recipe search in the oven (object type 15, item 2001): both recipes, then one by name
    a.got.clear();
    a.send(ops::OP_RecipesSearch, &search(15, 2001, 0, 100, ""));
    let mut found = vec![];
    for _ in 0..2 {
        let (_, r) = a.wait_for(ops::OP_RecipeReply).await;
        assert_eq!(
            (u32_at(&r, 0), u32_at(&r, 4), u32_at(&r, 16)),
            (15, 2001, 30)
        );
        found.push((u32_at(&r, 12), u32_at(&r, 8)));
    }
    found.sort();
    assert_eq!(
        found,
        vec![(9001, 2), (9002, 2)],
        "recipe id and component count"
    );
    a.got.clear();
    a.send(ops::OP_RecipesSearch, &search(15, 2001, 0, 100, "Flat"));
    let (_, r) = a.wait_for(ops::OP_RecipeReply).await;
    assert_eq!(u32_at(&r, 12), 9002);
    assert!(r[20..].starts_with(b"Test Flatbread\0"));
    a.pump(200).await;
    assert!(
        a.got.iter().all(|g| g.0 != ops::OP_RecipeReply),
        "only one match"
    );

    // ---- a recipe disabled while the zone runs (#disablerecipe, a script's recipe_disable) is gone from
    // the same search at once. (Before, the zone answered from its first read until it restarted.)
    for enabled in [0, 1] {
        db.conn()
            .await
            .unwrap()
            .query_drop(format!(
                "UPDATE {P}tradeskill_recipe SET enabled = {enabled} WHERE id = 9002"
            ))
            .await
            .unwrap();
        a.got.clear();
        a.send(ops::OP_RecipesSearch, &search(15, 2001, 0, 100, "Flat"));
        a.pump(300).await;
        let found = a.got.iter().filter(|g| g.0 == ops::OP_RecipeReply).count();
        assert_eq!(
            found, enabled,
            "recipes named Flat with enabled = {enabled}"
        );
    }

    // ---- recipe details: the id and the component items in network byte order, FFFFs first
    a.send(ops::OP_RecipeDetails, &9001u32.to_le_bytes());
    let (_, d) = a.wait_for(ops::OP_RecipeDetails).await;
    assert_eq!(&d[..4], &9001u32.to_be_bytes());
    assert_eq!(&d[4..36], &[0xFF; 32], "eight empty entries");
    assert_eq!(&d[36..40], &2002u32.to_be_bytes());
    assert!(d[44..].starts_with(b"Test Flour\0"));

    // ---- auto-combine recipe 9001 from the general inventory (slots 27 and 28): a success
    // without a skill-up (stage 1 fails against 99)
    rng.push(&[0.0, 100.0, 100.0]);
    a.got.clear();
    let mut rac: rof2::RecipeAutoCombine_Struct = eq_rof2::pod::zeroed();
    rac.object_type = 15;
    rac.some_id = 2001;
    rac.container_slot = server_to_rof2_slot(23);
    rac.recipe_id = 9001;
    a.send(ops::OP_RecipeAutoCombine, eq_rof2::pod::bytes(&rac));
    let (_, r) = a.wait_for(ops::OP_RecipeAutoCombine).await;
    let reply: rof2::RecipeAutoCombine_Struct = eq_rof2::pod::read(&r).unwrap();
    assert_eq!(
        ({ reply.recipe_id }, { reply.reply_code }),
        (9001, 0),
        "found everything"
    );
    now.retain(|r| r.0 != 27 && r.0 != 28);
    now.push((33, 2004));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "auto-combine").await;
    assert_eq!(recipes_made(&db, cid).await, vec![(9001, 2)], "made twice");
    assert_eq!(skill(&db, cid, 60).await, Some(11));
    assert!(rng.left().is_empty());

    // ---- again with nothing left to combine: reply code 0xFFFFFFF5, nothing changes
    a.got.clear();
    a.send(ops::OP_RecipeAutoCombine, eq_rof2::pod::bytes(&rac));
    let (_, r) = a.wait_for(ops::OP_RecipeAutoCombine).await;
    let reply: rof2::RecipeAutoCombine_Struct = eq_rof2::pod::read(&r).unwrap();
    assert_eq!({ reply.reply_code }, 0xFFFF_FFF5);
    assert_eq!(rows(&db, cid).await, now);

    drop(a);
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
}
