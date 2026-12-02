//! Group and raid leadership AAs (zone/aa.h, aa.cpp, exp.cpp, client.cpp, client_packet.cpp, groups.cpp,
//! raids.cpp - upstream 1d9cb5c): the ability indexes and costs, leadership exp (`CalculateLeadershipExp`,
//! `SetLeadershipEXP`, the group mentor's share), `OP_PurchaseLeadershipAA` and the save of the ranks, the
//! group mentor (`OP_GroupMentor`) and the bonus tables the abilities give.

use eq_db_repos::tables::character_leadership_abilities::CharacterLeadershipAbilities;
use eq_rof2::ops::*;
/// `LeadershipExpUpdate_Struct` (32 bytes)
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct LeadershipExpUpdate_Struct {
    pub unknown0000: u32,
    pub group_leadership_exp: u32,
    pub group_leadership_points: u32,
    pub unknown0012: u32,
    pub unknown0016: u32,
    pub raid_leadership_exp: u32,
    pub raid_leadership_points: u32,
    pub unknown0028: u32,
}
unsafe impl Pod for LeadershipExpUpdate_Struct {}

/// `UpdateLeadershipAA_Struct`
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct UpdateLeadershipAA_Struct {
    pub ability_id: u32,
    pub new_rank: u32,
    pub pointsleft: u32,
}
unsafe impl Pod for UpdateLeadershipAA_Struct {}

use crate::Server;
use crate::db::ok;
use crate::pod::{self, Pod};
use crate::worldserver::chat;

// leadership AA indexes (aa.h); the raid ones are the group ones' successors from 16 on
pub const GROUP_AA_MARK_NPC: usize = 0;
pub const GROUP_AA_NPC_HEALTH: usize = 1;
pub const GROUP_AA_DELEGATE_MAIN_ASSIST: usize = 2;
pub const GROUP_AA_DELEGATE_MARK_NPC: usize = 3;
pub const GROUP_AA_INSPECT_BUFFS: usize = 6;
pub const GROUP_AA_SPELL_AWARENESS: usize = 8;
pub const GROUP_AA_OFFENSE_ENHANCEMENT: usize = 9;
pub const GROUP_AA_MANA_ENHANCEMENT: usize = 10;
pub const GROUP_AA_HEALTH_ENHANCEMENT: usize = 11;
pub const GROUP_AA_HEALTH_REGENERATION: usize = 12;
pub const GROUP_AA_FIND_PATH_TO_PC: usize = 13;
pub const GROUP_AA_HEALTH_OF_TARGETS_TARGET: usize = 14;
pub const RAID_AA_MARK_NPC: usize = 16;
pub const RAID_AA_NPC_HEALTH: usize = 17;
pub const RAID_AA_DELEGATE_MAIN_ASSIST: usize = 18;
pub const RAID_AA_DELEGATE_MARK_NPC: usize = 19;
pub const RAID_AA_SPELL_AWARENESS: usize = 23;
pub const RAID_AA_OFFENSE_ENHANCEMENT: usize = 24;
pub const RAID_AA_MANA_ENHANCEMENT: usize = 25;
pub const RAID_AA_HEALTH_ENHANCEMENT: usize = 26;
pub const RAID_AA_HEALTH_REGENERATION: usize = 27;
pub const RAID_AA_FIND_PATH_TO_PC: usize = 28;
pub const RAID_AA_HEALTH_OF_TARGETS_TARGET: usize = 29;
/// `_maxLeaderAA`
pub const MAX_LEADER_AA: usize = 32;
pub const MAX_LEADERSHIP_TIERS: usize = 6;

/// `LeadershipAACosts` (each progression ends with a 0)
pub const LEADERSHIP_AA_COSTS: [[u8; MAX_LEADERSHIP_TIERS]; MAX_LEADER_AA] = [
    [1, 2, 3, 0, 0, 0],
    [2, 0, 0, 0, 0, 0],
    [4, 0, 0, 0, 0, 0],
    [4, 0, 0, 0, 0, 0],
    [4, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [4, 6, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [6, 0, 0, 0, 0, 0],
    [4, 5, 6, 7, 8, 0],
    [4, 6, 8, 0, 0, 0],
    [4, 6, 8, 0, 0, 0],
    [4, 6, 8, 0, 0, 0],
    [4, 0, 0, 0, 0, 0],
    [7, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [5, 6, 7, 0, 0, 0],
    [4, 0, 0, 0, 0, 0],
    [6, 7, 8, 0, 0, 0],
    [6, 6, 6, 0, 0, 0],
    [6, 6, 6, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [8, 0, 0, 0, 0, 0],
    [6, 7, 8, 9, 10, 0],
    [6, 8, 10, 0, 0, 0],
    [6, 8, 10, 0, 0, 0],
    [6, 8, 10, 0, 0, 0],
    [5, 0, 0, 0, 0, 0],
    [9, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0],
];

/// `GROUP_EXP_PER_POINT`, `RAID_EXP_PER_POINT` (common/features.h)
pub const GROUP_EXP_PER_POINT: u64 = 1000;
pub const RAID_EXP_PER_POINT: u64 = 2000;

/// `Chat::LeaderShip`
const CHAT_LEADERSHIP: u32 = 330;
/// string ids (string_ids.h)
const GAIN_GROUP_LEADERSHIP_POINT: u32 = 8585;
const GAIN_RAID_LEADERSHIP_POINT: u32 = 8589;
const MAX_GROUP_LEADERSHIP_POINTS: u32 = 8584;
const MAX_RAID_LEADERSHIP_POINTS: u32 = 8591;
const GAIN_GROUP_LEADERSHIP_EXP: u32 = 8788;
const GAIN_RAID_LEADERSHIP_EXP: u32 = 8789;

/// `MaxBankedGroupLeadershipPoints`
pub fn max_banked_group_points(level: u8) -> u32 {
    match level {
        0..=34 => 4,
        35..=50 => 6,
        _ => 8,
    }
}

/// `MaxBankedRaidLeadershipPoints`
pub fn max_banked_raid_points(level: u8) -> u32 {
    match level {
        0..=44 => 6,
        45..=54 => 8,
        _ => 10,
    }
}

/// The health and mana enhancement of a rank (aa.cpp)
pub fn hp_mana_bonus(rank: u32) -> i32 {
    match rank {
        1 => 30,
        2 => 60,
        3 => 100,
        _ => 0,
    }
}

/// The health regeneration of a rank
pub fn regen_bonus(rank: u32) -> i32 {
    match rank {
        1 => 4,
        2 => 6,
        3 => 8,
        _ => 0,
    }
}

/// The offense (ATK) enhancement of a rank
pub fn offense_bonus(rank: u32) -> i32 {
    match rank {
        1 => 10,
        2 => 19,
        3 => 28,
        4 => 34,
        5 => 40,
        _ => 0,
    }
}

/// Which leadership exp a kill feeds (`IsLeadershipEXPOn`'s branches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadKind {
    /// the leader of a group of three or more
    Group,
    /// the leader of a raid of 18 or more (raid exp only)
    RaidLeader,
    /// the leader of a raid group of three or more
    RaidGroup,
}

/// What `CalculateLeadershipExp` reads from the group or raid: the kind and the mentoree, already
/// checked (a mentor percent, the mentoree here and below its banked point cap): (entity id, percent).
#[derive(Clone, Copy, Debug)]
pub struct LeadExpCtx {
    pub kind: LeadKind,
    pub mentor: Option<(u16, i32)>,
}

/// `Client::SendLeadershipEXPUpdate`
pub fn send_leadership_exp_update(c: &mut crate::client::Client) {
    let mut eu: LeadershipExpUpdate_Struct = pod::zeroed();
    eu.group_leadership_exp = c.pp.group_leadership_exp;
    eu.group_leadership_points = c.pp.group_leadership_points;
    eu.raid_leadership_exp = c.pp.raid_leadership_exp;
    eu.raid_leadership_points = c.pp.raid_leadership_points;
    c.queue(OP_LeadershipExpUpdate, pod::to_vec(&eu));
}

/// `Client::SetLeadershipEXP`
pub fn set_leadership_exp(c: &mut crate::client::Client, mut group_exp: u64, mut raid_exp: u64) {
    while group_exp >= GROUP_EXP_PER_POINT {
        group_exp -= GROUP_EXP_PER_POINT;
        c.pp.group_leadership_points += 1;
        c.message_string(CHAT_LEADERSHIP, GAIN_GROUP_LEADERSHIP_POINT);
    }
    while raid_exp >= RAID_EXP_PER_POINT {
        raid_exp -= RAID_EXP_PER_POINT;
        c.pp.raid_leadership_points += 1;
        c.message_string(CHAT_LEADERSHIP, GAIN_RAID_LEADERSHIP_POINT);
    }
    c.pp.group_leadership_exp = group_exp as u32;
    c.pp.raid_leadership_exp = raid_exp as u32;
    send_leadership_exp_update(c);
}

/// `Client::AddLeadershipEXP`
pub fn add_leadership_exp(c: &mut crate::client::Client, group_exp: u64, raid_exp: u64) {
    let (g, r) = (
        u64::from(c.pp.group_leadership_exp),
        u64::from(c.pp.raid_leadership_exp),
    );
    set_leadership_exp(c, g + group_exp, r + raid_exp);
}

/// The side effects of `Client::CalculateLeadershipExp` (the 80% share of the kill is the exp formula's
/// `leadership_on`). The mentoree's share is left in `lead_mentor_out` for the server to hand over.
pub fn calculate_leadership_exp(
    c: &mut crate::client::Client,
    rules: &crate::rules::Rules,
    ctx: LeadExpCtx,
) {
    let group_rate = rules.i("Character:KillsPerGroupLeadershipAA");
    let raid_rate = rules.i("Character:KillsPerRaidLeadershipAA");
    if ctx.kind == LeadKind::RaidLeader {
        if c.pp.raid_leadership_points < max_banked_raid_points(c.level) && raid_rate > 0 {
            add_leadership_exp(c, 0, RAID_EXP_PER_POINT / raid_rate as u64);
            c.message_string(CHAT_LEADERSHIP, GAIN_RAID_LEADERSHIP_EXP);
        } else {
            c.message_string(CHAT_LEADERSHIP, MAX_RAID_LEADERSHIP_POINTS);
        }
        return;
    }
    if c.pp.group_leadership_points < max_banked_group_points(c.level) && group_rate > 0 {
        let mut exp = GROUP_EXP_PER_POINT / group_rate as u64;
        if let Some((mentoree, percent)) = ctx.mentor {
            let share = (exp as f32 * (percent as f32 / 100.0)) as u64;
            exp -= share;
            c.lead_mentor_out = Some((mentoree, share));
        }
        if exp > 0 {
            add_leadership_exp(c, exp, 0);
            c.message_string(CHAT_LEADERSHIP, GAIN_GROUP_LEADERSHIP_EXP);
        }
    } else {
        c.message_string(CHAT_LEADERSHIP, MAX_GROUP_LEADERSHIP_POINTS);
    }
}

/// `Database::Decode` of the `group_leaders.leadershipaa` blob: the 64 bytes with `'0'` added to each
/// (anything else is no abilities, like `GetGroupLeadershipInfo`).
pub fn decode_group_aas(blob: &[u8]) -> [u32; 16] {
    let mut out = [0u32; 16];
    if blob.len() == 64 {
        for (i, o) in out.iter_mut().enumerate() {
            let b = |k: usize| blob[i * 4 + k].wrapping_sub(b'0');
            *o = u32::from_le_bytes([b(0), b(1), b(2), b(3)]);
        }
    }
    out
}

/// `GroupMentor_Struct`
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GroupMentor_Struct {
    pub percent: i32,
    pub name: [i8; 64],
}
unsafe impl Pod for GroupMentor_Struct {}

impl Server {
    /// `ZoneDatabase::SaveCharacterLeadershipAbilities`: a row for every owned rank.
    pub(crate) async fn save_leadership_abilities(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let ranks = c.pp.leader_abilities.ranks;
        let character_id = c.character_id;
        let rows: Vec<CharacterLeadershipAbilities> = ranks
            .iter()
            .enumerate()
            .filter(|(_, r)| **r > 0)
            .map(|(slot, r)| CharacterLeadershipAbilities {
                id: character_id,
                slot: slot as u16,
                rank_: *r as u16,
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        let db = self.db.clone();
        ok(
            async {
                let mut conn = db.conn().await?;
                db.repo::<CharacterLeadershipAbilities>()
                    .replace_many(&mut conn, &rows)
                    .await
            }
            .await,
            "SaveCharacterLeadershipAbilities",
        );
    }

    /// Handle_OP_PurchaseLeadershipAA
    pub(crate) async fn handle_purchase_leadership_aa(&mut self, id: u16, d: &[u8]) {
        let Some(aaid) = pod::read::<u32>(d).filter(|_| d.len() == 4) else {
            return;
        };
        let aaid = aaid as usize;
        if aaid >= MAX_LEADER_AA {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let current = c.pp.leader_abilities.ranks[aaid] as usize;
        if current >= MAX_LEADERSHIP_TIERS {
            c.message(chat::RED, "This ability can be trained no further.");
            return;
        }
        let cost = u32::from(LEADERSHIP_AA_COSTS[aaid][current]);
        if cost == 0 {
            c.message(chat::RED, "This ability can be trained no further.");
            return;
        }
        let raid = aaid >= RAID_AA_MARK_NPC;
        let points = if raid {
            c.pp.raid_leadership_points
        } else {
            c.pp.group_leadership_points
        };
        if cost > points {
            c.message(
                chat::RED,
                "You do not have enough points to purchase this ability.",
            );
            return;
        }
        let left = points - cost;
        if raid {
            c.pp.raid_leadership_points = left;
        } else {
            c.pp.group_leadership_points = left;
        }
        let mut ranks = c.pp.leader_abilities.ranks;
        ranks[aaid] += 1;
        c.pp.leader_abilities.ranks = ranks;
        let mut u: UpdateLeadershipAA_Struct = pod::zeroed();
        u.ability_id = aaid as u32;
        u.new_rank = ranks[aaid];
        u.pointsleft = left;
        c.queue(OP_UpdateLeadershipAA, pod::to_vec(&u));
        self.save_leadership_abilities(id).await;
        self.leadership_ranks_changed(id, raid).await;
    }

    /// Handle_OP_GroupMentor (the group's part)
    pub(crate) async fn handle_group_mentor(&mut self, id: u16, d: &[u8]) {
        let Some(gm) = pod::read::<GroupMentor_Struct>(d)
            .filter(|_| d.len() == core::mem::size_of::<GroupMentor_Struct>())
        else {
            return;
        };
        let mut name = pod::cstr(&gm.name);
        name.truncate(63);
        let name = String::from_utf8_lossy(&name).to_string();
        let percent = { gm.percent };
        let Some(gid) = self.group_id_of_client(id) else {
            return;
        };
        let (name, percent) = if name.is_empty() {
            (String::new(), 0)
        } else {
            (name, percent)
        };
        if let Some(g) = self.groups.get_group_mut(gid) {
            g.mentor_name = name.clone();
            g.mentor_percent = percent;
        }
        self.group_leaders_set(gid, "mentoree", &name).await;
        self.group_leaders_set(gid, "mentor_percent", &percent.to_string())
            .await;
    }

    /// The exp context of a group member who is leading (`IsLeadershipEXPOn` and the mentoree), if any.
    pub(crate) fn leadership_exp_ctx(&self, id: u16) -> Option<LeadExpCtx> {
        let c = self.entity.clients.get(&id)?;
        if c.pp.leadAAActive == 0 {
            return None;
        }
        let name = String::from_utf8_lossy(&c.name).to_string();
        let g = self.groups.get_group_by_client_name(&name)?;
        if !(g.is_leader(&name) && g.count() > 2) {
            return None;
        }
        let mentor = (g.mentor_percent != 0)
            .then(|| self.entity.by_name(g.mentor_name.as_bytes()))
            .flatten()
            .filter(|m| {
                self.entity.clients.get(m).is_some_and(|m| {
                    m.pp.group_leadership_points < max_banked_group_points(m.level)
                })
            })
            .map(|m| (m, g.mentor_percent));
        Some(LeadExpCtx {
            kind: LeadKind::Group,
            mentor,
        })
    }

    /// Hand the mentoree its share of the leader's leadership exp (`mentoree->AddLeadershipEXP`).
    pub(crate) fn pay_leadership_mentor(&mut self, from: u16) {
        let Some((to, exp)) = self.cl(from).and_then(|c| c.lead_mentor_out.take()) else {
            return;
        };
        if let Some(m) = self.cl(to) {
            add_leadership_exp(m, exp, 0);
            m.message_string(CHAT_LEADERSHIP, GAIN_GROUP_LEADERSHIP_EXP);
        }
    }

    /// After a purchase: the leader's group (or raid) learns the new ranks.
    pub(crate) async fn leadership_ranks_changed(&mut self, id: u16, _raid: bool) {
        if let Some(gid) = self.group_id_of_client(id) {
            self.group_aas_changed(gid).await;
        }
    }

    /// `Group::UpdateGroupAAs`: the leader's group ranks (nothing when the leader is not in this zone,
    /// like upstream's null leader), kept in the `group_leaders` row. Returns whether they changed.
    pub(crate) async fn update_group_aas(&mut self, gid: u32) -> bool {
        let Some(g) = self.groups.get_group(gid) else {
            return false;
        };
        let mut ranks = [0u32; 16];
        if let Some(l) = self.entity.by_name(g.leader_name.as_bytes()) {
            let all = self.entity.clients[&l].pp.leader_abilities.ranks;
            ranks.copy_from_slice(&all[..16]);
        }
        let g = self.groups.get_group_mut(gid).unwrap();
        let changed = g.leader_aas != ranks;
        g.leader_aas = ranks;
        // upstream saves every time; the row only differs when the ranks do
        if changed {
            self.q_save_group_aa(gid, ranks).await;
        }
        changed
    }

    /// `Group::SendLeadershipAAUpdate`: every member in this zone gets the leader's ranks.
    pub(crate) fn send_leadership_aa_update(&mut self, gid: u32) {
        let Some(g) = self.groups.get_group(gid) else {
            return;
        };
        let marker = self
            .entity
            .by_name(g.roles.marker.as_bytes())
            .filter(|_| !g.roles.marker.is_empty())
            .map_or(0, u32::from);
        let (ranks, members) = (g.leader_aas, g.members.clone());
        for m in members {
            let Some(id) = self.entity.by_name(m.name.as_bytes()) else {
                continue;
            };
            let mut gj: eq_rof2::structs::emu::GroupJoin_Struct = pod::zeroed();
            gj.action = crate::groups::GROUP_ACT_AA_UPDATE;
            gj.leader_aas = eq_rof2::structs::emu::GroupLeadershipAA_Struct { ranks };
            gj.NPCMarkerID = marker;
            pod::strcpy(&mut gj.yourname, m.name.as_bytes());
            pod::strcpy(&mut gj.membername, m.name.as_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_GroupUpdate, pod::to_vec(&gj));
            }
        }
    }

    /// The leader's ranks of a group changed or the group did: update, tell the members, redo the bonuses.
    pub(crate) async fn group_aas_changed(&mut self, gid: u32) {
        self.update_group_aas(gid).await;
        self.send_leadership_aa_update(gid);
        self.refresh_lead_bonuses();
    }

    /// The bonuses (`GroupLeadershipAA*Enhancement` and friends) one client has from its group.
    fn lead_bonus_of(&self, id: u16) -> LeadBonus {
        let name = self.name_of(id);
        let Some(g) = self.groups.get_group_by_client_name(&name) else {
            return LeadBonus::default();
        };
        if g.count() < 3 {
            return LeadBonus::default();
        }
        let r = g.leader_aas;
        LeadBonus {
            hp: hp_mana_bonus(r[GROUP_AA_HEALTH_ENHANCEMENT]),
            mana: hp_mana_bonus(r[GROUP_AA_MANA_ENHANCEMENT]),
            regen: regen_bonus(r[GROUP_AA_HEALTH_REGENERATION]),
            offense: offense_bonus(r[GROUP_AA_OFFENSE_ENHANCEMENT]),
        }
    }

    /// Recompute every client's leadership bonuses; a change recalculates the client's maximums.
    pub(crate) fn refresh_lead_bonuses(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            let b = self.lead_bonus_of(id);
            let (data, rules) = (&self.combat_data, &self.rules);
            if let Some(c) = self.entity.clients.get_mut(&id)
                && c.lead_bonus != b
            {
                c.lead_bonus = b;
                c.calc_bonuses(data, rules);
            }
        }
    }

    /// The rank of a leadership ability the client's group or raid has (0 below three members).
    pub(crate) fn group_leadership_rank(&self, id: u16, aa: usize) -> u32 {
        let name = self.name_of(id);
        self.groups
            .get_group_by_client_name(&name)
            .filter(|g| g.count() >= 3)
            .map_or(0, |g| g.leader_aas[aa])
    }

    /// `Group::QueueHPPacketsForNPCHealthAA`: a group whose leader has the NPC Health AA sees the health of
    /// its main assist's target and of its marked NPCs, whoever is targeted.
    pub(crate) fn queue_npc_health_aa(&mut self, mob: u16, packet: &[u8]) {
        let members: Vec<Vec<u8>> = self
            .groups
            .groups
            .values()
            .filter(|g| g.leader_aas[GROUP_AA_NPC_HEALTH] > 0)
            .filter(|g| g.roles.assist_target == mob || g.roles.marked.contains(&mob))
            .flat_map(|g| g.members.iter().map(|m| m.name.as_bytes().to_vec()))
            .collect();
        for name in members {
            if let Some(id) = self.entity.by_name(&name)
                && let Some(c) = self.cl(id)
                && c.combat.target != Some(mob)
            {
                c.queue_connected(OP_MobHealth, packet.to_vec());
            }
        }
    }

    /// The `OP_DoGroupLeadershipAbility` inspect buffs ability: the target player's buffs, to the
    /// caller (`Client::InspectBuffs`; rank 2 adds the time left).
    pub(crate) fn inspect_buffs(&mut self, id: u16) {
        let Some(target) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .filter(|t| self.entity.clients.contains_key(t))
        else {
            return;
        };
        let rank = self.group_leadership_rank(id, GROUP_AA_INSPECT_BUFFS);
        if rank == 0 {
            return;
        }
        let Some(m) = self.entity.mob_ref(target) else {
            return;
        };
        let mut ib: eq_rof2::structs::emu::InspectBuffs_Struct = eq_rof2::pod::zeroed();
        let mut n = 0;
        for b in m.buffs.slots.iter().flatten() {
            if !self.spells.is_valid(u32::from(b.row.spell_id)) || n >= 42 {
                continue;
            }
            ib.spell_id[n] = u32::from(b.row.spell_id);
            if rank > 1 {
                // permanent buffs show as 0xFFFFFFFF
                ib.tics_remaining[n] = if self
                    .spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.buff_duration_formula == 50)
                {
                    -1
                } else {
                    b.row.ticsremaining as i32
                };
            }
            n += 1;
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_InspectBuffs, eq_rof2::pod::bytes(&ib).to_vec());
        }
    }
}

/// The bonuses of the group or raid leadership AAs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeadBonus {
    pub hp: i32,
    pub mana: i32,
    pub regen: i32,
    pub offense: i32,
}
