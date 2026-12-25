//! A fake RoF2 client kills an NPC that has a loot table, opens its corpse, takes the coin and an
//! item, closes the corpse and sees it go. The rows are checked in `zz_<pid>_` scratch tables.

use eq_rof2::ops;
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
const BLADE: u32 = 1_900_001;
const TOKEN: u32 = 1_900_002;

#[tokio::test]
pub(crate) async fn kill_npc_loot_coin_and_item_from_its_corpse() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping loot integration");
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
        ("loottable", ""),
        ("loottable_entries", ""),
        ("lootdrop", ""),
        ("lootdrop_entries", ""),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id).await;
        run(db, id, name, account).await;
    })
    .await;
}

async fn seed(db: &Db, id: u32) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let zone = db.t("zone");
    let spawn = db.t("spawn2");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let npc = db.t("npc_types");
    let skills = db.t("character_skills");
    let rules = db.t("rule_values");
    let items = db.t("items");
    let inventory = db.t("inventory");
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 200, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id = {id}"
        ),
        format!(
            "UPDATE {rules} SET rule_value = '100' WHERE rule_name = 'Aggro:ClientAggroCheckIdleInterval'"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 100), ({id}, {}, 45)",
            eq_formulas::mob::skill::OFFENSE,
            eq_formulas::mob::skill::HAND_TO_HAND
        ),
        format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit, loottable_id) VALUES (1, 'Loot_Test_NPC', 1, 1, 1, 9, 1, 1, 20, 10000, 1, 0, 1, 1, 1900001)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Loot test group')"),
        format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, 1, 100)"),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6, 3, 60, 0)"
        ),
        // the items; the character holds one so the inventory loads
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, size) VALUES ({BLADE}, 'Loot Test Blade', 'IT63', 1, 1, 1), ({TOKEN}, 'Loot Test Token', 'IT63', 1, 1, 1), (22292, 'Copper Coin', 'IT63', 1, 1, 1)"
        ),
        format!(
            "INSERT INTO {inventory} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({id}, 23, {TOKEN}, 0, '', 0)"
        ),
        // 1p 2g 3s 4c exactly (min = max), one drop of the blade (100%)
        format!(
            "INSERT INTO {} (id, name, mincash, maxcash, avgcoin) VALUES (1900001, 'Loot test table', 1234, 1234, 0)",
            db.t("loottable")
        ),
        format!(
            "INSERT INTO {} (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900001, 1900001, 1, 0, 0, 100)",
            db.t("loottable_entries")
        ),
        format!(
            "INSERT INTO {} (id, name) VALUES (1900001, 'Loot test drop')",
            db.t("lootdrop")
        ),
        format!(
            "INSERT INTO {} (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900001, {BLADE}, 1, 0, 100, 1)",
            db.t("lootdrop_entries")
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

fn spawn_id(b: &[u8]) -> u32 {
    let off = b.iter().position(|&c| c == 0).unwrap() + 1;
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    zone.rules.set("Combat:UseRevampHandToHand", "false");
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    let task = tokio::spawn(serve(zone, rx, ".".into(), 0));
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
    let (_, self_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc_spawn.starts_with(b"Loot_Test_NPC"));
    let myself = spawn_id(&self_spawn);
    let target = spawn_id(&npc_spawn);
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);

    // kill the NPC
    client.send(ops::OP_TargetMouse, &target.to_le_bytes());
    client.wait_for(ops::OP_MobHealth).await;
    client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
    // the NPC hits for 1 every 2 s: in 30 s that is 15, below the 25 hit points of a level 1 client, so the
    // client cannot die before the NPC whatever the dice say (before, 1-2 every 0.8 s killed it now and then)
    let start = std::time::Instant::now();
    let death = loop {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "NPC did not die"
        );
        let (_, (op, packet)) = client
            .wait_for_any(&[ops::OP_Damage, ops::OP_HPUpdate, ops::OP_Death])
            .await;
        if op == ops::OP_Death {
            break packet;
        }
    };
    assert_eq!(&death[..4], &target.to_le_bytes());
    client.wait_for(ops::OP_MobRename).await;
    client.send(ops::OP_AutoAttack, &[0, 0, 0, 0]);
    client.pump(100).await;
    client.got.clear();

    // open the corpse: the coin arrives, then the blade in corpse slot 23, the request echo and
    // the Loot All reply
    client.send(ops::OP_LootRequest, &target.to_le_bytes());
    let (_, money) = client.wait_for(ops::OP_MoneyOnCorpse).await;
    assert_eq!(money.len(), 20);
    assert_eq!(&money[..4], &[1, 0x42, 0xef, 0], "LootResponse::Normal");
    let coin: Vec<u32> = (0..4)
        .map(|i| u32::from_le_bytes(money[4 + i * 4..8 + i * 4].try_into().unwrap()))
        .collect();
    assert_eq!(coin, [1, 2, 3, 4], "platinum, gold, silver, copper");
    // Corpse::MakeLootRequestPackets takes the coin with `AddMoneyToPP(c, s, g, p)` (corpse.cpp:1298), whose
    // `update_client` defaults to false: the client learns the coin from OP_MoneyOnCorpse alone
    let (before, item) = client.wait_for(ops::OP_ItemPacket).await;
    assert!(
        !before.contains(&ops::OP_MoneyUpdate),
        "looting coin sends no OP_MoneyUpdate"
    );
    assert_eq!(&item[..4], &0x66u32.to_le_bytes(), "ItemPacketLoot");
    assert!(contains(&item, b"Loot Test Blade"));
    client.wait_for(ops::OP_LootRequest).await;
    let (_, all) = client.wait_for(ops::OP_MoneyOnCorpse).await;
    assert_eq!(all[0], 6, "LootResponse::LootAll");

    // the coin is in the saved currency
    let mut conn = db.conn().await.unwrap();
    let saved: Vec<(i32, i32, i32, i32)> = conn
        .query(format!(
            "SELECT platinum, gold, silver, copper FROM {} WHERE id = {id}",
            db.t("character_currency")
        ))
        .await
        .unwrap();
    assert_eq!(saved, [(1, 2, 3, 4)], "coin saved to character_currency");

    // take the blade to the cursor
    let take = rof2::LootingItem_Struct {
        lootee: target,
        looter: myself,
        slot_id: 23,
        unknown10: 0,
        auto_loot: 0,
        unknown16: 0,
    };
    client.send(ops::OP_LootItem, eq_rof2::pod::bytes(&take));
    client.wait_for(ops::OP_LootItem).await;
    let (_, cursor) = client.wait_for(ops::OP_ItemPacket).await;
    assert_eq!(&cursor[..4], &0x67u32.to_le_bytes(), "ItemPacketTrade");
    assert!(contains(&cursor, b"Loot Test Blade"));
    // "--You have looted a %1.--": the argument is the item link with the name (Corpse::LootItem)
    let (_, said) = client.wait_for(ops::OP_FormattedMessage).await;
    assert!(
        contains(&said, b"\x12") && contains(&said, b"Loot Test Blade"),
        "the looted message carries the item link: {said:?}"
    );
    let rows: Vec<(i32, u32)> = conn
        .query(format!(
            "SELECT slot_id, item_id FROM {} WHERE character_id = {id} ORDER BY slot_id",
            db.t("inventory")
        ))
        .await
        .unwrap();
    assert_eq!(
        rows,
        [(23, TOKEN), (33, BLADE)],
        "the blade is on the saved cursor"
    );

    // close it: the empty corpse goes away
    client.send(ops::OP_EndLootRequest, &target.to_le_bytes());
    client.wait_for(ops::OP_LootComplete).await;
    let (_, deleted) = client.wait_for(ops::OP_DeleteSpawn).await;
    assert_eq!(&deleted[..4], &target.to_le_bytes());
    task.abort();
    let _ = task.await;
}

/// Real loot tables (copied to scratch tables): NPCs spawned with the loot table of a low level gnoll
/// and a snake carry items often enough, and a table whose entries are all 100% always gives them.
#[tokio::test]
async fn spawned_npcs_carry_the_items_their_real_loot_tables_give() {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    let drops = "SELECT lootdrop_id FROM {p}loottable_entries";
    let _ = drops;
    let tables: Vec<(&str, &str)> = vec![
        ("loottable", "id IN (1638, 101211, 102747)"),
        (
            "loottable_entries",
            "loottable_id IN (1638, 101211, 102747)",
        ),
        (
            "lootdrop",
            "id IN (SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN (1638, 101211, 102747))",
        ),
        (
            "lootdrop_entries",
            "lootdrop_id IN (SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN (1638, 101211, 102747))",
        ),
        (
            "items",
            "id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN (SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN (1638, 101211, 102747)))",
        ),
        ("global_loot", "1 = 0"),
    ];
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        let (mut s, _rx) = server(0, db, vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        // table 102747 is three 93% drops of one item each with droplimit 1: a guard carries about 2.8
        for (lt, name, per_kill_at_least) in
            [(1638u32, "gnoll pup", 0.1f64), (102747, "guard", 2.0)]
        {
            let mut items = 0usize;
            let kills = 300;
            for _ in 0..kills {
                let t = NpcType {
                    npc_id: 2002,
                    level: 20,
                    loottable_id: lt,
                    ..NpcType::default()
                };
                let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
                s.npc_add_loot_table(&mut n).await;
                items += n.loot_items.len();
            }
            let per_kill = items as f64 / f64::from(kills);
            eprintln!("{name}: {per_kill:.2} items per kill");
            assert!(
                per_kill >= per_kill_at_least,
                "{name} carries items: {per_kill}"
            );
        }
    })
    .await;
}

/// Loot rows flagged in a scratch copy of a real table, read through the database: an entry of a later
/// expansion drops with CurrentExpansion -1 (all) and from that expansion on, not at 0 (classic), and an
/// entry behind a content flag only while the flag is on.
#[tokio::test]
async fn flagged_loot_rows_follow_the_current_expansion_and_content_flags() {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use mysql_async::prelude::Queryable;
    use std::sync::Arc;
    let drops = "SELECT lootdrop_id FROM loottable_entries WHERE loottable_id = 102747";
    let entries = format!("lootdrop_id IN ({drops})");
    let lootdrops = format!("id IN ({drops})");
    let tables = [
        ("loottable", "id = 102747"),
        ("loottable_entries", "loottable_id = 102747"),
        ("lootdrop", lootdrops.as_str()),
        ("lootdrop_entries", entries.as_str()),
        (
            "items",
            "id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN \
             (SELECT lootdrop_id FROM loottable_entries WHERE loottable_id = 102747))",
        ),
        ("global_loot", "1 = 0"),
    ];
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        // three drops of one item each, made certain; one is of expansion 1, one behind a flag
        let mut c = db.conn().await.unwrap();
        let e = db.t("lootdrop_entries");
        c.query_drop(format!("UPDATE {e} SET chance = 100"))
            .await
            .unwrap();
        c.query_drop(format!(
            "UPDATE {e} SET min_expansion = 1 WHERE item_id = 5352"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "UPDATE {e} SET content_flags = 'zz_flag' WHERE item_id = 9023"
        ))
        .await
        .unwrap();
        let (mut s, _rx) = server(0, db, vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let flag = eq_db_repos::tables::content_flags::ContentFlags {
            flag_name: "zz_flag".into(),
            enabled: 1,
            ..Default::default()
        };
        for (expansion, flags, want) in [
            (-1, vec![], vec![5352, 8276]),
            (0, vec![], vec![8276]),
            (1, vec![], vec![5352, 8276]),
            (3, vec![], vec![5352, 8276]),
            (0, vec![flag], vec![8276, 9023]),
        ] {
            s.content.current_expansion = expansion;
            s.content.content_flags = flags;
            let t = NpcType {
                npc_id: 2002,
                level: 20,
                loottable_id: 102747,
                ..NpcType::default()
            };
            let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
            s.npc_add_loot_table(&mut n).await;
            let mut got: Vec<u32> = n.loot_items.iter().map(|i| i.item_id).collect();
            got.sort_unstable();
            assert_eq!(got, want, "expansion {expansion}");
        }
    })
    .await;
}

/// The zone's own spawn path with the real qeynos2 and qeytoqrg content: the spawn2 rows, spawn groups,
/// NPC types, loot tables, global loot and items of those zones are copied to scratch tables, the zone
/// boots and spawns, and the NPCs that have a loot table carry items (a regression of "none of the
/// monsters have items on them" would show here).
#[tokio::test]
async fn zone_spawned_npcs_of_real_zones_carry_loot() {
    for (zone_id, short) in [(2u32, "qeynos2"), (4, "qeytoqrg")] {
        let groups = format!("SELECT spawngroupID FROM spawn2 WHERE zone = '{short}'");
        let npcs = format!("SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups})");
        let lts = format!("SELECT loottable_id FROM npc_types WHERE id IN ({npcs})");
        let lds =
            format!("SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN ({lts})");
        let spawn2 = format!("zone = '{short}'");
        let sg = format!("id IN ({groups})");
        let se = format!("spawngroupID IN ({groups})");
        let nt = format!("id IN ({npcs})");
        let lt = format!("id IN ({lts})");
        let lte = format!("loottable_id IN ({lts})");
        let ld = format!("id IN ({lds})");
        let lde = format!("lootdrop_id IN ({lds})");
        let it =
            format!("id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN ({lds}))");
        let mut tables = BOOT_TABLES.to_vec();
        for (t, f) in [
            ("spawn2", spawn2.as_str()),
            ("spawngroup", sg.as_str()),
            ("spawnentry", se.as_str()),
            ("npc_types", nt.as_str()),
            ("loottable", lt.as_str()),
            ("loottable_entries", lte.as_str()),
            ("lootdrop", ld.as_str()),
            ("lootdrop_entries", lde.as_str()),
            ("items", it.as_str()),
            ("global_loot", "*"),
            ("grid", ""),
        ] {
            tables.retain(|(n, _)| *n != t);
            tables.push((t, f));
        }
        with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
            let (mut s, _rx) = server(0, db, vec![]);
            assert!(s.startup().await);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, zone_id, 0, 0, short, 0, 0,
            ));
            assert!(s.zone_init(false).await, "zone init {short}");
            assert!(s.zone_init_npcs().await);
            let n = s.zone.as_ref().map_or(0, |z| z.spawns.spawn2_list.len());
            for i in 0..n {
                s.spawn2_process(i).await;
            }
            let (mut spawned, mut with_table, mut with_items) = (0, 0, 0);
            for npc in s.entity.npcs.values() {
                spawned += 1;
                if npc.npc_type.loottable_id != 0 {
                    with_table += 1;
                    if !npc.loot_items.is_empty() {
                        with_items += 1;
                    }
                }
            }
            eprintln!("{short}: {spawned} spawned, {with_table} with a loot table, {with_items} carry items");
            assert!(spawned > 20, "{short} spawned NPCs: {spawned}");
            assert!(with_table > 10, "{short} NPCs have loot tables: {with_table}");
            assert!(with_items * 10 >= with_table, "{short}: items on NPCs {with_items} of {with_table}");
        })
        .await;
    }
}

/// Every item a qeynos2 or qeytoqrg NPC can drop goes through the loot item packet and the RoF2
/// encoder: an item that fails to encode is dropped silently by the stream (an empty loot window).
#[tokio::test]
async fn every_real_loot_item_encodes_for_the_rof2_loot_window() {
    use crate::item_instance::ItemInstance;
    let zones = "('qeynos2', 'qeytoqrg')";
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE zone IN {zones}");
    let npcs = format!("SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups})");
    let lts = format!("SELECT loottable_id FROM npc_types WHERE id IN ({npcs})");
    let lds = format!("SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN ({lts})");
    let it = format!("id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN ({lds}))");
    let mut tables = BOOT_TABLES.to_vec();
    tables.push(("items", it.as_str()));
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let mut conn = db.conn().await.unwrap();
        let ids: Vec<u32> = conn
            .query(format!("SELECT id FROM {}", db.t("items")))
            .await
            .unwrap();
        drop(conn);
        s.load_items(ids.clone()).await;
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let (mut ok, mut bad) = (0, vec![]);
        for id in ids {
            let Some(item) = s.get_item(id) else { continue };
            let inst = ItemInstance::create_base(item, 1, &mut s.items.serials);
            let mut b = 0x66i32.to_le_bytes().to_vec();
            b.extend(c.items.serialize(&inst, 23 + 34));
            let ctx = eq_rof2::Context {
                now: 0,
                items: Some(&c.items.refs),
                extra_aa: &[],
            };
            match eq_rof2::encode(&ctx, ops::OP_ItemPacket, &b) {
                Ok(p) if !p.is_empty() => ok += 1,
                Ok(_) => bad.push((id, "nothing".to_string())),
                Err(e) => bad.push((id, e.to_string())),
            }
        }
        eprintln!(
            "{ok} items encode, {} do not: {:?}",
            bad.len(),
            &bad[..bad.len().min(10)]
        );
        assert!(
            ok > 100 && bad.is_empty(),
            "items that do not encode: {bad:?}"
        );
    })
    .await;
}

/// global_loot rows through LoadGlobalLoot (the test's own rows, in the shape of the live server's): the
/// rows of every zone and the ones that list the zone are loaded, a row that is off is not, the level
/// rule of the Box of Abu-Kar (level 35 and up) picks its table.
#[tokio::test]
async fn the_real_global_loot_rows_pick_tables_by_zone_and_level() {
    use crate::loot::{GlobalLootMob, global_loot_tables};
    let mut tables = BOOT_TABLES.to_vec();
    tables.push(("global_loot", ""));
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        db.raw(&format!(
            "INSERT INTO {} (description, loottable_id, enabled, min_level, max_level, race, zone) VALUES \
             ('Box of Abu-Kar', 999900, 1, 35, 0, NULL, NULL), \
             ('GLB-Tailoring-Low-Pelt', 110635, 1, 0, 0, '14|36|38|39|42', NULL), \
             ('GLB-Smithing-Low', 110637, 1, 0, 0, '1|2|3|4|5', NULL), \
             ('GLB-RawHide', 110645, 1, 0, 40, '1|3|4|6', '1|4|5|6|9|12'), \
             ('off', 110289, 0, 0, 0, NULL, NULL)",
            db.t("global_loot")
        ))
        .await;
        let (mut s, _rx) = server(0, db, vec![]);
        assert!(s.startup().await);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.load_global_loot().await;
        let all = s.zone.as_ref().unwrap().spawns.global_loot.clone();
        // the three rows of every zone: not the row that lists other zones, not the row that is off
        assert_eq!(all.len(), 3, "global loot rows");
        let mob = |level, race| GlobalLootMob {
            level,
            raid: false,
            rare: false,
            race,
            class: 1,
            body_type: 1,
            hotzone: false,
        };
        let high = global_loot_tables(&all, &mob(40, 1));
        let low = global_loot_tables(&all, &mob(10, 1));
        assert!(
            high.contains(&999_900),
            "a level 40 NPC gets the Box of Abu-Kar table: {high:?}"
        );
        assert!(!low.contains(&999_900), "a level 10 NPC does not: {low:?}");
        // the rows of every zone apply anywhere: by race (human is in the smithing lists, not the pelts)
        assert!(low.contains(&110_637) && !low.contains(&110_635));
        // GLB-RawHide lists zones (qeynos2 is zone 2: not one of them)
        assert!(!high.contains(&110_645));
    })
    .await;
}

/// On the real tables of a big zone: the loot and armor tints the zone's boot reads in one go are the ones each NPC's own
/// read gives, in the same order (the rolls follow it). Before, the boot read them NPC by NPC.
#[tokio::test]
async fn a_zones_npc_data_is_the_same_at_once_and_one_by_one() {
    const ZONE: &str = "gukbottom";
    let types = format!(
        "id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN (SELECT spawngroupID FROM spawn2 WHERE zone = '{ZONE}'))"
    );
    let zone = format!("zone = '{ZONE}'");
    let mut tables = BOOT_TABLES.to_vec();
    tables.retain(|t| !["npc_types", "npc_types_tint", "spawn2", "spawnentry"].contains(&t.0));
    tables.extend([
        ("npc_types", types.as_str()),
        ("npc_types_tint", "*"),
        ("spawn2", zone.as_str()),
        ("spawnentry", "*"),
        ("items", ""),
        ("loottable", "*"),
        ("loottable_entries", "*"),
        ("lootdrop", "*"),
        ("lootdrop_entries", "*"),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        // two tints for the types of the zone: the dump may have none there
        let (types, tints) = (db.t("npc_types"), db.t("npc_types_tint"));
        for sql in [
            format!("REPLACE INTO {tints} (id, tint_set_name, red1h, grn4b, blu9x) VALUES (9001, '', 1, 2, 3), (9002, '', 4, 5, 6)"),
            format!("UPDATE {types} SET armortint_id = ELT(1 + id % 4, 0, 9001, 9002, 9003)"),
        ] {
            assert!(db.raw_ok(&sql).await.is_some());
        }
        let zone = || {
            let (mut s, _) = server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s
        };
        let mut all = crate::npc_types::NpcTable::new();
        db.load_npc_types_data(&mut all, 0, Some((ZONE, 0)), false).await;
        assert!(all.len() > 50, "{} NPC types", all.len());
        for (id, t) in &all {
            let mut own = crate::npc_types::NpcTable::new();
            let o = db.load_npc_types_data(&mut own, *id, None, false).await;
            assert_eq!(o.unwrap().armor_tint, t.armor_tint, "NPC {id}");
        }
        let blue = |id: u32| all.values().filter(|t| t.npc_id % 4 == id).all(|t| t.armor_tint[8] & 0xFF == id * 3);
        assert!(blue(1) && blue(2), "the rows of tints 9001 and 9002");
        let mut ids: Vec<u32> = all.values().map(|t| t.loottable_id).collect();
        ids.sort_unstable();
        ids.dedup();
        let (mut a, mut b) = (zone(), zone());
        a.load_loot_tables(&ids).await;
        for id in &ids {
            b.load_loot_tables(&[*id]).await;
        }
        let a = &a.zone.as_ref().unwrap().spawns.loot;
        let b = &b.zone.as_ref().unwrap().spawns.loot;
        let mut seen = 0;
        for e in &b.table_entries {
            assert_eq!(
                format!("{:?}", a.table_entries(e.loottable_id)),
                format!("{:?}", b.table_entries(e.loottable_id))
            );
            let d = a.drop_entries(e.lootdrop_id, &Default::default());
            seen += d.len();
            assert_eq!(
                format!("{d:?}"),
                format!("{:?}", b.drop_entries(e.lootdrop_id, &Default::default()))
            );
        }
        assert!(seen > 100, "{seen} drops");
        assert_eq!(a.drops.len(), b.drops.len());
        assert_eq!(a.drop_entries.len(), b.drop_entries.len());

        // the item query fails: no table is kept without its items, and the next read has them all
        let mut c = zone();
        let (items, away) = (db.t("items"), db.t("lootdrop_away"));
        let rename = async |from: &str, to: &str| {
            let sql = format!("RENAME TABLE {from} TO {to}");
            assert!(db.raw_ok(&sql).await.is_some());
        };
        rename(&items, &away).await;
        c.load_loot_tables(&ids).await;
        assert!(c.zone.as_ref().unwrap().spawns.loot.tables.is_empty());
        rename(&away, &items).await;
        c.load_loot_tables(&ids).await;
        let c = &c.zone.as_ref().unwrap().spawns.loot;
        assert_eq!(c.drop_entries.len(), a.drop_entries.len());

        // a boot loads the tables of the whole zone (ZoneDatabase::LoadNPCTypesData), a table with coin and no items too:
        // one at a time such a table stayed out, and its NPCs had no coin
        let coin = 1_900_002;
        let npc = *all.keys().next().unwrap();
        for sql in [
            format!("INSERT INTO {} (id, name, mincash, maxcash, avgcoin) VALUES ({coin}, 'Coin only', 7, 7, 0)", db.t("loottable")),
            format!("UPDATE {types} SET loottable_id = {coin} WHERE id = {npc}"),
        ] {
            assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
        }
        let mut d = zone();
        d.zone.as_mut().unwrap().short_name = ZONE.into();
        d.populate_zone_spawn_list().await;
        let loot = &d.zone.as_ref().unwrap().spawns.loot;
        assert_eq!(loot.table(coin).map(|t| t.mincash), Some(7));
        assert!(loot.drop_entries.len() > 100);
    })
    .await;
}

/// A spell list that was read is kept, and so is the answer that there is none: neither asks the database again
/// (`npc_spells_cache`, `npc_spells_loadtried`). Before, every NPC read its list when it spawned.
#[tokio::test]
async fn a_spell_list_is_read_from_the_tables_once() {
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([("npc_spells", ""), ("npc_spells_entries", "")]);
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        let (lists, entries) = (db.t("npc_spells"), db.t("npc_spells_entries"));
        let (mut s, _) = server(0, db.clone(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut spell = crate::spell_data::SpellData::from_row(Default::default(), 900);
        spell.formula.effect_id = [254; 12];
        s.spells.insert_for_test(spell);
        let spells = async |s: &mut crate::Server, id: u32| {
            let t = crate::npc_types::NpcType {
                npc_id: 5,
                level: 50,
                npc_spells_id: id,
                ..Default::default()
            };
            let mut n = crate::npc::Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
            s.npc_load_spell_list(&mut n).await;
            n.spell_ai.map_or(0, |a| a.spells.len())
        };
        let sql = async |q: String| assert!(db.raw_ok(&q).await.is_some(), "{q}");
        let add = async |id: u32| {
            sql(format!("INSERT INTO {lists} (id) VALUES ({id})")).await;
            sql(format!(
                "INSERT INTO {entries} (npc_spells_id, spellid, type, minlevel, maxlevel) VALUES ({id}, 900, 1, 1, 255)"
            ))
            .await;
        };
        add(77).await;
        assert_eq!(spells(&mut s, 77).await, 1);
        assert_eq!(spells(&mut s, 78).await, 0);
        sql(format!("DELETE FROM {entries}")).await;
        sql(format!("DELETE FROM {lists}")).await;
        add(78).await;
        assert_eq!((spells(&mut s, 77).await, spells(&mut s, 78).await), (1, 0));
        // #reload npc_spells shows what the tables hold now
        s.reload_type_rest(18).await;
        assert_eq!((spells(&mut s, 77).await, spells(&mut s, 78).await), (0, 1));
    })
    .await;
}

/// `Zone::Init` spawns the first NPCs before `is_zone_loaded`, so `global_zone.lua` hears them and the zone's own script
/// does not; a spawn after the boot reaches both (`zone_init_npcs`). Before, `zone.lua` heard the spawns of the boot.
#[tokio::test]
async fn a_zone_boot_spawns_before_the_zone_script_is_there() {
    let (zone_id, short) = (2u32, "qeynos2");
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE zone = '{short}'");
    let npcs = format!("SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups})");
    let spawn2 = format!("zone = '{short}'");
    let sg = format!("id IN ({groups})");
    let se = format!("spawngroupID IN ({groups})");
    let nt = format!("id IN ({npcs})");
    let mut tables = BOOT_TABLES.to_vec();
    for (t, f) in [
        ("spawn2", spawn2.as_str()),
        ("spawngroup", sg.as_str()),
        ("spawnentry", se.as_str()),
        ("npc_types", nt.as_str()),
        ("grid", ""),
    ] {
        tables.retain(|(n, _)| *n != t);
        tables.push((t, f));
    }
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        let (mut s, _rx) = server(0, db, vec![]);
        assert!(s.startup().await);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, zone_id, 0, 0, short, 0, 0,
        ));
        assert!(s.zone_init(false).await, "zone init {short}");
        let dir = std::env::temp_dir().join(format!("zz_boot_scripts_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let count = |who: &str| {
            format!(
                "function event_spawn_zone(e) e.self:SetVariable('{who}', (e.self:GetVariable('{who}') or '') .. 'x') end\n"
            )
        };
        std::fs::create_dir_all(dir.join("quests").join(short)).unwrap();
        std::fs::create_dir_all(dir.join("quests/global")).unwrap();
        std::fs::write(dir.join("quests").join(short).join("zone.lua"), count("own")).unwrap();
        std::fs::write(dir.join("quests/global/global_zone.lua"), count("global")).unwrap();
        s.cfg.dir = dir.clone();
        s.cfg.quest_dir = "quests".into();
        assert!(s.zone_init_npcs().await);
        s.quest_flush().await;
        let heard = |s: &crate::Server, who: &str| {
            s.quest_prox.zone_vars.get(who).map_or(0, String::len)
        };
        let booted = heard(&s, "global");
        assert!(booted > 20, "global_zone.lua heard the boot: {booted}");
        assert_eq!(heard(&s, "own"), 0, "zone.lua did not");
        let t = s.entity.npcs.values().next().unwrap().npc_type.clone();
        s.add_npc(crate::npc::Npc::new(t, 0, [0.0; 4], None));
        s.quest_flush().await;
        assert_eq!(heard(&s, "own"), 1);
        assert_eq!(heard(&s, "global"), booted + 1);
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}
