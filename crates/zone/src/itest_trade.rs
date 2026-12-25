//! Player to player trade integration test: two fake RoF2 clients in one zone. A trades a sword and
//! a stack of arrows plus platinum for B's arrows plus gold (OP_TradeRequest / OP_TradeRequestAck,
//! OP_MoveItem into trade slots 3000+, OP_MoveCoin, OP_TradeAcceptClick on both sides): the items and
//! coin change hands and the rows of both characters follow; then a second trade is cancelled
//! with coin in the window and nothing moves. Tests write only to zz_ scratch tables; loopback
//! binds only.

use std::time::Duration;

use eq_rof2::ops;
use eq_rof2::slots::server_to_rof2_slot;
use eq_rof2::structs::rof2;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;
const SWORD_ID: u32 = 1201;
const ARROW_ID: u32 = 1202;

#[tokio::test]
async fn two_players_trade_items_and_coin_and_a_cancel_moves_nothing() {
    let Some(pool) = db_pool().await else { return };
    let characters: Vec<(u32, String, u32)> = pool
        .get_conn()
        .await
        .unwrap()
        .query(
            "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' ORDER BY c.id LIMIT 2",
        )
        .await
        .unwrap();
    pool.disconnect().await.ok();
    if characters.len() < 2 {
        eprintln!("test database has fewer than two usable characters, skipping trade integration");
        return;
    }
    let ids = format!("{},{}", characters[0].0, characters[1].0);
    let accounts = format!("{},{}", characters[0].2, characters[1].2);
    let id_filter = format!("id IN ({ids})");
    let char_filter = format!("char_id IN ({ids})");
    let acct_filter = format!("id IN ({accounts})");
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("guild_members", char_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("base_data", "level = 1 AND class = 1"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("faction_list_mod", ""),
        ("faction_values", ""),
        ("skill_caps", ""),
        ("character_currency", ""),
        ("character_skills", ""),
        ("character_spells", ""),
        ("character_memmed_spells", ""),
        ("character_languages", ""),
        ("character_material", ""),
        ("character_bandolier", ""),
        ("character_potionbelt", ""),
        ("character_leadership_abilities", ""),
        ("zone_flags", ""),
        ("data_buckets", ""),
        ("trader", ""),
        ("spells_new", ""),
        ("inventory", ""),
        ("sharedbank", ""),
        ("items", ""),
        ("character_item_recast", ""),
        ("character_evolving_items", ""),
        ("inventory_snapshots", ""),
        ("character_parcels", ""),
        ("character_parcels_containers", ""),
    ]);
    let cids = [characters[0].0, characters[1].0];
    let names = [characters[0].1.clone(), characters[1].1.clone()];
    let aids = [characters[0].2, characters[1].2];
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, cids).await;
        run(db, names, cids, aids).await;
    })
    .await;
}

async fn seed(db: &Db, cids: [u32; 2]) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let currency = db.t("character_currency");
    let zone = db.t("zone");
    let items = db.t("items");
    let inventory = db.t("inventory");
    let ids = format!("{},{}", cids[0], cids[1]);
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 50, class = 1, race = 1, gm = 0, zone_id = {ZONE_ID}, x = 1.1, y = 6.0, z = 3.0, heading = 0 WHERE id IN ({ids})"
        ),
        format!(
            "REPLACE INTO {currency} (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank, platinum_cursor, gold_cursor, silver_cursor, copper_cursor) VALUES ({}, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0), ({}, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
            cids[0], cids[1]
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype) VALUES ({SWORD_ID}, 'Test Trade Sword', 'IT63', 1, 1, 500, 1, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, stacksize, itemtype) VALUES ({ARROW_ID}, 'Test Trade Arrows', 'IT63', 1, 1, 10, 1, 1, 20, 27)"
        ),
        format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({}, 23, {SWORD_ID}, 1, '', 0), ({}, 24, {ARROW_ID}, 10, '', 0), ({}, 23, {ARROW_ID}, 15, '', 0)",
            cids[0], cids[0], cids[1]
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

fn spawn_id(b: &[u8]) -> u32 {
    let off = b.iter().position(|&c| c == 0).unwrap() + 1;
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

async fn zone_in(port: u16, name: &str) -> (FakeClient, u32) {
    let mut c = FakeClient::connect(port).await;
    c.zone_entry(name.as_bytes());
    let (_, me) = c.wait_for(ops::OP_ZoneEntry).await;
    c.wait_for(ops::OP_NewZone).await;
    c.send(ops::OP_ReqClientSpawn, &[]);
    c.wait_for(ops::OP_WorldObjectsSent).await;
    c.send(ops::OP_WorldObjectsSent, &[]);
    c.wait_for(ops::OP_SpawnAppearance).await;
    c.send(ops::OP_ClientReady, &[]);
    (c, spawn_id(&me))
}

fn mv(from: u32, to: u32, n: u32) -> Vec<u8> {
    let m = rof2::MoveItem_Struct {
        from_slot: server_to_rof2_slot(from),
        to_slot: server_to_rof2_slot(to),
        number_in_stack: n,
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

fn coin(kind: i32, amount: i32) -> Vec<u8> {
    let mut v = vec![];
    for x in [1i32, 3, kind, kind, amount] {
        v.extend(x.to_le_bytes());
    }
    v
}

fn pair(to: u32, from: u32) -> Vec<u8> {
    let mut v = to.to_le_bytes().to_vec();
    v.extend(from.to_le_bytes());
    v
}

/// `c` sends and is pumped, so the packet leaves its connection.
async fn tx(c: &mut FakeClient, op: eq_rof2::EmuOp, body: &[u8]) {
    c.send(op, body);
    c.pump(100).await;
}

/// Pump until `c` has got `op` (a loaded machine is slow), then a little more.
async fn settle(c: &mut FakeClient, op: eq_rof2::EmuOp) {
    let t0 = eq_clock::real::now();
    while !c.got.iter().any(|(o, _)| *o == op) {
        c.pump(50).await;
        assert!(t0.elapsed() < Duration::from_secs(10), "no {op:?}");
    }
    c.pump(200).await;
}

type Rows = Vec<(i32, u32, i32)>;

async fn inv_rows(db: &Db, cid: u32) -> Rows {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT slot_id, item_id, charges FROM {} WHERE character_id = {cid} ORDER BY slot_id",
        db.t("inventory")
    ))
    .await
    .unwrap()
}

async fn purse(db: &Db, cid: u32) -> (u32, u32) {
    let mut c = db.conn().await.unwrap();
    c.query_first(format!(
        "SELECT platinum, gold FROM {} WHERE id = {cid}",
        db.t("character_currency")
    ))
    .await
    .unwrap()
    .unwrap()
}

/// Wait for what the write-behind queue has not written yet.
async fn until<F, Fut>(what: &str, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let t0 = eq_clock::real::now();
    while !f().await {
        assert!(t0.elapsed() < Duration::from_secs(10), "timeout: {what}");
        eq_clock::real::sleep(Duration::from_millis(50)).await;
    }
}

async fn run(db: Db, names: [String; 2], cids: [u32; 2], aids: [u32; 2]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    let _task = tokio::spawn(serve(zone, rx, ".".into(), 0));

    let mut world = FakeWorld::accept(&listener).await;
    world.frame().await;
    world.expect_any(OP_LS_ZONE_BOOT).await;
    let port = UdpSocket::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut connect: ServerConnectInfo = pod::zeroed();
    connect.port = port;
    world.send(OP_SET_CONNECT_INFO, pod::bytes(&connect)).await;
    for i in 0..2 {
        let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
        incoming.zoneid = ZONE_ID;
        incoming.accid = aids[i];
        incoming.charid = cids[i];
        incoming.lsid = 1000 + i as u32;
        incoming.wid = 50 + i as u32;
        pod::strn0cpy(&mut incoming.charname, names[i].as_bytes());
        pod::strn0cpy(&mut incoming.lskey, b"lskey");
        world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;
    }
    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }

    let (mut a, a_id) = zone_in(port, &names[0]).await;
    let (mut b, b_id) = zone_in(port, &names[1]).await;
    a.pump(200).await;
    a.got.clear();
    b.got.clear();
    assert_eq!(inv_rows(&db, cids[0]).await.len(), 2);
    assert_eq!(inv_rows(&db, cids[1]).await.len(), 1);

    // ---- A asks, B agrees: both windows open ----
    tx(&mut a, ops::OP_TradeRequest, &pair(b_id, a_id)).await;
    settle(&mut b, ops::OP_TradeRequest).await;
    tx(&mut b, ops::OP_TradeRequestAck, &pair(a_id, b_id)).await;
    settle(&mut a, ops::OP_TradeRequestAck).await;

    // ---- A: the sword and the arrows, 4 platinum; B: 15 arrows, 3 gold ----
    tx(&mut a, ops::OP_MoveItem, &mv(23, 33, 0)).await;
    tx(&mut a, ops::OP_MoveItem, &mv(33, 3000, 0)).await;
    tx(&mut a, ops::OP_MoveItem, &mv(24, 33, 0)).await;
    tx(&mut a, ops::OP_MoveItem, &mv(33, 3001, 0)).await;
    tx(&mut a, ops::OP_MoveCoin, &coin(3, 4)).await;
    tx(&mut b, ops::OP_MoveItem, &mv(23, 33, 0)).await;
    tx(&mut b, ops::OP_MoveItem, &mv(33, 3000, 0)).await;
    tx(&mut b, ops::OP_MoveCoin, &coin(2, 3)).await;
    settle(&mut b, ops::OP_TradeCoins).await;
    settle(&mut a, ops::OP_TradeCoins).await;
    assert!(
        b.got
            .iter()
            .filter(|(o, _)| *o == ops::OP_ItemPacket)
            .count()
            >= 2,
        "B is shown A's two items"
    );
    // the window items are saved in the trade slots, nothing is in the partner's inventory yet
    until("trade slots saved", || async {
        inv_rows(&db, cids[0]).await.iter().all(|r| r.0 >= 3000)
    })
    .await;

    // ---- both accept ----
    tx(&mut a, ops::OP_TradeAcceptClick, &pair(b_id, a_id)).await;
    settle(&mut b, ops::OP_TradeAcceptClick).await;
    assert!(!b.got.iter().any(|(o, _)| *o == ops::OP_FinishTrade));
    tx(&mut b, ops::OP_TradeAcceptClick, &pair(a_id, b_id)).await;
    settle(&mut a, ops::OP_FinishTrade).await;
    settle(&mut b, ops::OP_FinishTrade).await;
    until("items moved", || async {
        inv_rows(&db, cids[0]).await == vec![(23, ARROW_ID, 15)]
            && inv_rows(&db, cids[1]).await == vec![(23, SWORD_ID, 1), (24, ARROW_ID, 10)]
    })
    .await;
    until("coin moved", || async {
        purse(&db, cids[0]).await == (6, 3) && purse(&db, cids[1]).await == (4, 2)
    })
    .await;

    // ---- a second trade with coin in the window is cancelled: nothing moves ----
    a.got.clear();
    b.got.clear();
    tx(&mut b, ops::OP_TradeRequest, &pair(a_id, b_id)).await;
    settle(&mut a, ops::OP_TradeRequest).await;
    tx(&mut a, ops::OP_TradeRequestAck, &pair(b_id, a_id)).await;
    settle(&mut b, ops::OP_TradeRequestAck).await;
    tx(&mut b, ops::OP_MoveCoin, &coin(3, 2)).await;
    settle(&mut a, ops::OP_TradeCoins).await;
    until("coin in the window", || async {
        purse(&db, cids[1]).await == (2, 2)
    })
    .await;
    let mut cancel = a_id.to_le_bytes().to_vec();
    cancel.extend(0u32.to_le_bytes());
    tx(&mut a, ops::OP_CancelTrade, &cancel).await;
    settle(&mut b, ops::OP_CancelTrade).await;
    until("coin back", || async {
        purse(&db, cids[1]).await == (4, 2) && purse(&db, cids[0]).await == (6, 3)
    })
    .await;
    assert_eq!(inv_rows(&db, cids[0]).await, vec![(23, ARROW_ID, 15)]);
    assert_eq!(
        inv_rows(&db, cids[1]).await,
        vec![(23, SWORD_ID, 1), (24, ARROW_ID, 10)]
    );
}
