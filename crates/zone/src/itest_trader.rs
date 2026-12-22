//! Bazaar trader integration test: two fake RoF2 clients in one zone. The trader (A) puts a sword
//! and a stack of arrows from a Trader's Satchel up for sale (OP_Trader, the `trader` table), the
//! customer (B) clicks the trader (OP_TraderShop), sees the items, the trader changes a price, B
//! buys part of the stack and then the sword (OP_TraderShop BuyTraderItem): the coin moves, the
//! items move, both sides are saved, and the trader is out of trader mode when nothing is left.
//! Tests write only to zz_<pid>_ scratch tables; loopback binds only.

use std::time::{Duration, Instant};

use eq_rof2::ops;
use eq_rof2::pod as epod;
use eq_rof2::structs::rof2::{
    BazaarInspect_Struct, BazaarSearch_Struct, BeginTrader_Struct, TraderBuy_Struct,
    TraderClick_Struct, TraderPriceUpdate_Struct,
};
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{
    BOOT_TABLES, FakeWorld, Scratch, db_pool, seed_test_characters, server, test_character,
    with_scratch_at,
};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;
const SATCHEL_ID: u32 = 1100;
const SWORD_ID: u32 = 1101;
const ARROW_ID: u32 = 1102;

#[tokio::test]
async fn trader_sells_to_a_customer_and_leaves_trader_mode_when_sold_out() {
    trader_case(Mode::Sell).await;
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Sell,
    Raise,
    Parcel,
}

/// A purchase from the search window is delivered by parcel: the coin and the delivery fee go,
/// a parcel is in the mailbox, the trader loses the item and gets the coin.
#[tokio::test]
async fn trader_sells_by_parcel_from_the_search_window() {
    trader_case(Mode::Parcel).await;
}

/// A price raised while a customer browses ends trader mode (the customer is told to leave).
#[tokio::test]
async fn trader_raising_a_price_under_a_customer_ends_trader_mode() {
    trader_case(Mode::Raise).await;
}

async fn trader_case(mode: Mode) {
    let Some(pool) = db_pool().await else { return };
    pool.disconnect().await.ok();
    // two characters made for this test, not the first two of the real database
    let characters = [test_character(0), test_character(1)];
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", ""),
        ("account", ""),
        ("guild_members", ""),
        ("character_bind", ""),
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
        seed_test_characters(&db, 2).await;
        seed(&db, cids).await;
        run(db, names, cids, aids, mode).await;
    })
    .await;
}

async fn seed(db: &Db, cids: [u32; 2]) {
    let mut conn = db.conn().await.unwrap();
    // a database before upstream's 9326-9328 migrations lacks this column (the repo reads it)
    for t in ["character_parcels", "character_parcels_containers"] {
        conn.query_drop(format!(
            "ALTER TABLE {} ADD COLUMN IF NOT EXISTS evolve_amount bigint(20) NOT NULL DEFAULT 0",
            db.t(t)
        ))
        .await
        .unwrap();
    }
    let character = db.t("character_data");
    let currency = db.t("character_currency");
    let zone = db.t("zone");
    let items = db.t("items");
    let inventory = db.t("inventory");
    let ids = format!("{},{}", cids[0], cids[1]);
    let trader = cids[0];
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 50, class = 1, race = 1, gm = 0, zone_id = {ZONE_ID}, x = 1.1, y = 6.0, z = 3.0, heading = 0 WHERE id IN ({ids})"
        ),
        format!(
            "REPLACE INTO {currency} (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank, platinum_cursor, gold_cursor, silver_cursor, copper_cursor) VALUES ({}, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0), ({}, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
            cids[0], cids[1]
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype, itemclass, bagslots, bagtype, bagsize) VALUES ({SATCHEL_ID}, 'Test Trader Satchel', 'IT63', 1, 1, 0, 1, 0, 0, 1, 10, 51, 3)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype) VALUES ({SWORD_ID}, 'Test Trader Sword', 'IT63', 1, 1, 500, 1, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, stacksize, itemtype) VALUES ({ARROW_ID}, 'Test Trader Arrows', 'IT63', 1, 1, 10, 1, 1, 20, 27)"
        ),
        format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({trader}, 23, {SATCHEL_ID}, 0, '', 0), ({trader}, 4010, {SWORD_ID}, 1, '', 0), ({trader}, 4011, {ARROW_ID}, 10, '', 0)"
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

/// What `c` got of `op` so far (the other packets stay).
fn take(c: &mut FakeClient, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.got)
        .into_iter()
        .partition(|(o, _)| *o == op);
    c.got = rest;
    mine.into_iter().map(|(_, d)| d).collect()
}

/// Pump until `c` has got every op of `expect` (a loaded machine is slow), then a little more
/// for what follows.
async fn settle(c: &mut FakeClient, expect: &[eq_rof2::EmuOp]) {
    let t0 = Instant::now();
    loop {
        c.pump(50).await;
        if expect.iter().all(|e| c.got.iter().any(|(o, _)| o == e)) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "no {expect:?}");
    }
    c.pump(250).await;
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

async fn rows(db: &Db, sql: String) -> Vec<(u32, u32, i32)> {
    let mut conn = db.conn().await.unwrap();
    conn.query(sql).await.unwrap()
}

/// Wait for what the write-behind queue has not written yet.
async fn until<F, Fut>(what: &str, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let t0 = Instant::now();
    while !f().await {
        assert!(t0.elapsed() < Duration::from_secs(10), "timeout: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn serial_str(sn: u32) -> [i8; 17] {
    let mut a = [0i8; 17];
    for (i, b) in format!("{sn:016}").bytes().enumerate() {
        a[i] = b as i8;
    }
    a
}

async fn run(db: Db, names: [String; 2], cids: [u32; 2], aids: [u32; 2], mode: Mode) {
    let raise = mode == Mode::Raise;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    zone.rules.set("Bazaar:ParcelDeliveryCostMod", "0.20");
    // the window shows every trader whatever the database says (the alternate search shows one shard)
    zone.rules.set("Bazaar:UseAlternateBazaarSearch", "false");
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

    // ---- A becomes a trader: the sword for 1000 copper, the arrows for 100 each ----
    let mut begin: BeginTrader_Struct = epod::zeroed();
    begin.action = 1;
    let mut items = begin.items;
    for (k, it) in items.iter_mut().enumerate().take(16) {
        it.serial_number = serial_str(k as u32 + 1);
    }
    begin.items = items;
    let mut costs = begin.item_cost;
    costs[0] = 1000;
    costs[1] = 100;
    begin.item_cost = costs;
    a.send(ops::OP_Trader, epod::bytes(&begin));
    settle(&mut a, &[ops::OP_Trader]).await;
    let traders = take(&mut a, ops::OP_Trader);
    assert!(
        traders.iter().any(|t| u32_at(t, 0) == 22),
        "TraderAck2 first, then the mode on: {} packets",
        traders.len()
    );
    assert!(
        traders
            .iter()
            .any(|t| u32_at(t, 0) == 1 && u32_at(t, 4) == a_id),
        "OP_Trader BeginTraderMode with the trader's entity id"
    );
    world.expect_any(OP_TRADER_MESSAGING).await;
    let listed = rows(
        &db,
        format!(
            "SELECT item_id, item_cost, item_charges FROM {} WHERE char_id = {} ORDER BY slot_id",
            db.t("trader"),
            cids[0]
        ),
    )
    .await;
    assert_eq!(
        listed,
        vec![(SWORD_ID, 1000, 1), (ARROW_ID, 100, 10)],
        "what the trader put up is in the trader table"
    );
    let serials: Vec<(u32, u32)> = db
        .conn()
        .await
        .unwrap()
        .query(format!(
            "SELECT item_id, item_sn FROM {} WHERE char_id = {} ORDER BY slot_id",
            db.t("trader"),
            cids[0]
        ))
        .await
        .unwrap();
    let (sword_sn, arrow_sn) = (serials[0].1, serials[1].1);

    // world tells every zone: the customer's bazaar window learns the trader
    let mut tm = Vec::new();
    for v in [1u32, ZONE_ID, 0, cids[0], a_id] {
        tm.extend(v.to_le_bytes());
    }
    let mut name = [0u8; 64];
    name[..names[0].len()].copy_from_slice(names[0].as_bytes());
    tm.extend(name);
    world.send(OP_TRADER_MESSAGING, &tm).await;
    settle(&mut b, &[ops::OP_TraderShop]).await;
    let shop = take(&mut b, ops::OP_TraderShop);
    assert!(
        shop.iter().any(|s| u32_at(s, 0) == 24),
        "AddTraderToBazaarWindow reaches the customer"
    );

    // ---- B searches the bazaar window ----
    let search = |name: &str, min_cost: u32| {
        let mut q: BazaarSearch_Struct = epod::zeroed();
        q.action = 7;
        q.search_scope = 0;
        q.item_stat = u32::MAX;
        q.slot = u32::MAX;
        q.r#type = u32::MAX;
        q.race = u32::MAX;
        q._class = u32::MAX;
        q.min_level = 1;
        q.max_level = 100;
        q.max_results = 50;
        q.min_cost = min_cost;
        let mut n = q.item_name;
        for (i, c) in name.bytes().enumerate() {
            n[i] = c as i8;
        }
        q.item_name = n;
        q
    };
    let has = |p: &[u8], what: &[u8]| p.windows(what.len()).any(|w| w == what);
    b.got.clear();
    b.send(ops::OP_TraderShop, epod::bytes(&search("", 0)));
    settle(&mut b, &[ops::OP_BazaarSearch]).await;
    let found = take(&mut b, ops::OP_BazaarSearch);
    let list = found
        .iter()
        .find(|p| has(p, b"Test Trader Sword"))
        .expect("the result list");
    assert!(has(list, b"Test Trader Arrows"), "both items are listed");
    assert_eq!(u32_at(list, 10), 2, "two results");
    assert!(
        found
            .iter()
            .any(|p| u32_at(p, 0) == 12 && u32_at(p, 8) == u32::MAX),
        "BazaarSearchDone follows"
    );
    assert!(
        found.iter().any(|p| p.len() == 14),
        "and the delivery costs"
    );
    // a name narrows it, a minimum price (in platinum) too
    b.send(ops::OP_TraderShop, epod::bytes(&search("Arrows", 0)));
    settle(&mut b, &[ops::OP_BazaarSearch]).await;
    let found = take(&mut b, ops::OP_BazaarSearch);
    let list = found
        .iter()
        .find(|p| has(p, b"Test Trader Arrows"))
        .expect("a list");
    assert!(!has(list, b"Test Trader Sword") && u32_at(list, 10) == 1);
    b.send(ops::OP_TraderShop, epod::bytes(&search("", 1)));
    settle(&mut b, &[ops::OP_BazaarSearch]).await;
    let found = take(&mut b, ops::OP_BazaarSearch);
    let list = found
        .iter()
        .find(|p| has(p, b"Test Trader"))
        .expect("a list");
    assert!(
        has(list, b"Test Trader Sword") && !has(list, b"Test Trader Arrows"),
        "1 platinum and up"
    );
    // nothing matches: only the done packet
    b.send(
        ops::OP_TraderShop,
        epod::bytes(&search("Nothing Like This", 0)),
    );
    settle(&mut b, &[ops::OP_BazaarSearch]).await;
    let found = take(&mut b, ops::OP_BazaarSearch);
    assert!(
        found.len() == 1 && u32_at(&found[0], 0) == 12,
        "no result, just done"
    );
    // the welcome numbers, the trader list, the inspect link
    let mut w: TraderClick_Struct = epod::zeroed();
    w.action = 9;
    b.send(ops::OP_TraderShop, epod::bytes(&w));
    w.action = 26;
    b.send(ops::OP_TraderShop, epod::bytes(&w));
    let mut ins: BazaarInspect_Struct = epod::zeroed();
    ins.action = 18;
    ins.trader_id = cids[0];
    ins.serial_number = serial_str(sword_sn);
    ins.item_id = SWORD_ID;
    b.send(ops::OP_TraderShop, epod::bytes(&ins));
    settle(
        &mut b,
        &[
            ops::OP_TraderShop,
            ops::OP_TraderBulkSend,
            ops::OP_ItemLinkResponse,
        ],
    )
    .await;
    let welcome = take(&mut b, ops::OP_TraderShop);
    assert!(
        welcome
            .iter()
            .any(|p| u32_at(p, 0) == 9 && u32_at(p, 8) == 1 && u32_at(p, 12) == 2),
        "the welcome: one trader, two items"
    );
    let bulk = take(&mut b, ops::OP_TraderBulkSend);
    assert!(
        bulk.len() == 1 && u32_at(&bulk[0], 0) == 1 && has(&bulk[0], names[0].as_bytes()),
        "the trader list names the trader"
    );
    assert!(
        !take(&mut b, ops::OP_ItemLinkResponse).is_empty(),
        "the inspect link"
    );

    if mode == Mode::Parcel {
        let mut buy: TraderBuy_Struct = epod::zeroed();
        buy.action = 10;
        buy.method = 1;
        let mut seller = buy.seller_name;
        for (i, c) in names[0].bytes().enumerate() {
            seller[i] = c as i8;
        }
        buy.seller_name = seller;
        buy.trader_id = cids[0];
        buy.serial_number = serial_str(arrow_sn);
        buy.price = 100;
        buy.quantity = 2;
        let coin = |cid: u32| {
            let db = db.clone();
            async move {
                let mut c = db.conn().await.unwrap();
                let p: Option<(u32, u32, u32, u32)> = c
                    .query_first(format!(
                        "SELECT platinum, gold, silver, copper FROM {} WHERE id = {cid}",
                        db.t("character_currency")
                    ))
                    .await
                    .unwrap();
                p.unwrap()
            }
        };
        let mailbox = || {
            let db = db.clone();
            async move {
                let mut c = db.conn().await.unwrap();
                c.query::<(u32, u32, u32, String), _>(format!(
                    "SELECT char_id, item_id, quantity, from_name FROM {}",
                    db.t("character_parcels")
                ))
                .await
                .unwrap()
            }
        };
        let arrows_row = || {
            let db = db.clone();
            async move {
                let mut c = db.conn().await.unwrap();
                c.query::<(u32, u32, u8), _>(format!(
                    "SELECT item_charges, item_cost, active_transaction FROM {} WHERE item_id = {ARROW_ID}",
                    db.t("trader")
                ))
                .await
                .unwrap()
            }
        };
        assert_eq!(arrows_row().await, vec![(10, 100, 0)]);
        // the search sets what the buyer has seen
        b.got.clear();
        b.send(ops::OP_TraderShop, epod::bytes(&search("", 0)));
        settle(&mut b, &[ops::OP_BazaarSearch]).await;
        b.got.clear();
        let before = coin(cids[1]).await;

        // ---- hostile: a price of 0, a wrong price, quantity 0 ----
        for (price, quantity) in [(0u32, 2u32), (1, 2), (99, 2), (100, 0)] {
            let mut bad = buy;
            bad.price = price;
            bad.quantity = quantity;
            b.send(ops::OP_TraderShop, epod::bytes(&bad));
            settle(&mut b, &[ops::OP_TraderShop]).await;
            let reply = take(&mut b, ops::OP_TraderShop);
            assert!(
                reply
                    .iter()
                    .any(|p| u32_at(p, 0) == 10 && u32_at(p, 272) == u32::MAX),
                "price {price} quantity {quantity} is refused"
            );
            assert_eq!(coin(cids[1]).await, before, "no coin moved");
            assert!(mailbox().await.is_empty(), "no parcel was made");
            assert_eq!(
                arrows_row().await,
                vec![(10, 100, 0)],
                "the row is free again"
            );
        }
        // a buyer is not the trader
        let mut own = buy;
        own.trader_id = cids[1];
        b.send(ops::OP_TraderShop, epod::bytes(&own));
        settle(&mut b, &[ops::OP_TraderShop]).await;
        assert!(!take(&mut b, ops::OP_TraderShop).is_empty());
        assert!(mailbox().await.is_empty());

        // ---- the trader's zone cannot serve it: the coin comes back, the row is free ----
        b.send(ops::OP_TraderShop, epod::bytes(&buy));
        b.pump(300).await;
        let request = world.expect_any(OP_BAZAAR_PURCHASE).await;
        assert_eq!(request.len(), 320);
        assert_eq!(
            u32_at(&request, 272),
            0,
            "a request, whatever the client sent"
        );
        assert_eq!(arrows_row().await, vec![(10, 100, 1)], "the row is held");
        assert_ne!(coin(cids[1]).await, before, "the coin is taken");
        let mut refused = request.clone();
        refused[272..276].copy_from_slice(&2u32.to_le_bytes());
        world.send(OP_BAZAAR_PURCHASE, &refused).await;
        settle(&mut b, &[ops::OP_TraderShop]).await;
        let reply = take(&mut b, ops::OP_TraderShop);
        assert!(
            reply
                .iter()
                .any(|p| u32_at(p, 0) == 10 && u32_at(p, 272) == u32::MAX)
        );
        // the denominations may differ after a refund; the value is what counts
        let cp = |c: (u32, u32, u32, u32)| c.0 * 1000 + c.1 * 100 + c.2 * 10 + c.3;
        until("the coin is back", || async {
            cp(coin(cids[1]).await) == cp(before)
        })
        .await;
        assert_eq!(
            arrows_row().await,
            vec![(10, 100, 0)],
            "the row is free again"
        );
        assert!(mailbox().await.is_empty(), "no parcel for a refused sale");

        // ---- B buys 2 of the 10 arrows from the search window, by parcel ----
        b.got.clear();
        a.got.clear();
        b.send(ops::OP_TraderShop, epod::bytes(&buy));
        b.pump(300).await;
        let request = world.expect_any(OP_BAZAAR_PURCHASE).await;
        // ---- the sale is made only of what was paid for, and only when the buyer can get it ----
        let answered = |a: &[u8]| u32_at(a, 272);
        let held = vec![(10, 100, 1)];
        // a zone of the build before, which makes the parcel itself once it hears "done": it names the row
        // where this build writes 0, and is refused
        assert_eq!(u32_at(&request, 316), 0);
        let mut old = request.clone();
        old[316..320].copy_from_slice(&request[312..316]);
        old[312..316].copy_from_slice(&10u32.to_le_bytes());
        world.send(OP_BAZAAR_PURCHASE, &old).await;
        let answer = world.expect_any(OP_BAZAAR_PURCHASE).await;
        assert_eq!(answered(&answer), 2, "a mismatched zone is refused");
        assert_eq!(arrows_row().await, held, "nothing left the trader");
        // the item is not the one the buyer paid for (an augment more or less)
        let mut other = request.clone();
        other[284..288].copy_from_slice(&9999u32.to_le_bytes());
        world.send(OP_BAZAAR_PURCHASE, &other).await;
        let answer = world.expect_any(OP_BAZAAR_PURCHASE).await;
        assert_eq!(answered(&answer), 2, "another item than the one paid for");
        assert_eq!(arrows_row().await, held, "nothing left the trader");
        // the buyer's mailbox filled up meanwhile
        let exec = |sql: String| {
            let db = db.clone();
            async move {
                let mut c = db.conn().await.unwrap();
                c.query_drop(sql).await.unwrap();
            }
        };
        let full: Vec<String> = (1..=50).map(|s| format!("({}, {s}, 1)", cids[1])).collect();
        exec(format!(
            "INSERT INTO {} (char_id, slot_id, item_id) VALUES {}",
            db.t("character_parcels"),
            full.join(",")
        ))
        .await;
        world.send(OP_BAZAAR_PURCHASE, &request).await;
        let answer = world.expect_any(OP_BAZAAR_PURCHASE).await;
        assert_eq!(answered(&answer), 2, "no room for the parcel");
        assert_eq!(arrows_row().await, held, "nothing left the trader");
        exec(format!("DELETE FROM {}", db.t("character_parcels"))).await;
        // the trader raises the price while the purchase is on its way: what was paid is what is owed
        let mut up: TraderPriceUpdate_Struct = epod::zeroed();
        up.action = 3;
        up.serial_number = serial_str(arrow_sn);
        up.new_price = 200;
        a.send(ops::OP_Trader, epod::bytes(&up));
        settle(&mut a, &[ops::OP_Trader]).await;
        a.got.clear();
        // a second buyer of the same row, before the first is settled, is refused
        b.send(ops::OP_TraderShop, epod::bytes(&buy));
        settle(&mut b, &[ops::OP_TraderShop]).await;
        let second = take(&mut b, ops::OP_TraderShop);
        assert!(
            second
                .iter()
                .any(|p| u32_at(p, 0) == 10 && u32_at(p, 272) == u32::MAX),
            "the row is held by the first purchase"
        );
        assert!(
            !take(&mut b, ops::OP_SpecialMesg).is_empty(),
            "'You paid 40c for the parcel delivery.'"
        );
        assert!(
            mailbox().await.is_empty(),
            "no parcel before the trader's zone answered"
        );
        // the world sends the request on to the zone of the trader: the item leaves, the coin comes
        world.send(OP_BAZAAR_PURCHASE, &request).await;
        settle(&mut a, &[ops::OP_DeleteItem, ops::OP_MoneyUpdate]).await;
        assert!(
            take(&mut a, ops::OP_DeleteItem).len() == 2,
            "two arrows leave the trader's satchel"
        );
        // and its answer goes back to the buyer's zone
        let answer = world.expect_any(OP_BAZAAR_PURCHASE).await;
        assert_eq!(u32_at(&answer, 272), 1, "done");
        assert_eq!(
            mailbox().await,
            vec![(cids[1], ARROW_ID, 2, names[0].clone())],
            "the parcel is written where the item leaves, not later"
        );
        world.send(OP_BAZAAR_PURCHASE, &answer).await;
        settle(&mut b, &[ops::OP_TraderShop]).await;
        let reply = take(&mut b, ops::OP_TraderShop);
        assert!(
            reply
                .iter()
                .any(|p| u32_at(p, 0) == 10 && u32_at(p, 272) == 0),
            "the purchase is answered, not refused"
        );
        let parcel = world.expect_any(OP_PARCEL_DELIVERY).await;
        assert!(
            has(&parcel, names[1].as_bytes()),
            "the delivery names the buyer"
        );
        assert_eq!(
            mailbox().await,
            vec![(cids[1], ARROW_ID, 2, names[0].clone())],
            "the parcel is B's"
        );
        assert_eq!(
            arrows_row().await,
            vec![(8, 200, 0)],
            "the trader table keeps 8"
        );
        // 100 platinum less 200 copper and the 20% fee (40 copper): 99p 7g 6s
        until("B paid the price and the fee", || async {
            coin(cids[1]).await == (99, 7, 6, 0)
        })
        .await;
        until("the trader is paid", || async {
            let c = coin(cids[0]).await;
            (c.1, c.2) == (2, 0)
        })
        .await;
        // an answer nobody waits for does nothing
        world.send(OP_BAZAAR_PURCHASE, &answer).await;
        b.pump(300).await;
        assert_eq!(mailbox().await.len(), 1);
        return;
    }

    // ---- B clicks the trader ----
    let mut click: TraderClick_Struct = epod::zeroed();
    click.action = 28;
    click.trader_id = a_id;
    b.send(ops::OP_TraderShop, epod::bytes(&click));
    settle(&mut b, &[ops::OP_TraderShop, ops::OP_ItemPacket]).await;
    let reply = take(&mut b, ops::OP_TraderShop);
    assert!(
        reply
            .iter()
            .any(|s| u32_at(s, 0) == 28 && u32_at(s, 8) == 1),
        "ClickTrader approved"
    );
    settle(&mut a, &[ops::OP_Trader]).await;
    let browsing = take(&mut a, ops::OP_Trader);
    assert!(
        browsing
            .iter()
            .any(|t| u32_at(t, 0) == 13 && u32_at(t, 4) == b_id),
        "the trader is told who is browsing"
    );
    let merchant_items: Vec<_> = take(&mut b, ops::OP_ItemPacket)
        .into_iter()
        .filter(|p| u32_at(p, 0) == 0x64)
        .collect();
    assert_eq!(
        merchant_items.len(),
        2,
        "the customer sees both items as merchant items"
    );

    if raise {
        // ---- A raises a price under B's eyes: trader mode ends ----
        let mut up: TraderPriceUpdate_Struct = epod::zeroed();
        up.action = 3;
        up.serial_number = serial_str(arrow_sn);
        up.new_price = 200;
        a.send(ops::OP_Trader, epod::bytes(&up));
        settle(&mut a, &[]).await;
        let left = rows(
            &db,
            format!(
                "SELECT item_id, item_cost, item_charges FROM {}",
                db.t("trader")
            ),
        )
        .await;
        assert!(
            left.is_empty(),
            "the trader table is empty after the refused raise"
        );
        settle(&mut b, &[ops::OP_ShopEnd]).await;
        assert!(
            !take(&mut b, ops::OP_ShopEnd).is_empty(),
            "the customer's shop window is closed"
        );
        let off = world.expect_any(OP_TRADER_MESSAGING).await;
        assert_eq!(u32_at(&off, 0), 0, "world is told the trader is off");
        return;
    }

    // ---- A lowers the sword to 800 while B browses: B sees the new price ----
    let mut down: TraderPriceUpdate_Struct = epod::zeroed();
    down.action = 3;
    down.serial_number = serial_str(sword_sn);
    down.new_price = 800;
    a.send(ops::OP_Trader, epod::bytes(&down));
    settle(&mut a, &[ops::OP_Trader]).await;
    let status = take(&mut a, ops::OP_Trader);
    assert!(
        status
            .iter()
            .any(|t| u32_at(t, 0) == 3 && u32_at(t, 4) == 1),
        "the trader gets the price-updated status"
    );
    settle(&mut b, &[ops::OP_ItemPacket]).await;
    let refreshed: Vec<_> = take(&mut b, ops::OP_ItemPacket)
        .into_iter()
        .filter(|p| u32_at(p, 0) == 0x64)
        .collect();
    assert_eq!(
        refreshed.len(),
        1,
        "the customer gets the sword again with its new price"
    );
    let sword_cost = rows(
        &db,
        format!(
            "SELECT item_id, item_cost, item_charges FROM {} WHERE item_id = {SWORD_ID}",
            db.t("trader")
        ),
    )
    .await;
    assert_eq!(sword_cost, vec![(SWORD_ID, 800, 1)]);

    // ---- hostile: the client's price is not the trader's ----
    for price in [0u32, 1, 99, 101] {
        let mut bad: TraderBuy_Struct = epod::zeroed();
        bad.action = 10;
        bad.trader_id = a_id;
        bad.serial_number = serial_str(arrow_sn);
        bad.price = price;
        bad.quantity = 4;
        b.send(ops::OP_TraderShop, epod::bytes(&bad));
        settle(&mut b, &[ops::OP_TraderShop]).await;
        let reply = take(&mut b, ops::OP_TraderShop);
        assert!(
            reply
                .iter()
                .any(|p| u32_at(p, 0) == 10 && u32_at(p, 272) == u32::MAX),
            "price {price} for arrows listed at 100 is refused"
        );
    }
    let still = rows(
        &db,
        format!(
            "SELECT item_id, item_cost, item_charges FROM {} WHERE item_id = {ARROW_ID}",
            db.t("trader")
        ),
    )
    .await;
    assert_eq!(still, vec![(ARROW_ID, 100, 10)], "nothing sold");
    a.got.clear();

    // ---- B buys 4 of the 10 arrows ----
    let mut buy: TraderBuy_Struct = epod::zeroed();
    buy.action = 10;
    buy.method = 0;
    buy.trader_id = a_id;
    buy.serial_number = serial_str(arrow_sn);
    buy.price = 100;
    buy.quantity = 4;
    b.send(ops::OP_TraderShop, epod::bytes(&buy));
    settle(&mut b, &[ops::OP_TraderShop]).await;
    let bought = take(&mut b, ops::OP_TraderShop);
    assert!(
        bought
            .iter()
            .any(|s| u32_at(s, 0) == 10 && u32_at(s, 272) == 0),
        "the customer's purchase is answered, not refused"
    );
    settle(&mut a, &[ops::OP_Trader]).await;
    let a_got = std::mem::take(&mut a.got);
    assert!(
        a_got
            .iter()
            .filter(|(o, _)| *o == ops::OP_DeleteItem)
            .count()
            == 4,
        "four arrows leave the trader's satchel"
    );
    assert!(
        a_got
            .iter()
            .any(|(o, d)| *o == ops::OP_Trader && u32_at(d, 0) == 10),
        "the trader is told what sold"
    );
    until("the arrows sold", || async {
        let arrows = rows(
            &db,
            format!(
                "SELECT character_id, slot_id, charges FROM {} WHERE item_id = {ARROW_ID} ORDER BY character_id",
                db.t("inventory")
            ),
        )
        .await;
        let t = rows(
            &db,
            format!("SELECT item_id, item_cost, item_charges FROM {} WHERE item_id = {ARROW_ID}", db.t("trader")),
        )
        .await;
        arrows.len() == 2
            && arrows[0] == (cids[0].min(cids[1]), if cids[0] < cids[1] { 4011 } else { 23 }, if cids[0] < cids[1] { 6 } else { 4 })
            && t == vec![(ARROW_ID, 100, 6)]
    })
    .await;
    until("the coin moved", || async {
        let c: Vec<(u32, u32, u32)> = db
            .conn()
            .await
            .unwrap()
            .query(format!(
                "SELECT id, platinum, gold FROM {} WHERE id IN ({},{}) ORDER BY id",
                db.t("character_currency"),
                cids[0],
                cids[1]
            ))
            .await
            .unwrap();
        let (a_pay, b_pay) = if cids[0] < cids[1] {
            (c[0], c[1])
        } else {
            (c[1], c[0])
        };
        a_pay == (cids[0], 0, 4) && b_pay == (cids[1], 99, 6)
    })
    .await;

    // ---- B buys the sword: the trader still has arrows, so still trades ----
    let mut buy: TraderBuy_Struct = epod::zeroed();
    buy.action = 10;
    buy.trader_id = a_id;
    buy.serial_number = serial_str(sword_sn);
    buy.price = 800;
    buy.quantity = 1;
    b.got.clear();
    a.got.clear();
    b.send(ops::OP_TraderShop, epod::bytes(&buy));
    settle(&mut b, &[ops::OP_TraderShop]).await;
    settle(&mut a, &[ops::OP_MoveItem]).await;
    let a_got = std::mem::take(&mut a.got);
    assert!(
        a_got.iter().any(|(o, _)| *o == ops::OP_MoveItem),
        "the sword leaves the trader's satchel"
    );
    assert!(
        !a_got
            .iter()
            .any(|(o, d)| *o == ops::OP_Trader && u32_at(d, 0) == 2),
        "the trader still trades with arrows left"
    );
    assert!(
        take(&mut b, ops::OP_ShopEnd).is_empty(),
        "the customer's window stays open"
    );

    // ---- B buys the 6 arrows left: sold out, the trader leaves trader mode ----
    let mut buy: TraderBuy_Struct = epod::zeroed();
    buy.action = 10;
    buy.trader_id = a_id;
    buy.serial_number = serial_str(arrow_sn);
    buy.price = 100;
    buy.quantity = 6;
    b.send(ops::OP_TraderShop, epod::bytes(&buy));
    settle(&mut b, &[ops::OP_ShopEnd]).await;
    settle(&mut a, &[ops::OP_Trader]).await;
    assert!(
        !take(&mut b, ops::OP_ShopEnd).is_empty(),
        "the customer's shop window closes when the trader is sold out"
    );
    let a_got = std::mem::take(&mut a.got);
    assert!(
        a_got
            .iter()
            .any(|(o, d)| *o == ops::OP_Trader && u32_at(d, 0) == 2),
        "the trader gets the end-trader-mode packet"
    );
    let off = world.expect_any(OP_TRADER_MESSAGING).await;
    assert_eq!(u32_at(&off, 0), 0, "world is told the trader is off");
    until("sold out", || async {
        let mine = rows(
            &db,
            format!(
                "SELECT character_id, item_id, charges FROM {} WHERE character_id = {} ORDER BY item_id",
                db.t("inventory"),
                cids[1]
            ),
        )
        .await;
        let t = rows(&db, format!("SELECT item_id, item_cost, item_charges FROM {}", db.t("trader"))).await;
        // the sword, and the arrows stacked together
        mine.iter().any(|r| r.1 == SWORD_ID)
            && mine.iter().filter(|r| r.1 == ARROW_ID).map(|r| r.2).sum::<i32>() == 10
            && t.is_empty()
    })
    .await;
    let left = rows(
        &db,
        format!(
            "SELECT character_id, item_id, charges FROM {} WHERE character_id = {} AND item_id IN ({SWORD_ID}, {ARROW_ID})",
            db.t("inventory"),
            cids[0]
        ),
    )
    .await;
    assert!(left.is_empty(), "nothing of it is left with the trader");
}
