//! Requests a client can send that the handlers refuse (test only). The database tests use scratch
//! copies and skip without `EQEMU_SERVER_DIR`.

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::db::Db;
use crate::guilds::{GUILD_LEADER, GuildDemoteStruct};
use crate::itest::{server, with_scratch};

const GUILD_TABLES: [(&str, &str); 6] = [
    ("character_data", "*"),
    ("guilds", ""),
    ("guild_members", ""),
    ("guild_ranks", ""),
    ("guild_permissions", ""),
    ("guild_bank", ""),
];

fn connected(s: &mut Server, name: &[u8], character_id: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = name.to_vec();
    c.character_id = character_id;
    s.entity.add_client(c)
}

/// The rows of one column of one table, as text.
async fn column(db: &Db, table: &str, column: &str, filter: &str) -> Vec<String> {
    db.raw(&format!(
        "SELECT `{column}` FROM {} WHERE {filter}",
        db.t(table)
    ))
    .await
    .into_iter()
    .map(|r| String::from_utf8_lossy(r[0].as_deref().unwrap_or_default()).into_owned())
    .collect()
}

/// A zone with guild 7: the two characters of the database, the first one at `rank`.
async fn guild_zone(db: &Db, rank: u8) -> (Server, u16, u32, Vec<u8>) {
    let chars = db
        .raw(&format!(
            "SELECT `id`, `name` FROM {} WHERE `deleted_at` IS NULL AND `name` <> '' ORDER BY `id` LIMIT 1",
            db.t("character_data")
        ))
        .await;
    let text = |i: usize| chars[0][i].clone().unwrap_or_default();
    let cid: u32 = String::from_utf8_lossy(&text(0)).parse().unwrap();
    let name = text(1);
    db.raw(&format!(
        "INSERT INTO {} (`id`, `name`, `leader`, `minstatus`, `motd`, `motd_setter`, `channel`, `url`) \
         VALUES (7, 'Guards', 999999, 0, '', '', '', '')",
        db.t("guilds")
    ))
    .await;
    db.raw(&format!(
        "INSERT INTO {} (`char_id`, `guild_id`, `rank`, `public_note`) VALUES ({cid}, 7, {rank}, '')",
        db.t("guild_members")
    ))
    .await;
    let (mut s, _) = server(0, db.clone(), vec![]);
    s.guilds.load_guilds(db).await;
    let id = connected(&mut s, &name, cid);
    let c = s.cl(id).unwrap();
    c.guild_id = 7;
    c.guildrank = rank;
    (s, id, cid, name)
}

fn demote(name: &[u8], rank: u32) -> Vec<u8> {
    let mut p: GuildDemoteStruct = crate::pod::zeroed();
    crate::pod::strcpy(&mut p.name, name);
    crate::pod::strcpy(&mut p.target, name);
    p.rank = rank;
    crate::pod::bytes(&p).to_vec()
}

/// An officer may demote itself: to a rank below its own, never to leader or to a rank there is not.
#[tokio::test]
async fn a_demotion_only_lowers_the_rank() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, cid, name) = guild_zone(&db, 3).await;
        let rank = async || column(&db, "guild_members", "rank", &format!("char_id = {cid}")).await;
        for bad in [u32::from(GUILD_LEADER), 0, 2, 3, 9, 0x101] {
            s.handle_guild_demote(id, &demote(&name, bad)).await;
            assert_eq!(rank().await, ["3"], "rank {bad}");
        }
        s.handle_guild_demote(id, &demote(&name, 4)).await;
        assert_eq!(rank().await, ["4"]);
    })
    .await;
}

/// `UpdateDbDeleteGuild`: a guild with items in its bank is not deleted.
#[tokio::test]
async fn a_guild_with_bank_items_is_not_deleted() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, _, _) = guild_zone(&db, GUILD_LEADER).await;
        db.raw(&format!(
            "INSERT INTO {} (`guild_id`, `area`, `slot`, `item_id`) VALUES (7, 1, 0, 1001)",
            db.t("guild_bank")
        ))
        .await;
        s.handle_guild_delete(id, &[]).await;
        assert_eq!(column(&db, "guilds", "id", "id = 7").await, ["7"]);
        assert_eq!(s.cl(id).unwrap().guild_id, 7);
        db.raw(&format!("DELETE FROM {}", db.t("guild_bank"))).await;
        s.handle_guild_delete(id, &[]).await;
        assert!(column(&db, "guilds", "id", "id = 7").await.is_empty());
    })
    .await;
}

/// `Handle_OP_GuildInviteAccept`: an invitation from before the character joined another guild does not
/// move it.
#[tokio::test]
async fn an_old_invitation_does_not_move_a_guild_member() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, cid, _) = guild_zone(&db, 5).await;
        s.guilds.record_invite(cid, 8, 8);
        let mut p: crate::guilds::GuildInviteAccept_Struct = crate::pod::zeroed();
        p.guild_id = 8;
        p.response = 8;
        s.handle_guild_invite_accept(id, crate::pod::bytes(&p))
            .await;
        let got = column(
            &db,
            "guild_members",
            "guild_id",
            &format!("char_id = {cid}"),
        )
        .await;
        assert_eq!(got, ["7"]);
        assert_eq!(s.cl(id).unwrap().guild_id, 7);
    })
    .await;
}
