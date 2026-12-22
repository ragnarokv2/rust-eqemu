//! Tests of leadership.rs: the tables, leadership exp on kills (with a mentor), the purchase.

use std::sync::Arc;

use eq_formulas::{Formulas, Vanilla};
use eq_rof2::ops::*;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::groups::Group;
use crate::leadership::*;
use crate::npc::Npc;
use crate::npc_types::NpcType;

/// Three players in group 1 ("Lead" leads, level 20) and an even-con NPC.
pub(crate) fn fixture() -> (Server, [u16; 3], u16) {
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
    s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
    let mut ids = [0u16; 3];
    let mut g = Group::new(1, "Lead".into());
    for (i, n) in ["Lead", "Bee", "Cee"].iter().enumerate() {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = n.as_bytes().to_vec();
        c.character_id = i as u32 + 1;
        c.level = 20;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 20;
        c.pp.level2 = 20;
        // the experience the level starts at
        let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 20);
        c.exp_enabled = true;
        c.data_loaded = true;
        ids[i] = s.entity.add_client(c);
        g.add_member(n.to_string(), i as u32 + 1, false);
    }
    s.groups.groups.insert(1, g);
    let t = NpcType {
        name: "Orc_a".into(),
        level: 20,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
    (s, ids, npc)
}

/// An even-con NPC for the exp split.
pub(crate) fn orc() -> Npc {
    let t = NpcType {
        name: "Orc_a".into(),
        level: 20,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    Npc::new(Arc::new(t), 0, [0.0; 4], None)
}

pub(crate) fn sent(s: &Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(o, _)| *o == op)
        .map(|(_, d)| d.clone())
        .collect()
}

#[test]
fn the_tables_match_upstream() {
    assert_eq!(LEADERSHIP_AA_COSTS[GROUP_AA_MARK_NPC], [1, 2, 3, 0, 0, 0]);
    assert_eq!(LEADERSHIP_AA_COSTS[RAID_AA_OFFENSE_ENHANCEMENT][4], 10);
    assert_eq!(LEADERSHIP_AA_COSTS[GROUP_AA_HEALTH_OF_TARGETS_TARGET][0], 7);
    assert_eq!(
        (
            hp_mana_bonus(2),
            regen_bonus(3),
            offense_bonus(5),
            offense_bonus(6)
        ),
        (60, 8, 40, 0)
    );
    assert_eq!(
        [
            max_banked_group_points(34),
            max_banked_group_points(35),
            max_banked_group_points(51)
        ],
        [4, 6, 8]
    );
    assert_eq!(
        [
            max_banked_raid_points(44),
            max_banked_raid_points(54),
            max_banked_raid_points(55)
        ],
        [6, 8, 10]
    );
}

#[test]
fn the_group_blob_is_the_ranks_with_zero_chars_added() {
    let mut blob = vec![b'0'; 64];
    blob[0] += 2;
    blob[4] += 1;
    let r = decode_group_aas(&blob);
    assert_eq!((r[0], r[1], r[2]), (2, 1, 0));
    assert_eq!(decode_group_aas(&blob[..63]), [0; 16]);
}

#[test]
fn leadership_exp_rolls_over_into_points() {
    let (mut s, [lead, ..], _) = fixture();
    let c = s.cl(lead).unwrap();
    add_leadership_exp(c, 999, 1999);
    assert_eq!(
        ({ c.pp.group_leadership_points }, {
            c.pp.raid_leadership_points
        }),
        (0, 0)
    );
    add_leadership_exp(c, 2, 3);
    assert_eq!(
        ({ c.pp.group_leadership_points }, {
            c.pp.group_leadership_exp
        }),
        (1, 1)
    );
    assert_eq!(
        ({ c.pp.raid_leadership_points }, {
            c.pp.raid_leadership_exp
        }),
        (1, 2)
    );
    assert_eq!(sent(&s, lead, OP_LeadershipExpUpdate).len(), 2);
}

#[tokio::test]
async fn a_kill_gives_the_leader_leadership_exp_and_costs_20_percent() {
    let (mut s, [lead, bee, _], _) = fixture();
    let base = s.entity.clients[&bee].pp.exp;
    s.split_group_exp(1, &orc(), 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    let plain = s.entity.clients[&bee].pp.exp - base;
    assert!(plain > 100, "a member takes exp: {plain}");
    // the leader has leadership exp off
    assert_eq!({ s.entity.clients[&lead].pp.group_leadership_exp }, 0);
    assert_eq!({ s.entity.clients[&lead].pp.exp } - base, plain);
    s.cl(lead).unwrap().pp.leadAAActive = 1;
    s.cl(lead).unwrap().pp.exp = base;
    s.split_group_exp(1, &orc(), 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    let c = &s.entity.clients[&lead];
    // 1000 per point / 250 kills per point
    assert_eq!({ c.pp.group_leadership_exp }, 4);
    let led = c.pp.exp - base;
    assert!(
        led.abs_diff((plain as f32 * 0.8) as u32) <= 1,
        "{led} of {plain}"
    );
    assert_eq!({ s.entity.clients[&bee].pp.group_leadership_exp }, 0);
    assert_eq!(sent(&s, lead, OP_LeadershipExpUpdate).len(), 1);
}

#[tokio::test]
async fn a_full_bank_stops_the_leadership_exp() {
    let (mut s, [lead, ..], _) = fixture();
    let n = orc();
    s.cl(lead).unwrap().pp.leadAAActive = 1;
    s.cl(lead).unwrap().pp.group_leadership_points = 4; // level 20: 4 banked at most
    s.split_group_exp(1, &n, 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    assert_eq!({ s.entity.clients[&lead].pp.group_leadership_exp }, 0);
    assert!(sent(&s, lead, OP_LeadershipExpUpdate).is_empty());
}

#[tokio::test]
async fn the_mentoree_gets_its_share() {
    let (mut s, [lead, bee, _], _) = fixture();
    let n = orc();
    s.cl(lead).unwrap().pp.leadAAActive = 1;
    let mut d = vec![0u8; 68];
    d[..4].copy_from_slice(&50i32.to_le_bytes());
    d[4..7].copy_from_slice(b"Bee");
    s.handle_group_mentor(lead, &d).await;
    assert_eq!(s.groups.get_group(1).unwrap().mentor_percent, 50);
    s.split_group_exp(1, &n, 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    assert_eq!({ s.entity.clients[&lead].pp.group_leadership_exp }, 2);
    assert_eq!({ s.entity.clients[&bee].pp.group_leadership_exp }, 2);
    // an empty name clears it
    s.handle_group_mentor(lead, &[0u8; 68]).await;
    let g = s.groups.get_group(1).unwrap();
    assert_eq!((g.mentor_name.as_str(), g.mentor_percent), ("", 0));
}

#[tokio::test]
async fn buying_a_leadership_ability() {
    let (mut s, [lead, ..], _) = fixture();
    let buy = |aa: u32| aa.to_le_bytes().to_vec();
    // no points
    s.handle_purchase_leadership_aa(lead, &buy(0)).await;
    assert!(sent(&s, lead, OP_UpdateLeadershipAA).is_empty());
    s.cl(lead).unwrap().pp.group_leadership_points = 4;
    s.handle_purchase_leadership_aa(lead, &buy(0)).await; // mark NPC rank 1: 1 point
    s.handle_purchase_leadership_aa(lead, &buy(0)).await; // rank 2: 2 points
    let c = &s.entity.clients[&lead];
    assert_eq!({ c.pp.leader_abilities.ranks[0] }, 2);
    assert_eq!({ c.pp.group_leadership_points }, 1);
    let p = sent(&s, lead, OP_UpdateLeadershipAA);
    assert_eq!(p.len(), 2);
    let w = |p: &[u8], i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!((w(&p[1], 0), w(&p[1], 1), w(&p[1], 2)), (0, 2, 1));
    // rank 3 costs 3: refused, and so are a bad id and a short packet
    s.handle_purchase_leadership_aa(lead, &buy(0)).await;
    s.handle_purchase_leadership_aa(lead, &buy(32)).await;
    s.handle_purchase_leadership_aa(lead, &[0, 0]).await;
    assert_eq!({ s.entity.clients[&lead].pp.leader_abilities.ranks[0] }, 2);
    // a raid ability is paid with raid points
    s.cl(lead).unwrap().pp.raid_leadership_points = 9;
    s.handle_purchase_leadership_aa(lead, &buy(24)).await; // raid offense: 6
    let c = &s.entity.clients[&lead];
    assert_eq!({ c.pp.leader_abilities.ranks[24] }, 1);
    assert_eq!({ c.pp.raid_leadership_points }, 3);
    assert_eq!({ c.pp.group_leadership_points }, 1);
    // an ability with one rank cannot go on
    s.cl(lead).unwrap().pp.group_leadership_points = 9;
    s.handle_purchase_leadership_aa(lead, &buy(1)).await;
    s.handle_purchase_leadership_aa(lead, &buy(1)).await;
    assert_eq!({ s.entity.clients[&lead].pp.leader_abilities.ranks[1] }, 1);
    assert_eq!({ s.entity.clients[&lead].pp.group_leadership_points }, 7);
}

fn set_rank(s: &mut Server, id: u16, aa: usize, rank: u32) {
    let c = s.cl(id).unwrap();
    let mut r = c.pp.leader_abilities.ranks;
    r[aa] = rank;
    c.pp.leader_abilities.ranks = r;
}

#[tokio::test]
async fn the_leaders_ranks_reach_every_member() {
    let (mut s, [lead, bee, cee], _) = fixture();
    let buy = 9u32.to_le_bytes(); // offense enhancement: 4 points for rank 1
    s.cl(lead).unwrap().pp.group_leadership_points = 4;
    s.handle_purchase_leadership_aa(lead, &buy).await;
    assert_eq!(s.groups.get_group(1).unwrap().leader_aas[9], 1);
    for id in [lead, bee, cee] {
        let p: Vec<_> = sent(&s, id, OP_GroupUpdate)
            .into_iter()
            .filter(|p| u32::from_le_bytes(p[..4].try_into().unwrap()) == 10)
            .collect();
        assert_eq!(p.len(), 1, "one AA update each");
        // GroupJoin_Struct: action, yourname, membername, then the 16 ranks at 132
        assert_eq!(
            u32::from_le_bytes(p[0][132 + 9 * 4..][..4].try_into().unwrap()),
            1
        );
        assert_eq!(
            &p[0][4..4 + 3],
            s.entity.clients[&id].name.get(..3).unwrap()
        );
    }
    // a member who zones in gets them with the group packet
    let g = s.groups.get_group(1).unwrap().clone();
    crate::groups::send_group_update_packet(s.cl(bee).unwrap(), &g);
    let up = sent(&s, bee, OP_GroupUpdate);
    let last = up.last().unwrap();
    assert_eq!(
        u32::from_le_bytes(last[452 + 9 * 4..][..4].try_into().unwrap()),
        1
    );
}

#[tokio::test]
async fn the_bonuses_need_three_in_the_group_and_follow_the_ranks() {
    let (mut s, [lead, bee, _], _) = fixture();
    let max = |s: &Server, id: u16| s.entity.clients[&id].max_hp;
    for id in [lead, bee] {
        let (d, r) = (&s.combat_data, &s.rules);
        s.entity.clients.get_mut(&id).unwrap().calc_bonuses(d, r);
    }
    let before = max(&s, bee);
    set_rank(&mut s, lead, GROUP_AA_HEALTH_ENHANCEMENT, 2);
    set_rank(&mut s, lead, GROUP_AA_HEALTH_REGENERATION, 3);
    set_rank(&mut s, lead, GROUP_AA_OFFENSE_ENHANCEMENT, 5);
    set_rank(&mut s, lead, GROUP_AA_MANA_ENHANCEMENT, 1);
    s.group_aas_changed(1).await;
    let b = s.entity.clients[&bee].lead_bonus;
    assert_eq!((b.hp, b.mana, b.regen, b.offense), (60, 30, 8, 40));
    assert_eq!(max(&s, bee), before + 60);
    // regeneration is a plain add to the base
    let (data, rules) = (&s.combat_data, &s.rules);
    let with = s.entity.clients[&bee].calc_hp_regen(data, rules, true);
    s.cl(bee).unwrap().lead_bonus.regen = 0;
    let without = s.entity.clients[&bee].calc_hp_regen(&s.combat_data, &s.rules, true);
    assert_eq!(with - without, 8);
    s.cl(bee).unwrap().lead_bonus.regen = 8;
    // the leader's ATK
    let m = crate::combat::client_mob(&s.entity.clients[&bee], &s.combat_data, &s.rules);
    assert_eq!(m.atk, m.itembonuses.atk + 40);
    // two in the group: nothing
    s.remove_group_member(1, "Cee").await;
    s.refresh_lead_bonuses();
    assert_eq!(s.entity.clients[&bee].lead_bonus, LeadBonus::default());
    assert_eq!(max(&s, bee), before);
}

#[tokio::test]
async fn the_npc_health_and_hott_packets() {
    let (mut s, [lead, bee, cee], npc) = fixture();
    let pkt = [1u8, 2, 3, 4, 5, 6];
    let mobhealth = |s: &Server, id| sent(s, id, OP_MobHealth).len();
    // the group's assist target, no AA: only the targeters hear
    s.groups.get_group_mut(1).unwrap().roles.assist_target = npc;
    s.cl(cee).unwrap().combat.target = Some(npc);
    s.queue_mob_health(npc, &pkt);
    assert_eq!(
        [mobhealth(&s, lead), mobhealth(&s, bee), mobhealth(&s, cee)],
        [0, 0, 1]
    );
    // with the AA the others hear it too (and the targeter once)
    s.groups.get_group_mut(1).unwrap().leader_aas[GROUP_AA_NPC_HEALTH] = 1;
    s.queue_mob_health(npc, &pkt);
    assert_eq!(
        [mobhealth(&s, lead), mobhealth(&s, bee), mobhealth(&s, cee)],
        [1, 1, 2]
    );
    // a mob that is neither the assist target nor marked stays quiet
    s.groups.get_group_mut(1).unwrap().roles.assist_target = 0;
    s.queue_mob_health(npc, &pkt);
    assert_eq!([mobhealth(&s, lead), mobhealth(&s, bee)], [1, 1]);
    // marked: the same
    s.groups.get_group_mut(1).unwrap().roles.marked[0] = npc;
    s.queue_mob_health(npc, &pkt);
    assert_eq!(mobhealth(&s, lead), 2);
    // HoTT: lead targets the NPC, the NPC targets Bee: lead hears about Bee
    s.cl(lead).unwrap().combat.target = Some(npc);
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(bee);
    let n = mobhealth(&s, lead);
    s.queue_mob_health(bee, &pkt);
    assert_eq!(mobhealth(&s, lead), n + 1);
}

#[tokio::test]
async fn inspect_buffs_needs_the_ability_and_three_members() {
    let (mut s, [lead, bee, _], _) = fixture();
    let mut d = [0u8; 8];
    d[..4].copy_from_slice(&6u32.to_le_bytes());
    s.cl(lead).unwrap().combat.target = Some(bee);
    s.handle_do_group_leadership_ability(lead, &d).await;
    assert!(
        sent(&s, lead, OP_InspectBuffs).is_empty(),
        "no rank, no packet"
    );
    s.groups.get_group_mut(1).unwrap().leader_aas[GROUP_AA_INSPECT_BUFFS] = 1;
    s.handle_do_group_leadership_ability(lead, &d).await;
    let p = sent(&s, lead, OP_InspectBuffs);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].len(), 336);
    // a target that is not a player: nothing
    s.cl(lead).unwrap().combat.target = None;
    s.handle_do_group_leadership_ability(lead, &d).await;
    assert_eq!(sent(&s, lead, OP_InspectBuffs).len(), 1);
}

/// The fixture's three players as a raid: Lead leads the raid and the (leaderless) raid group 0 is Bee's.
/// `pad` more members from nowhere make the raid bigger.
fn raid_fixture(pad: usize) -> (Server, [u16; 3]) {
    let (mut s, ids, _) = fixture();
    s.groups.groups.clear();
    let mut r = crate::raids::Raid::new(7, "Lead");
    let m = |name: &str, group: u32, gl: bool, rl: bool| crate::raids::RaidMember {
        name: name.into(),
        group,
        level: 20,
        is_group_leader: gl,
        is_raid_leader: rl,
        ..Default::default()
    };
    r.members
        .push(m("Lead", crate::raids::RAID_GROUPLESS, false, true));
    r.members.push(m("Bee", 0, true, false));
    r.members.push(m("Cee", 0, false, false));
    r.members.push(m("Dee", 0, false, false));
    for i in 0..pad {
        r.members.push(m(
            &format!("Far{i}"),
            crate::raids::RAID_GROUPLESS,
            false,
            false,
        ));
    }
    s.raids.raids.insert(7, r);
    (s, ids)
}

fn raid_aa_packets(s: &Server, id: u16) -> Vec<Vec<u8>> {
    sent(s, id, OP_RaidUpdate)
        .into_iter()
        .filter(|p| u32::from_le_bytes(p[..4].try_into().unwrap()) == RAID_SET_LEADER_ABILITIES)
        .collect()
}

#[tokio::test]
async fn a_raid_group_leaders_ranks_reach_the_raid_group() {
    let (mut s, [lead, bee, cee]) = raid_fixture(0);
    s.raid_sync_leadership().await;
    // everybody in the zone was told once (an empty state)
    assert_eq!(raid_aa_packets(&s, cee).len(), 1);
    s.raid_sync_leadership().await;
    assert_eq!(
        raid_aa_packets(&s, cee).len(),
        1,
        "nothing changed, nothing sent"
    );
    // Bee buys health enhancement rank 1 for 4 group points
    s.cl(bee).unwrap().pp.group_leadership_points = 4;
    s.handle_purchase_leadership_aa(bee, &11u32.to_le_bytes())
        .await;
    assert_eq!(s.raids.raids[&7].group_aa[0][11], 1);
    let p = raid_aa_packets(&s, cee);
    assert_eq!(p.len(), 2);
    // action, two names, then the group ranks (132) and the raid ranks (196)
    assert_eq!(
        u32::from_le_bytes(p[1][132 + 11 * 4..][..4].try_into().unwrap()),
        1
    );
    assert_eq!(&p[1][4..7], b"Cee");
    // the raid leader is in no group: its packet has no group ranks, and is not resent
    assert_eq!(raid_aa_packets(&s, lead).len(), 1);
    // four in the raid group: the bonus is there for its members, not for the leader
    assert_eq!(s.entity.clients[&cee].lead_bonus.hp, 30);
    assert_eq!(s.entity.clients[&lead].lead_bonus.hp, 0);
    // buffs of the group members can be inspected with the ability
    s.raids.raids.get_mut(&7).unwrap().group_aa[0][GROUP_AA_INSPECT_BUFFS] = 1;
    s.cl(cee).unwrap().combat.target = Some(bee);
    let mut d = [0u8; 8];
    d[..4].copy_from_slice(&6u32.to_le_bytes());
    s.handle_do_group_leadership_ability(cee, &d).await;
    assert_eq!(sent(&s, cee, OP_InspectBuffs).len(), 1);
}

/// `Raid::SendRaidMoveAll` (raids.cpp:1297) and `Raid::GroupUpdate` (:1446) send a member moved out of all raid
/// groups no `raidSetLeaderAbilities` (the raid's ranks come with the make-leader); a change of the raid leader's ranks still reaches it (`SendAllRaidLeadershipAA`, :1636).
#[tokio::test]
async fn leaving_a_raid_group_sends_no_ranks() {
    let (mut s, [lead, _, cee]) = raid_fixture(0);
    s.raid_sync_leadership().await;
    s.raids.raids.get_mut(&7).unwrap().members[2].group = crate::raids::RAID_GROUPLESS;
    s.raid_sync_leadership().await;
    assert_eq!(raid_aa_packets(&s, cee).len(), 1);
    // the raid ranks are the raid leader's own (`Raid::UpdateRaidAAs`, raids.cpp:465)
    s.cl(lead).unwrap().pp.leader_abilities.ranks[26] = 1;
    s.raid_sync_leadership().await;
    assert_eq!(raid_aa_packets(&s, cee).len(), 2);
}

#[tokio::test]
async fn the_raid_leaders_ranks_need_eighteen() {
    let (mut s, [lead, _, cee]) = raid_fixture(0);
    s.cl(lead).unwrap().pp.raid_leadership_points = 6;
    s.handle_purchase_leadership_aa(lead, &26u32.to_le_bytes())
        .await; // raid health enhancement
    assert_eq!(s.raids.raids[&7].raid_aa[10], 1);
    assert_eq!(s.entity.clients[&cee].lead_bonus.hp, 0, "four in the raid");
    // 14 more members make 18
    let r = s.raids.raids.get_mut(&7).unwrap();
    for i in 0..14 {
        r.members.push(crate::raids::RaidMember {
            name: format!("Far{i}"),
            group: crate::raids::RAID_GROUPLESS,
            ..Default::default()
        });
    }
    s.raid_sync_leadership().await;
    assert_eq!(s.entity.clients[&cee].lead_bonus.hp, 30);
    // the raid ranks came to the member with the raid packet
    let last = raid_aa_packets(&s, cee).pop().unwrap();
    assert_eq!(
        u32::from_le_bytes(last[196 + 10 * 4..][..4].try_into().unwrap()),
        1
    );
}

#[tokio::test]
async fn raid_leaders_and_raid_group_leaders_earn_leadership_exp() {
    let (mut s, [lead, bee, cee]) = raid_fixture(14);
    for id in [lead, bee] {
        s.cl(id).unwrap().pp.leadAAActive = 1;
    }
    // the raid group 0 has Bee as mentoree of nobody yet; Cee is the mentoree at 50%
    let mut d = vec![0u8; 68];
    d[..4].copy_from_slice(&50i32.to_le_bytes());
    d[4..7].copy_from_slice(b"Cee");
    s.handle_group_mentor(bee, &d).await;
    assert_eq!(s.raids.raids[&7].group_mentor[0], ("Cee".to_string(), 50));
    s.split_raid_exp(7, &orc(), 6000, crate::death::EXP_SOURCE_KILL)
        .await;
    // the raid leader gets raid exp only: 2000 per point / 250 kills
    assert_eq!(
        ({ s.entity.clients[&lead].pp.raid_leadership_exp }, {
            s.entity.clients[&lead].pp.group_leadership_exp
        }),
        (8, 0)
    );
    // the group leader gets group exp, half of it to the mentoree
    assert_eq!({ s.entity.clients[&bee].pp.group_leadership_exp }, 2);
    assert_eq!({ s.entity.clients[&cee].pp.group_leadership_exp }, 2);
    // a raid under eighteen: the leader earns nothing
    let (mut s, [lead, ..]) = raid_fixture(0);
    s.cl(lead).unwrap().pp.leadAAActive = 1;
    s.split_raid_exp(7, &orc(), 6000, crate::death::EXP_SOURCE_KILL)
        .await;
    assert_eq!({ s.entity.clients[&lead].pp.raid_leadership_exp }, 0);
}

/// The ranks and the group blob reach the database and read back (scratch `zz_` tables).
#[tokio::test]
async fn the_ranks_are_saved_and_read_back() {
    use crate::itest::{Scratch, with_scratch_at};
    use eq_db_repos::tables::character_leadership_abilities::CharacterLeadershipAbilities;
    use eq_db_repos::tables::group_leaders::GroupLeaders;

    with_scratch_at(
        Scratch("zz_"),
        &[
            ("character_leadership_abilities", ""),
            ("group_leaders", ""),
        ],
        |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut ids = vec![];
            let mut g = Group::new(1, "Lead".into());
            for (i, n) in ["Lead", "Bee", "Cee"].iter().enumerate() {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = ClientState::Connected;
                c.conn_state = ConnState::ClientConnectFinished;
                c.name = n.as_bytes().to_vec();
                c.character_id = 900_000 + i as u32;
                ids.push(s.entity.add_client(c));
                g.add_member(n.to_string(), 900_000 + i as u32, false);
            }
            s.groups.groups.insert(1, g);
            let mut conn = db.conn().await.unwrap();
            db.repo::<GroupLeaders>()
                .replace_one(
                    &mut conn,
                    &GroupLeaders {
                        gid: 1,
                        leadername: "Lead".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            drop(conn);
            let lead = ids[0];
            s.cl(lead).unwrap().pp.group_leadership_points = 6;
            s.handle_purchase_leadership_aa(lead, &0u32.to_le_bytes())
                .await;
            s.handle_purchase_leadership_aa(lead, &0u32.to_le_bytes())
                .await;
            s.handle_purchase_leadership_aa(lead, &1u32.to_le_bytes())
                .await;
            let mut conn = db.conn().await.unwrap();
            let rows = db
                .repo::<CharacterLeadershipAbilities>()
                .get_where(&mut conn, "id = 900000 ORDER BY slot")
                .await
                .unwrap();
            let got: Vec<(u16, u16)> = rows.iter().map(|r| (r.slot, r.rank_)).collect();
            assert_eq!(got, vec![(0, 2), (1, 1)]);
            // the group's row holds the ranks with '0' added to every byte; the group reads them back
            let row = db
                .repo::<GroupLeaders>()
                .get_where(&mut conn, "gid = 1")
                .await
                .unwrap()
                .remove(0);
            assert_eq!(row.leadershipaa.len(), 64);
            assert_eq!(row.leadershipaa[0], b'0' + 2);
            let r = decode_group_aas(&row.leadershipaa);
            assert_eq!((r[0], r[1], r[2]), (2, 1, 0));
            assert_eq!(s.groups.get_group(1).unwrap().leader_aas, r);
        },
    )
    .await;
}

/// `Group::SplitExp` (exp.cpp:1121): the highest level and the member count are the group's, a bot's too. A bot of
/// level 60 in a group of level 20 players makes a level 20 kill gray (nobody gets experience); at level 20 the
/// bot counts as a fourth member in the split and the players get their shares.
#[tokio::test]
async fn a_bot_in_the_group_counts_for_the_split() {
    let (mut s, [_, bee, _], _) = fixture();
    let row = eq_db_repos::tables::bot_data::BotData {
        bot_id: 7,
        owner_id: 1,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 60,
        ..Default::default()
    };
    let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
    s.groups
        .groups
        .get_mut(&1)
        .unwrap()
        .members
        .push(crate::groups::GroupMember {
            name: "Botty".into(),
            character_id: 0,
            is_merc: false,
            roles: 0,
        });
    let base = s.entity.clients[&bee].pp.exp;
    s.split_group_exp(1, &orc(), 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    let exp = s.entity.clients[&bee].pp.exp;
    assert_eq!(exp, base, "gray against the bot's level");
    s.entity.npcs.get_mut(&bot).unwrap().level = 20;
    s.split_group_exp(1, &orc(), 3000, crate::death::EXP_SOURCE_KILL)
        .await;
    let exp = s.entity.clients[&bee].pp.exp;
    assert!(exp > base, "a white kill pays");
}
