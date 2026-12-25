//! Integration test for guilds:
//! two fake RoF2 clients in one zone:
//! create a guild (GM), invite, accept, /gu heard by both, promote, remove.
//! Tests write only to zz_<pid>_ scratch tables; loopback binds only.

use std::time::Duration;

use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::chat::CHAN_GUILD;
use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod::{self, strcpy};
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;

async fn test_characters(pool: &mysql_async::Pool) -> Vec<(u32, String, u32)> {
    let mut c = pool.get_conn().await.unwrap();
    c.query(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' ORDER BY c.id LIMIT 2",
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn guilds_create_invite_accept_chat_promote_remove() {
    let Some(pool) = db_pool().await else { return };
    let chars = test_characters(&pool).await;
    pool.disconnect().await.ok();
    if chars.len() < 2 {
        eprintln!("test database does not have 2 usable characters, skipping guilds test");
        return;
    }

    let ids = format!("{},{}", chars[0].0, chars[1].0);
    let accts = format!("{},{}", chars[0].2, chars[1].2);
    let id_filter = format!("id IN ({ids})");
    let acct_filter = format!("id IN ({accts})");

    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("character_buffs", ""),
        ("base_data", "level = 1 AND class = 1"),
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
        ("guilds", ""),
        ("guild_members", ""),
        ("guild_ranks", ""),
        ("guild_permissions", ""),
    ]);

    let names = [chars[0].1.clone(), chars[1].1.clone()];
    let cids = [chars[0].0, chars[1].0];
    let aids = [chars[0].2, chars[1].2];

    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, cids, aids).await;
        run(db, names, cids, aids).await;
    })
    .await;
}

async fn seed(db: &Db, cids: [u32; 2], aids: [u32; 2]) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let account = db.t("account");
    let zone = db.t("zone");
    let members = db.t("guild_members");
    let guilds = db.t("guilds");

    let ids = format!("{},{}", cids[0], cids[1]);
    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, cur_hp = 200, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id IN ({ids})"
        ),
        // Make Client A a GM (admin = 100)
        format!("UPDATE {character} SET gm = 1 WHERE id = {}", cids[0]),
        format!("UPDATE {account} SET status = 100 WHERE id = {}", aids[0]),
        // Clean up any existing guild membership
        format!("DELETE FROM {members} WHERE char_id IN ({ids})"),
        format!("DELETE FROM {guilds}"),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

async fn run(db: Db, names: [String; 2], cids: [u32; 2], aids: [u32; 2]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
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

    // Connect Client A (GM)
    let mut client_a = FakeClient::connect(port).await;
    client_a.zone_entry(names[0].as_bytes());
    client_a.wait_for(ops::OP_ZoneEntry).await;
    client_a.wait_for(ops::OP_NewZone).await;
    client_a.send(ops::OP_ReqClientSpawn, &[]);
    client_a.wait_for(ops::OP_WorldObjectsSent).await;
    client_a.send(ops::OP_WorldObjectsSent, &[]);
    client_a.wait_for(ops::OP_SpawnAppearance).await;
    client_a.send(ops::OP_ClientReady, &[]);

    // Connect Client B (Regular player)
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
    eq_clock::real::sleep(Duration::from_millis(100)).await;

    // Both clients receive initial OP_GuildMOTD at zone-in
    client_a.wait_for(ops::OP_GuildMOTD).await;
    client_b.wait_for(ops::OP_GuildMOTD).await;

    // 1. GM creates guild via #guild create <ClientA> TestGuild
    client_a.say(
        8,
        b"",
        format!("#guild create {} TestGuild", names[0]).as_bytes(),
    );
    client_a.pump(100).await;

    // Client A receives confirmation message
    let (_, msg_create) = client_a.wait_for(ops::OP_SpecialMesg).await;
    let create_text = String::from_utf8_lossy(&msg_create);
    assert!(
        create_text.contains("Guild Created"),
        "Confirmation received: {create_text}"
    );

    // World link receives OP_REFRESH_GUILD and OP_GUILD_SEND_GUILD_LIST from zone
    world.expect_any(crate::servertalk::OP_REFRESH_GUILD).await;
    world
        .expect_any(crate::servertalk::OP_GUILD_SEND_GUILD_LIST)
        .await;

    // Verify guild in DB
    let gid: u32 = {
        let mut conn = db.conn().await.unwrap();
        let gid_opt: Option<u32> = conn
            .query_first(format!(
                "SELECT id FROM {} WHERE name = 'TestGuild' AND leader = {}",
                db.t("guilds"),
                cids[0]
            ))
            .await
            .unwrap();
        assert!(gid_opt.is_some(), "Guild exists in DB");
        gid_opt.unwrap()
    };

    // Verify Client A is leader (rank 1) in guild_members
    {
        let mut conn = db.conn().await.unwrap();
        let rank: Option<u32> = conn
            .query_first(format!(
                "SELECT `rank` FROM {} WHERE char_id = {} AND guild_id = {gid}",
                db.t("guild_members"),
                cids[0]
            ))
            .await
            .unwrap();
        assert_eq!(
            rank,
            Some(crate::guilds::GUILD_LEADER as u32),
            "Client A is leader in DB"
        );
    }

    // 2. Client A invites Client B (OP_GuildInvite)
    let mut gc: crate::guilds::GuildCommand_Struct = pod::zeroed();
    strcpy(&mut gc.othername, names[1].as_bytes());
    strcpy(&mut gc.myname, names[0].as_bytes());
    gc.guildeqid = gid as u16;
    gc.officer = 0; // Recruit
    client_a.send(ops::OP_GuildInvite, pod::bytes(&gc));
    client_a.pump(100).await;

    // Client B receives OP_GuildInvite
    let (_, inv_data) = client_b.wait_for(ops::OP_GuildInvite).await;
    let gc_recv: crate::guilds::GuildCommand_Struct = pod::read(&inv_data).unwrap();
    assert_eq!(pod::cstr(&gc_recv.othername), names[1].as_bytes());
    assert_eq!(pod::cstr(&gc_recv.myname), names[0].as_bytes());

    // 3. Client B accepts invitation (OP_GuildInviteAccept)
    let mut gj: crate::guilds::GuildInviteAccept_Struct = pod::zeroed();
    gj.guild_id = gid;
    gj.response = crate::guilds::GUILD_INVITE_ACCEPT;
    strcpy(&mut gj.inviter, names[0].as_bytes());
    client_b.send(ops::OP_GuildInviteAccept, pod::bytes(&gj));
    client_b.pump(100).await;

    // World link receives OP_GUILD_CHAR_REFRESH from zone
    world
        .expect_any(crate::servertalk::OP_GUILD_CHAR_REFRESH)
        .await;

    // Client B receives OP_GuildMemberList and OP_GuildMOTD
    // (the zone sends the MOTD first; wait_for skips what it passes)
    client_b.wait_for(ops::OP_GuildMOTD).await;
    client_b.wait_for(ops::OP_GuildMemberList).await;

    // Client A receives join notification message
    let (_, join_msg) = client_a.wait_for(ops::OP_SpecialMesg).await;
    let join_text = String::from_utf8_lossy(&join_msg);
    assert!(
        join_text.contains("joined the guild"),
        "Client A heard join: {join_text}"
    );

    // Verify Client B is in guild_members DB as recruit (rank 6)
    {
        let mut conn = db.conn().await.unwrap();
        let rank: Option<u32> = conn
            .query_first(format!(
                "SELECT `rank` FROM {} WHERE char_id = {} AND guild_id = {gid}",
                db.t("guild_members"),
                cids[1]
            ))
            .await
            .unwrap();
        assert_eq!(
            rank,
            Some(crate::guilds::GUILD_RECRUIT as u32),
            "Client B is recruit in DB"
        );
    }

    // 4. Guild Chat (/gu): Client A sends message; zone sends OP_CHANNEL_MESSAGE to world
    client_a.say(u32::from(CHAN_GUILD), b"", b"Hail guildmates!");
    client_a.pump(100).await;

    // World server receives OP_CHANNEL_MESSAGE from zone and echoes it back (cross-zone routing)
    let scm = world.expect_any(OP_CHANNEL_MESSAGE).await;
    world.send(OP_CHANNEL_MESSAGE, &scm).await;

    // Both Client A and Client B hear /gu chat!
    let (_, cm_b) = client_b.wait_for(ops::OP_ChannelMessage).await;
    assert!(
        cm_b.windows(16).any(|w| w == b"Hail guildmates!"),
        "Client B heard /gu"
    );

    let (_, cm_a) = client_a.wait_for(ops::OP_ChannelMessage).await;
    assert!(
        cm_a.windows(16).any(|w| w == b"Hail guildmates!"),
        "Client A heard /gu"
    );

    // 5. Promote: Client A promotes Client B to Member (rank 5)
    let mut gp: crate::guilds::GuildPromoteStruct = pod::zeroed();
    strcpy(&mut gp.target, names[1].as_bytes());
    gp.myrank = crate::guilds::GUILD_MEMBER as u32;
    client_a.send(ops::OP_GuildPromote, pod::bytes(&gp));
    client_a.pump(100).await;

    // World server receives OP_GUILD_RANK_UPDATE
    world
        .expect_any(crate::servertalk::OP_GUILD_RANK_UPDATE)
        .await;

    // Verify Client B's rank updated in DB to GUILD_MEMBER (5)
    {
        let mut conn = db.conn().await.unwrap();
        let rank: Option<u32> = conn
            .query_first(format!(
                "SELECT `rank` FROM {} WHERE char_id = {} AND guild_id = {gid}",
                db.t("guild_members"),
                cids[1]
            ))
            .await
            .unwrap();
        assert_eq!(
            rank,
            Some(crate::guilds::GUILD_MEMBER as u32),
            "Client B promoted to Member in DB"
        );
    }

    // 5b. Banker flags: a member cannot make himself a banker, the leader can
    let manage = |who: &[u8], member: &[u8], enabled: u32| {
        let mut b = vec![0u8; 136];
        b[4..4 + who.len()].copy_from_slice(who);
        b[68..68 + member.len()].copy_from_slice(member);
        b[132..136].copy_from_slice(&enabled.to_le_bytes());
        b
    };
    let banker_of = |cid: u32| {
        let db = db.clone();
        async move {
            let mut conn = db.conn().await.unwrap();
            conn.query_first::<(u32, u32), _>(format!(
                "SELECT `banker`, `alt` FROM {} WHERE char_id = {cid}",
                db.t("guild_members")
            ))
            .await
            .unwrap()
        }
    };
    client_b.send(
        ops::OP_GuildManageBanker,
        &manage(names[1].as_bytes(), names[1].as_bytes(), 1),
    );
    client_b.pump(100).await;
    assert_eq!(
        banker_of(cids[1]).await,
        Some((0, 0)),
        "a member is no banker"
    );
    // a short packet is dropped without a word
    client_b.send(ops::OP_GuildManageBanker, &[1, 2, 3]);
    client_a.send(
        ops::OP_GuildManageBanker,
        &manage(names[0].as_bytes(), names[1].as_bytes(), 3),
    );
    let got = client_a
        .pump_until(|| banker_of(cids[1]), Some((1, 1)))
        .await;
    assert_eq!(got, Some((1, 1)), "banker and alt set");
    world
        .expect_any(crate::servertalk::OP_GUILD_RANK_UPDATE)
        .await;
    // a member may clear his own alt flag but not the banker flag
    client_b.send(
        ops::OP_GuildManageBanker,
        &manage(names[1].as_bytes(), names[1].as_bytes(), 1),
    );
    let got = client_b
        .pump_until(|| banker_of(cids[1]), Some((1, 0)))
        .await;
    assert_eq!(got, Some((1, 0)));
    client_b.send(
        ops::OP_GuildManageBanker,
        &manage(names[1].as_bytes(), names[1].as_bytes(), 0),
    );
    client_b.pump(100).await;
    assert_eq!(
        banker_of(cids[1]).await,
        Some((1, 0)),
        "only the leader unsets a banker"
    );

    // 5c. Leadership: a member cannot take it, the leader hands it over and back
    let transfer = |new_leader: &[u8]| {
        let mut b = vec![0u8; 128];
        b[64..64 + new_leader.len()].copy_from_slice(new_leader);
        b
    };
    let leader_of = |gid: u32| {
        let db = db.clone();
        async move {
            let mut conn = db.conn().await.unwrap();
            conn.query_first::<u32, _>(format!(
                "SELECT leader FROM {} WHERE id = {gid}",
                db.t("guilds")
            ))
            .await
            .unwrap()
        }
    };
    client_b.send(ops::OP_GuildLeader, &transfer(names[1].as_bytes()));
    client_b.pump(100).await;
    assert_eq!(
        leader_of(gid).await,
        Some(cids[0]),
        "a member takes nothing"
    );
    client_a.send(ops::OP_GuildLeader, &transfer(names[1].as_bytes()));
    let got = client_a.pump_until(|| leader_of(gid), Some(cids[1])).await;
    assert_eq!(got, Some(cids[1]));
    assert_eq!(banker_of(cids[1]).await.map(|b| b.0), Some(1));
    {
        let mut conn = db.conn().await.unwrap();
        let ranks: Vec<(u32, u32)> = conn
            .query(format!(
                "SELECT char_id, `rank` FROM {} WHERE guild_id = {gid} ORDER BY char_id",
                db.t("guild_members")
            ))
            .await
            .unwrap();
        let rank_of = |c: u32| ranks.iter().find(|r| r.0 == c).map(|r| r.1);
        assert_eq!(rank_of(cids[0]), Some(crate::guilds::GUILD_OFFICER as u32));
        assert_eq!(rank_of(cids[1]), Some(crate::guilds::GUILD_LEADER as u32));
    }
    client_b.send(ops::OP_GuildLeader, &transfer(names[0].as_bytes()));
    client_b.pump(100).await;
    assert_eq!(leader_of(gid).await, Some(cids[0]), "handed back");

    // 6. Remove: Client A removes Client B from guild
    let mut gr: crate::guilds::GuildCommand_Struct = pod::zeroed();
    strcpy(&mut gr.othername, names[1].as_bytes());
    strcpy(&mut gr.myname, names[0].as_bytes());
    gr.guildeqid = gid as u16;
    // the RoF2 GuildCommand_Struct is 140 bytes (unknown136 is new in RoF2): a 136 byte packet is rejected
    let mut wire = pod::bytes(&gr).to_vec();
    wire.extend([0u8; 4]);
    client_a.send(ops::OP_GuildRemove, &wire);
    client_a.pump(100).await;

    // World server receives OP_GUILD_MEMBER_REMOVE (ZoneGuildManager::RemoveMember)
    world
        .expect_any(crate::servertalk::OP_GUILD_MEMBER_REMOVE)
        .await;

    // Client B receives removal message
    // (B's earlier banker and leader messages come first)
    let remove_text = loop {
        let (_, m) = client_b.wait_for(ops::OP_SpecialMesg).await;
        let t = String::from_utf8_lossy(&m).to_string();
        if t.contains("removed from the guild") {
            break t;
        }
    };
    assert!(
        remove_text.contains("removed from the guild"),
        "Client B heard removal: {remove_text}"
    );

    // Verify Client B is removed from guild_members in DB
    {
        let mut conn = db.conn().await.unwrap();
        let count: Option<i64> = conn
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE char_id = {}",
                db.t("guild_members"),
                cids[1]
            ))
            .await
            .unwrap();
        assert_eq!(count, Some(0), "Client B removed from guild_members table");
    }
}
