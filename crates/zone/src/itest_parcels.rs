//! Parcel integration test: two fake RoF2 clients and a parcel merchant NPC in one zone. The
//! sender opens the merchant and sends an item and then coin to the other character by name
//! (`character_parcels`, the world delivery message), the receiver is told, opens the merchant,
//! sees the parcels and retrieves them (inventory and coin saved, rows deleted). A parcel to a name
//! nobody has is refused and the item stays.
//! Tests write only to zz_<pid>_ scratch tables; loopback binds only.

use std::time::{Duration, Instant};

use eq_rof2::ops;
use eq_rof2::pod as epod;
use eq_rof2::slots::server_to_rof2_typeless_slot;
use eq_rof2::structs::rof2::Parcel_Struct;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::merchant::{MERCHANT_OPEN, MerchantClick_Struct};
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;
const NPC_ID: u32 = 1900101;
const SWORD_ID: u32 = 1201;
const MONEY_ITEM_ID: u32 = 99990;
const BAG_ID: u32 = 1202;
const ARROW_ID: u32 = 1203;

/// Also: a retrieve pays only for a row it deletes. Before, a delete that failed, or found no row, was logged after the
/// coin or item had been handed out, and the parcel could be taken again.
#[tokio::test]
async fn parcels_are_sent_delivered_and_retrieved() {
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
        eprintln!(
            "test database has fewer than two usable characters, skipping parcel integration"
        );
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
        ("merchantlist", ""),
        ("merchantlist_temp", ""),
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
    let spawn = db.t("spawn2");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let npc = db.t("npc_types");
    let items = db.t("items");
    let inventory = db.t("inventory");
    // a database before upstream's 9326-9328 migrations lacks this column (the repo reads it)
    for t in ["character_parcels", "character_parcels_containers"] {
        conn.query_drop(format!(
            "ALTER TABLE {} ADD COLUMN IF NOT EXISTS evolve_amount bigint(20) NOT NULL DEFAULT 0",
            db.t(t)
        ))
        .await
        .unwrap();
    }
    let ids = format!("{},{}", cids[0], cids[1]);
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 50, class = 1, race = 1, gm = 0, zone_id = {ZONE_ID}, x = 1.1, y = 6.0, z = 3.0, heading = 0 WHERE id IN ({ids})"
        ),
        format!(
            "REPLACE INTO {currency} (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank, platinum_cursor, gold_cursor, silver_cursor, copper_cursor) VALUES ({}, 5000045, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0), ({}, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
            cids[0], cids[1]
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype) VALUES ({SWORD_ID}, 'Test Parcel Sword', 'IT63', 1, 1, 500, 1, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype, itemclass, bagslots, bagsize) VALUES ({BAG_ID}, 'Test Parcel Bag', 'IT63', 1, 1, 1, 1, 0, 11, 1, 4, 3)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, stacksize, itemtype) VALUES ({MONEY_ITEM_ID}, 'Parcel Money', 'IT63', 1, 1, 0, 1, 1, 2147483647, 11)"
        ),
        format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({}, 24, {SWORD_ID}, 1, '', 0)",
            cids[0]
        ),
        format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit, merchant_id, is_parcel_merchant) VALUES ({NPC_ID}, 'Test_Parcel_Merchant', 50, 1, 41, 1000, 1, 2, 8, 10000, 100, 0, 1, 1, {NPC_ID}, 1)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Parcel test group')"),
        format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, {NPC_ID}, 100)"),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6.0, 3.0, 60, 0)"
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

fn spawn_id(b: &[u8]) -> u32 {
    let off = b.iter().position(|&c| c == 0).unwrap() + 1;
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn take(c: &mut FakeClient, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.got)
        .into_iter()
        .partition(|(o, _)| *o == op);
    c.got = rest;
    mine.into_iter().map(|(_, d)| d).collect()
}

/// Pump until `c` has got every op of `expect`, then a little more for what follows.
async fn settle(c: &mut FakeClient, expect: &[eq_rof2::EmuOp]) {
    let t0 = Instant::now();
    loop {
        c.pump(50).await;
        if expect.iter().all(|e| c.got.iter().any(|(o, _)| o == e)) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "no {expect:?}");
    }
    c.pump(250).await;
}

/// How many of `item` the character's saved inventory holds
async fn owned(db: &Db, cid: u32, item: u32) -> u32 {
    let sql = format!(
        "SELECT COUNT(*) FROM {} WHERE character_id = {cid} AND item_id = {item}",
        db.t("inventory")
    );
    db.conn()
        .await
        .unwrap()
        .query_first(sql)
        .await
        .unwrap()
        .unwrap_or(0)
}

async fn platinum(db: &Db, cid: u32) -> u32 {
    let sql = format!(
        "SELECT platinum FROM {} WHERE id = {cid}",
        db.t("character_currency")
    );
    db.conn()
        .await
        .unwrap()
        .query_first(sql)
        .await
        .unwrap()
        .unwrap_or(0)
}

/// Sends `retrieve` while every delete of a parcel row fails, and waits for the answer and the saves
async fn refused_while_the_delete_fails(db: &Db, c: &mut FakeClient, retrieve: &[u8]) {
    let table = db.t("character_parcels");
    let run = |sql: String| async move { db.conn().await.unwrap().query_drop(sql).await.unwrap() };
    run(format!(
        "CREATE TRIGGER {table}_kept BEFORE DELETE ON {table} FOR EACH ROW SIGNAL SQLSTATE '45000'"
    ))
    .await;
    c.got.clear();
    c.send(ops::OP_ShopRetrieveParcel, retrieve);
    settle(c, &[ops::OP_ShopRetrieveParcel]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    run(format!("DROP TRIGGER {table}_kept")).await;
}

async fn until<F, Fut>(what: &str, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let t0 = Instant::now();
    while !f().await {
        assert!(t0.elapsed() < Duration::from_secs(30), "timeout: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn has(p: &[u8], what: &[u8]) -> bool {
    p.windows(what.len()).any(|w| w == what)
}

fn parcel_struct(
    npc: u32,
    slot: u32,
    quantity: u32,
    money: u32,
    to: &str,
    note: &str,
) -> Parcel_Struct {
    let mut p: Parcel_Struct = epod::zeroed();
    p.npc_id = npc;
    p.inventory_slot =
        server_to_rof2_typeless_slot(slot, eq_rof2::consts::eq::invtype::typePossessions);
    p.quantity = quantity;
    p.money_flag = money;
    let mut t = p.send_to;
    for (i, c) in to.bytes().enumerate() {
        t[i] = c as i8;
    }
    p.send_to = t;
    let mut n = p.note;
    for (i, c) in note.bytes().enumerate() {
        n[i] = c as i8;
    }
    p.note = n;
    p
}

/// ServerOP_ParcelDelivery (Parcel_Struct: item_slot and the name)
fn delivery(slot: u32, to: &str) -> Vec<u8> {
    let mut p: eq_rof2::structs::emu::Parcel_Struct = epod::zeroed();
    p.item_slot = slot;
    let mut t = p.send_to;
    for (i, c) in to.bytes().enumerate() {
        t[i] = c as i8;
    }
    p.send_to = t;
    epod::to_vec(&p)
}

async fn parcels(db: &Db) -> Vec<(u32, u32, u32, u32, String)> {
    let mut conn = db.conn().await.unwrap();
    conn.query(format!(
        "SELECT char_id, item_id, slot_id, quantity, from_name FROM {} ORDER BY id",
        db.t("character_parcels")
    ))
    .await
    .unwrap()
}

async fn run(db: Db, names: [String; 2], cids: [u32; 2], aids: [u32; 2]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(
        listener.local_addr().unwrap().port(),
        crate::itest::pool_of_one(&db),
        vec![],
    );
    assert!(zone.startup().await);
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    // no delay between parcels: the test sends two in a row. 0 is no delay, as `Timer(0)` with `Enable()` in the C++
    // (before, 0 left the 30 s default and the second send was refused)
    zone.rules.set("Parcel:ParcelDeliveryDelay", "0");
    // the saves are queued, as in a server
    zone.writer.set_sync(false);
    let writer = zone.writer.clone();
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

    // A: sees the merchant spawn too
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(names[0].as_bytes());
    a.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc_spawn) = a.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc_spawn.starts_with(b"Test_Parcel_Merchant"));
    let merchant = spawn_id(&npc_spawn);
    a.wait_for(ops::OP_NewZone).await;
    a.send(ops::OP_ReqClientSpawn, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    let mut b = FakeClient::connect(port).await;
    b.zone_entry(names[1].as_bytes());
    let (_, me) = b.wait_for(ops::OP_ZoneEntry).await;
    let b_id = spawn_id(&me);
    b.wait_for(ops::OP_NewZone).await;
    b.send(ops::OP_ReqClientSpawn, &[]);
    b.wait_for(ops::OP_WorldObjectsSent).await;
    b.send(ops::OP_WorldObjectsSent, &[]);
    b.wait_for(ops::OP_SpawnAppearance).await;
    b.send(ops::OP_ClientReady, &[]);
    a.pump(300).await;
    a.got.clear();
    b.got.clear();

    let open = MerchantClick_Struct {
        npc_id: merchant,
        player_id: 0,
        command: MERCHANT_OPEN,
        rate: 1.0,
        tab_display: 0,
        unknown020: 0,
    };

    // ---- A opens the parcel merchant ----
    a.send(ops::OP_ShopRequest, pod::bytes(&open));
    settle(&mut a, &[ops::OP_ShopRequest]).await;
    let shop = take(&mut a, ops::OP_ShopRequest);
    assert_eq!(u32_at(&shop[0], 8), MERCHANT_OPEN, "the merchant opens");
    assert_eq!(
        u32_at(&shop[0], 16),
        crate::merchant::TAB_SELL_BUY_PARCEL as u32,
        "with the sell, buy and parcel tabs"
    );

    // ---- a parcel to nobody is refused, the sword stays ----
    a.send(
        ops::OP_ShopSendParcel,
        epod::bytes(&parcel_struct(merchant, 24, 1, 0, "Nobodyherenow", "x")),
    );
    settle(&mut a, &[ops::OP_ShopSendParcel]).await;
    assert!(
        !take(&mut a, ops::OP_FinishTrade).is_empty(),
        "the window is acked"
    );
    assert!(parcels(&db).await.is_empty(), "nothing was sent to nobody");

    // ---- A sends the sword to B ----
    // A's saves come to wait once the send is under way (behind them already, it is refused), and A counts
    // as having entered a zone since: the sword still leaves
    let slow = |on: bool| {
        let t = db.t("character_parcels");
        let sql = if on {
            format!("CREATE TRIGGER {t}_slow BEFORE INSERT ON {t} FOR EACH ROW DO SLEEP(3)")
        } else {
            format!("DROP TRIGGER {t}_slow")
        };
        let db = db.clone();
        async move {
            db.conn().await.unwrap().query_drop(sql).await.unwrap();
        }
    };
    let late = |at: i64| {
        let sql = format!(
            "UPDATE {} SET last_login = {at} WHERE id = {}",
            db.t("character_data"),
            cids[0]
        );
        let db = db.clone();
        async move {
            db.conn().await.unwrap().query_drop(sql).await.unwrap();
        }
    };
    let wait = |w: crate::writer::DbWriter| async move {
        w.submit(cids[0], |_| tokio::time::sleep(Duration::from_secs(10)))
            .await;
    };
    slow(true).await;
    late(eq_db_repos::now() + 600).await;
    a.send(
        ops::OP_ShopSendParcel,
        epod::bytes(&parcel_struct(
            merchant,
            24,
            1,
            0,
            &names[1],
            "here is a sword",
        )),
    );
    a.pump(500).await;
    wait(writer.clone()).await;
    settle(&mut a, &[ops::OP_ShopSendParcel, ops::OP_ShopParcelIcon]).await;
    slow(false).await;
    let sent = parcels(&db).await;
    assert_eq!(
        sent,
        vec![(cids[1], SWORD_ID, 1, 1, names[0].clone())],
        "the parcel is in the mailbox of the receiver"
    );
    let delivered = world.expect_any(OP_PARCEL_DELIVERY).await;
    assert_eq!(u32_at(&delivered, 4), 1, "the slot of the parcel");
    assert!(
        has(&delivered, names[1].as_bytes()),
        "and the receiver's name"
    );
    until("the sword left A", || async {
        let mut c = db.conn().await.unwrap();
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE character_id = {} AND item_id = {SWORD_ID}",
                db.t("inventory"),
                cids[0]
            ))
            .await
            .unwrap();
        n == Some(0)
    })
    .await;
    late(0).await;
    // (what waited behind has run before the next send)
    while writer.wait_at(cids[0], "test").await.is_err() {}

    // ---- world delivers: B is told and the icon lights ----
    world
        .send(OP_PARCEL_DELIVERY, &delivery(1, &names[1]))
        .await;
    settle(&mut b, &[ops::OP_ShopParcelIcon]).await;
    let icon = take(&mut b, ops::OP_ShopParcelIcon);
    assert_eq!(u32_at(icon.last().unwrap(), 0), 1, "the parcel icon is on");
    assert!(
        !take(&mut b, ops::OP_SimpleMessage).is_empty(),
        "'You have received a new parcel delivery!'"
    );

    // ---- B opens the parcel merchant and sees it ----
    b.got.clear();
    b.send(ops::OP_ShopRequest, pod::bytes(&open));
    settle(&mut b, &[ops::OP_ShopRequest, ops::OP_ItemPacket]).await;
    let parcel_items = take(&mut b, ops::OP_ItemPacket);
    assert!(
        parcel_items.iter().any(|p| has(p, b"Test Parcel Sword")
            && has(p, names[0].as_bytes())
            && has(p, b"here is a sword")),
        "the parcel window lists the sword with the sender and the note"
    );

    // ---- B retrieves it ----
    let mut retrieve = Vec::new();
    for v in [merchant, b_id, 1, SWORD_ID] {
        retrieve.extend(v.to_le_bytes());
    }
    // a row that cannot be deleted pays nothing
    refused_while_the_delete_fails(&db, &mut b, &retrieve).await;
    assert_eq!(owned(&db, cids[1], SWORD_ID).await, 0, "no sword");
    assert_eq!(parcels(&db).await.len(), 1, "the parcel waits");

    b.send(ops::OP_ShopRetrieveParcel, &retrieve);
    settle(
        &mut b,
        &[
            ops::OP_ShopDeleteParcel,
            ops::OP_ShopRetrieveParcel,
            ops::OP_ShopParcelIcon,
        ],
    )
    .await;
    let icon = take(&mut b, ops::OP_ShopParcelIcon);
    assert_eq!(u32_at(icon.last().unwrap(), 0), 0, "the icon goes off");
    until("the sword is B's", || async {
        let mut c = db.conn().await.unwrap();
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE character_id = {} AND item_id = {SWORD_ID}",
                db.t("inventory"),
                cids[1]
            ))
            .await
            .unwrap();
        n == Some(1) && parcels(&db).await.is_empty()
    })
    .await;

    // ---- A sends 40 platinum (more copper than one item holds charges): the coin moves into the window, then goes by parcel ----
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut mc = Vec::new();
    for v in [1i32, 3, 3, 3, 40] {
        mc.extend(v.to_le_bytes());
    }
    // the same for coin: the save at the send is made
    a.send(ops::OP_MoveCoin, &mc);
    a.pump(200).await;
    a.got.clear();
    slow(true).await;
    late(eq_db_repos::now() + 600).await;
    a.send(
        ops::OP_ShopSendParcel,
        epod::bytes(&parcel_struct(
            merchant,
            u32::MAX,
            40_000,
            1,
            &names[1],
            "money",
        )),
    );
    a.pump(500).await;
    wait(writer.clone()).await;
    settle(&mut a, &[ops::OP_ShopSendParcel]).await;
    slow(false).await;
    let sent = parcels(&db).await;
    assert_eq!(
        sent,
        vec![(cids[1], MONEY_ITEM_ID, 1, 40_000, names[0].clone())],
        "the coin parcel is in the mailbox"
    );
    world.expect_any(OP_PARCEL_DELIVERY).await;
    until("the coin left A", || async {
        let mut c = db.conn().await.unwrap();
        let p: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {} WHERE id = {}",
                db.t("character_currency"),
                cids[0]
            ))
            .await
            .unwrap();
        p == Some(5_000_005)
    })
    .await;
    late(0).await;
    // (what waited behind has run before the next send)
    while writer.wait_at(cids[0], "test").await.is_err() {}

    // B's window is open: the new parcel appears in it, and B takes the coin
    b.got.clear();
    world
        .send(OP_PARCEL_DELIVERY, &delivery(1, &names[1]))
        .await;
    settle(&mut b, &[ops::OP_ItemPacket]).await;
    let mut retrieve = Vec::new();
    for v in [merchant, b_id, 1, MONEY_ITEM_ID] {
        retrieve.extend(v.to_le_bytes());
    }
    refused_while_the_delete_fails(&db, &mut b, &retrieve).await;
    assert_eq!(platinum(&db, cids[1]).await, 0, "no coin");
    assert_eq!(parcels(&db).await.len(), 1, "the parcel waits");

    // the coin is paid and its save refused: the parcel stays, and the coin is taken back
    let currency = db.t("character_currency");
    let sql = |q: String| {
        let db = db.clone();
        async move {
            db.conn().await.unwrap().query_drop(q).await.unwrap();
        }
    };
    sql(format!(
        "CREATE TRIGGER {currency}_no BEFORE INSERT ON {currency} FOR EACH ROW SIGNAL SQLSTATE '45000'"
    ))
    .await;
    b.got.clear();
    b.send(ops::OP_ShopRetrieveParcel, &retrieve);
    settle(&mut b, &[ops::OP_ShopRetrieveParcel]).await;
    b.pump(500).await;
    sql(format!("DROP TRIGGER {currency}_no")).await;
    assert_eq!(parcels(&db).await.len(), 1, "not saved, not deleted");
    b.got.clear();

    b.send(ops::OP_ShopRetrieveParcel, &retrieve);
    settle(&mut b, &[ops::OP_ShopDeleteParcel]).await;
    until("the coin is B's", || async {
        let mut c = db.conn().await.unwrap();
        let p: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {} WHERE id = {}",
                db.t("character_currency"),
                cids[1]
            ))
            .await
            .unwrap();
        p == Some(40) && parcels(&db).await.is_empty()
    })
    .await;

    // ---- more copper than a parcel row can carry is not sent, and stays A's ----
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let mut mc = Vec::new();
    for v in [1i32, 3, 3, 3, 5_000_000] {
        mc.extend(v.to_le_bytes());
    }
    a.send(ops::OP_MoveCoin, &mc);
    a.pump(200).await;
    a.got.clear();
    a.send(
        ops::OP_ShopSendParcel,
        epod::bytes(&parcel_struct(
            merchant,
            u32::MAX,
            u32::MAX,
            1,
            &names[1],
            "too much",
        )),
    );
    settle(&mut a, &[ops::OP_ShopSendParcel]).await;
    assert!(parcels(&db).await.is_empty(), "no parcel with a part of it");
    until("the coin is A's", || async {
        let mut c = db.conn().await.unwrap();
        let p: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {} WHERE id = {}",
                db.t("character_currency"),
                cids[0]
            ))
            .await
            .unwrap();
        p == Some(5_000_005)
    })
    .await;

    // ---- the row is gone behind the open window (pruned, or taken by another session) ----
    let slot = 1;
    db.conn()
        .await
        .unwrap()
        .query_drop(format!(
            "INSERT INTO {} (char_id, item_id, slot_id, quantity, from_name, note, sent_date) VALUES ({}, {MONEY_ITEM_ID}, {slot}, 1000, '{}', 'again', NOW())",
            db.t("character_parcels"),
            cids[1],
            names[0]
        ))
        .await
        .unwrap();
    b.got.clear();
    world
        .send(OP_PARCEL_DELIVERY, &delivery(slot, &names[1]))
        .await;
    settle(&mut b, &[ops::OP_ItemPacket]).await;
    db.conn()
        .await
        .unwrap()
        .query_drop(format!("DELETE FROM {}", db.t("character_parcels")))
        .await
        .unwrap();
    let mut gone = Vec::new();
    for v in [merchant, b_id, slot, MONEY_ITEM_ID] {
        gone.extend(v.to_le_bytes());
    }
    b.got.clear();
    b.send(ops::OP_ShopRetrieveParcel, &gone);
    settle(&mut b, &[ops::OP_ShopRetrieveParcel]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        platinum(&db, cids[1]).await,
        40,
        "a parcel that is not there pays nothing"
    );
    assert!(
        !take(&mut b, ops::OP_ShopDeleteParcel).is_empty(),
        "and leaves the window"
    );

    // ---- a bag whose contents cannot be read stays a parcel ----
    let run = |sql: String| {
        let db = db.clone();
        async move { db.conn().await.unwrap().query_drop(sql).await.unwrap() }
    };
    let (table, contents) = (
        db.t("character_parcels"),
        db.t("character_parcels_containers"),
    );
    run(format!(
        "INSERT INTO {table} (id, char_id, item_id, slot_id, quantity, from_name, note, sent_date) VALUES (900, {}, {BAG_ID}, 2, 1, '{}', 'a bag', NOW())",
        cids[1], names[0]
    ))
    .await;
    run(format!(
        "INSERT INTO {contents} (parcels_id, slot_id, item_id, quantity) VALUES (900, 0, {SWORD_ID}, 1)"
    ))
    .await;
    b.got.clear();
    world
        .send(OP_PARCEL_DELIVERY, &delivery(2, &names[1]))
        .await;
    settle(&mut b, &[ops::OP_ItemPacket]).await;
    let mut bag = Vec::new();
    for v in [merchant, b_id, 2, BAG_ID] {
        bag.extend(v.to_le_bytes());
    }
    run(format!("RENAME TABLE {contents} TO {contents}_away")).await;
    b.send(ops::OP_ShopRetrieveParcel, &bag);
    settle(&mut b, &[ops::OP_ShopRetrieveParcel]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    run(format!("RENAME TABLE {contents}_away TO {contents}")).await;
    assert_eq!(owned(&db, cids[1], BAG_ID).await, 0, "no empty bag");
    assert_eq!(parcels(&db).await.len(), 1, "the parcel waits");
    let swords = owned(&db, cids[1], SWORD_ID).await;
    b.got.clear();
    b.send(ops::OP_ShopRetrieveParcel, &bag);
    settle(&mut b, &[ops::OP_ShopDeleteParcel]).await;
    until("the bag and what is in it are B's", || async {
        owned(&db, cids[1], BAG_ID).await == 1
            && owned(&db, cids[1], SWORD_ID).await == swords + 1
            && parcels(&db).await.is_empty()
    })
    .await;

    // ---- more than a stack in one parcel is handed out whole, as upstream does ----
    run(format!(
        "INSERT INTO {} (id, Name, idfile, nodrop, norent, price, size, stackable, stacksize, itemtype) VALUES ({ARROW_ID}, 'Test Parcel Arrow', 'IT63', 1, 1, 1, 1, 1, 20, 27)",
        db.t("items")
    ))
    .await;
    run(format!(
        "INSERT INTO {table} (id, char_id, item_id, slot_id, quantity, from_name, note, sent_date) VALUES (901, {}, {ARROW_ID}, 3, 30, '{}', 'arrows', NOW())",
        cids[1], names[0]
    ))
    .await;
    b.got.clear();
    world
        .send(OP_PARCEL_DELIVERY, &delivery(3, &names[1]))
        .await;
    settle(&mut b, &[ops::OP_ItemPacket]).await;
    let mut arrows = Vec::new();
    for v in [merchant, b_id, 3, ARROW_ID] {
        arrows.extend(v.to_le_bytes());
    }
    b.got.clear();
    b.send(ops::OP_ShopRetrieveParcel, &arrows);
    settle(&mut b, &[ops::OP_ShopDeleteParcel]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut conn = db.conn().await.unwrap();
    let got: Option<u32> = conn.query_first(format!(
        "SELECT CAST(COALESCE(SUM(charges), 0) AS UNSIGNED) FROM {} WHERE character_id = {} AND item_id = {ARROW_ID}",
        db.t("inventory"),
        cids[1]
    )).await.unwrap();
    assert_eq!(got, Some(30), "none of it is lost with the row");
}
