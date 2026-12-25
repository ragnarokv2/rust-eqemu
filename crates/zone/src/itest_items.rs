//! The items integration test: a fake world and a fake RoF2 client zone a character with a real
//! inventory (scratch `zz_rustitems_*` copies of the tables, synthetic items) into rust-zone, then
//! equip, split and re-stack a stack, try an equip the class may not do, move an item out of the
//! bank (with a banker near), destroy the cursor item, camp, zone in again and compare the rows
//! and the inventory packet with what zone.exe writes and sends.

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
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::*;

const P: Scratch = Scratch("zz_rustitems_");

/// The synthetic `items` rows: (id, Name, columns).
const ITEMS: &[(u32, &str, &str)] = &[
    (
        1001,
        "Test Backpack",
        "itemclass=1, bagslots=10, bagsize=3, size=3",
    ),
    (
        1002,
        "Test Arrows",
        "stackable=1, stacksize=100, itemtype=27, size=1",
    ),
    (
        1003,
        "Test Sword",
        "slots=24576, classes=65535, races=65535, itemtype=0, size=2, damage=5, delay=20",
    ),
    (1004, "Rented Thing", "size=1"),
    (1005, "Test Gem", "size=1"),
    (1006, "Cursor Note", "size=1"),
    (1007, "Second Note", "size=1"),
    (
        1008,
        "Warrior Plate",
        "slots=131072, classes=1, races=65535, size=2",
    ),
    (22292, "Copper Coin", "size=1"),
];

/// The starting inventory: (slot, item, charges).
const START: &[(i32, u32, i32)] = &[
    (23, 1001, 0),
    (4010, 1005, 0),
    (24, 1002, 10),
    (25, 1003, 0),
    (26, 1004, 0),
    (27, 1008, 0),
    (33, 1006, 0),
    (6011, 1007, 0),
    (2000, 1005, 0),
];

pub(crate) fn mv(from: u32, to: u32, n: u32) -> Vec<u8> {
    let m = rof2::MoveItem_Struct {
        from_slot: server_to_rof2_slot(from),
        to_slot: server_to_rof2_slot(to),
        number_in_stack: n,
    };
    eq_rof2::pod::bytes(&m).to_vec()
}

async fn rows(db: &Db, cid: u32) -> Vec<(i32, u32, i32)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT slot_id, item_id, charges FROM {P}inventory WHERE character_id = {cid} ORDER BY slot_id"
    ))
    .await
    .unwrap()
}

/// Polls the inventory rows until they are `want` (the zone saves as it handles the packets).
async fn wait_rows(db: &Db, cid: u32, c: &mut FakeClient, want: &[(i32, u32, i32)], what: &str) {
    let t0 = eq_clock::real::now();
    loop {
        let got = rows(db, cid).await;
        if got == want {
            return;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "{what}: rows {got:?}, want {want:?}"
        );
        c.pump(50).await;
    }
}

#[tokio::test]
async fn zone_in_with_items_move_bank_delete_camp_rezone() {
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
        ("character_skills", w.clone()),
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
        // the one no-rent item
        c.query_drop(format!("UPDATE {P}items SET norent = 0 WHERE id = 1004"))
            .await
            .unwrap();
        for (s, i, ch) in START {
            c.query_drop(format!(
                "INSERT INTO {P}inventory (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({cid}, {s}, {i}, {ch}, '', 0)"
            ))
            .await
            .unwrap();
        }
        // a banker (class 40) spawned where the character stands, for the bank move
        for q in [
            format!(
                "INSERT INTO {P}npc_types (id, name, class, race, level, gender) VALUES (1900001, 'Test_Banker', 40, 1, 20, 0)"
            ),
            format!("INSERT INTO {P}spawngroup (id, name) VALUES (1900001, 'zz_test_banker')"),
            format!(
                "INSERT INTO {P}spawnentry (spawngroupID, npcID, chance) VALUES (1900001, 1900001, 100)"
            ),
            format!(
                "INSERT INTO {P}spawn2 (id, spawngroupID, zone, version, x, y, z, respawntime) VALUES (1900001, 1900001, 'bazaar', 0, 1, 2, 3, 600)"
            ),
        ] {
            c.query_drop(q).await.unwrap();
        }
        // offline for an hour: no-rent items go at zone-in (NoRentExpired); a bard (the plate
        // below is a warrior's) and a GM (the camp at the end is at once), whatever the character copied is
        c.query_drop(format!(
            "UPDATE {P}character_data SET x = 1, y = 2, z = 3, heading = 0, class = 8, gm = 1, last_login = UNIX_TIMESTAMP() - 3600"
        ))
        .await
        .unwrap();
        c.query_drop(format!("UPDATE {P}account SET status = 255"))
            .await
            .unwrap();
    }
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let wport = l.local_addr().unwrap().port();
    let (mut s, rx) = server(wport, db.clone(), vec![]);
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
    let incoming = |n: u32| {
        let mut inc: ServerZoneIncomingClient_Struct = pod::zeroed();
        inc.zoneid = zone_id;
        inc.accid = aid;
        inc.charid = cid;
        inc.lsid = 2000 + n;
        inc.wid = 70 + n;
        pod::strn0cpy(&mut inc.charname, name.as_bytes());
        pod::strn0cpy(&mut inc.lskey, b"lskey");
        pod::to_vec(&inc)
    };
    w.send(OP_ZONE_INC_CLIENT, &incoming(0)).await;
    loop {
        let (op, d) = w.msg().await;
        if op == OP_SET_ZONE && d[2] != 0 {
            break;
        }
    }
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    // ---- zone-in: the no-rent item is gone, five possessions go out in OP_CharInventory and
    // the second cursor item as a limbo OP_ItemPacket
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(name.as_bytes());
    let (before, inv) = a.wait_for(ops::OP_CharInventory).await;
    assert!(!before.contains(&ops::OP_ItemPacket));
    assert_eq!(
        &inv[..4],
        &5u32.to_le_bytes(),
        "23, 24, 25, 27 and the cursor"
    );
    for n in [
        "Test Backpack",
        "Test Gem",
        "Test Arrows",
        "Test Sword",
        "Warrior Plate",
        "Cursor Note",
    ] {
        assert!(
            inv.windows(n.len()).any(|w| w == n.as_bytes()),
            "{n} in OP_CharInventory"
        );
    }
    assert!(!inv.windows(12).any(|w| w == b"Rented Thing"));
    let (_, ip) = a.wait_for(ops::OP_ItemPacket).await;
    assert_eq!(&ip[..4], &0x6Au32.to_le_bytes(), "ItemPacketLimbo");
    assert!(ip.windows(11).any(|w| w == b"Second Note"));
    let start: Vec<(i32, u32, i32)> = vec![
        (23, 1001, 0),
        (24, 1002, 10),
        (25, 1003, 0),
        (27, 1008, 0),
        (33, 1006, 0),
        (2000, 1005, 0),
        (4010, 1005, 0),
        (6011, 1007, 0),
    ];
    assert_eq!(rows(&db, cid).await, start, "RemoveNoRent deleted slot 26");
    {
        let mut c = db.conn().await.unwrap();
        let zero: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {P}inventory WHERE guid = 0"))
            .await
            .unwrap();
        assert_eq!(zero, Some(0), "GetInventory rewrites every row's guid");
    }
    a.wait_for(ops::OP_NewZone).await;
    a.send(ops::OP_ReqClientSpawn, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(300).await;

    // ---- equip the sword (25 -> primary 13)
    a.send(ops::OP_MoveItem, &mv(25, 13, 0));
    let mut now = start.clone();
    now.retain(|r| r.0 != 25);
    now.insert(0, (13, 1003, 0));
    wait_rows(&db, cid, &mut a, &now, "equip").await;

    // ---- split 4 arrows into the backpack's second slot (24 -> 4011), then stack them back
    a.send(ops::OP_MoveItem, &mv(24, 4011, 4));
    let mut split = now.clone();
    split.iter_mut().find(|r| r.0 == 24).unwrap().2 = 6;
    split.push((4011, 1002, 4));
    split.sort();
    wait_rows(&db, cid, &mut a, &split, "split").await;
    a.send(ops::OP_MoveItem, &mv(4011, 24, 4));
    wait_rows(&db, cid, &mut a, &now, "stack").await;

    // ---- a bard may not wear warrior plate: refused, then the slots are resent
    a.got.clear();
    a.send(ops::OP_MoveItem, &mv(27, 17, 0));
    let (_, m) = a.wait_for(ops::OP_SpecialMesg).await;
    assert!(
        m.windows(20).any(|w| w == b"Your class, deity an"),
        "SwapItem fail message"
    );
    let (_, m) = a.wait_for(ops::OP_SpecialMesg).await;
    assert!(m.windows(28).any(|w| w == b"Inventory Desyncronization d"));
    let (_, coin) = a.wait_for(ops::OP_ItemPacket).await;
    assert!(
        coin.windows(11).any(|w| w == b"Copper Coin"),
        "the resync token first"
    );
    let (_, plate) = a.wait_for(ops::OP_ItemPacket).await;
    assert!(plate.windows(13).any(|w| w == b"Warrior Plate"));
    assert_eq!(
        rows(&db, cid).await,
        now,
        "nothing saved for a refused move"
    );

    // ---- bank: the gem leaves bank slot 2000 for general slot 28 (a banker is near)
    a.send(ops::OP_MoveItem, &mv(2000, 28, 0));
    now.retain(|r| r.0 != 2000);
    now.push((28, 1005, 0));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "bank").await;

    // ---- destroy the cursor item: the queued note moves up to the cursor
    let del = rof2::DeleteItem_Struct {
        from_slot: server_to_rof2_slot(33),
        to_slot: server_to_rof2_slot(u32::MAX),
        number_in_stack: 1,
    };
    a.send(ops::OP_DeleteItem, eq_rof2::pod::bytes(&del));
    now.retain(|r| r.0 != 33 && r.0 != 6011);
    now.push((33, 1007, 0));
    now.sort();
    wait_rows(&db, cid, &mut a, &now, "delete").await;

    // ---- drop the cursor item on the ground (OP_GroundSpawn from the client), then pick it up
    // again: the cursor row goes away and comes back
    a.pump(100).await;
    a.send(ops::OP_GroundSpawn, &[0u8; 8]);
    // the RoF2 object packet starts with the drop id
    let (_, obj) = a.wait_for(ops::OP_GroundSpawn).await;
    let drop_id = u32::from_le_bytes(obj[0..4].try_into().unwrap());
    let kept = now.clone();
    now.retain(|r| r.0 != 33);
    wait_rows(&db, cid, &mut a, &now, "drop").await;
    let mut click = drop_id.to_le_bytes().to_vec();
    click.extend(0u32.to_le_bytes());
    a.send(ops::OP_ClickObject, &click);
    now = kept;
    wait_rows(&db, cid, &mut a, &now, "pickup").await;

    // ---- camp (at once for a GM) and log out
    a.send(ops::OP_Camp, &[]);
    a.pump(400).await;
    a.send(ops::OP_Logout, &[]);
    a.pump(300).await;
    // the who-list entry of CompleteConnect, then the removal at logout
    loop {
        let cl: ServerClientList_Struct = pod::read(&w.expect_any(OP_CLIENT_LIST).await).unwrap();
        if cl.remove == 2 {
            break;
        }
    }
    eq_clock::real::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        rows(&db, cid).await,
        now,
        "camp does not touch the inventory"
    );

    // ---- zone in again: the saved inventory comes back
    w.send(OP_ZONE_INC_CLIENT, &incoming(1)).await;
    eq_clock::real::sleep(Duration::from_millis(200)).await;
    let mut b = FakeClient::connect(port).await;
    b.zone_entry(name.as_bytes());
    let (_, inv) = b.wait_for(ops::OP_CharInventory).await;
    assert_eq!(
        &inv[..4],
        &6u32.to_le_bytes(),
        "13, 23, 24, 27, 28 and the cursor"
    );
    assert!(
        inv.windows(11).any(|w| w == b"Second Note"),
        "the cursor item"
    );
    assert_eq!(rows(&db, cid).await, now);
    drop(b);
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
}

/// Client::SummonItem onto the cursor and into a slot, saved as SaveCursor / SaveInventory do:
/// the cursor queue goes to slot 33, then 6011, 6012... (CURSOR_BAG_BEGIN + 1 on).
#[tokio::test]
async fn summon_item_saves_like_zone() {
    let tables = [
        ("items", ""),
        ("inventory", ""),
        ("character_item_recast", ""),
        ("character_data", ""),
    ];
    with_scratch_at(P, &tables, |db| async move {
        {
            let mut c = db.conn().await.unwrap();
            for (id, n, cols) in &ITEMS[..3] {
                let (k, v): (Vec<&str>, Vec<&str>) =
                    cols.split(", ").map(|kv| kv.split_once('=').unwrap()).unzip();
                c.query_drop(format!(
                    "INSERT INTO {P}items (id, Name, idfile, nodrop, norent, {}) VALUES ({id}, '{n}', 'IT63', 1, 1, {})",
                    k.join(", "),
                    v.join(", ")
                ))
                .await
                .unwrap();
            }
        }
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let addr = "127.0.0.1:1".parse().unwrap();
        let mut c = crate::client::Client::new(addr, 0, &s.rules);
        c.character_id = 99;
        c.items.loaded = true;
        let id = s.entity.add_client(c);
        assert!(s.summon_item(id, 1003, -1, [0; 6], false, 33, (0, 0, 0)).await);
        assert!(s.summon_item(id, 1002, 30, [0; 6], false, 33, (0, 0, 0)).await);
        assert!(s.summon_item(id, 1001, 0, [0; 6], false, 23, (0, 0, 0)).await);
        assert!(!s.summon_item(id, 4242, 1, [0; 6], false, 33, (0, 0, 0)).await, "no such item");
        assert_eq!(
            rows(&db, 99).await,
            vec![(23, 1001, 0), (33, 1003, 0), (6011, 1002, 30)]
        );
        let c = s.cl(id).unwrap();
        assert_eq!(c.items.inv.cursor.len(), 2);
    })
    .await;
}

/// An items query that fails at zone-in fails the inventory load (no saves), instead of loading a
/// cached bag without its contents and letting a move delete their rows.
#[tokio::test]
async fn failed_item_load_fails_the_inventory_load() {
    let tables = [
        ("items", ""),
        ("inventory", ""),
        ("character_item_recast", ""),
        ("character_evolving_items", ""),
        ("character_data", ""),
        ("sharedbank", ""),
    ];
    with_scratch_at(P, &tables, |db| async move {
        let mut c = db.conn().await.unwrap();
        for (s, i) in [(23, 1001), (4010, 1005)] {
            c.query_drop(format!(
                "INSERT INTO {P}inventory (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (99, {s}, {i}, 0, '', 0)"
            ))
            .await
            .unwrap();
        }
        c.query_drop(format!("DROP TABLE {P}items")).await.unwrap();
        drop(c);
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let mut src = crate::item_data::DbItems::default();
        let mut bag: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        bag.ID = 1001;
        bag.ItemClass = 1;
        bag.BagSlots = 10;
        src.insert(bag);
        s.items.source = Box::new(src);
        let addr = "127.0.0.1:1".parse().unwrap();
        let mut cl = crate::client::Client::new(addr, 0, &s.rules);
        cl.character_id = 99;
        let id = s.entity.add_client(cl);
        assert!(!s.load_inventory(id).await);
        assert!(!s.cl(id).unwrap().items.loaded, "no inventory writes");
    })
    .await;
}
