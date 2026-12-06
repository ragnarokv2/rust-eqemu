//! A fake RoF2 client starts auto-attack, defeats an NPC and receives saved solo XP.

use eq_formulas::mob::skill;
use eq_rof2::ops;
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

#[tokio::test]
async fn auto_attack_kills_npc_and_saves_solo_xp() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping combat integration");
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
            skill::OFFENSE,
            skill::HAND_TO_HAND
        ),
        format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit) VALUES (1, 'Combat_Test_NPC', 1, 1, 1, 9, 1, 1, 20, 10000, 1, 0, 1, 1)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Combat test group')"),
        format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, 1, 100)"),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6, 3, 60, 0)"
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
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
    assert!(npc_spawn.starts_with(b"Combat_Test_NPC"));
    let spawn_id = |b: &[u8]| {
        let off = b.iter().position(|&c| c == 0).unwrap() + 1;
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    };
    let myself = spawn_id(&self_spawn);
    let target = spawn_id(&npc_spawn);
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);

    client.send(ops::OP_TargetMouse, &target.to_le_bytes());
    let (_, health) = client.wait_for(ops::OP_MobHealth).await;
    assert_eq!(health, [target as u8, (target >> 8) as u8, 100]);
    client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
    // the NPC hits for 1 every 2 s: in 30 s that is 15, below the 25 hit points of a level 1 client, so the
    // client cannot die before the NPC whatever the dice say (before, 1-2 every 0.8 s killed it now and then)
    let start = std::time::Instant::now();
    let mut swung = false;
    let mut retaliated = false;
    let mut hp_fell = false;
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
        if op == ops::OP_HPUpdate {
            let spawn = u16::from_le_bytes(packet[..2].try_into().unwrap());
            let hp = u32::from_le_bytes(packet[2..6].try_into().unwrap());
            hp_fell |= u32::from(spawn) == myself && hp < 200;
        } else {
            let hit =
                eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(&packet).unwrap();
            let (source, defender) = (u32::from(hit.source), u32::from(hit.target));
            if (source, defender) == (myself, target) {
                swung = true;
            }
            if (source, defender) == (target, myself) && hit.damage > 0 {
                assert!(swung, "neutral NPC attacked before the client swung");
                retaliated = true;
            }
        }
    };
    assert!(
        retaliated,
        "NPC did not send positive OP_Damage to the client"
    );
    assert!(hp_fell, "client current HP did not decrease");
    let ctx = format!("target {target}, myself {myself}, death {death:?}");
    assert_eq!(&death[..4], &target.to_le_bytes(), "victim: {ctx}");
    assert_eq!(&death[4..8], &myself.to_le_bytes(), "killer: {ctx}");
    assert_eq!(&death[8..12], &target.to_le_bytes(), "corpse: {ctx}");
    client.wait_for(ops::OP_ExpUpdate).await;
    client.wait_for(ops::OP_MobRename).await;
    client.send(ops::OP_AutoAttack, &[0, 0, 0, 0]);

    let mut conn = db.conn().await.unwrap();
    let xp: Option<u32> = conn
        .query_first(format!(
            "SELECT exp FROM {} WHERE id = {id}",
            db.t("character_data")
        ))
        .await
        .unwrap();
    assert!(xp.unwrap_or_default() > 100);
    let respawn: Option<u32> = conn
        .query_first(format!(
            "SELECT duration FROM {} WHERE id = 1",
            db.t("respawn_times")
        ))
        .await
        .unwrap();
    assert_eq!(respawn, Some(60));
    task.abort();
    let _ = task.await;
}
