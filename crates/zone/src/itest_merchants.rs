//! NPC merchant integration tests: a fake RoF2 client zones in near an NPC merchant,
//! opens the merchant (OP_ShopRequest), buys an item (OP_ShopPlayerBuy: currency deducted,
//! item added to inventory table), sells the item back (OP_ShopPlayerSell: currency restored,
//! item removed from inventory, item added to merchantlist_temp), and closes the shop (OP_ShopEnd).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eq_rof2::ops;
use eq_rof2::slots::server_to_rof2_typeless_slot;
use eq_rof2::structs::rof2;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::loop_stats::LoopStats;
use crate::merchant::{MERCHANT_OPEN, MerchantClick_Struct};
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2; // qeynos2
const MERCHANT_NPC_ID: u32 = 1900001;
const PERM_ITEM_ID: u32 = 1000;
const TEMP_ITEM_ID: u32 = 1001;
const BAG_ITEM_ID: u32 = 1002;

#[tokio::test]
pub(crate) async fn merchant_open_buy_sell_temp_list_lifecycle() {
    merchant_case(Case::Lifecycle).await;
}

/// A purchase that cannot be delivered must not take the coin (the C++ takes it first, with no refund).
#[tokio::test]
async fn merchant_buy_with_full_inventory_keeps_the_coin() {
    merchant_case(Case::FullInventory).await;
}

/// Clicks are handled between the ticks without moving them: under a flood of them the tick keeps its
/// 32 ms, and each one is answered.
#[tokio::test]
async fn a_flood_of_clicks_leaves_the_tick_rate() {
    merchant_case(Case::Flood).await;
}

enum Case {
    Lifecycle,
    FullInventory,
    Flood,
}

async fn merchant_case(case: Case) {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool
        .get_conn()
        .await
        .unwrap()
        .query_first(
            "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
        )
        .await
        .unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping merchant integration");
        return;
    };

    let id_filter = format!("id = {id}");
    let char_filter = format!("char_id = {id}");
    let acct_filter = format!("id = {account}");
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
    ]);

    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id).await;
        match case {
            Case::Lifecycle => run(db, id, name, account).await,
            Case::FullInventory => run_full(db, id, name, account).await,
            Case::Flood => run_flood(db, id, name, account).await,
        }
    })
    .await;
}

async fn run_flood(db: Db, id: u32, name: String, account: u32) {
    let stats = Arc::new(Mutex::new(LoopStats::default()));
    let (mut client, npc, _world, _task) =
        enter(&db, id, &name, account, Some(stats.clone())).await;
    client.pump(500).await;
    client.got.clear();
    let ticks = || stats.lock().unwrap().tick_lag_us.summary().0;
    let (before, start, mut sent) = (ticks(), Instant::now(), 0);
    while start.elapsed() < Duration::from_secs(1) {
        for _ in 0..20 {
            client.send(ops::OP_ShopEnd, &[]);
            sent += 1;
        }
        client.pump(5).await;
    }
    let (ran, due) = (ticks() - before, start.elapsed().as_millis() as usize / 32);
    // some slack for a loaded test machine: a starved tick would run a fraction of these
    assert!(ran * 4 >= due * 3, "{ran} ticks of {due}");
    assert!(ran <= due + 1, "{ran} ticks of {due}");
    let click = MerchantClick_Struct {
        npc_id: npc,
        player_id: 0,
        command: MERCHANT_OPEN,
        rate: 1.0,
        tab_display: 0,
        unknown020: 0,
    };
    client.send(ops::OP_ShopRequest, pod::bytes(&click));
    let (answers, _) = client.wait_for(ops::OP_ShopRequest).await;
    let confirmed = answers.iter().filter(|o| **o == ops::OP_ShopEndConfirm);
    assert_eq!(confirmed.count(), sent);
}

async fn run_full(db: Db, id: u32, name: String, account: u32) {
    let inventory = db.t("inventory");
    let mut conn = db.conn().await.unwrap();
    let mut slots: Vec<i16> = (24..=32).collect();
    slots.extend((0..8).map(|j| crate::inventory_profile::InventoryProfile::calc_slot_id2(23, j)));
    slots.push(33);
    for slot in slots {
        conn.query_drop(format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({id}, {slot}, {PERM_ITEM_ID}, 0, '', 0)"
        ))
        .await
        .unwrap();
    }
    let (mut client, npc, _world, _task) = enter(&db, id, &name, account, None).await;
    let buy = rof2::Merchant_Sell_Struct {
        npcid: npc,
        playerid: 0,
        itemslot: 2,
        unknown12: 0,
        quantity: 1,
        unknown20: 0,
        price: 0,
        unknown28: 0,
    };
    client.send(ops::OP_ShopPlayerBuy, eq_rof2::pod::bytes(&buy));
    client.send(ops::OP_ShopEnd, &[]);
    let (skipped, _) = client.wait_for(ops::OP_ShopEndConfirm).await;
    assert!(
        !skipped.contains(&ops::OP_ShopPlayerBuy),
        "refused, no buy reply"
    );
    let currency = db.t("character_currency");
    let (plat,): (u32,) = conn
        .query_first(format!("SELECT platinum FROM {currency} WHERE id = {id}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(plat, 100, "no coin taken");
    let rows: Vec<u32> = conn
        .query(format!(
            "SELECT item_id FROM {inventory} WHERE character_id = {id} AND item_id = {TEMP_ITEM_ID}"
        ))
        .await
        .unwrap();
    assert!(rows.is_empty());
}

async fn seed(db: &Db, id: u32) {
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
    let merchantlist = db.t("merchantlist");
    let merchantlist_temp = db.t("merchantlist_temp");

    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 50, class = 1, race = 1, gm = 0, zone_id = {ZONE_ID}, x = 1.1, y = 6.0, z = 3.0, heading = 0 WHERE id = {id}"
        ),
        format!(
            "REPLACE INTO {currency} (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank, platinum_cursor, gold_cursor, silver_cursor, copper_cursor) VALUES ({id}, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, sellrate, size, stackable, itemtype) VALUES ({PERM_ITEM_ID}, 'Permanent Merchant Sword', 'IT63', 1, 1, 500, 1.0, 1, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, sellrate, size, stackable, itemtype) VALUES ({TEMP_ITEM_ID}, 'Temporary Merchant Dagger', 'IT63', 1, 1, 1000, 1.0, 1, 0, 0)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, price, size, stackable, itemtype, itemclass, bagslots) VALUES ({BAG_ITEM_ID}, 'Starting Backpack', 'IT63', 1, 1, 0, 1, 0, 0, 1, 8)"
        ),
        format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({id}, 23, {BAG_ITEM_ID}, 0, '', 0)"
        ),
        format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit, merchant_id, keeps_sold_items) VALUES ({MERCHANT_NPC_ID}, 'Test_Merchant', 50, 1, 41, 1000, 1, 2, 8, 10000, 100, 0, 1, 1, {MERCHANT_NPC_ID}, 1)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Merchant test group')"),
        format!(
            "INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, {MERCHANT_NPC_ID}, 100)"
        ),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6.0, 3.0, 60, 0)"
        ),
        format!(
            "INSERT INTO {merchantlist} (merchantid, slot, item, faction_required, level_required, alt_currency_cost, classes_required, probability) VALUES ({MERCHANT_NPC_ID}, 1, {PERM_ITEM_ID}, 0, 0, 0, 65535, 100)"
        ),
        format!(
            "INSERT INTO {merchantlist_temp} (npcid, slot, zone_id, instance_id, itemid, charges) VALUES ({MERCHANT_NPC_ID}, 2, {ZONE_ID}, 0, {TEMP_ITEM_ID}, 1)"
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

async fn enter(
    db: &Db,
    id: u32,
    name: &str,
    account: u32,
    stats: Option<Arc<Mutex<LoopStats>>>,
) -> (FakeClient, u32, FakeWorld, tokio::task::JoinHandle<i32>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    zone.loop_stats = stats;
    assert!(zone.startup().await);
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    zone.rules.set("Merchant:UsePriceMod", "false"); // simplifies price checks (1000 copper = 1 plat)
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

    let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
    incoming.zoneid = ZONE_ID;
    incoming.accid = account;
    incoming.charid = id;
    incoming.lsid = 1000;
    incoming.wid = 50;
    pod::strn0cpy(&mut incoming.charname, name.as_bytes());
    pod::strn0cpy(&mut incoming.lskey, b"lskey");
    world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;
    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }

    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    let (_, _self_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc_spawn.starts_with(b"Test_Merchant"));

    let spawn_id = |b: &[u8]| {
        let off = b.iter().position(|&c| c == 0).unwrap() + 1;
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    };
    let merchant_entity_id = spawn_id(&npc_spawn);

    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    (client, merchant_entity_id, world, _task)
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let (mut client, merchant_entity_id, _world, _task) =
        enter(&db, id, &name, account, None).await;

    // 1. Open merchant shop
    let click = MerchantClick_Struct {
        npc_id: merchant_entity_id,
        player_id: 0,
        command: MERCHANT_OPEN,
        rate: 1.0,
        tab_display: 0,
        unknown020: 0,
    };
    client.send(ops::OP_ShopRequest, pod::bytes(&click));
    let (_, shop_resp) = client.wait_for(ops::OP_ShopRequest).await;
    assert_eq!(&shop_resp[8..12], &MERCHANT_OPEN.to_le_bytes());

    // Wait for the merchant inventory item packet
    let (_, _item_pkt) = client.wait_for(ops::OP_ItemPacket).await;

    // 2. Buy the temporary item (slot 2)
    let buy = rof2::Merchant_Sell_Struct {
        npcid: merchant_entity_id,
        playerid: 0,
        itemslot: 2,
        unknown12: 0,
        quantity: 1,
        unknown20: 0,
        price: 0,
        unknown28: 0,
    };
    client.send(ops::OP_ShopPlayerBuy, eq_rof2::pod::bytes(&buy));
    let (_, _buy_resp) = client.wait_for(ops::OP_ShopPlayerBuy).await;

    // Verify database after buy:
    // Money down: 1050 copper deducted
    let mut conn = db.conn().await.unwrap();
    let currency_tbl = db.t("character_currency");
    let inventory_tbl = db.t("inventory");
    let temp_tbl = db.t("merchantlist_temp");

    let (plat, gold, silver, copper): (u32, u32, u32, u32) = conn
        .query_first(format!(
            "SELECT platinum, gold, silver, copper FROM {currency_tbl} WHERE id = {id}"
        ))
        .await
        .unwrap()
        .unwrap();
    let money_after_buy = plat * 1000 + gold * 100 + silver * 10 + copper;
    assert_eq!(
        money_after_buy,
        100_000 - 1050,
        "1050 copper deducted for item purchase"
    );

    // Item in inventory: row with item_id TEMP_ITEM_ID should exist
    let inv_rows: Vec<(i32, u32)> = conn
        .query(format!(
            "SELECT slot_id, item_id FROM {inventory_tbl} WHERE character_id = {id} AND item_id = {TEMP_ITEM_ID}"
        ))
        .await
        .unwrap();
    assert_eq!(inv_rows.len(), 1, "item must be in player inventory");
    let bought_slot = inv_rows[0].0 as u32;

    // 3. Sell the item back
    let sell = rof2::Merchant_Purchase_Struct {
        npcid: merchant_entity_id,
        inventory_slot: server_to_rof2_typeless_slot(
            bought_slot,
            eq_rof2::consts::eq::invtype::typePossessions,
        ),
        quantity: 1,
        price: 0,
    };
    client.send(ops::OP_ShopPlayerSell, eq_rof2::pod::bytes(&sell));
    let (skipped, _sell_resp) = client.wait_for(ops::OP_ShopPlayerSell).await;
    // upstream sends no client delete: it makes the client print "Tried to sell possessions that were NULL"
    assert!(
        !skipped.contains(&ops::OP_DeleteItem) && !skipped.contains(&ops::OP_DeleteCharge),
        "sale must not send a delete packet"
    );

    // Verify database after sell:
    // Money up: total money should increase back
    let (plat_after, gold_after, silver_after, copper_after): (u32, u32, u32, u32) = conn
        .query_first(format!(
            "SELECT platinum, gold, silver, copper FROM {currency_tbl} WHERE id = {id}"
        ))
        .await
        .unwrap()
        .unwrap();
    let money_after_sell = plat_after * 1000 + gold_after * 100 + silver_after * 10 + copper_after;
    assert!(
        money_after_sell > money_after_buy,
        "money increased after selling item back"
    );

    // Item removed from inventory: row should no longer exist
    let inv_rows_after_sell: Vec<(i32, u32)> = conn
        .query(format!(
            "SELECT slot_id, item_id FROM {inventory_tbl} WHERE character_id = {id} AND item_id = {TEMP_ITEM_ID}"
        ))
        .await
        .unwrap();
    assert!(
        inv_rows_after_sell.is_empty(),
        "item must be removed from inventory after sell"
    );

    // Item added to temporary merchant list
    let temp_rows: Vec<(u32, u32, u32)> = conn
        .query(format!(
            "SELECT npcid, itemid, charges FROM {temp_tbl} WHERE npcid = {MERCHANT_NPC_ID}"
        ))
        .await
        .unwrap();
    assert_eq!(
        temp_rows.len(),
        1,
        "sold item must be on temp merchant list"
    );
    assert_eq!(temp_rows[0], (MERCHANT_NPC_ID, TEMP_ITEM_ID, 1));

    // 4. Close merchant shop
    client.send(ops::OP_ShopEnd, &[]);
    client.wait_for(ops::OP_ShopEndConfirm).await;
}
