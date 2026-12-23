//! Requests a client can send that the handlers refuse (test only). The database tests use scratch
//! copies and skip without `EQEMU_SERVER_DIR`.

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::db::Db;
use crate::guilds::{GUILD_LEADER, GuildDemoteStruct};
use crate::itest::{server, with_scratch};

const GUILD_TABLES: [(&str, &str); 7] = [
    ("character_data", "*"),
    ("guilds", ""),
    ("guild_members", ""),
    ("guild_ranks", ""),
    ("guild_permissions", ""),
    ("guild_bank", ""),
    ("guild_tributes", ""),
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
    // Client::IsGuildLeader reads the guild's leader id, not the rank
    let leader = if rank == GUILD_LEADER { cid } else { 999_999 };
    db.raw(&format!(
        "INSERT INTO {} (`id`, `name`, `leader`, `minstatus`, `motd`, `motd_setter`, `channel`, `url`) \
         VALUES (7, 'Guards', {leader}, 0, '', '', '', '')",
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
        // (rank 3 again, which may demote itself)
        s.cl(id).unwrap().guildrank = 3;
        s.cl(id).unwrap().outbox.clear();
        s.handle_guild_demote(id, &demote(&name, 9)).await;
        let said: String = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect();
        assert!(said.contains("cannot be demoted any further!"), "{said}");
    })
    .await;
}

/// A promotion only raises the rank: the promote right does not lower a member. Before, an officer
/// "promoted" a senior member down to recruit.
#[tokio::test]
async fn a_promotion_only_raises_the_rank() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, cid, name) = guild_zone(&db, 4).await;
        let rank = async || column(&db, "guild_members", "rank", &format!("char_id = {cid}")).await;
        // the member on file is rank 4; the client sending is a senior officer
        s.cl(id).unwrap().guildrank = 2;
        let action = crate::guilds::GUILD_ACTION_MEMBERS_PROMOTE as usize;
        s.guilds.guilds.get_mut(&7).unwrap().permissions[action] = 0xFF;
        let promote = |rank: u32| {
            let mut p = vec![0u8; 136];
            p[..name.len()].copy_from_slice(&name);
            p[132..136].copy_from_slice(&rank.to_le_bytes());
            p
        };
        for bad in [8, 5, 4] {
            s.handle_guild_promote(id, &promote(bad)).await;
            assert_eq!(rank().await, ["4"], "rank {bad}");
        }
        s.handle_guild_promote(id, &promote(3)).await;
        assert_eq!(rank().await, ["3"]);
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

/// `Handle_OP_GuildUpdate`: a rank name is for a rank there is and is not empty; a permission is one of
/// the thirty actions for one of the eight ranks.
#[tokio::test]
async fn a_guild_update_takes_only_ranks_and_actions_there_are() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, _, _) = guild_zone(&db, GUILD_LEADER).await;
        let permission = |rank: u32, function_id: u32| {
            let mut p: crate::guilds::GuildPermission_Struct = crate::pod::zeroed();
            p.action = crate::guilds::GUILD_UPDATE_PERMISSIONS;
            (p.rank, p.function_id, p.value) = (rank, function_id, 1);
            crate::pod::bytes(&p).to_vec()
        };
        let name = |rank: u32, name: &[u8]| {
            let mut p = crate::guilds::GUILD_UPDATE_RANKS.to_le_bytes().to_vec();
            p.extend([0; 76]);
            p.extend(rank.to_le_bytes());
            p.extend_from_slice(name);
            p.push(0);
            p
        };
        for p in [
            permission(3, 0),
            permission(3, 31),
            permission(3, 0xFFFF_FFFF),
            permission(0, 1),
            permission(9, 1),
            name(9, b"Ninth"),
            name(0x1_0000, b"Far"),
            name(3, b""),
        ] {
            s.handle_guild_update(id, &p).await;
        }
        assert!(
            column(&db, "guild_permissions", "perm_id", "1")
                .await
                .is_empty()
        );
        assert!(column(&db, "guild_ranks", "rank", "1").await.is_empty());
        s.handle_guild_update(id, &permission(3, 30)).await;
        s.handle_guild_update(id, &name(8, &[b'a'; 4000])).await;
        assert_eq!(
            column(&db, "guild_permissions", "perm_id", "1").await,
            ["30"]
        );
        assert_eq!(column(&db, "guild_ranks", "rank", "1").await, ["8"]);
        assert!(s.guilds.get_guild(7).unwrap().rank_names[8].len() <= 75);
        s.handle_guild_update(id, &name(7, &[0xff; 75])).await;
        assert!(s.guilds.get_guild(7).unwrap().rank_names[7].len() <= 75);
    })
    .await;
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A duel starts when the player who was asked accepts, and only one of the two can end it.
#[test]
fn a_duel_is_accepted_by_the_player_asked_and_ended_by_the_two() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let a = connected(&mut s, b"Asker", 1);
    let b = connected(&mut s, b"Asked", 2);
    let c = connected(&mut s, b"Other", 3);
    let (wa, wb) = (u32::from(a), u32::from(b));
    s.handle_request_duel(a, &words(&[wb, wb]));
    s.handle_duel_accept(a, &words(&[wb, wa]));
    assert!(!s.cl(a).unwrap().dueling && !s.cl(b).unwrap().dueling);
    s.handle_duel_accept(b, &words(&[wa, wb]));
    assert!(s.cl(a).unwrap().dueling && s.cl(b).unwrap().dueling);
    s.handle_duel_decline(c, &words(&[wa, wb, 0]));
    assert!(s.cl(a).unwrap().dueling && s.cl(b).unwrap().dueling);
    s.handle_duel_decline(b, &words(&[wa, wb, 0]));
    assert!(!s.cl(a).unwrap().dueling && !s.cl(b).unwrap().dueling);
}

/// A player removes its own account's petition by name, not another's; a GM removes any.
#[tokio::test]
async fn a_petition_is_removed_by_its_owner_or_a_gm() {
    with_scratch(&[("petitions", "")], |db| async move {
        db.raw(&format!(
            "INSERT INTO {} (`petid`, `charname`, `accountname`, `lastgm`, `petitiontext`, `zone`, `charclass`, `charrace`, `charlevel`) \
             VALUES (5, 'Victim', 'victim', '', 'help', 'qeynos', 1, 1, 1)",
            db.t("petitions")
        ))
        .await;
        let (mut s, _) = server(0, db.clone(), vec![]);
        let id = connected(&mut s, b"Other", 1);
        s.cl(id).unwrap().account_name = b"other".to_vec();
        s.handle_pdelete_petition(id, b"Victim\0").await;
        assert_eq!(column(&db, "petitions", "petid", "1").await, ["5"]);
        s.cl(id).unwrap().account_name = b"victim".to_vec();
        s.handle_pdelete_petition(id, b"Victim\0").await;
        assert!(column(&db, "petitions", "petid", "1").await.is_empty());
    })
    .await;
}

/// The mentor share is a percentage: a number above 100 or below 0 is not taken as one.
#[tokio::test]
async fn the_mentor_share_is_a_percentage() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let leader = connected(&mut s, b"Lead", 1);
    let mut group = crate::groups::Group::new(9, "Lead".into());
    for (i, n) in ["Lead", "Two", "Three"].into_iter().enumerate() {
        if i > 0 {
            connected(&mut s, n.as_bytes(), i as u32 + 1);
        }
        group.add_member(n.into(), i as u32 + 1, false);
    }
    s.groups.groups.insert(9, group);
    for c in s.entity.clients.values_mut() {
        c.level = 50;
    }
    s.cl(leader).unwrap().pp.leadAAActive = 1;
    for (sent, share) in [(i32::MAX, 100), (25, 25)] {
        let mut p: crate::leadership::GroupMentor_Struct = crate::pod::zeroed();
        p.percent = sent;
        crate::pod::strcpy(&mut p.name, b"Two");
        s.handle_group_mentor(leader, crate::pod::bytes(&p)).await;
        let ctx = s.leadership_exp_ctx(leader).unwrap();
        assert_eq!(ctx.mentor.map(|m| m.1), Some(share));
    }
}

/// A position that is no number in the world (NaN, infinite, absurdly far) is not taken: the character
/// row would not save with it.
#[test]
fn a_position_that_is_no_place_is_not_taken() {
    use crate::structs::emu::PlayerPositionUpdateClient_Struct;
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let id = connected(&mut s, b"Walker", 1);
    s.cl(id).unwrap().position = [1.0, 2.0, 3.0, 0.0];
    let update = |x: f32, y: f32, z: f32, dx: f32| {
        let mut p: PlayerPositionUpdateClient_Struct = crate::pod::zeroed();
        (p.x_pos, p.y_pos, p.z_pos, p.delta_x) = (x, y, z, dx);
        crate::pod::bytes(&p).to_vec()
    };
    for bad in [f32::NAN, f32::INFINITY, -f32::INFINITY, 3.0e38] {
        s.handle_client_update(id, &update(bad, 5.0, 3.0, 0.0));
        s.handle_client_update(id, &update(4.0, bad, 3.0, 0.0));
        s.handle_client_update(id, &update(4.0, 5.0, bad, 0.0));
        s.handle_client_update(id, &update(4.0, 5.0, 3.0, bad));
        assert_eq!(s.cl(id).unwrap().position[..3], [1.0, 2.0, 3.0], "{bad}");
    }
    s.handle_client_update(id, &update(4.0, 5.0, 3.0, 0.0));
    assert_eq!(s.cl(id).unwrap().position[..3], [4.0, 5.0, 3.0]);
}

/// `ServerOP_GroupFollow`: an accept that finds the group full adds nobody (upstream stops there).
#[tokio::test]
async fn an_accept_from_another_zone_does_not_overfill_a_group() {
    use crate::groups::{Group, ServerGroupFollow_Struct};
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let (link, mut rx) = crate::servertalk::test_link();
    s.world = link;
    connected(&mut s, b"Lead", 1);
    let mut group = Group::new(9, "Lead".into());
    for n in ["Lead", "B", "C", "D", "E", "F"] {
        group.add_member(n.into(), 0, false);
    }
    s.groups.groups.insert(9, group);
    let mut p: ServerGroupFollow_Struct = crate::pod::zeroed();
    crate::pod::strcpy(&mut p.gf.name1, b"Lead");
    crate::pod::strcpy(&mut p.gf.name2, b"Seventh");
    s.world_handle_group_message(
        crate::servertalk::OP_SERVER_GROUP_FOLLOW,
        crate::pod::bytes(&p),
    )
    .await;
    let sent: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|f| u16::from_le_bytes([f[9], f[10]]))
        .collect();
    assert!(
        !sent.contains(&crate::servertalk::OP_GROUP_JOIN),
        "{sent:?}"
    );
    // the inviter still hears the answer, as upstream sends it before the add
    let lead = s.entity.by_name(b"Lead").unwrap();
    assert!(
        s.cl(lead)
            .unwrap()
            .outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_GroupFollow)
    );
}

/// `OP_FriendsWho`: world is asked about at most as many names as a friends list holds.
#[tokio::test]
async fn a_friends_who_is_as_long_as_a_friends_list() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let (link, mut rx) = crate::servertalk::test_link();
    s.world = link;
    let id = connected(&mut s, b"Lonely", 1);
    s.handle_connected(id, eq_rof2::ops::OP_FriendsWho, &b"Lonely,".repeat(100_000))
        .await;
    let sent = rx.try_recv().expect("the request");
    assert!(sent.len() < 8192, "{}", sent.len());
    assert_eq!(sent.windows(6).filter(|w| w == b"Lonely").count(), 101);
}

/// `Corpse::EndLoot`: only who is looting a corpse ends the looting of it; anybody else changes nothing
/// (an emptied player corpse would be deleted, and with it the resurrection).
#[tokio::test]
async fn only_the_looter_ends_the_looting() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let looter = connected(&mut s, b"Looter", 1);
    let other = connected(&mut s, b"Other", 2);
    let mut loot = crate::corpse::CorpseLoot::empty(0, 0);
    loot.being_looted_by = Some(looter);
    s.entity.corpses.insert(
        700,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot,
            player: None,
        },
    );
    let corpse = 700u32.to_le_bytes();
    s.handle_end_loot_request(other, &corpse).await;
    let c = &s.entity.corpses[&700].loot;
    assert_eq!((c.being_looted_by, c.depop), (Some(looter), false));
    s.handle_end_loot_request(looter, &corpse).await;
    let c = &s.entity.corpses[&700].loot;
    assert_eq!((c.being_looted_by, c.depop), (None, true));
}

/// `DoEvolveItemToggle`: a character switches only an evolving item it holds.
#[tokio::test]
async fn an_evolving_item_is_switched_by_its_owner() {
    with_scratch(&[("character_evolving_items", "")], |db| async move {
        db.raw(&format!(
            "INSERT INTO {} (`id`, `character_id`, `item_id`, `activated`) VALUES (9, 1, 1001, 0)",
            db.t("character_evolving_items")
        ))
        .await;
        let (mut s, _) = server(0, db.clone(), vec![]);
        let owner = connected(&mut s, b"Owner", 1);
        let other = connected(&mut s, b"Other", 2);
        // the item itself: only who holds it may switch it (the row may still name the one who traded it away)
        let holds = |s: &mut Server, who: u16| {
            let item = crate::item_instance::test_item(1001, |_| {});
            let mut inst = crate::item_instance::ItemInstance::new(item, 1, &mut s.items.serials);
            inst.evolving.id = 9;
            s.cl(who).unwrap().items.inv.put_item(23, inst);
        };
        holds(&mut s, owner);
        let mut p = vec![0u8; 24];
        p[8..16].copy_from_slice(&9u64.to_le_bytes());
        p[20..24].copy_from_slice(&1u32.to_le_bytes());
        let activated =
            async || column(&db, "character_evolving_items", "activated", "id = 9").await;
        s.handle_evolve_item(other, &p).await;
        assert_eq!(activated().await, ["0"]);
        s.handle_evolve_item(owner, &p).await;
        assert_eq!(activated().await, ["1"]);
        // traded to the other player, the row not yet rewritten
        let inst = s.cl(owner).unwrap().items.inv.pop_item(23).unwrap();
        s.cl(other).unwrap().items.inv.put_item(23, inst);
        p[20..24].fill(0);
        s.handle_evolve_item(owner, &p).await;
        assert_eq!(activated().await, ["1"], "gone from its inventory");
        s.handle_evolve_item(other, &p).await;
        assert_eq!(activated().await, ["0"], "the new holder");
    })
    .await;
}

/// `Handle_OP_ShopRequest`: a feigned player and a charmed merchant get a closed window.
#[tokio::test]
async fn no_shop_while_feigned_or_at_a_charmed_merchant() {
    use crate::merchant::MerchantClick_Struct;
    crate::timer::set_for_test(0);
    let (mut s, _) = server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let id = connected(&mut s, b"Buyer", 1);
    let merchant = s.add_npc(crate::npc::Npc::new(
        std::sync::Arc::new(crate::npc_types::NpcType {
            name: "Seller".into(),
            class_: 41,
            merchanttype: 77,
            level: 30,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    ));
    let mut p: MerchantClick_Struct = crate::pod::zeroed();
    (p.npc_id, p.player_id) = (u32::from(merchant), u32::from(id));
    let answer = async |s: &mut Server| {
        s.cl(id).unwrap().outbox.clear();
        s.handle_shop_request(id, crate::pod::bytes(&p)).await;
        let c = s.cl(id).unwrap();
        let sent = c
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_ShopRequest)
            .expect("an answer");
        // MerchantClick_Struct.command: 1 opens the window
        u32::from_le_bytes(sent.1[8..12].try_into().unwrap())
    };
    assert_eq!(answer(&mut s).await, 1);
    s.cl(id).unwrap().combat.feigned = true;
    assert_eq!(answer(&mut s).await, 0, "feigned");
    let told = s
        .cl(id)
        .unwrap()
        .outbox
        .iter()
        .filter(|(_, d)| String::from_utf8_lossy(d).contains("cannot use a merchant"))
        .count();
    assert_eq!(told, 1, "told once");
    s.cl(id).unwrap().combat.feigned = false;
    s.entity.npcs.get_mut(&merchant).unwrap().pet = Some(crate::pets::PetState::new(
        id,
        b"Buyer".to_vec(),
        crate::pets::pet_type::CHARMED,
        0,
        0,
    ));
    assert_eq!(answer(&mut s).await, 0, "charmed");
}

/// `TraderOn`: a character that is a buyer does not become a trader.
#[tokio::test]
async fn a_buyer_is_no_trader() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let id = connected(&mut s, b"Both", 1);
    s.cl(id).unwrap().buyer.active = true;
    s.handle_trader(id, &crate::trader::act::TRADER_ON.to_le_bytes())
        .await;
    let c = s.cl(id).unwrap();
    assert!(!c.bazaar.trader);
    let said: String = c
        .outbox
        .iter()
        .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
        .collect();
    assert!(said.contains("Trader and Buyer"), "{said}");
}

/// `Handle_OP_Disarm`: nobody dead or zoning disarms, and trying ends invisibility.
#[tokio::test]
async fn disarming_needs_the_living_and_ends_invisibility() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let id = connected(&mut s, b"Rogue", 1);
    crate::player_skills::cap_every_skill(&mut s, id);
    let c = s.cl(id).unwrap();
    c.pp.skills[16] = 10;
    c.invisible = 1;
    c.combat.dead = true;
    let p: Vec<u8> = [u32::from(id), u32::from(id), 10, 0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    s.handle_disarm(id, &p);
    let c = s.cl(id).unwrap();
    assert!(!c.combat.ability2.active() && c.invisible == 1, "dead");
    (c.combat.dead, c.zoning) = (false, true);
    s.handle_disarm(id, &p);
    assert!(!s.cl(id).unwrap().combat.ability2.active(), "zoning");
    s.cl(id).unwrap().zoning = false;
    s.handle_disarm(id, &p);
    let c = s.cl(id).unwrap();
    assert!(c.combat.ability2.active() && c.invisible == 0);
}

/// `#guild delete` names the guild after deleting it, so one that is gone is "Invalid Guild", as the arm64 build of
/// gm_commands/guild.cpp does.
#[tokio::test]
async fn a_deleted_guild_is_named_invalid_guild() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, _, _) = guild_zone(&db, GUILD_LEADER).await;
        s.cl(id).unwrap().admin = 255;
        s.cl(id).unwrap().pp.gm = 1;
        s.command_dispatch(id, b"#guild delete 7", false).await;
        let said: String = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect();
        assert!(
            said.contains("Guild Successfully Deleted | Name: Invalid Guild (7)"),
            "{said}"
        );
    })
    .await;
}

/// `#guild delete` of a guild that stays (its bank holds items) tells nobody it is gone.
#[tokio::test]
async fn a_guild_command_that_cannot_delete_changes_nothing() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, _, _) = guild_zone(&db, GUILD_LEADER).await;
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        db.raw(&format!(
            "INSERT INTO {} (`guild_id`, `area`, `slot`, `item_id`) VALUES (7, 1, 0, 1001)",
            db.t("guild_bank")
        ))
        .await;
        s.cl(id).unwrap().admin = 255;
        s.cl(id).unwrap().pp.gm = 1;
        s.command_dispatch(id, b"#guild delete 7", false).await;
        let said: String = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect();
        assert!(said.contains("Guild Unsuccessfully Deleted"), "{said}");
        assert_eq!(s.cl(id).unwrap().guild_id, 7);
        let sent: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| u16::from_le_bytes([f[9], f[10]]))
            .collect();
        assert!(
            !sent.contains(&crate::servertalk::OP_DELETE_GUILD),
            "{sent:?}"
        );
    })
    .await;
}
/// `UpdateDbDeleteGuild`: a bank that cannot be read is not an empty one.
#[tokio::test]
async fn a_guild_is_not_deleted_when_its_bank_cannot_be_read() {
    let db = crate::itest::dead_db();
    let mut guilds = crate::guilds::GuildManager::default();
    guilds.guilds.insert(
        7,
        crate::guilds::Guild {
            id: 7,
            ..Default::default()
        },
    );
    assert!(!guilds.delete_guild(&db, 7).await);
    assert!(guilds.guild_exists(7));
}
/// An invitation ends with the next change of the character's membership, and a member accepts none.
#[tokio::test]
async fn an_invitation_does_not_outlive_a_membership() {
    with_scratch(&GUILD_TABLES, |db| async move {
        let (mut s, id, cid, _) = guild_zone(&db, 5).await;
        let accept = |guild: u32| {
            let mut p: crate::guilds::GuildInviteAccept_Struct = crate::pod::zeroed();
            (p.guild_id, p.response) = (guild, 3);
            crate::pod::bytes(&p).to_vec()
        };
        // for the guild it is in: the invitation is from before it joined
        s.guilds.record_invite(cid, 7, 3);
        s.handle_guild_invite_accept(id, &accept(7)).await;
        let rank = column(&db, "guild_members", "rank", &format!("char_id = {cid}")).await;
        assert_eq!(rank, ["5"]);
        // invited, then removed: the old invitation does not bring it back
        s.guilds.record_invite(cid, 7, 3);
        s.guilds.remove_member(&db, cid).await;
        s.cl(id).unwrap().guild_id = crate::guilds::GUILD_NONE;
        s.handle_guild_invite_accept(id, &accept(7)).await;
        let got = column(&db, "guild_members", "rank", &format!("char_id = {cid}")).await;
        assert!(got.is_empty(), "{got:?}");
        // a change made in another zone reaches this one through world
        s.guilds.record_invite(cid, 7, 3);
        let mut m: crate::guilds::ServerGuildCharRefresh_Struct = crate::pod::zeroed();
        (m.guild_id, m.char_id) = (crate::guilds::GUILD_NONE, cid);
        s.world_handle_guild_message(
            crate::servertalk::OP_GUILD_CHAR_REFRESH,
            crate::pod::bytes(&m),
        )
        .await;
        assert!(s.guilds.pending_invites.is_empty());
    })
    .await;
}
/// Both players must still point at each other: an entity id is given out again.
#[test]
fn a_duel_needs_both_sides() {
    let (mut s, _) = server(0, crate::itest::dead_db(), vec![]);
    let a = connected(&mut s, b"Asker", 1);
    let b = connected(&mut s, b"Asked", 2);
    let (wa, wb) = (u32::from(a), u32::from(b));
    s.handle_request_duel(a, &words(&[wb, wb]));
    // the id `a` is another player now
    s.cl(a).unwrap().duel_target = 0;
    s.handle_duel_accept(b, &words(&[wa, wb]));
    assert!(!s.cl(a).unwrap().dueling && !s.cl(b).unwrap().dueling);
    s.cl(a).unwrap().dueling = true;
    s.handle_duel_decline(b, &words(&[wa, wb, 0]));
    assert!(s.cl(a).unwrap().dueling, "not b's duel");
}
