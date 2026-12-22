//! Player death, corpses, consent, drag and resurrection. The database tests use a fake RoF2
//! client against `zz_<pid>_` scratch tables (loopback only): the player dies to an NPC, the
//! corpse row and items are stored, the player respawns at the bind point, zones back, loots the
//! corpse and the coin and items are back; a stored corpse loads at boot and decays. The
//! in-memory tests cover consent and drag, the hover window and a resurrection.

use eq_rof2::ops;
use eq_rof2::structs::rof2;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::inventory_profile::InventoryProfile;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;
const BLADE: u32 = 1_900_011;
const TOKEN: u32 = 1_900_012;
const BAG: u32 = 1_900_013;
const INNER: u32 = 1_900_014;
const GEM: u32 = 1_900_015;

/// the loss for a level 20 player with the default rules: 20 * (20 / 18.0) * 12000
const LOSS: u32 = 266_666;

fn spawn_id(b: &[u8]) -> u32 {
    let off = b.iter().position(|&c| c == 0).unwrap() + 1;
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The first character in the test database (the tests skip without one).
async fn character() -> Option<(u32, String, u32)> {
    let pool = db_pool().await?;
    let found: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    if found.is_none() {
        eprintln!("test database has no usable character, skipping player corpse integration");
    }
    found
}

fn tables(id: u32, account: u32) -> Vec<(String, String)> {
    let mut t: Vec<(String, String)> = BOOT_TABLES
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let id_filter = format!("id = {id}");
    let char_filter = format!("char_id = {id}");
    let acct_filter = format!("id = {account}");
    for (name, filter) in [
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("guild_members", char_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("base_data", "level = 20 AND class = 1"),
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
        ("character_corpses", ""),
        ("character_corpse_items", ""),
    ] {
        t.push((name.to_string(), filter.to_string()));
    }
    t
}

async fn seed_common(db: &Db, id: u32, decay_ms: Option<u32>) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let zone = db.t("zone");
    let rules = db.t("rule_values");
    let items = db.t("items");
    let bind = db.t("character_bind");
    let mut statements = vec![
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 20, class = 1, race = 1, gm = 0, exp = 9000000, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 20, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id = {id}"
        ),
        format!(
            "REPLACE INTO {bind} (id, slot, zone_id, instance_id, x, y, z, heading) VALUES ({id}, 0, {ZONE_ID}, 0, 5, 6, 3, 0)"
        ),
        format!("DELETE FROM {rules} WHERE rule_name = 'Aggro:ClientAggroCheckIdleInterval'"),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, size) VALUES ({BLADE}, 'Corpse Test Blade', 'IT63', 1, 1, 1), ({TOKEN}, 'Corpse Test Token', 'IT63', 1, 1, 1), ({INNER}, 'Corpse Test Inner', 'IT63', 1, 1, 1), ({GEM}, 'Corpse Test Gem', 'IT63', 1, 1, 1), (22292, 'Copper Coin', 'IT63', 1, 1, 1)"
        ),
        format!(
            "INSERT INTO {items} (id, Name, idfile, nodrop, norent, size, itemclass, bagslots, bagsize, bagwr, bagtype) VALUES ({BAG}, 'Corpse Test Bag', 'IT63', 1, 1, 3, 1, 4, 4, 0, 0)"
        ),
    ];
    // the rules the test relies on, in every rule set (the local database may differ from upstream)
    let mut wanted: Vec<(&str, String)> = vec![
        ("Character:LeaveCorpses", "true".into()),
        ("Character:LeaveNakedCorpses", "false".into()),
        ("Character:DeathItemLossLevel", "10".into()),
        ("Character:DeathExpLossLevel", "10".into()),
        ("Character:DeathExpLossMaxLevel", "255".into()),
        ("Character:UseDeathExpLossMult", "false".into()),
        ("Character:DeathKeepLevel", "false".into()),
        ("Character:RespawnFromHover", "false".into()),
        ("Character:LeaveCursorMoneyOnCorpse", "false".into()),
        ("Zone:EnableShadowrest", "true".into()),
        (
            "Character:CorpseDecayTime",
            decay_ms.unwrap_or(604_800_000).to_string(),
        ),
        ("Character:CorpseResTime", "10800000".into()),
        ("NPC:CorpseUnlockTimer", "150000".into()),
        ("Spells:BuffsFadeOnDeath", "true".into()),
        ("Character:CheckCursorEmptyWhenLooting", "true".into()),
        // on in the PEQ rule set: the loss would scale with a level_exp_mods row this scratch has not
        ("Zone:LevelBasedEXPMods", "false".into()),
    ];
    for (name, value) in wanted.drain(..) {
        statements.push(format!("DELETE FROM {rules} WHERE rule_name = '{name}'"));
        statements.push(format!(
            "INSERT INTO {rules} (ruleset_id, rule_name, rule_value) SELECT ruleset_id, '{name}', '{value}' FROM {}",
            db.t("rule_sets")
        ));
    }
    for s in statements {
        conn.query_drop(s).await.unwrap();
    }
}

/// zone with a hostile NPC (hits for 3000, 100000 hp) and the character holding a blade (slot 13),
/// a token (23), a bag (24) with an inner item, and coin
async fn seed_death(db: &Db, id: u32) {
    seed_common(db, id, None).await;
    let mut conn = db.conn().await.unwrap();
    let inner_slot = InventoryProfile::calc_slot_id2(24, 0);
    for s in [
        format!(
            "INSERT INTO {} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit) VALUES (1, 'Corpse_Test_NPC', 1, 1, 1, 100000, 3000, 3000, 8, 10000, 1, 0, 1, 1)",
            db.t("npc_types")
        ),
        format!(
            "INSERT INTO {} (id, name) VALUES (1, 'Corpse test group')",
            db.t("spawngroup")
        ),
        format!(
            "INSERT INTO {} (spawngroupID, npcID, chance) VALUES (1, 1, 100)",
            db.t("spawnentry")
        ),
        format!(
            "INSERT INTO {} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6, 3, 60, 0)",
            db.t("spawn2")
        ),
        format!(
            "INSERT INTO {} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({id}, 13, {BLADE}, 0, '', 0), ({id}, 23, {TOKEN}, 0, '', 0), ({id}, 24, {BAG}, 0, '', 0), ({id}, {inner_slot}, {INNER}, 0, '', 0)",
            db.t("inventory")
        ),
        format!(
            "INSERT INTO {} (id, platinum, gold, silver, copper) VALUES ({id}, 5, 6, 7, 8) ON DUPLICATE KEY UPDATE platinum = 5, gold = 6, silver = 7, copper = 8",
            db.t("character_currency")
        ),
        format!(
            "INSERT INTO {} (id, skill_id, value) VALUES ({id}, {}, 100), ({id}, {}, 45)",
            db.t("character_skills"),
            eq_formulas::mob::skill::OFFENSE,
            eq_formulas::mob::skill::HAND_TO_HAND
        ),
    ] {
        conn.query_drop(s).await.unwrap();
    }
}

/// The zone up and the fake world connected; returns the serve task, the world and the client port.
async fn boot(db: &Db) -> (tokio::task::JoinHandle<i32>, FakeWorld, u16) {
    boot_with(db, true).await
}

/// `sync_writes` false runs the saves through the write-behind queue, as the binary does.
async fn boot_with(db: &Db, sync_writes: bool) -> (tokio::task::JoinHandle<i32>, FakeWorld, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    zone.writer.set_sync(sync_writes);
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
    (task, world, port)
}

/// world admits the character and the client walks the zone-in; returns the client, its own spawn
/// id and every other spawn it was shown (spawn id, record)
async fn login(
    world: &mut FakeWorld,
    port: u16,
    id: u32,
    name: &str,
    account: u32,
) -> (FakeClient, u32, Vec<(u32, Vec<u8>)>) {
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
    let (_, own) = client.wait_for(ops::OP_ZoneEntry).await;
    let myself = spawn_id(&own);
    let mut others = vec![];
    loop {
        let (_, (op, body)) = client
            .wait_for_any(&[ops::OP_ZoneEntry, ops::OP_NewZone])
            .await;
        if op == ops::OP_NewZone {
            break;
        }
        others.push((spawn_id(&body), body));
    }
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    (client, myself, others)
}

/// Fights the hostile NPC until it kills the player; returns once the bind transfer arrives.
async fn die(world: &mut FakeWorld, port: u16, id: u32, name: &str, account: u32) -> FakeClient {
    let (mut client, myself, others) = login(world, port, id, name, account).await;
    let npc = others
        .iter()
        .find(|(_, b)| b.starts_with(b"Corpse_Test_NPC"))
        .expect("the hostile NPC")
        .0;
    client.send(ops::OP_TargetMouse, &npc.to_le_bytes());
    client.wait_for(ops::OP_MobHealth).await;
    client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
    let (_, death) = client.wait_for(ops::OP_Death).await;
    assert_eq!(&death[..4], &myself.to_le_bytes(), "the player died");
    client.wait_for(ops::OP_ZonePlayerToBind).await;
    client
}

/// A GM's death leaves no corpse and takes nothing (upstream Client::Death: the corpse, the
/// experience and the item loss are inside `if (!GetGM())`): live 2026-11-30 a GM character died
/// in a dynamic zone, respawned at the bind point and had no corpse row.
#[tokio::test]
async fn a_gm_death_leaves_no_corpse_and_keeps_the_coin() {
    let Some((id, name, account)) = character().await else {
        return;
    };
    let t = tables(id, account);
    let t: Vec<(&str, &str)> = t.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        seed_death(&db, id).await;
        let mut conn = db.conn().await.unwrap();
        conn.query_drop(format!(
            "UPDATE {} SET gm = 1 WHERE id = {id}",
            db.t("character_data")
        ))
        .await
        .unwrap();
        // the GM flag counts with GM status on the account (zone-in clears it otherwise)
        conn.query_drop(format!(
            "UPDATE {} SET status = 255 WHERE id = {account}",
            db.t("account")
        ))
        .await
        .unwrap();
        let (task, mut world, port) = boot(&db).await;
        let client = die(&mut world, port, id, &name, account).await;
        let corpses: Vec<u32> = conn
            .query(format!(
                "SELECT id FROM {} WHERE charid = {id}",
                db.t("character_corpses")
            ))
            .await
            .unwrap();
        assert!(corpses.is_empty(), "a GM leaves no corpse: {corpses:?}");
        let money: Vec<(i32, i32, i32, i32)> = conn
            .query(format!(
                "SELECT platinum, gold, silver, copper FROM {} WHERE id = {id}",
                db.t("character_currency")
            ))
            .await
            .unwrap();
        assert_eq!(money, [(5, 6, 7, 8)], "the coin stays with the GM");
        drop(client);
        task.abort();
    })
    .await;
}

/// The corpse row and the coin are in the database when the zone shuts down right after the
/// death, with the saves going through the write-behind queue.
#[tokio::test]
async fn a_player_corpse_with_the_coin_survives_a_shutdown_right_after_the_death() {
    let Some((id, name, account)) = character().await else {
        return;
    };
    let t = tables(id, account);
    let t: Vec<(&str, &str)> = t.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        seed_death(&db, id).await;
        let (task, mut world, port) = boot_with(&db, false).await;
        let client = die(&mut world, port, id, &name, account).await;
        drop(client);
        world.send(OP_SHUTDOWN_ALL, &[]).await;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(30), task).await;
        let mut conn = db.conn().await.unwrap();
        let corpses: Vec<(u32, u32, u32, u32)> = conn
            .query(format!(
                "SELECT platinum, gold, silver, copper FROM {} WHERE charid = {id}",
                db.t("character_corpses")
            ))
            .await
            .unwrap();
        assert_eq!(corpses, [(5, 6, 7, 8)], "the corpse row holds the coin");
        let money: Vec<(i32, i32, i32, i32)> = conn
            .query(format!(
                "SELECT platinum, gold, silver, copper FROM {} WHERE id = {id}",
                db.t("character_currency")
            ))
            .await
            .unwrap();
        assert_eq!(
            money,
            [(0, 0, 0, 0)],
            "the player's coin went to the corpse"
        );
    })
    .await;
}

#[tokio::test]
async fn die_to_an_npc_respawn_at_bind_and_loot_the_corpse() {
    let Some((id, name, account)) = character().await else {
        return;
    };
    let t = tables(id, account);
    let t: Vec<(&str, &str)> = t.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        seed_death(&db, id).await;
        die_and_loot(db, id, name, account).await;
    })
    .await;
}

async fn die_and_loot(db: Db, id: u32, name: String, account: u32) {
    let (task, mut world, port) = boot(&db).await;
    let (mut client, myself, others) = login(&mut world, port, id, &name, account).await;
    let npc = others
        .iter()
        .find(|(_, b)| b.starts_with(b"Corpse_Test_NPC"))
        .expect("the hostile NPC")
        .0;

    // fight it until it kills us
    client.send(ops::OP_TargetMouse, &npc.to_le_bytes());
    client.wait_for(ops::OP_MobHealth).await;
    client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
    let (_, death) = client.wait_for(ops::OP_Death).await;
    assert_eq!(&death[..4], &myself.to_le_bytes(), "the player died");
    client.wait_for(ops::OP_ZonePlayerToBind).await;

    // the corpse row, with the coin and every possession (a bag with its content)
    let mut conn = db.conn().await.unwrap();
    type CorpseRow = (u32, u32, u32, u32, u32, u32, u32, i8);
    let corpses: Vec<CorpseRow> = conn
        .query(format!(
            "SELECT id, charid, exp, platinum, gold, silver, copper, is_buried FROM {} WHERE charid = {id}",
            db.t("character_corpses")
        ))
        .await
        .unwrap();
    assert_eq!(corpses.len(), 1, "one corpse row: {corpses:?}");
    let (corpse_db, _, rez_exp, p, g, s, c, buried) = corpses[0];
    assert_eq!(
        (p, g, s, c, buried),
        (5, 6, 7, 8, 0),
        "the coin is on the corpse"
    );
    assert_eq!(
        rez_exp, LOSS,
        "the experience lost is what a rez gives back"
    );
    let inner_slot = InventoryProfile::calc_slot_id2(24, 0) as u32;
    let items: Vec<(u32, u32)> = conn
        .query(format!(
            "SELECT equip_slot, item_id FROM {} WHERE corpse_id = {corpse_db} ORDER BY equip_slot",
            db.t("character_corpse_items")
        ))
        .await
        .unwrap();
    // (the inventory load puts an item that cannot be worn in 13 into the first free slot)
    assert_eq!(
        items,
        [(23, TOKEN), (24, BAG), (25, BLADE), (inner_slot, INNER)],
        "the corpse holds what the player carried"
    );
    // and the player has none of it
    let left: Vec<(i32, u32)> = conn
        .query(format!(
            "SELECT slot_id, item_id FROM {} WHERE character_id = {id}",
            db.t("inventory")
        ))
        .await
        .unwrap();
    assert!(left.is_empty(), "inventory rows left: {left:?}");
    let money: Vec<(i32, i32, i32, i32)> = conn
        .query(format!(
            "SELECT platinum, gold, silver, copper FROM {} WHERE id = {id}",
            db.t("character_currency")
        ))
        .await
        .unwrap();
    assert_eq!(money, [(0, 0, 0, 0)], "the player has no coin");
    let exp: Vec<u32> = conn
        .query(format!(
            "SELECT exp FROM {} WHERE id = {id}",
            db.t("character_data")
        ))
        .await
        .unwrap();
    assert_eq!(exp, [9_000_000 - LOSS], "the experience loss is saved");

    // the dead timer ends the session; the player zones back in at the bind point
    client.pump(6000).await;
    drop(client);
    let (mut client, myself2, others) = login(&mut world, port, id, &name, account).await;
    assert_ne!(myself2, myself);
    let (corpse, record) = others
        .iter()
        .find(|(_, b)| contains(b, b"'s corpse"))
        .expect("the corpse is shown to the player");
    assert_eq!(*corpse, myself, "the corpse took the id the player had");
    assert!(contains(
        record,
        name.trim_end_matches(char::is_numeric).as_bytes()
    ));

    // loot it: the coin, three items (the bag's content goes with the bag)
    client.send(ops::OP_LootRequest, &corpse.to_le_bytes());
    let (_, money) = client.wait_for(ops::OP_MoneyOnCorpse).await;
    assert_eq!(&money[..4], &[1, 0x42, 0xef, 0], "LootResponse::Normal");
    let coin: Vec<u32> = (0..4)
        .map(|i| u32::from_le_bytes(money[4 + i * 4..8 + i * 4].try_into().unwrap()))
        .collect();
    assert_eq!(coin, [5, 6, 7, 8]);
    let mut shown = vec![];
    for _ in 0..3 {
        let (_, item) = client.wait_for(ops::OP_ItemPacket).await;
        assert_eq!(&item[..4], &0x66u32.to_le_bytes(), "ItemPacketLoot");
        shown.push(item);
    }
    assert!(contains(&shown[0], b"Corpse Test Token"));
    assert!(contains(&shown[1], b"Corpse Test Bag"));
    assert!(contains(&shown[2], b"Corpse Test Blade"));
    client.wait_for(ops::OP_LootRequest).await;
    client.wait_for(ops::OP_MoneyOnCorpse).await;
    for slot in [23u32, 24, 25] {
        let take = rof2::LootingItem_Struct {
            lootee: *corpse,
            looter: myself2,
            slot_id: slot as u16,
            unknown10: 0,
            auto_loot: 1,
            unknown16: 0,
        };
        client.send(ops::OP_LootItem, eq_rof2::pod::bytes(&take));
        client.wait_for(ops::OP_LootItem).await;
        client.pump(60).await;
    }
    let mut got: Vec<u32> = conn
        .query(format!(
            "SELECT item_id FROM {} WHERE character_id = {id}",
            db.t("inventory")
        ))
        .await
        .unwrap();
    got.sort_unstable();
    assert_eq!(
        got,
        [BLADE, TOKEN, BAG, INNER],
        "the inventory is back, bag content too"
    );
    let money: Vec<(i32, i32, i32, i32)> = conn
        .query(format!(
            "SELECT platinum, gold, silver, copper FROM {} WHERE id = {id}",
            db.t("character_currency")
        ))
        .await
        .unwrap();
    assert_eq!(money, [(5, 6, 7, 8)], "the coin is back");
    let left: Vec<u32> = conn
        .query(format!(
            "SELECT item_id FROM {} WHERE corpse_id = {corpse_db}",
            db.t("character_corpse_items")
        ))
        .await
        .unwrap();
    assert!(
        left.is_empty(),
        "looted items leave the corpse rows: {left:?}"
    );

    // closing the empty corpse deletes it
    client.send(ops::OP_EndLootRequest, &corpse.to_le_bytes());
    client.wait_for(ops::OP_LootComplete).await;
    let (_, deleted) = client.wait_for(ops::OP_DeleteSpawn).await;
    assert_eq!(&deleted[..4], &corpse.to_le_bytes());
    let rows: Vec<u32> = conn
        .query(format!(
            "SELECT id FROM {} WHERE charid = {id}",
            db.t("character_corpses")
        ))
        .await
        .unwrap();
    assert!(rows.is_empty(), "the emptied corpse row is gone");
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn a_stored_corpse_loads_at_boot_and_decays_into_a_buried_row() {
    let Some((id, name, account)) = character().await else {
        return;
    };
    let t = tables(id, account);
    let t: Vec<(&str, &str)> = t.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        // a short decay time (the load adds nothing for a corpse that just died: 2 s)
        seed_common(&db, id, Some(3000)).await;
        let mut conn = db.conn().await.unwrap();
        conn.query_drop(format!(
            "INSERT INTO {} (id, charid, charname, zone_id, instance_id, x, y, z, heading, time_of_death, is_rezzed, is_buried, exp, size, level, race, gender, class, deity, texture, helm_texture, copper, silver, gold, platinum, rezzable, rez_time) VALUES (7001, 4000000, 'Zzcorpseowner', {ZONE_ID}, 0, 3, 4, 3, 0, NOW(), 0, 0, 1000, 6, 20, 1, 0, 1, 396, 255, 255, 1, 2, 3, 4, 1, 600000)",
            db.t("character_corpses")
        ))
        .await
        .unwrap();
        conn.query_drop(format!(
            "INSERT INTO {} (corpse_id, equip_slot, item_id, charges, aug_1, aug_2, aug_3, aug_4, aug_5, aug_6, attuned, custom_data, ornamenticon, ornamentidfile, ornament_hero_model) VALUES (7001, 13, {BLADE}, 0, 0, 0, 0, 0, 0, 0, 0, '', 0, 0, 0)",
            db.t("character_corpse_items")
        ))
        .await
        .unwrap();
        drop(conn);
        decay_run(db, id, name, account).await;
    })
    .await;
}

/// The items of a stored corpse cannot be read (here: a column is gone). The corpse is not made: made
/// without its items it would be an empty corpse, deleted with its stored items when its loot window
/// closes. Its rows stay as they are, for the next load.
#[tokio::test]
async fn a_stored_corpse_whose_items_cannot_be_read_is_left_alone() {
    let Some((id, name, account)) = character().await else {
        return;
    };
    let t = tables(id, account);
    let t: Vec<(&str, &str)> = t.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        seed_common(&db, id, Some(3000)).await;
        let mut conn = db.conn().await.unwrap();
        conn.query_drop(format!(
            "INSERT INTO {} (id, charid, charname, zone_id, instance_id, x, y, z, heading, time_of_death, is_rezzed, is_buried, exp, size, level, race, gender, class, deity, texture, helm_texture, copper, silver, gold, platinum, rezzable, rez_time) VALUES (7001, 4000000, 'Zzcorpseowner', {ZONE_ID}, 0, 3, 4, 3, 0, NOW(), 0, 0, 1000, 6, 20, 1, 0, 1, 396, 255, 255, 0, 0, 0, 0, 1, 600000)",
            db.t("character_corpses")
        ))
        .await
        .unwrap();
        conn.query_drop(format!(
            "INSERT INTO {} (corpse_id, equip_slot, item_id, charges, aug_1, aug_2, aug_3, aug_4, aug_5, aug_6, attuned, custom_data, ornamenticon, ornamentidfile, ornament_hero_model) VALUES (7001, 13, {BLADE}, 0, 0, 0, 0, 0, 0, 0, 0, '', 0, 0, 0)",
            db.t("character_corpse_items")
        ))
        .await
        .unwrap();
        conn.query_drop(format!(
            "ALTER TABLE {} DROP COLUMN attuned",
            db.t("character_corpse_items")
        ))
        .await
        .unwrap();
        drop(conn);
        let (task, mut world, port) = boot(&db).await;
        let (_client, _, others) = login(&mut world, port, id, &name, account).await;
        assert!(
            !others
                .iter()
                .any(|(_, b)| contains(b, b"Zzcorpseowner's corpse")),
            "the corpse was made without its items"
        );
        // longer than the 2 s decay of a corpse made without its age
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        let mut conn = db.conn().await.unwrap();
        let stored: Vec<(i8, i64)> = conn
            .query(format!(
                "SELECT c.is_buried, (SELECT COUNT(*) FROM {} i WHERE i.corpse_id = c.id) FROM {} c WHERE c.id = 7001",
                db.t("character_corpse_items"),
                db.t("character_corpses")
            ))
            .await
            .unwrap();
        assert_eq!(stored, [(0, 1)], "the corpse row and its item are as stored");
        task.abort();
        let _ = task.await;
    })
    .await;
}

async fn decay_run(db: Db, id: u32, name: String, account: u32) {
    let (task, mut world, port) = boot(&db).await;
    let (mut client, _, others) = login(&mut world, port, id, &name, account).await;
    let (corpse, record) = others
        .iter()
        .find(|(_, b)| contains(b, b"Zzcorpseowner's corpse"))
        .expect("the stored corpse is in the zone");
    let _ = record;
    // it decays: the corpse goes from the zone and the row is buried (Zone:EnableShadowrest)
    let (_, deleted) = client.wait_for(ops::OP_DeleteSpawn).await;
    assert_eq!(&deleted[..4], &corpse.to_le_bytes());
    let mut conn = db.conn().await.unwrap();
    let buried: Vec<i8> = conn
        .query(format!(
            "SELECT is_buried FROM {} WHERE id = 7001",
            db.t("character_corpses")
        ))
        .await
        .unwrap();
    assert_eq!(buried, [1], "the decayed corpse is buried, not deleted");
    task.abort();
    let _ = task.await;
}

// ---- in-memory tests

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::itest::{dead_db, test_zone_row};

fn add_client(s: &mut Server, name: &str, character_id: u32, at: [f32; 4]) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = name.as_bytes().to_vec();
    c.character_id = character_id;
    c.level = 20;
    c.position = at;
    s.entity.add_client(c)
}

fn ops_of(s: &Server, id: u16) -> Vec<eq_rof2::EmuOp> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .map(|&(op, _)| op)
        .collect()
}

fn owner_corpse(s: &mut Server, owner: &str, character_id: u32, at: [f32; 4]) -> u16 {
    use crate::death::Corpse;
    use crate::player_corpse::PlayerCorpseData;
    let corpse = Corpse {
        position: at,
        spawn: pod::zeroed(),
        decay: crate::timer::Timer::new(600_000),
        loot: crate::corpse::CorpseLoot::empty(20, 0),
        player: Some(PlayerCorpseData::for_test(character_id, owner.as_bytes())),
    };
    s.add_player_corpse(corpse, None)
}

#[tokio::test]
async fn consent_lets_a_second_player_drag_the_corpse_and_deny_takes_it_back() {
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    let owner = add_client(&mut s, "Owner", 1, [0.0; 4]);
    let friend = add_client(&mut s, "Friend", 2, [50.0, 50.0, 0.0, 0.0]);
    let stranger = add_client(&mut s, "Stranger", 3, [50.0, 50.0, 0.0, 0.0]);
    let corpse = owner_corpse(&mut s, "Owner", 1, [60.0, 60.0, 0.0, 0.0]);
    let name = {
        let c = &s.entity.corpses[&corpse];
        pod::cstr(&c.spawn.spawn.name)
    };
    assert_eq!(
        name,
        b"Owner's corpse"
            .iter()
            .copied()
            .chain(corpse.to_string().bytes())
            .collect::<Vec<u8>>()
    );
    let drag = |who: &[u8]| {
        let mut b = vec![0u8; 152];
        b[..who.len()].copy_from_slice(who);
        b
    };

    // nobody consented: the stranger cannot drag it
    s.handle_corpse_drag(stranger, &drag(&name)).await;
    assert!(s.entity.clients[&stranger].dragged_corpses.is_empty());
    assert_eq!(s.entity.corpses[&corpse].position[0], 60.0);

    // the owner consents Friend; the zone applies it (no world link here); the two second
    // throttle timer starts closed, as in the C++
    s.entity
        .clients
        .get_mut(&owner)
        .unwrap()
        .consent_throttle_timer
        .trigger();
    s.handle_consent(owner, b"Friend\0", false);
    assert!(ops_of(&s, owner).contains(&ops::OP_ConsentResponse));
    assert!(ops_of(&s, friend).contains(&ops::OP_ConsentResponse));
    // a second consent inside two seconds is refused
    s.handle_consent(owner, b"Stranger\0", false);
    // consenting yourself is refused
    s.entity
        .clients
        .get_mut(&owner)
        .unwrap()
        .consent_throttle_timer
        .trigger();
    s.handle_consent(owner, b"Owner\0", false);

    s.handle_corpse_drag(friend, &drag(&name)).await;
    assert_eq!(
        s.entity.clients[&friend].dragged_corpses,
        [(String::from_utf8(name.clone()).unwrap(), corpse)]
    );
    assert_eq!(
        &s.entity.corpses[&corpse].position[..2],
        &[50.0, 50.0],
        "summoned to Friend"
    );
    // the stranger is still refused, and someone else is dragging it
    s.handle_corpse_drag(stranger, &drag(&name)).await;
    assert!(s.entity.clients[&stranger].dragged_corpses.is_empty());

    // dropping it, then the owner denies Friend
    s.handle_corpse_drop(friend, &[0]);
    assert!(s.entity.clients[&friend].dragged_corpses.is_empty());
    s.entity
        .clients
        .get_mut(&owner)
        .unwrap()
        .consent_throttle_timer
        .trigger();
    s.handle_consent(owner, b"Friend\0", true);
    s.entity.clients.get_mut(&friend).unwrap().position = [90.0, 90.0, 0.0, 0.0];
    s.handle_corpse_drag(friend, &drag(&name)).await;
    assert!(
        s.entity.clients[&friend].dragged_corpses.is_empty(),
        "consent was denied"
    );

    // consent does not let anyone loot (only the owner may, as upstream)
    s.entity
        .clients
        .get_mut(&owner)
        .unwrap()
        .consent_throttle_timer
        .trigger();
    s.handle_consent(owner, b"Friend\0", false);
    s.entity.clients.get_mut(&friend).unwrap().position = [60.0, 60.0, 0.0, 0.0];
    s.entity.clients.get_mut(&friend).unwrap().outbox.clear();
    s.handle_loot_request(friend, &(corpse as u32).to_le_bytes())
        .await;
    assert_eq!(s.entity.corpses[&corpse].loot.being_looted_by, None);
    assert!(ops_of(&s, friend).contains(&ops::OP_MoneyOnCorpse));
}

#[tokio::test]
async fn hover_window_respawns_at_bind_and_a_rez_brings_the_player_back_to_the_corpse() {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_formulas::combat::DamageHitInfo;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.rules.set("Character:RespawnFromHover", "true");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Hoverer".to_vec();
    c.character_id = 9;
    c.level = 20;
    c.current_hp = 5;
    c.pp.exp = 5_000_000;
    c.pp.platinum = 7;
    c.pp.binds[0].zone_id = 2;
    c.pp.binds[0].x = 10.0;
    let old = s.entity.add_client(c);
    let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    npc.id = 2;
    s.entity.npcs.insert(2, npc);
    // the world's rez data for the test: spell 1 revives for 90%
    let mut spell = crate::spell_data::SpellData::from_row(Default::default(), 1);
    spell.formula.effect_id = [254; 12];
    spell.formula.effect_id[0] = 81;
    spell.formula.base_value[0] = 90;
    s.spells.insert_for_test(spell);

    for damage_done in [5, 1, 9, 1] {
        let hit = DamageHitInfo {
            damage_done,
            ..Default::default()
        };
        s.apply_melee_damage(2, old, &hit).await;
    }
    // the corpse has the player's old id; the player a new one
    let corpse = &s.entity.corpses[&old];
    assert!(corpse.player.is_some());
    assert_eq!(
        corpse.loot.coin.platinum, 0,
        "RespawnFromHover keeps the coin on the player"
    );
    let id = s.entity.by_name(b"Hoverer").unwrap();
    assert_ne!(id, old);
    let c = &s.entity.clients[&id];
    assert!(c.combat.dead && c.hover_timer.is_some());
    assert_eq!({ c.pp.exp }, 5_000_000 - LOSS);
    // a corpse can be targeted (upstream's GetMob finds corpses): the target of #castspell and rez aims
    s.handle_melee_target(id, ops::OP_TargetMouse, &u32::from(old).to_le_bytes());
    assert_eq!(s.entity.clients[&id].combat.target, Some(old));
    let sent = ops_of(&s, id);
    assert!(sent.contains(&ops::OP_RespawnWindow));
    assert!(
        !sent.contains(&ops::OP_ZonePlayerToBind),
        "no zoning while hovering"
    );

    // an offer to resurrect arrives (the rez spell effect calls cast_rezz); the player takes it
    let mut r: eq_rof2::structs::emu::Resurrect_Struct = eq_rof2::pod::zeroed();
    pod::strn0cpy(&mut r.your_name, b"Hoverer");
    pod::strn0cpy(&mut r.rezzer_name, b"Cleric");
    pod::strn0cpy(
        &mut r.corpse_name,
        &pod::cstr(&s.entity.corpses[&old].spawn.spawn.name),
    );
    r.spellid = 1;
    r.zone_id = 2;
    s.world_rezz_player(&crate::player_corpse::rezz_player_packet(
        0,
        LOSS,
        ops::OP_RezzRequest.0,
        &r,
    ));
    assert!(ops_of(&s, id).contains(&ops::OP_RezzRequest));
    assert_eq!(s.entity.clients[&id].pending_rezz_exp, LOSS as i32);
    // a second offer while one is pending is rejected
    s.world_rezz_player(&crate::player_corpse::rezz_player_packet(
        0,
        LOSS,
        ops::OP_RezzRequest.0,
        &r,
    ));

    // choose "Resurrect" in the window
    s.handle_respawn_window(id, &1u32.to_le_bytes()).await;
    let c = &s.entity.clients[&id];
    assert!(!c.combat.dead, "back among the living");
    assert!(ops_of(&s, id).contains(&ops::OP_ZonePlayerToBind));
    // ClearHover: the player gets its own spawn again and its buffs
    assert!(ops_of(&s, id).contains(&ops::OP_ZoneEntry));
    assert!(ops_of(&s, id).contains(&ops::OP_BuffCreate));
    // 90% of the lost experience came back (the C++ divides by 100 first)
    assert_eq!({ c.pp.exp }, 5_000_000 - LOSS + (LOSS / 100 * 90));
    assert!(ops_of(&s, id).contains(&ops::OP_RequestClientZoneChange));
    assert_eq!(s.entity.clients[&id].pending_rezz_exp, -1);
    // answering again is refused
    s.rezz_answer(id, 1, 1, 2, 0, [0.0; 3]).await;
}

#[tokio::test]
async fn hover_timer_runs_out_and_the_player_goes_to_the_bind_point() {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_formulas::combat::DamageHitInfo;
    use std::sync::Arc;

    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.rules.set("Character:RespawnFromHover", "true");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Hoverer".to_vec();
    c.level = 20;
    c.current_hp = 5;
    c.pp.exp = 5_000_000;
    c.pp.binds[0].zone_id = 2;
    let old = s.entity.add_client(c);
    let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
    npc.id = 2;
    s.entity.npcs.insert(2, npc);
    for damage_done in [5, 1, 9, 1] {
        let hit = DamageHitInfo {
            damage_done,
            ..Default::default()
        };
        s.apply_melee_damage(2, old, &hit).await;
    }
    let id = s.entity.by_name(b"Hoverer").unwrap();
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .hover_timer
        .as_mut()
        .unwrap()
        .trigger();
    assert!(s.client_process(id).await);
    // this test zone is not loaded, so the bind point (zone 2) is another zone: a zone change
    assert!(s.entity.clients[&id].hover_timer.is_none());
    assert!(ops_of(&s, id).contains(&ops::OP_RequestClientZoneChange));
}

fn rezz_answer_packet(corpse: &[u8], spell: u32, zone: u16, at: [f32; 3]) -> Vec<u8> {
    let mut r: eq_rof2::structs::emu::Resurrect_Struct = eq_rof2::pod::zeroed();
    pod::strn0cpy(&mut r.corpse_name, corpse);
    r.action = 1;
    r.spellid = spell;
    r.zone_id = zone;
    (r.x, r.y, r.z) = (at[0], at[1], at[2]);
    eq_rof2::pod::to_vec(&r)
}

/// F-REZ-1: an OP_RezzAnswer with no offer pending neither moves the player nor touches the
/// corpse its packet names.
#[tokio::test]
async fn an_unsolicited_rezz_answer_changes_nothing() {
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    let victim = add_client(&mut s, "Victim", 1, [0.0; 4]);
    let hostile = add_client(&mut s, "Hostile", 2, [10.0, 10.0, 0.0, 0.0]);
    let corpse = owner_corpse(&mut s, "Victim", 1, [60.0, 60.0, 0.0, 0.0]);
    let _ = victim;
    s.entity
        .corpses
        .get_mut(&corpse)
        .unwrap()
        .player
        .as_mut()
        .unwrap()
        .rezzed_exp = 1000;
    let name = pod::cstr(&s.entity.corpses[&corpse].spawn.spawn.name);
    s.handle_rezz_answer(hostile, &rezz_answer_packet(&name, 1, 99, [5.0, 6.0, 7.0]))
        .await;
    assert!(
        !ops_of(&s, hostile).contains(&ops::OP_RequestClientZoneChange),
        "no teleport without an offer"
    );
    let p = s.entity.corpses[&corpse].player.as_ref().unwrap();
    assert!(
        !p.rezzed && p.rezzed_exp == 1000,
        "the named corpse is untouched"
    );
}

/// F-REZ-1: with an offer pending the answer takes the offered place, not the packet's.
#[tokio::test]
async fn a_rezz_answer_uses_the_offered_place_not_the_packets() {
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    let me = add_client(&mut s, "Dead", 1, [0.0; 4]);
    let mut r: eq_rof2::structs::emu::Resurrect_Struct = eq_rof2::pod::zeroed();
    pod::strn0cpy(&mut r.your_name, b"Dead");
    pod::strn0cpy(&mut r.rezzer_name, b"Cleric");
    pod::strn0cpy(&mut r.corpse_name, b"Dead's corpse9");
    r.spellid = 1;
    r.zone_id = 2;
    (r.x, r.y, r.z) = (11.0, 22.0, 33.0);
    s.world_rezz_player(&crate::player_corpse::rezz_player_packet(
        77,
        0,
        ops::OP_RezzRequest.0,
        &r,
    ));
    assert_eq!(s.entity.clients[&me].pending_rezz_corpse_db_id, 77);
    s.handle_rezz_answer(
        me,
        &rezz_answer_packet(b"Other's corpse1", 5, 99, [1.0, 2.0, 3.0]),
    )
    .await;
    let sent = &s.entity.clients[&me].outbox;
    let (_, b) = sent
        .iter()
        .find(|(op, _)| *op == ops::OP_RequestClientZoneChange)
        .expect("the accepted rez moves the player");
    assert_eq!(u16::from_le_bytes([b[0], b[1]]), 2, "the offered zone");
    let y = f32::from_le_bytes(b[4..8].try_into().unwrap());
    assert_eq!(y, 22.0, "the offered position");
}

/// F-WB-1: a corpse row is written only after the owner's queued character saves are done.
#[tokio::test(flavor = "current_thread")]
async fn the_corpse_save_waits_for_the_owners_queued_saves() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.writer = crate::writer::DbWriter::new(Db::none());
    let _owner = add_client(&mut s, "Owner", 1, [0.0; 4]);
    let corpse = owner_corpse(&mut s, "Owner", 1, [60.0, 60.0, 0.0, 0.0]);
    s.entity
        .corpses
        .get_mut(&corpse)
        .unwrap()
        .player
        .as_mut()
        .unwrap()
        .changed = true;
    let done = Arc::new(AtomicBool::new(false));
    let d = done.clone();
    s.writer
        .submit(1, move |_| {
            let d = d.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                d.store(true, Ordering::SeqCst);
            }
        })
        .await;
    s.save_player_corpse(corpse).await;
    assert!(
        done.load(Ordering::SeqCst),
        "the queued character save finished before the corpse was written"
    );
}

/// Live 2026-12-03: a dead player's corpse took the old entity id, the loop that still held that
/// id destroyed "the client" and took the corpse with it. Removing a client (or an NPC) never
/// removes a corpse that has the id.
#[tokio::test]
async fn removing_the_owner_or_a_stale_id_keeps_the_corpse() {
    let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
    let owner = add_client(&mut s, "Owner", 1, [0.0; 4]);
    let old = owner;
    let new = s.entity.rekey_client(old).unwrap();
    let mut corpse = owner_corpse(&mut s, "Owner", 1, [0.0; 4]);
    let c = s.entity.corpses.remove(&corpse).unwrap();
    s.entity.release_id(corpse);
    corpse = s.add_player_corpse(c, Some(old));
    assert_eq!(corpse, old);
    // the stale id of a process_clients snapshot, an NPC removal of the same id
    s.client_destroy(old).await;
    s.remove_npc(old);
    assert!(s.entity.corpses.contains_key(&old), "the corpse stays");
    assert!(s.entity.clients.contains_key(&new));
    // the owner leaves (zone, camp, disconnect)
    s.client_destroy(new).await;
    assert!(s.entity.clients.is_empty());
    assert!(s.entity.corpses.contains_key(&old), "the corpse stays");
    // and the zone's client loop skips an id that is gone
    s.process_clients().await;
    assert!(s.entity.corpses.contains_key(&old));
}

async fn sql(db: &Db, q: String) {
    db.conn().await.unwrap().query_drop(q).await.unwrap();
}

async fn number(db: &Db, q: String) -> i64 {
    let mut c = db.conn().await.unwrap();
    c.query_first(q).await.unwrap().unwrap_or(0)
}

/// A corpse write that fails changes nothing: the death save is all or nothing, a corpse row that
/// could not be deleted is written over, and a corpse whose row could not be unburied, moved or
/// marked as resurrected is not handed out.
#[tokio::test]
async fn a_failed_corpse_write_neither_loses_nor_duplicates() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        let cid = s.entity.clients[&c].character_id;
        let (corpses, items) = (db.t("character_corpses"), db.t("character_corpse_items"));
        let (inv, money) = (db.t("inventory"), db.t("character_currency"));
        sql(
            &db,
            format!("INSERT INTO {money} (id, platinum) VALUES ({cid}, 7)"),
        )
        .await;
        sql(
            &db,
            format!("INSERT INTO {inv} (character_id, slot_id, item_id) VALUES ({cid}, 23, 1001)"),
        )
        .await;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.items.inv.put_item(23, inst);
            cl.pp.platinum = 0;
        }
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        s.entity
            .corpses
            .get_mut(&id)
            .unwrap()
            .player
            .as_mut()
            .unwrap()
            .changed = true;
        let platinum = format!("SELECT platinum FROM {money} WHERE id = {cid}");
        let held = format!("SELECT COUNT(*) FROM {inv} WHERE character_id = {cid}");

        // ---- the death save: the items' insert fails
        sql(
            &db,
            format!("ALTER TABLE {items} RENAME COLUMN attuned TO gone"),
        )
        .await;
        s.save_player_corpse(id).await;
        assert_eq!(
            number(&db, format!("SELECT COUNT(*) FROM {corpses}")).await,
            0
        );
        assert_eq!(
            number(&db, held.clone()).await,
            1,
            "the item stays in the inventory"
        );
        assert_eq!(number(&db, platinum.clone()).await, 7, "the coin stays");
        sql(
            &db,
            format!("ALTER TABLE {items} RENAME COLUMN gone TO attuned"),
        )
        .await;
        s.save_player_corpse(id).await;
        assert_eq!(
            number(&db, format!("SELECT COUNT(*) FROM {items}")).await,
            1
        );
        assert_eq!(number(&db, held).await, 0);
        assert_eq!(number(&db, platinum).await, 0);
        let db_id = s.entity.corpses[&id].player.as_ref().unwrap().db_id;
        assert_ne!(db_id, 0);

        // ---- the row cannot be deleted: it keeps its id, so the depop's save writes it
        sql(
            &db,
            format!("ALTER TABLE {corpses} RENAME COLUMN id TO gone"),
        )
        .await;
        s.delete_player_corpse(id).await;
        let p = s.entity.corpses[&id].player.as_ref().unwrap();
        assert!(p.db_id == db_id && p.changed);
        // an emptied one stays up to be deleted later: depopped, its row brings it back
        let l = &mut s.entity.corpses.get_mut(&id).unwrap().loot;
        (l.items, l.coin, l.depop) = (vec![], Default::default(), false);
        s.delete_player_corpse(id).await;
        assert!(!s.entity.corpses[&id].loot.depop, "kept");
        sql(
            &db,
            format!("ALTER TABLE {corpses} RENAME COLUMN gone TO id"),
        )
        .await;

        // ---- a buried corpse whose row stays buried is not put up
        s.entity.corpses.clear();
        sql(&db, format!("UPDATE {corpses} SET is_buried = 1")).await;
        sql(
            &db,
            format!("ALTER TABLE {corpses} ADD CONSTRAINT zz_buried CHECK (is_buried = 1)"),
        )
        .await;
        s.quest_summon_buried_corpse(cid, [0.0; 4]).await;
        assert!(s.entity.corpses.is_empty(), "unburied");
        // nor one whose row cannot be moved here
        assert_eq!(s.summon_all_corpses(c, [0.0; 4]).await, 0);
        assert!(s.entity.corpses.is_empty(), "summoned");
    })
    .await;
}

/// A death save that failed is not replayed over what the player has done since, the corpse cannot
/// be looted before it is written, a commit whose reply was lost is not inserted twice, and a
/// corpse whose move to the graveyard fails stays.
#[tokio::test]
async fn a_late_corpse_save_takes_nothing_new() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
        ("graveyard", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        let (corpses, items) = (db.t("character_corpses"), db.t("character_corpse_items"));
        let inv = db.t("inventory");
        let item = |id: u32| {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            crate::item_instance::ItemInstance::new(
                std::sync::Arc::new(d),
                1,
                &mut crate::item_instance::Serials::default(),
            )
        };
        sql(
            &db,
            format!("INSERT INTO {inv} (character_id, slot_id, item_id) VALUES (9, 23, 1001)"),
        )
        .await;
        {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.items.inv.put_item(23, item(1001));
        }
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);

        // the death cannot be written: no loot
        sql(
            &db,
            format!("ALTER TABLE {items} RENAME COLUMN attuned TO gone"),
        )
        .await;
        s.save_player_corpse(id).await;
        s.handle_loot_request(c, &u32::from(id).to_le_bytes()).await;
        assert!(s.entity.corpses[&id].loot.being_looted_by.is_none());
        assert_eq!(s.entity.corpses[&id].loot.items.len(), 1);

        // the player has put something else into the slot since
        s.cl(c).unwrap().items.inv.put_item(23, item(1002));
        sql(
            &db,
            format!("UPDATE {inv} SET item_id = 1002 WHERE character_id = 9"),
        )
        .await;
        sql(
            &db,
            format!("ALTER TABLE {items} RENAME COLUMN gone TO attuned"),
        )
        .await;
        s.save_player_corpse(id).await;
        let slot = format!("SELECT item_id FROM {inv} WHERE character_id = 9 AND slot_id = 23");
        assert_eq!(number(&db, slot).await, 1002, "the new item stays");
        let count = format!("SELECT COUNT(*) FROM {corpses}");
        assert_eq!(number(&db, count.clone()).await, 1);
        let db_id = s.entity.corpses[&id].player.as_ref().unwrap().db_id;

        // the commit went through and its reply was lost: the next save finds the row
        {
            let p = s
                .entity
                .corpses
                .get_mut(&id)
                .unwrap()
                .player
                .as_mut()
                .unwrap();
            (p.db_id, p.save_failed, p.changed) = (0, true, true);
        }
        s.save_player_corpse(id).await;
        assert_eq!(number(&db, count).await, 1, "not inserted twice");
        assert_eq!(s.entity.corpses[&id].player.as_ref().unwrap().db_id, db_id);

        // the move to the graveyard fails: the corpse stays where its row says it is
        let graveyard = db.t("graveyard");
        sql(
            &db,
            format!("INSERT INTO {graveyard} (id, zone_id) VALUES (1, 4)"),
        )
        .await;
        sql(
            &db,
            format!("ALTER TABLE {corpses} ADD CONSTRAINT zz_stay CHECK (zone_id <> 4)"),
        )
        .await;
        s.zone.as_mut().unwrap().graveyard_id = 1.0;
        assert_eq!(s.move_player_corpses_to_graveyard(false).await, 0);
        assert!(s.entity.corpses.contains_key(&id));
    })
    .await;
}

/// A resurrection whose corpse cannot be marked gives nothing and leaves the corpse its
/// experience, from the answer to a cast and from the hover window.
#[tokio::test]
async fn a_rez_that_cannot_be_marked_gives_nothing() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [("character_corpses", "")];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        let mut spell = crate::spell_data::SpellData::from_row(Default::default(), 1);
        spell.formula.effect_id = [254; 12];
        spell.formula.effect_id[0] = 81;
        spell.formula.base_value[0] = 90;
        s.spells.insert_for_test(spell);
        let corpse = s
            .make_player_corpse(c, 90, 1000, 0)
            .await
            .expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        s.save_player_corpse(id).await;
        let db_id = s.entity.corpses[&id].player.as_ref().unwrap().db_id;
        assert_ne!(db_id, 0);
        let name = String::from_utf8_lossy(&pod::cstr(&s.entity.corpses[&id].spawn.spawn.name))
            .into_owned();
        let corpses = db.t("character_corpses");
        sql(
            &db,
            format!("ALTER TABLE {corpses} ADD CONSTRAINT zz_rez CHECK (is_rezzed = 0)"),
        )
        .await;
        let offer = |s: &mut Server| {
            let cl = s.cl(c).unwrap();
            cl.pending_rezz_exp = 1000;
            cl.pending_rezz_spell_id = 1;
            cl.pending_rezz_corpse_db_id = db_id;
            cl.pending_rezz_corpse_name = name.clone();
        };
        let kept = |s: &Server| {
            let p = s.entity.corpses[&id].player.as_ref().unwrap();
            assert_eq!(
                ({ s.entity.clients[&c].pp.exp }, p.rezzed_exp, p.rezzed),
                (0, 1000, false)
            );
        };
        s.cl(c).unwrap().pp.exp = 0;

        offer(&mut s);
        s.handle_rezz_answer(c, &rezz_answer_packet(name.as_bytes(), 1, 2, [0.0; 3]))
            .await;
        kept(&s);

        // the hover window's "Resurrect"
        offer(&mut s);
        s.cl(c).unwrap().combat.dead = true;
        s.handle_respawn_window(c, &1u32.to_le_bytes()).await;
        kept(&s);
        let cl = &s.entity.clients[&c];
        assert!(cl.combat.dead, "still hovering");
        assert!(cl.hover_timer.is_some(), "the way to the bind point");
        assert!(ops_of(&s, c).contains(&ops::OP_RespawnWindow));
    })
    .await;
}

/// A death written late for an owner who has gone: not while they are online elsewhere, and only
/// what their rows still hold as the death left it goes into the corpse.
#[tokio::test]
async fn a_late_death_save_for_an_owner_who_left_takes_only_what_is_still_there() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        let (corpses, items) = (db.t("character_corpses"), db.t("character_corpse_items"));
        let (inv, money) = (db.t("inventory"), db.t("character_currency"));
        sql(&db, format!("INSERT INTO {money} (id, platinum) VALUES (9, 7)")).await;
        sql(&db, format!("INSERT INTO {inv} (character_id, slot_id, item_id) VALUES (9, 23, 1001), (9, 24, 1002)")).await;
        {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.pp.platinum = 7;
            for (slot, item) in [(23, 1001), (24, 1002)] {
                let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                d.ID = item;
                cl.items.inv.put_item(
                    slot,
                    crate::item_instance::ItemInstance::new(
                        std::sync::Arc::new(d),
                        1,
                        &mut crate::item_instance::Serials::default(),
                    ),
                );
            }
        }
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        sql(&db, format!("ALTER TABLE {items} RENAME COLUMN attuned TO gone")).await;
        s.save_player_corpse(id).await;
        sql(&db, format!("ALTER TABLE {items} RENAME COLUMN gone TO attuned")).await;

        // the owner leaves; in another zone one of the items has moved
        s.remove_entity(c, None);
        sql(&db, format!("UPDATE {inv} SET slot_id = 30 WHERE character_id = 9 AND item_id = 1001")).await;
        let count = format!("SELECT COUNT(*) FROM {corpses}");
        s.save_player_corpse(id).await;
        assert_eq!(number(&db, count.clone()).await, 0, "the owner is online elsewhere");

        s.entity.corpses.get_mut(&id).unwrap().player.as_mut().unwrap().owner_online = false;
        s.save_player_corpse(id).await;
        assert_eq!(number(&db, count).await, 1);
        let held = format!("SELECT COUNT(*) FROM {inv} WHERE character_id = 9 AND item_id = 1001");
        assert_eq!(number(&db, held).await, 1, "the moved item stays with its owner");
        let taken = format!("SELECT SUM(item_id) FROM {items}");
        assert_eq!(number(&db, format!("SELECT CAST(({taken}) AS SIGNED)")).await, 1002);
        let left: Vec<u32> = s.entity.corpses[&id].loot.items.iter().map(|i| i.item_id).collect();
        assert_eq!(left, [1002]);
        // the coin was never taken off the stored purse: taken now, and in the corpse once
        assert_eq!(number(&db, format!("SELECT platinum FROM {money} WHERE id = 9")).await, 0);
        assert_eq!(number(&db, format!("SELECT platinum FROM {corpses}")).await, 7);
    })
    .await;
}

/// A corpse still unsaved is written by a loot request only once that request may loot it, and at
/// most once a second.
#[tokio::test]
async fn a_loot_request_saves_an_unsaved_corpse_only_when_it_may_loot_it() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        s.cl(c).unwrap().items.loaded = true;
        let (corpses, items) = (db.t("character_corpses"), db.t("character_corpse_items"));
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        let request = (id as u32).to_le_bytes();
        let broken = format!("ALTER TABLE {corpses} RENAME COLUMN charname TO gone");
        let mended = format!("ALTER TABLE {corpses} RENAME COLUMN gone TO charname");
        sql(&db, broken.clone()).await;
        s.save_player_corpse(id).await;
        sql(&db, mended.clone()).await;
        let count = format!("SELECT COUNT(*) FROM {corpses}");
        let _ = items;

        // too far to loot: nothing is written for them
        let near = s.entity.clients[&c].position;
        s.cl(c).unwrap().position[0] += 1000.0;
        s.handle_loot_request(c, &request).await;
        assert_eq!(number(&db, count.clone()).await, 0, "too far");

        s.cl(c).unwrap().position = near;
        sql(&db, broken).await;
        s.handle_loot_request(c, &request).await;
        sql(&db, mended).await;
        s.handle_loot_request(c, &request).await;
        assert_eq!(number(&db, count.clone()).await, 0, "one try a second");
        assert_eq!(s.entity.corpses[&id].loot.being_looted_by, None);

        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        s.handle_loot_request(c, &request).await;
        assert_eq!(number(&db, count).await, 1);
        assert_eq!(s.entity.corpses[&id].loot.being_looted_by, Some(c));
    })
    .await;
}

/// Coin the owner has spent some of since the death is not in the purse to take: the late corpse
/// gets none, whether they are gone or here in another session.
#[tokio::test]
async fn a_late_death_save_gets_no_coin_from_a_purse_that_changed() {
    if db_pool().await.is_none() {
        return;
    }
    for here in [false, true] {
        let t = [
            ("character_corpses", ""),
            ("character_corpse_items", ""),
            ("character_currency", ""),
            ("inventory", ""),
        ];
        with_scratch_at(Scratch("zz_"), &t, move |db| async move {
            let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.cl(c).unwrap().character_id = 9;
            s.cl(c).unwrap().items.loaded = true;
            s.cl(c).unwrap().pp.platinum = 7;
            let (corpses, money) = (db.t("character_corpses"), db.t("character_currency"));
            sql(
                &db,
                format!("INSERT INTO {money} (id, platinum) VALUES (9, 7)"),
            )
            .await;
            let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
            let id = s.add_player_corpse(corpse, None);
            sql(
                &db,
                format!("ALTER TABLE {corpses} RENAME COLUMN charname TO gone"),
            )
            .await;
            s.save_player_corpse(id).await;
            sql(
                &db,
                format!("ALTER TABLE {corpses} RENAME COLUMN gone TO charname"),
            )
            .await;

            // loaded again, or away: 4 of the 7 platinum are spent
            sql(&db, format!("UPDATE {money} SET platinum = 3 WHERE id = 9")).await;
            if here {
                let cl = s.cl(c).unwrap();
                cl.death_stamp = 0;
                cl.pp.platinum = 3;
            } else {
                s.remove_entity(c, None);
                s.entity
                    .corpses
                    .get_mut(&id)
                    .unwrap()
                    .player
                    .as_mut()
                    .unwrap()
                    .owner_online = false;
            }
            s.save_player_corpse(id).await;
            let stored = format!("SELECT platinum FROM {money} WHERE id = 9");
            assert_eq!(number(&db, stored).await, 3);
            assert_eq!(
                number(&db, format!("SELECT platinum FROM {corpses}")).await,
                0,
                "here: {here}"
            );
            assert!(s.entity.corpses[&id].loot.coin.is_empty());
        })
        .await;
    }
}

/// An owner here in another session keeps the coin until the late corpse is written.
#[tokio::test]
async fn a_late_death_save_takes_the_coin_only_when_it_is_written() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        s.cl(c).unwrap().items.loaded = true;
        s.cl(c).unwrap().pp.platinum = 7;
        let (corpses, money) = (db.t("character_corpses"), db.t("character_currency"));
        sql(
            &db,
            format!("INSERT INTO {money} (id, platinum) VALUES (9, 7)"),
        )
        .await;
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        sql(
            &db,
            format!("ALTER TABLE {corpses} RENAME COLUMN charname TO gone"),
        )
        .await;
        s.save_player_corpse(id).await;
        // loaded again from the rows the death never reached
        let cl = s.cl(c).unwrap();
        cl.death_stamp = 0;
        cl.pp.platinum = 7;
        s.save_player_corpse(id).await;
        assert_eq!(
            { s.entity.clients[&c].pp.platinum },
            7,
            "nothing written yet"
        );
        sql(
            &db,
            format!("ALTER TABLE {corpses} RENAME COLUMN gone TO charname"),
        )
        .await;
        s.save_player_corpse(id).await;
        assert_eq!({ s.entity.clients[&c].pp.platinum }, 0);
        let stored = format!("SELECT platinum FROM {money} WHERE id = 9");
        assert_eq!(number(&db, stored).await, 0);
        assert_eq!(
            number(&db, format!("SELECT platinum FROM {corpses}")).await,
            7
        );
    })
    .await;
}

/// The death's transaction stops at its first failed statement: after a deadlock the server has
/// rolled back, and what followed would be committed a statement at a time. A deadlock is tried
/// again whole; another failure leaves no corpse.
#[tokio::test]
async fn a_failed_death_write_stops_the_transaction_there() {
    if db_pool().await.is_none() {
        return;
    }
    let t = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_currency", ""),
        ("inventory", ""),
    ];
    with_scratch_at(Scratch("zz_"), &t, move |db| async move {
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        s.db = db.clone();
        s.cl(c).unwrap().character_id = 9;
        let (corpses, inv) = (db.t("character_corpses"), db.t("inventory"));
        let money = db.t("character_currency");
        sql(
            &db,
            format!("INSERT INTO {money} (id, platinum) VALUES (9, 7)"),
        )
        .await;
        sql(
            &db,
            format!("INSERT INTO {inv} (character_id, slot_id, item_id) VALUES (9, 23, 1001)"),
        )
        .await;
        {
            let cl = s.cl(c).unwrap();
            cl.items.loaded = true;
            cl.pp.platinum = 7;
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 1001;
            cl.items.inv.put_item(
                23,
                crate::item_instance::ItemInstance::new(
                    std::sync::Arc::new(d),
                    1,
                    &mut crate::item_instance::Serials::default(),
                ),
            );
        }
        let corpse = s.make_player_corpse(c, 90, 0, 0).await.expect("a corpse");
        let id = s.add_player_corpse(corpse, None);
        let count = format!("SELECT COUNT(*) FROM {corpses}");
        let held = format!("SELECT COUNT(*) FROM {inv} WHERE character_id = 9");
        let trigger = format!("{}zz_death", db.t(""));
        let fail = |when: &str| {
            format!(
                "CREATE OR REPLACE TRIGGER {trigger} BEFORE DELETE ON {inv} FOR EACH ROW {when}"
            )
        };

        // the death's first write fails for good: nothing after it runs
        sql(&db, fail("SIGNAL SQLSTATE '45000'")).await;
        s.save_player_corpse(id).await;
        assert_eq!(number(&db, count.clone()).await, 0, "no corpse");
        assert_eq!(number(&db, held.clone()).await, 1);
        assert_eq!(
            number(&db, format!("SELECT platinum FROM {money}")).await,
            7
        );

        // a deadlock the first time (a sequence does not roll back): the whole is tried again
        let seq = format!("{}zz_seq", db.t(""));
        sql(&db, format!("CREATE OR REPLACE SEQUENCE {seq}")).await;
        sql(
            &db,
            fail(&format!(
                "IF NEXTVAL({seq}) = 1 THEN SIGNAL SQLSTATE '40001' SET MYSQL_ERRNO = 1213; END IF"
            )),
        )
        .await;
        s.save_player_corpse(id).await;
        sql(&db, format!("DROP SEQUENCE {seq}")).await;
        assert_eq!(number(&db, count).await, 1);
        assert_eq!(number(&db, held).await, 0);
        assert_eq!(
            number(&db, format!("SELECT platinum FROM {money}")).await,
            0
        );
    })
    .await;
}
