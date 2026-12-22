//! Integration test for player groups:
//! two fake RoF2 clients in one zone:
//! invite, accept, /gsay heard by both, kill an NPC and both get split XP, disband.
//! Tests write only to zz_<pid>_ scratch tables; loopback binds only.

use std::time::{Duration, Instant};

use eq_formulas::mob::skill;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::chat::CHAN_GROUP;
use crate::db::Db;
use crate::itest::{
    BOOT_TABLES, FakeWorld, Scratch, db_pool, seed_test_characters, server, test_character,
    with_scratch_at,
};
use crate::itest_client::FakeClient;
use crate::pod::{self, strcpy};
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};
use eq_rof2::structs::rof2::{GroupFollow_Struct, GroupGeneric_Struct, GroupInvite_Struct};

const ZONE_ID: u32 = 2;

#[tokio::test]
async fn player_groups_invite_accept_chat_split_xp_and_disband() {
    let Some(pool) = db_pool().await else { return };
    pool.disconnect().await.ok();
    // two characters made for this test, not the first two of the real database
    let chars = [test_character(0), test_character(1)];

    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", ""),
        ("account", ""),
        ("guild_members", ""),
        ("character_bind", ""),
        ("character_buffs", ""),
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
        ("group_id", ""),
        ("group_leaders", ""),
    ]);

    let names = [chars[0].1.clone(), chars[1].1.clone()];
    let cids = [chars[0].0, chars[1].0];
    let aids = [chars[0].2, chars[1].2];

    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed_test_characters(&db, 2).await;
        seed(&db, cids).await;
        run(db, names, cids, aids).await;
    })
    .await;
}

async fn seed(db: &Db, cids: [u32; 2]) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let zone = db.t("zone");
    let spawn = db.t("spawn2");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let npc = db.t("npc_types");
    let skills = db.t("character_skills");
    let rules = db.t("rule_values");

    let ids = format!("{},{}", cids[0], cids[1]);
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 200, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id IN ({ids})"
        ),
        format!(
            "REPLACE INTO {rules} (ruleset_id, rule_name, rule_value) VALUES (1, 'Aggro:ClientAggroCheckIdleInterval', '100')"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({}, {}, 100), ({}, {}, 45), ({}, {}, 100), ({}, {}, 45)",
            cids[0],
            skill::OFFENSE,
            cids[0],
            skill::HAND_TO_HAND,
            cids[1],
            skill::OFFENSE,
            cids[1],
            skill::HAND_TO_HAND
        ),
        format!(
            // one swing in 10 s: at 0.8 s it killed the level 1 player before its hits landed, about once in 40 runs
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit) VALUES (1, 'Combat_Test_NPC', 1, 1, 1, 9, 1, 2, 100, 10000, 1, 0, 1, 1)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Combat test group')"),
        format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, 1, 100)"),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 2.5, 3, 60, 0)"
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

async fn run(db: Db, names: [String; 2], cids: [u32; 2], aids: [u32; 2]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    zone.rules.set("Combat:UseRevampHandToHand", "false");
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

    // Connect Client A
    let mut client_a = FakeClient::connect(port).await;
    client_a.zone_entry(names[0].as_bytes());
    let (_, self_spawn_a) = client_a.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc_spawn) = client_a.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc_spawn.starts_with(b"Combat_Test_NPC"));

    let spawn_id = |b: &[u8]| {
        let off = b.iter().position(|&c| c == 0).unwrap() + 1;
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    };
    let myself_a = spawn_id(&self_spawn_a);
    let _ = myself_a;
    let target_npc = spawn_id(&npc_spawn);

    client_a.wait_for(ops::OP_NewZone).await;
    client_a.send(ops::OP_ReqClientSpawn, &[]);
    client_a.wait_for(ops::OP_WorldObjectsSent).await;
    client_a.send(ops::OP_WorldObjectsSent, &[]);
    client_a.wait_for(ops::OP_SpawnAppearance).await;
    client_a.send(ops::OP_ClientReady, &[]);

    // Connect Client B
    let mut client_b = FakeClient::connect(port).await;
    client_b.zone_entry(names[1].as_bytes());
    client_b.wait_for(ops::OP_ZoneEntry).await;
    client_b.wait_for(ops::OP_NewZone).await;
    client_b.send(ops::OP_ReqClientSpawn, &[]);
    client_b.wait_for(ops::OP_WorldObjectsSent).await;
    client_b.send(ops::OP_WorldObjectsSent, &[]);
    client_b.wait_for(ops::OP_SpawnAppearance).await;
    client_b.send(ops::OP_ClientReady, &[]);

    // Wait for Client B's spawn on Client A
    client_a.wait_for(ops::OP_ZoneEntry).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 1. Group Invite: Client A invites Client B
    let mut gi: GroupInvite_Struct = eq_rof2::pod::zeroed();
    strcpy(&mut gi.invitee_name, names[1].as_bytes());
    strcpy(&mut gi.inviter_name, names[0].as_bytes());
    client_a.send(ops::OP_GroupInvite, eq_rof2::pod::bytes(&gi));
    client_a.pump(100).await;

    // Client B receives OP_GroupInvite
    let (_, invite_pkt) = client_b.wait_for(ops::OP_GroupInvite).await;
    let gi_recv: GroupInvite_Struct = eq_rof2::pod::read(&invite_pkt).unwrap();
    assert_eq!(pod::cstr(&gi_recv.inviter_name), names[0].as_bytes());
    assert_eq!(pod::cstr(&gi_recv.invitee_name), names[1].as_bytes());

    // 2. Group Accept: Client B accepts invitation (OP_GroupFollow)
    let mut gf: GroupFollow_Struct = eq_rof2::pod::zeroed();
    strcpy(&mut gf.name1, names[0].as_bytes());
    strcpy(&mut gf.name2, names[1].as_bytes());
    client_b.send(ops::OP_GroupFollow, eq_rof2::pod::bytes(&gf));
    client_b.pump(100).await;

    // Client A receives OP_GroupFollow and OP_GroupUpdateB
    client_a.wait_for(ops::OP_GroupFollow).await;
    client_a.wait_for(ops::OP_GroupUpdateB).await;

    // Client B receives OP_GroupAcknowledge and OP_GroupUpdateB
    client_b.wait_for(ops::OP_GroupAcknowledge).await;
    client_b.wait_for(ops::OP_GroupUpdateB).await;

    // Check database: group_id rows for both, group_leaders leader = names[0]
    {
        let mut conn = db.conn().await.unwrap();
        let rows: Vec<(u32, String)> = conn
            .query(format!("SELECT group_id, name FROM {}", db.t("group_id")))
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "Both members in group_id table");
        assert_eq!(rows[0].0, rows[1].0, "Both members share same group_id");

        let leader: Option<String> = conn
            .query_first(format!(
                "SELECT leadername FROM {} WHERE gid = {}",
                db.t("group_leaders"),
                rows[0].0
            ))
            .await
            .unwrap();
        assert_eq!(
            leader.as_deref(),
            Some(names[0].as_str()),
            "Leader is Client A"
        );
    }

    // 3. Group Chat (/gsay): Client A sends message; both receive it
    client_a.say(u32::from(CHAN_GROUP), b"", b"test gsay message");
    client_a.pump(100).await;

    let (_, cm_b) = client_b.wait_for(ops::OP_ChannelMessage).await;
    assert!(
        cm_b.windows(17).any(|w| w == b"test gsay message"),
        "Client B heard /gsay"
    );

    let (_, cm_a) = client_a.wait_for(ops::OP_ChannelMessage).await;
    assert!(
        cm_a.windows(17).any(|w| w == b"test gsay message"),
        "Client A heard /gsay"
    );

    // 4. Kill NPC: both get split XP
    client_a.send(ops::OP_TargetMouse, &target_npc.to_le_bytes());
    client_a.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);

    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(50), "NPC did not die");
        let (_, (op, _)) = client_a
            .wait_for_any(&[ops::OP_Damage, ops::OP_HPUpdate, ops::OP_Death])
            .await;
        if op == ops::OP_Death {
            break;
        }
    }
    client_a.send(ops::OP_AutoAttack, &[0, 0, 0, 0]);

    // Both clients receive OP_ExpUpdate!
    client_a.wait_for(ops::OP_ExpUpdate).await;
    client_b.wait_for(ops::OP_ExpUpdate).await;

    // Check DB: both characters' exp > 100
    {
        let mut conn = db.conn().await.unwrap();
        let exp_a: Option<u32> = conn
            .query_first(format!(
                "SELECT exp FROM {} WHERE id = {}",
                db.t("character_data"),
                cids[0]
            ))
            .await
            .unwrap();
        let exp_b: Option<u32> = conn
            .query_first(format!(
                "SELECT exp FROM {} WHERE id = {}",
                db.t("character_data"),
                cids[1]
            ))
            .await
            .unwrap();
        assert!(exp_a.unwrap_or(0) > 100, "Client A gained kill exp");
        assert!(exp_b.unwrap_or(0) > 100, "Client B gained split kill exp");
    }

    // 5. Disband: Client A disbands the group
    let mut gd: GroupGeneric_Struct = eq_rof2::pod::zeroed();
    strcpy(&mut gd.name1, names[0].as_bytes());
    strcpy(&mut gd.name2, names[0].as_bytes());
    client_a.send(ops::OP_GroupDisband, eq_rof2::pod::bytes(&gd));
    client_a.pump(100).await;

    // Both receive disband packet
    client_a
        .wait_for_any(&[
            ops::OP_GroupDisbandYou,
            ops::OP_GroupDisbandOther,
            ops::OP_GroupUpdate,
        ])
        .await;
    client_b
        .wait_for_any(&[
            ops::OP_GroupDisbandYou,
            ops::OP_GroupDisbandOther,
            ops::OP_GroupUpdate,
        ])
        .await;

    // Verify DB: group_id rows are removed, group_leaders row is removed
    {
        let mut conn = db.conn().await.unwrap();
        let count_members: Option<usize> = conn
            .query_first(format!("SELECT COUNT(*) FROM {}", db.t("group_id")))
            .await
            .unwrap();
        let count_leaders: Option<usize> = conn
            .query_first(format!("SELECT COUNT(*) FROM {}", db.t("group_leaders")))
            .await
            .unwrap();
        assert_eq!(count_members.unwrap_or(1), 0, "group_id cleared on disband");
        assert_eq!(
            count_leaders.unwrap_or(1),
            0,
            "group_leaders cleared on disband"
        );
    }
}

/// `Client::LeaveGroup` (groups.cpp:1258-1305): a camping player's bots do not count and leave with it. Before, they
/// stayed in the others' group as members no zone held.
#[tokio::test]
async fn a_player_who_leaves_takes_its_bots_out_of_the_group() {
    // the bot tables are not in the PEQ dump: the columns read, in a table of this test's own
    crate::itest::with_scratch(&[], |db| async move {
        db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("bot_data")))
            .await;
        db.raw(&format!(
            "CREATE TABLE {} (bot_id INT, owner_id INT, name VARCHAR(64))",
            db.t("bot_data")
        ))
        .await;
        db.raw(&format!(
            "INSERT INTO {} (`bot_id`, `owner_id`, `name`) VALUES (1, 2, 'Mybot')",
            db.t("bot_data")
        ))
        .await;
        let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Me".to_vec();
        c.character_id = 2;
        let id = s.entity.add_client(c);
        let mut g = crate::groups::Group::new(7, "Lead".into());
        for (n, cid) in [("Lead", 1), ("Me", 2), ("Mybot", 0)] {
            g.add_member(n.into(), cid, false);
        }
        s.groups.groups.insert(7, g);
        s.client_leave_group(id).await;
        // one player is left: no group
        assert!(!s.groups.groups.contains_key(&7));
        db.raw(&format!("DROP TABLE {}", db.t("bot_data"))).await;
    })
    .await;
}
