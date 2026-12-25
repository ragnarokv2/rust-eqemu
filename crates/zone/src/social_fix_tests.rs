//! Guild and group handlers against upstream's: each case failed before its fix.
use crate::client::{Client, ClientState, ConnState};
use crate::groups::Group;
use crate::guilds::{GUILD_LEADER, GUILD_NONE, Guild, demoted_rank};
use crate::pod::{self, strcpy};
use crate::{Server, itest};
use eq_rof2::ops::*;

const GUILD_TABLES: &[&str] = &[
    "character_data",
    "guilds",
    "guild_members",
    "guild_ranks",
    "guild_permissions",
    "guild_tributes",
    "guild_bank",
];

fn copies(names: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    names.iter().map(|t| (*t, "1 = 0")).collect()
}

fn add(s: &mut Server, name: &str, cid: u32, gid: u32, rank: u8) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = name.as_bytes().to_vec();
    c.character_id = cid;
    c.guild_id = gid;
    c.guildrank = rank;
    s.entity.add_client(c)
}

fn got(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> bool {
    s.cl(id).unwrap().outbox.iter().any(|(o, _)| *o == op)
}

fn sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<u16> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|f| eq_servertalk::parse_message(&f[5..]).unwrap().0)
        .collect()
}

async fn count(db: &crate::db::Db, table: &str, which: &str) -> usize {
    db.raw(&format!("SELECT 1 FROM {} WHERE {which}", db.t(table)))
        .await
        .len()
}

/// guild 5 led by character 1; (char id, name, rank) its members
async fn guild(s: &mut Server, db: &crate::db::Db, members: &[(u32, &str, u8)]) {
    db.raw(&format!("INSERT INTO {} (`id`, `name`, `leader`, `motd`, `motd_setter`, `channel`, `url`, `favor`) VALUES (5, 'G', 1, '', '', '', '', 0)", db.t("guilds"))).await;
    for (cid, name, rank) in members {
        db.raw(&format!(
            "INSERT INTO {} (`id`, `account_id`, `name`) VALUES ({cid}, {}, '{name}')",
            db.t("character_data"),
            9000 + cid
        ))
        .await;
        db.raw(&format!("INSERT INTO {} (`char_id`, `guild_id`, `rank`, `tribute_enable`, `total_tribute`, `last_tribute`, `banker`, `public_note`, `alt`, `online`) VALUES ({cid}, 5, {rank}, 0, 0, 0, 0, '', 0, 0)", db.t("guild_members"))).await;
    }
    let mut g = Guild {
        id: 5,
        leader: 1,
        ..Default::default()
    };
    g.permissions.fill(0xFF);
    s.guilds.guilds.insert(5, g);
}

#[test]
fn a_demotion_goes_down_to_a_real_rank() {
    assert_eq!(demoted_rank(5, 8), Some(8));
    assert_eq!(demoted_rank(5, 5), None);
    assert_eq!(demoted_rank(5, 2), None);
    assert_eq!(demoted_rank(5, 9), None);
    assert_eq!(demoted_rank(5, 258), None);
}

#[tokio::test]
async fn demote_and_delete_check_what_upstream_checks() {
    itest::with_scratch(&copies(GUILD_TABLES), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        guild(&mut s, &db, &[(1, "Boss", GUILD_LEADER), (2, "Low", 5)]).await;
        let boss = add(&mut s, "Boss", 1, 5, GUILD_LEADER);
        let mut d: crate::guilds::GuildDemoteStruct = pod::zeroed();
        strcpy(&mut d.target, b"Low");
        d.rank = 9;
        s.handle_guild_demote(boss, pod::bytes(&d)).await;
        assert_eq!(
            count(&db, "guild_members", "`char_id` = 2 AND `rank` = 5").await,
            1
        );
        // the rank of a leader without being the guild's leader
        let other = add(&mut s, "Low", 2, 5, GUILD_LEADER);
        s.handle_guild_delete(other, &[]).await;
        assert_eq!(count(&db, "guilds", "`id` = 5").await, 1);
    })
    .await;
}

#[tokio::test]
async fn a_member_removed_here_is_told_by_the_echo() {
    itest::with_scratch(&copies(GUILD_TABLES), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        guild(
            &mut s,
            &db,
            &[(1, "Boss", GUILD_LEADER), (2, "Low", 5), (3, "Gm", 5)],
        )
        .await;
        let boss = add(&mut s, "Boss", 1, 5, GUILD_LEADER);
        let low = add(&mut s, "Low", 2, 5, 5);
        let gm = add(&mut s, "Gm", 3, 5, 5);
        s.cl(boss).unwrap().admin = 250;
        s.cl(boss).unwrap().pp.gm = 1;
        for (name, target) in [("Low", low), ("Gm", gm)] {
            if target == low {
                let mut c: crate::guilds::GuildCommand_Struct = pod::zeroed();
                strcpy(&mut c.othername, name.as_bytes());
                s.handle_guild_remove(boss, pod::bytes(&c)).await;
            } else {
                s.handle_gm_guild_command(boss, "set Gm 0").await;
            }
            // world echoes what it was sent
            while let Ok(f) = rx.try_recv() {
                let (op, body) = eq_servertalk::parse_message(&f[5..]).unwrap();
                if op == crate::servertalk::OP_GUILD_MEMBER_REMOVE {
                    let body = body.to_vec();
                    s.world_handle_guild_message(op, &body).await;
                }
            }
            assert!(got(&mut s, target, OP_GuildMemberDelete), "{name}");
            assert_eq!(s.cl(target).unwrap().guild_id, GUILD_NONE, "{name}");
        }
    })
    .await;
}

#[tokio::test]
async fn setting_a_guildless_character_guildless_removes_nobody() {
    itest::with_scratch(&copies(GUILD_TABLES), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        db.raw(&format!(
            "INSERT INTO {} (`id`, `account_id`, `name`) VALUES (2, 9002, 'Free')",
            db.t("character_data")
        ))
        .await;
        let gm = add(&mut s, "Gm", 3, GUILD_NONE, 0);
        s.cl(gm).unwrap().admin = 250;
        s.cl(gm).unwrap().pp.gm = 1;
        s.handle_gm_guild_command(gm, "set Free 0").await;
        assert!(!sent(&mut rx).contains(&crate::servertalk::OP_GUILD_MEMBER_REMOVE));
    })
    .await;
}

#[tokio::test]
async fn a_gm_repairs_a_guild_whose_leader_has_no_member_row() {
    itest::with_scratch(&copies(GUILD_TABLES), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        guild(&mut s, &db, &[(2, "Next", 5)]).await;
        let gm = add(&mut s, "Gm", 3, GUILD_NONE, 0);
        s.cl(gm).unwrap().admin = 250;
        s.cl(gm).unwrap().pp.gm = 1;
        s.handle_gm_guild_command(gm, "setleader 5 2").await;
        assert_eq!(count(&db, "guilds", "`leader` = 2").await, 1);
        assert_eq!(
            count(&db, "guild_members", "`char_id` = 2 AND `rank` = 1").await,
            1
        );
    })
    .await;
}

/// A zone that missed a change of leader still knows the old one: it must not hand the guild on.
#[tokio::test]
async fn a_leader_of_the_past_hands_nothing_on() {
    itest::with_scratch(&copies(GUILD_TABLES), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        guild(&mut s, &db, &[(2, "Next", 5), (3, "Third", 5)]).await;
        db.raw(&format!(
            "UPDATE {} SET `leader` = 3 WHERE `id` = 5",
            db.t("guilds")
        ))
        .await;
        assert!(s.set_guild_leader(5, 2).await.is_err());
        assert_eq!(count(&db, "guilds", "`leader` = 3").await, 1);
        assert_eq!(
            count(&db, "guild_members", "`char_id` = 2 AND `rank` = 1").await,
            0
        );
        assert_eq!(s.guilds.get_guild(5).unwrap().leader, 3, "and it knows now");
    })
    .await;
}

/// Without world there is no echo: a removed member loses the guild (and its bank) here at once.
#[tokio::test]
async fn a_member_removed_without_world_is_out_at_once() {
    let mut s = itest::server(0, itest::dead_db(), vec![]).0;
    let id = add(&mut s, "Gone", 3, 5, 1);
    s.world = crate::servertalk::Link::default();
    s.send_guild_member_remove(5, b"Gone");
    assert_eq!(s.cl(id).unwrap().guild_id, GUILD_NONE);
}

#[tokio::test]
async fn a_guild_delete_that_fails_half_way_deletes_nothing() {
    let tables: Vec<&str> = GUILD_TABLES
        .iter()
        .copied()
        .filter(|t| *t != "guild_members")
        .collect();
    itest::with_scratch(&copies(&tables), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("guild_members")))
            .await;
        guild(&mut s, &db, &[]).await;
        assert!(!s.guilds.delete_guild(&db, 5).await);
        assert_eq!(count(&db, "guilds", "`id` = 5").await, 1);
    })
    .await;
}

fn group_of(names: &[(&str, u32)]) -> Group {
    let mut g = Group::new(7, names[0].0.into());
    for (n, c) in names {
        g.add_member((*n).into(), *c, false);
    }
    g
}

async fn rows(db: &crate::db::Db, rows: &str) {
    db.raw(&format!(
        "INSERT INTO {} (`group_id`, `name`, `character_id`, `bot_id`, `merc_id`) VALUES {rows}",
        db.t("group_id")
    ))
    .await;
}

fn accept(name: &str) -> Vec<u8> {
    let mut f: crate::groups::ServerGroupFollow_Struct = pod::zeroed();
    f.character_id = 99;
    strcpy(&mut f.gf.name1, b"Host");
    strcpy(&mut f.gf.name2, name.as_bytes());
    pod::to_vec(&f)
}

#[tokio::test]
async fn an_accept_for_a_full_group_adds_nothing() {
    itest::with_scratch(&copies(&["group_id"]), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        add(&mut s, "Host", 1, GUILD_NONE, 0);
        let names = [
            ("Host", 1),
            ("B", 2),
            ("C", 3),
            ("D", 4),
            ("E", 5),
            ("F", 6),
        ];
        s.groups.groups.insert(7, group_of(&names));
        s.world_handle_group_message(crate::servertalk::OP_SERVER_GROUP_FOLLOW, &accept("Late"))
            .await;
        assert_eq!(count(&db, "group_id", "name = 'Late'").await, 0);
        assert_eq!(sent(&mut rx), Vec::<u16>::new());
    })
    .await;
}

#[tokio::test]
async fn the_accept_is_acknowledged_after_the_row_is_written() {
    itest::with_scratch(&copies(&["group_id"]), |db| async move {
        use mysql_async::prelude::Queryable;
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        add(&mut s, "Host", 1, GUILD_NONE, 0);
        s.groups
            .groups
            .insert(7, group_of(&[("Host", 1), ("B", 2)]));
        let mut lock = db.conn().await.unwrap();
        lock.query_drop(format!("LOCK TABLES {} WRITE", db.t("group_id")))
            .await
            .unwrap();
        let waited = eq_clock::real::timeout(
            std::time::Duration::from_millis(500),
            s.world_handle_group_message(crate::servertalk::OP_SERVER_GROUP_FOLLOW, &accept("New")),
        )
        .await;
        assert!(!sent(&mut rx).contains(&crate::servertalk::OP_SERVER_GROUP_FOLLOW_ACK));
        assert!(waited.is_err());
        lock.query_drop("UNLOCK TABLES").await.unwrap();
        s.writer.flush_all().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn removing_a_member_without_an_id_keeps_the_bot_rows() {
    itest::with_scratch(&copies(&["group_id", "character_data"]), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        rows(&db, "(7, 'Gone', 0, 0, 0), (8, 'Bot', 0, 5, 0)").await;
        s.groups
            .groups
            .insert(7, group_of(&[("Host", 1), ("Gone", 0), ("C", 3)]));
        s.remove_group_member(7, "Gone").await;
        assert_eq!(count(&db, "group_id", "name = 'Gone'").await, 0);
        assert_eq!(count(&db, "group_id", "bot_id = 5").await, 1);

        db.raw(&format!(
            "INSERT INTO {} (`id`, `account_id`, `name`) VALUES (44, 9044, 'Far')",
            db.t("character_data")
        ))
        .await;
        let mut j: crate::groups::ServerGroupJoin_Struct = pod::zeroed();
        j.gid = 7;
        j.zoneid = 999;
        strcpy(&mut j.member_name, b"Far");
        s.world_handle_group_message(crate::servertalk::OP_GROUP_JOIN, pod::bytes(&j))
            .await;
        let far = s.groups.get_group(7).unwrap();
        let far = far.members.iter().find(|m| m.name == "Far").unwrap();
        assert_eq!(far.character_id, 44);
    })
    .await;
}

#[tokio::test]
async fn a_failed_group_read_removes_nobody() {
    // no group_id copy: every read of it fails
    itest::with_scratch(&copies(&["character_data"]), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("group_id")))
            .await;
        let me = add(&mut s, "Me", 2, GUILD_NONE, 0);
        s.groups
            .groups
            .insert(7, group_of(&[("Host", 1), ("Me", 2)]));
        let writer = s.writer.clone();
        let reads = crate::zone_entry::read_connect(
            &db,
            &writer,
            2,
            "Me",
            false,
            (s.group_log.seq(), 0),
            (false, false),
        )
        .await;
        s.zone_in_connect.insert(me, reads);
        s.client_connect_group(me).await;
        assert!(s.groups.get_group(7).unwrap().has_member("Me"));
    })
    .await;
}

#[tokio::test]
async fn a_character_without_a_raid_row_leaves_the_cached_raid() {
    itest::with_scratch(&copies(&["raid_members"]), |db| async move {
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        let me = add(&mut s, "Me", 2, GUILD_NONE, 0);
        let mut r = crate::raids::Raid::new(7, "Me");
        r.members.push(crate::raids::RaidMember {
            name: "Me".into(),
            ..Default::default()
        });
        s.raids.raids.insert(7, r);
        s.client_connect_raid(me).await;
        assert_eq!(s.raid_id_of("Me"), None);
    })
    .await;
}
