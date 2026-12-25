#![allow(clippy::collapsible_if, clippy::manual_range_contains)]
//! Raids (zone/raids.cpp, Handle_OP_RaidCommand, world/zone ServerOP_Raid* messages, exp.cpp
//! Raid::SplitExp, the raid loot types of attack.cpp's corpse creation).
//!
//! The raid lives in `Server::raids` and is written through to `raid_members`/`raid_details`; the
//! other zones learn about a change from a ServerOP_Raid* message and reload the raid from the
//! database, the way `Raid::LearnMembers` does. Not ported: bots. The raid-wide money split is
//! `raid_split_money` (titles.rs); the raid leadership AAs are in leadership.rs.

use std::collections::HashMap;

use eq_db_repos::escape;
use eq_db_repos::tables::raid_details::RaidDetails;
use eq_db_repos::tables::raid_members::RaidMembers;
use eq_formulas::exp::con;
use eq_rof2::EmuOp;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::*;

use crate::chat::CHAN_RAID;
use crate::pod::{self, cstr, strcpy, to_vec};
use crate::worldserver::chat;
use crate::{Server, log};

pub const MAX_RAID_MEMBERS: usize = 72;
pub const MAX_RAID_GROUPS: u32 = 12;
pub const RAID_GROUPLESS: u32 = 0xFFFF_FFFF;

// raid packet actions (common/raid.h)
pub const RAID_ADD: u32 = 0;
pub const RAID_REMOVE2: u32 = 1;
pub const RAID_DISBAND: u32 = 5;
pub const RAID_CREATE: u32 = 8;
pub const RAID_LOCK: u32 = 17;
pub const RAID_UNLOCK: u32 = 18;
/// raid invitations a client can have open at once
const OPEN_RAID_INVITES: usize = 8;
const RAID_INVITE_MS: u32 = 5 * 60_000;
pub const RAID_SET_LEADER: u32 = 20; // also "invite to raid"
pub const RAID_MAKE_LEADER: u32 = 30;
pub const RAID_SET_LEADER_ABILITIES: u32 = 14;
pub const RAID_SET_MOTD: u32 = 35;

// raid commands the client sends
pub const CMD_INVITE_INTO_EXISTING: u32 = 0;
pub const CMD_ACCEPT_INVITE: u32 = 1;
pub const CMD_INVITE: u32 = 3;
pub const CMD_DISBAND: u32 = 5;
pub const CMD_MOVE_GROUP: u32 = 6;
pub const CMD_LOCK: u32 = 8;
pub const CMD_UNLOCK: u32 = 9;
pub const CMD_LOOT_TYPE: u32 = 20;
pub const CMD_ADD_LOOTER: u32 = 21;
pub const CMD_REMOVE_LOOTER: u32 = 22;
pub const CMD_MAKE_LEADER: u32 = 30;
pub const CMD_LOOT_TYPE2: u32 = 32;
pub const CMD_ADD_LOOTER2: u32 = 33;
pub const CMD_REMOVE_LOOTER2: u32 = 34;
pub const CMD_SET_MOTD: u32 = 35;
pub const CMD_SET_NOTE: u32 = 36;

// RaidLootType
pub const LOOT_LEADER_ONLY: u32 = 1;
pub const LOOT_LEADER_AND_GROUP_LEADERS: u32 = 2;
pub const LOOT_LEADER_SELECTED: u32 = 3;
pub const LOOT_ENTIRE_RAID: u32 = 4;

// ServerOP_Raid*
pub const OP_RAID_ADD: u16 = 0x0100;
pub const OP_RAID_REMOVE: u16 = 0x0101;
pub const OP_RAID_DISBAND: u16 = 0x0102;
pub const OP_RAID_LOCK_FLAG: u16 = 0x0103;
pub const OP_RAID_GROUP_LEADER: u16 = 0x0104;
pub const OP_RAID_LEADER: u16 = 0x0105;
pub const OP_RAID_GROUP_SAY: u16 = 0x0106;
pub const OP_RAID_SAY: u16 = 0x0107;
pub const OP_DETAILS_CHANGE: u16 = 0x0108;
pub const OP_UPDATE_GROUP: u16 = 0x010A;
pub const OP_RAID_GROUP_DISBAND: u16 = 0x010B;
pub const OP_RAID_CHANGE_GROUP: u16 = 0x010C;
pub const OP_RAID_GROUP_ADD: u16 = 0x010D;
pub const OP_RAID_GROUP_REMOVE: u16 = 0x010E;
pub const OP_RAID_MOTD: u16 = 0x0113;
pub const OP_RAID_NOTE: u16 = 0x0114;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerRaidGeneralAction_Struct {
    pub zoneid: u32,
    pub instance_id: u16,
    pub rid: u32,
    pub gid: u32,
    pub playername: [i8; 64],
}
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerRaidMessage_Struct {
    pub rid: u32,
    pub gid: u32,
    pub language: u8,
    pub lang_skill: u8,
    pub from: [i8; 64],
}
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerRaidGroupAction_Struct {
    pub membername: [i8; 64],
    pub gid: u32,
    pub rid: u32,
}
const _: () = {
    assert!(core::mem::size_of::<ServerRaidGeneralAction_Struct>() == 78);
    assert!(core::mem::size_of::<ServerRaidMessage_Struct>() == 74);
    assert!(core::mem::size_of::<ServerRaidGroupAction_Struct>() == 72);
};
crate::pod::pod!(RaidLeadershipAA_Struct { ranks });
crate::pod::pod!(RaidGeneral_Struct {
    action,
    player_name,
    unknown1,
    leader_name,
    parameter
});
crate::pod::pod!(RaidAddMember_Struct {
    raidGen,
    _class,
    level,
    isGroupLeader,
    flags
});
crate::pod::pod!(RaidLeadershipUpdate_Struct {
    action,
    player_name,
    leader_name,
    group,
    raid,
    Unknown260
});
crate::pod::pod!(RaidCreate_Struct {
    action,
    leader_name,
    leader_id
});
crate::pod::pod!(RaidMOTD_Struct { general, motd });
crate::pod::pod!(RaidNote_Struct { general, note });
crate::pod::pod!(ServerRaidGeneralAction_Struct {
    zoneid,
    instance_id,
    rid,
    gid,
    playername
});
crate::pod::pod!(ServerRaidMessage_Struct {
    rid,
    gid,
    language,
    lang_skill,
    from
});
crate::pod::pod!(ServerRaidGroupAction_Struct {
    membername,
    gid,
    rid
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RaidMember {
    pub name: String,
    pub character_id: u32,
    pub group: u32,
    pub class: u8,
    pub level: u8,
    pub is_group_leader: bool,
    pub is_raid_leader: bool,
    pub is_looter: bool,
    /// `raid_members.bot_id`: a bot member (`is_bot`), whose `character_id` is 0
    pub bot_id: u32,
    /// main assister slot 1 to 3 (0: none), `raid_members.is_assister`
    pub main_assister: u8,
    /// raid marker slot 1 to 3 (0: none), `raid_members.is_marker`
    pub main_marker: u8,
}

#[derive(Clone, Debug)]
pub struct Raid {
    pub id: u32,
    pub leader: String,
    pub members: Vec<RaidMember>,
    pub loot_type: u32,
    pub locked: bool,
    pub motd: String,
    /// `raid_members.note` of the members that have one (name, note)
    pub notes: Vec<(String, String)>,
    /// `raid_details.marked_npc_N_*` (raid_roles.rs)
    pub marked: [crate::raid_roles::MarkedNpc; 3],
    /// the group leaders' group leadership ranks per raid group and the raid leader's raid ranks
    pub group_aa: [[u32; 16]; 12],
    pub raid_aa: [u32; 16],
    /// `group_mentor`: the mentoree's name and percent per raid group
    pub group_mentor: [(String, i32); 12],
}

impl Raid {
    pub fn new(id: u32, leader: &str) -> Self {
        Self {
            id,
            leader: leader.to_string(),
            members: vec![],
            loot_type: LOOT_ENTIRE_RAID,
            locked: false,
            motd: String::new(),
            notes: vec![],
            marked: Default::default(),
            group_aa: Default::default(),
            raid_aa: [0; 16],
            group_mentor: Default::default(),
        }
    }
    pub fn count(&self) -> usize {
        self.members.len()
    }
    pub fn member(&self, name: &str) -> Option<&RaidMember> {
        self.members
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }
    pub(crate) fn member_mut(&mut self, name: &str) -> Option<&mut RaidMember> {
        self.members
            .iter_mut()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }
    pub fn group_of(&self, name: &str) -> u32 {
        self.member(name).map_or(RAID_GROUPLESS, |m| m.group)
    }
    pub fn group_count(&self, gid: u32) -> usize {
        self.members.iter().filter(|m| m.group == gid).count()
    }
    /// Raid::GetFreeGroup: the first group without a member
    pub fn free_group(&self) -> u32 {
        (0..MAX_RAID_GROUPS)
            .find(|&g| self.group_count(g) == 0)
            .unwrap_or(RAID_GROUPLESS)
    }
    pub fn group_leader(&self, gid: u32) -> Option<&RaidMember> {
        self.members
            .iter()
            .find(|m| m.group == gid && m.is_group_leader)
    }
    /// who may loot a kill: attack.cpp's switch over `GetLootType`
    pub fn looters(&self) -> Vec<&RaidMember> {
        self.members
            .iter()
            .filter(|m| match self.loot_type {
                LOOT_LEADER_ONLY => m.is_raid_leader,
                LOOT_LEADER_AND_GROUP_LEADERS => m.is_raid_leader || m.is_group_leader,
                LOOT_LEADER_SELECTED => m.is_looter,
                _ => true,
            })
            .collect()
    }
}

#[derive(Default)]
pub struct RaidManager {
    pub raids: HashMap<u32, Raid>,
}

impl RaidManager {
    /// (`EntityList::GetRaidByName`)
    pub fn by_member(&self, name: &str) -> Option<&Raid> {
        self.raids.values().find(|r| r.member(name).is_some())
    }
    pub(crate) fn next_id(&self) -> u32 {
        self.raids.keys().max().map_or(1, |m| m + 1)
    }
}

fn general(action: u32, player: &str, leader: &str, parameter: u32) -> Vec<u8> {
    let mut g: RaidGeneral_Struct = pod::zeroed();
    g.action = action;
    strcpy(&mut g.player_name, player.as_bytes());
    strcpy(&mut g.leader_name, leader.as_bytes());
    g.parameter = parameter;
    to_vec(&g)
}

fn add_packet(m: &RaidMember) -> Vec<u8> {
    let mut a: RaidAddMember_Struct = pod::zeroed();
    a.raidGen.action = RAID_ADD;
    a.raidGen.parameter = m.group;
    strcpy(&mut a.raidGen.leader_name, m.name.as_bytes());
    strcpy(&mut a.raidGen.player_name, m.name.as_bytes());
    a._class = m.class;
    a.level = m.level;
    a.isGroupLeader = m.is_group_leader as u8;
    to_vec(&a)
}

fn make_leader_packet(who: &str, raid_aa: [u32; 16]) -> Vec<u8> {
    let mut l: RaidLeadershipUpdate_Struct = pod::zeroed();
    l.action = RAID_MAKE_LEADER;
    l.raid = RaidLeadershipAA_Struct { ranks: raid_aa };
    strcpy(&mut l.player_name, who.as_bytes());
    strcpy(&mut l.leader_name, who.as_bytes());
    to_vec(&l)
}

fn group_update_packet(raid: &Raid, to: &str) -> Option<Vec<u8>> {
    let grp = raid.group_of(to);
    if grp >= MAX_RAID_GROUPS {
        return None;
    }
    let mut gu: GroupUpdate2_Struct = pod::zeroed();
    gu.action = crate::groups::GROUP_ACT_UPDATE;
    let mut i = 0;
    for m in raid.members.iter().filter(|m| m.group == grp) {
        if m.is_group_leader {
            strcpy(&mut gu.leadersname, m.name.as_bytes());
        }
        if !m.name.eq_ignore_ascii_case(to) && i < 5 {
            strcpy(&mut gu.membername[i], m.name.as_bytes());
            i += 1;
        }
    }
    if gu.leadersname[0] == 0 {
        strcpy(&mut gu.leadersname, to.as_bytes());
    }
    strcpy(&mut gu.yourname, to.as_bytes());
    gu.leader_aas = GroupLeadershipAA_Struct {
        ranks: raid.group_aa[grp as usize],
    };
    Some(to_vec(&gu))
}

pub(crate) fn db_member_row(rid: u32, m: &RaidMember) -> RaidMembers {
    RaidMembers {
        raidid: rid as i32,
        charid: m.character_id as i32,
        groupid: m.group,
        _class: m.class as i8,
        level: m.level as i8,
        name: m.name.clone(),
        isgroupleader: m.is_group_leader as i8,
        israidleader: m.is_raid_leader as i8,
        islooter: m.is_looter as i8,
        bot_id: m.bot_id as i32,
        is_marker: m.main_marker,
        is_assister: m.main_assister,
        ..Default::default()
    }
}

/// The columns of a `raid_members` row that change alone
#[derive(Clone, Copy)]
enum RaidCol {
    Group,
    GroupLeader,
    Looter,
}

impl Server {
    fn zone_ident(&self) -> (u32, u16) {
        self.zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16))
    }

    pub(crate) fn raid_world_send(&mut self, op: u16, rid: u32, gid: u32, name: &str) {
        let (zoneid, instance_id) = self.zone_ident();
        let mut r: ServerRaidGeneralAction_Struct = pod::zeroed();
        r.zoneid = zoneid;
        r.instance_id = instance_id;
        r.rid = rid;
        r.gid = gid;
        strcpy(&mut r.playername, name.as_bytes());
        self.world.send(op, pod::bytes(&r));
    }

    pub fn raid_id_of(&self, name: &str) -> Option<u32> {
        self.raids.by_member(name).map(|r| r.id)
    }

    /// QueuePacket to every member that is in this zone
    fn raid_queue(&mut self, rid: u32, op: EmuOp, data: &[u8]) {
        let ids: Vec<u16> = self
            .raids
            .raids
            .get(&rid)
            .map(|r| {
                r.members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            if let Some(c) = self.cl(id) {
                c.queue(op, data.to_vec());
            }
        }
    }

    fn raid_queue_to(&mut self, id: u16, op: EmuOp, data: Vec<u8>) {
        if let Some(c) = self.cl(id) {
            c.queue(op, data);
        }
    }

    pub(crate) fn send_raid_create(&mut self, rid: u32, to: u16) {
        let Some(leader) = self.raids.raids.get(&rid).map(|r| r.leader.clone()) else {
            return;
        };
        let mut rc: RaidCreate_Struct = pod::zeroed();
        rc.action = RAID_CREATE;
        strcpy(&mut rc.leader_name, leader.as_bytes());
        rc.leader_id = self
            .entity
            .by_name(leader.as_bytes())
            .map_or(0, |i| i as u32);
        self.raid_queue_to(to, OP_RaidJoin, to_vec(&rc));
    }

    /// Raid::SendRaidAddAll: the member's row, then its assister and marker roles.
    pub(crate) fn send_raid_add_all(&mut self, rid: u32, who: &str) {
        let Some(m) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(who).cloned())
        else {
            return;
        };
        self.raid_queue(rid, OP_RaidUpdate, &add_packet(&m));
        if m.main_assister != 0 {
            self.raid_send_delegate_all(rid, crate::raid_roles::RAID_DELEGATE_MAIN_ASSIST, who);
        }
        if m.main_marker != 0 {
            self.raid_send_delegate_all(rid, crate::raid_roles::RAID_DELEGATE_MAIN_MARKER, who);
        }
    }

    /// Raid::SendRaidRemove: drop `who`'s row on one client.
    fn send_raid_remove_to(&mut self, rid: u32, who: &str, to: u16) {
        if self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(who))
            .is_some()
        {
            self.raid_queue_to(to, OP_RaidUpdate, general(RAID_REMOVE2, who, who, 0));
        }
    }

    fn send_raid_remove_all(&mut self, rid: u32, who: &str) {
        self.raid_queue(rid, OP_RaidUpdate, &general(RAID_REMOVE2, who, who, 0));
    }

    /// `Raid::SendBulkRaid(to)`: the add of every other member, each followed by what `SendRaidAdd` sends after it, the
    /// member's assister and marker roles; then the notes
    pub(crate) fn send_bulk_raid(&mut self, rid: u32, to: u16) {
        let to_name = self.name_of(to);
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        let others: Vec<(Vec<u8>, String)> = r
            .members
            .iter()
            .filter(|m| !m.name.eq_ignore_ascii_case(&to_name))
            .map(|m| (add_packet(m), m.name.clone()))
            .collect();
        for (p, name) in others {
            self.raid_queue_to(to, OP_RaidUpdate, p);
            self.raid_send_member_delegates_to(rid, &name, to);
        }
        self.send_raid_notes(rid);
    }

    /// Raid::SendRaidNotes: each member's note to the whole raid (action raidSetNote: the member in
    /// `leader_name`, the raid leader in `player_name`)
    fn send_raid_notes(&mut self, rid: u32) {
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        let (leader, notes) = (r.leader.clone(), r.notes.clone());
        for (who, note) in notes {
            let mut n: RaidNote_Struct = pod::zeroed();
            n.general.action = CMD_SET_NOTE;
            strcpy(&mut n.general.leader_name, who.as_bytes());
            strcpy(&mut n.general.player_name, leader.as_bytes());
            strcpy(&mut n.note, note.as_bytes());
            self.raid_queue(rid, OP_RaidUpdate, &to_vec(&n));
        }
    }

    fn send_raid_motd_to(&mut self, rid: u32, to: u16) {
        let Some(motd) = self.raids.raids.get(&rid).map(|r| r.motd.clone()) else {
            return;
        };
        if motd.is_empty() {
            return;
        }
        let name = self.name_of(to);
        let mut m: RaidMOTD_Struct = pod::zeroed();
        m.general.action = RAID_SET_MOTD;
        strcpy(&mut m.general.player_name, name.as_bytes());
        strcpy(&mut m.general.leader_name, name.as_bytes());
        strcpy(&mut m.motd, motd.as_bytes());
        self.raid_queue_to(to, OP_RaidUpdate, to_vec(&m));
    }

    fn send_raid_lock_to(&mut self, rid: u32, to: u16) {
        let Some(locked) = self.raids.raids.get(&rid).map(|r| r.locked) else {
            return;
        };
        let name = self.name_of(to);
        let act = if locked { RAID_LOCK } else { RAID_UNLOCK };
        self.raid_queue_to(to, OP_RaidUpdate, general(act, &name, &name, 0));
    }

    /// the packets a client gets when it becomes part of (or moves in) the raid
    fn send_raid_state_to(&mut self, rid: u32, to: u16) {
        self.send_raid_create(rid, to);
        self.send_raid_make_leader_to(rid, to);
        self.send_raid_bulk_and_lock_to(rid, to);
    }

    /// `Raid::SendMakeLeaderPacketTo(leadername, c)`
    fn send_raid_make_leader_to(&mut self, rid: u32, to: u16) {
        let Some((leader, aa)) = self
            .raids
            .raids
            .get(&rid)
            .map(|r| (r.leader.clone(), r.raid_aa))
        else {
            return;
        };
        self.raid_queue_to(to, OP_RaidUpdate, make_leader_packet(&leader, aa));
    }

    /// `Raid::SendRaidMoveAll`'s part for the mover itself (raids.cpp:1297-1315): create, bulk, lock. The make-leader that
    /// ends it goes to everybody, the mover included, and not to the mover alone before.
    fn send_raid_move_state_to(&mut self, rid: u32, to: u16) {
        self.send_raid_create(rid, to);
        self.send_raid_bulk_and_lock_to(rid, to);
    }

    fn send_raid_bulk_and_lock_to(&mut self, rid: u32, to: u16) {
        self.send_bulk_raid(rid, to);
        if self.raids.raids.get(&rid).is_some_and(|r| r.locked) {
            self.send_raid_lock_to(rid, to);
        }
    }

    /// Raid::GroupUpdate: OP_GroupUpdate to everybody in the raid group
    pub fn raid_group_update(&mut self, rid: u32, gid: u32, tell_world: bool) {
        if gid >= MAX_RAID_GROUPS {
            return;
        }
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        let pkts: Vec<(String, Vec<u8>)> = r
            .members
            .iter()
            .filter(|m| m.group == gid)
            .filter_map(|m| group_update_packet(r, &m.name).map(|p| (m.name.clone(), p)))
            .collect();
        for (name, p) in pkts {
            if let Some(id) = self.entity.by_name(name.as_bytes()) {
                self.raid_queue_to(id, OP_GroupUpdate, p);
                // SendGroupLeadershipAA(m.member, gid) (raids.cpp:1449-1453)
                self.raid_send_leadership_aa(rid, id);
            }
        }
        if tell_world {
            self.raid_world_send(OP_UPDATE_GROUP, rid, gid, "");
        }
    }

    /// `Raid::SendGroupLeadershipAA(c, gid)`: the leadership AAs of the client's raid group (none for
    /// `RAID_GROUPLESS`) and of the raid. A bot is not sent any.
    pub(crate) fn send_group_leadership_aa_to(&mut self, rid: u32, id: u16, gid: u32) {
        if self.rules.b("Bots:Enabled") && self.bot_entity_by_name(&self.name_of(id)).is_some() {
            return;
        }
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        let name = self.name_of(id);
        let mut l: RaidLeadershipUpdate_Struct = pod::zeroed();
        l.action = RAID_SET_LEADER_ABILITIES;
        strcpy(&mut l.player_name, name.as_bytes());
        strcpy(&mut l.leader_name, name.as_bytes());
        if gid != RAID_GROUPLESS {
            l.group = GroupLeadershipAA_Struct {
                ranks: r.group_aa[gid as usize],
            };
        }
        l.raid = RaidLeadershipAA_Struct { ranks: r.raid_aa };
        self.raid_queue_to(id, OP_RaidUpdate, to_vec(&l));
    }

    fn send_group_disband_to(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            crate::groups::send_group_disband_packet(c);
        }
    }

    // ---- database ----

    /// Database::SetRaidGroupLeaderInfo: the `raid_leaders` row of a raid group (or of the raid,
    /// `RAID_GROUPLESS`) with its leadership AAs cleared, made when there is none.
    async fn raid_db_set_group_leader_info(&self, gid: u32, rid: u32) {
        use mysql_async::prelude::Queryable;
        let t = self.db.t("raid_leaders");
        let Ok(mut c) = self.db.conn().await else {
            return;
        };
        crate::db::ok(
            c.query_drop(format!(
                "UPDATE {t} SET leadershipaa = '' WHERE gid = {gid} AND rid = {rid}"
            ))
            .await,
            "raid leadership clear",
        );
        if c.affected_rows() != 0 {
            return;
        }
        crate::db::ok(c
            .query_drop(format!(
                "REPLACE INTO {t} (gid, rid, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent) VALUES ({gid}, {rid}, '', '', '', '', '', '', 0)"
            ))
            .await, "raid leadership insert");
    }

    /// The member's `raid_members` row, replaced in one transaction: an insert that fails puts the old row back
    /// (a `Raid::SetGroupLeader`, `MoveMember` etc. of the C++ update the changed columns of the row in place).
    pub(crate) async fn raid_db_save_member(&self, rid: u32, m: &RaidMember) {
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let saved: crate::db::R<()> = async {
            let mut tx = conn
                .start_transaction(mysql_async::TxOpts::default())
                .await?;
            self.db
                .repo::<RaidMembers>()
                .delete_where(&mut tx, &format!("name = '{}'", escape(&m.name)))
                .await?;
            self.db
                .repo::<RaidMembers>()
                .insert_one(&mut tx, db_member_row(rid, m))
                .await?;
            tx.commit().await
        }
        .await;
        // a failed save drops the transaction: the row stays as it was
        crate::db::ok(saved, "raid member save");
    }

    pub(crate) async fn raid_db_save_details(&self, r: &Raid) {
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut conn) = self.db.conn().await {
            let row = RaidDetails {
                raidid: r.id as i32,
                loottype: r.loot_type as i32,
                locked: r.locked as i8,
                motd: r.motd.clone(),
                marked_npc_1_entity_id: u32::from(r.marked[0].entity_id),
                marked_npc_1_zone_id: r.marked[0].zone_id,
                marked_npc_1_instance_id: r.marked[0].instance_id,
                marked_npc_2_entity_id: u32::from(r.marked[1].entity_id),
                marked_npc_2_zone_id: r.marked[1].zone_id,
                marked_npc_2_instance_id: r.marked[1].instance_id,
                marked_npc_3_entity_id: u32::from(r.marked[2].entity_id),
                marked_npc_3_zone_id: r.marked[2].zone_id,
                marked_npc_3_instance_id: r.marked[2].instance_id,
            };
            crate::db::ok(
                self.db
                    .repo::<RaidDetails>()
                    .replace_one(&mut conn, &row)
                    .await,
                "raid details save",
            );
        }
    }

    /// One column of `raid_details` (`Raid::LockRaid`, `ChangeLootType`, `SaveRaidMOTD`): the others, the marked
    /// NPCs among them, are other zones' to write
    async fn raid_db_set_detail(&self, rid: u32, set: String) {
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let table = self.db.t("raid_details");
        self.db
            .raw(&format!("UPDATE {table} SET {set} WHERE raidid = {rid}"))
            .await;
    }

    async fn raid_db_delete_where(&self, filter: String) {
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<RaidMembers>()
                    .delete_where(&mut conn, &filter)
                    .await,
                "raid members delete",
            );
        }
    }

    pub(crate) async fn raid_db_next_id(&self) -> u32 {
        if let Ok(mut conn) = self.db.conn().await {
            if let Ok(rows) = self
                .db
                .repo::<RaidDetails>()
                .get_where(&mut conn, "1 = 1 ORDER BY raidid DESC LIMIT 1")
                .await
            {
                if let Some(r) = rows.first() {
                    return r.raidid as u32 + 1;
                }
            }
        }
        1
    }

    /// Raid::LearnMembers + GetRaidDetails: replace our copy with what the database says.
    /// False when there is no database (or no such raid).
    pub(crate) async fn raid_reload(&mut self, rid: u32) -> bool {
        let Ok(mut conn) = self.db.conn().await else {
            return false;
        };
        let Ok(rows) = self
            .db
            .repo::<RaidMembers>()
            .get_where(&mut conn, &format!("raidid = {rid}"))
            .await
        else {
            return false;
        };
        if rows.is_empty() {
            return false;
        }
        let det = self
            .db
            .repo::<RaidDetails>()
            .get_where(&mut conn, &format!("raidid = {rid}"))
            .await
            .ok()
            .and_then(|d| d.into_iter().next());
        let mut raid = Raid::new(rid, "");
        for r in rows {
            if r.israidleader != 0 {
                raid.leader = r.name.clone();
            }
            if !r.note.is_empty() {
                raid.notes.push((r.name.clone(), r.note.clone()));
            }
            raid.members.push(RaidMember {
                name: r.name,
                character_id: r.charid as u32,
                group: r.groupid,
                class: r._class as u8,
                level: r.level as u8,
                is_group_leader: r.isgroupleader != 0,
                is_raid_leader: r.israidleader != 0,
                is_looter: r.islooter != 0,
                bot_id: r.bot_id as u32,
                main_assister: r.is_assister,
                main_marker: r.is_marker,
            });
        }
        if let Some(d) = det {
            raid.loot_type = d.loottype as u32;
            raid.locked = d.locked != 0;
            raid.motd = d.motd;
            raid.marked = [
                crate::raid_roles::MarkedNpc {
                    entity_id: d.marked_npc_1_entity_id as u16,
                    zone_id: d.marked_npc_1_zone_id,
                    instance_id: d.marked_npc_1_instance_id,
                },
                crate::raid_roles::MarkedNpc {
                    entity_id: d.marked_npc_2_entity_id as u16,
                    zone_id: d.marked_npc_2_zone_id,
                    instance_id: d.marked_npc_2_instance_id,
                },
                crate::raid_roles::MarkedNpc {
                    entity_id: d.marked_npc_3_entity_id as u16,
                    zone_id: d.marked_npc_3_zone_id,
                    instance_id: d.marked_npc_3_instance_id,
                },
            ];
        }
        // EntityList::AddRaid
        self.raids.raids.insert(rid, raid);
        // the leadership read takes a connection of its own
        drop(conn);
        self.raid_load_leadership(rid).await;
        true
    }

    // ---- membership ----

    /// `Raid::AddMember(c, group, rleader, gleader, looter)` (raids.cpp:109-199): the row, the group's update (with its
    /// abilities) or the member's own abilities when it is in no group, the add to everybody, the message of the day, the HP,
    /// the world's add and the assist target (raids.cpp:203; the accept callers send it once more after the lock, as upstream
    /// does). The raid window (create, the others, make-leader, lock) is the caller's (`raid_join_client`).
    #[allow(clippy::too_many_arguments)]
    pub async fn raid_add_member(
        &mut self,
        rid: u32,
        id: u16,
        group: u32,
        rleader: bool,
        gleader: bool,
        looter: bool,
    ) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let m = RaidMember {
            name: String::from_utf8_lossy(&c.name).to_string(),
            character_id: c.character_id,
            group,
            class: c.class_,
            level: c.level,
            is_group_leader: gleader,
            is_raid_leader: rleader,
            is_looter: looter,
            ..Default::default()
        };
        let Some(r) = self.raids.raids.get_mut(&rid) else {
            return;
        };
        if r.count() >= MAX_RAID_MEMBERS || r.member(&m.name).is_some() {
            return;
        }
        r.members.push(m.clone());
        if rleader {
            r.leader = m.name.clone();
        }
        self.raid_db_save_member(rid, &m).await;
        // the raid_leaders rows the leadership AAs and mentors are saved in
        if rleader {
            let g = if group != RAID_GROUPLESS {
                group
            } else {
                RAID_GROUPLESS
            };
            self.raid_db_set_group_leader_info(g, rid).await;
        }
        // (the ranks of the raid's or the group's leader are read at once: raids.cpp:143-155)
        if rleader {
            self.raid_update_raid_aas(rid).await;
        }
        if group != RAID_GROUPLESS && gleader {
            self.raid_db_set_group_leader_info(group, rid).await;
            self.raid_update_group_aas(rid, group).await;
        }
        // a member of a raid group is told with its group (the group update carries its abilities too), any other alone
        if group < MAX_RAID_GROUPS {
            self.raid_group_update(rid, group, true);
        } else {
            self.raid_send_leadership_aa(rid, id);
        }
        self.send_raid_add_all(rid, &m.name);
        self.send_raid_motd_to(rid, id);
        self.send_raid_hp_to(rid, id);
        self.raid_world_send(OP_RAID_ADD, rid, 0, &m.name);
        self.raid_send_assist_target_to(rid, id);
    }

    /// Raid::RemoveMember (+ SendRaidDisband to the member)
    pub async fn raid_remove_member(&mut self, rid: u32, name: &str) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(name).cloned())
        else {
            return;
        };
        let old_group = me.group;
        let mid = self.entity.by_name(name.as_bytes());
        // no old invitation brings a removed member back
        self.raid_invites.remove(&name.to_ascii_lowercase());
        if me.bot_id != 0 {
            // a bot leaving (`Bot::RemoveBotFromRaid`, bot.cpp:7243-7255; `HandleOfflineBots`, bot_raid.cpp:112-133) only
            // goes: no group leader handover, no roles, no extended targets
        } else if self.rules.b("Bots:Enabled") && mid.is_some() {
            // the bots' branch for a leaver of this zone (client_packet.cpp:12818-12832): its roles and slots, all the raid's
            // extended targets of it, then the raid's new leader; no group leader handover
            self.raid_remove_delegates(rid, name).await;
            self.send_remove_all_raid_xtargets_of(name);
            self.raid_set_new_leader(rid, &me).await;
            // all the bots of the owner leave with it (they are not camped): `HandleBotGroupDisband`, `HandleOfflineBots`
            self.raid_handle_bot_group_disband(rid, me.character_id, RAID_GROUPLESS)
                .await;
            self.raid_handle_offline_bots(rid, me.character_id).await;
        } else {
            // client_packet.cpp:12862-12877: a leaving leader hands over first, the group (`SetGroupLeader(leaver, false)`,
            // then the first other member of the group) and then the raid (`SetNewRaidLeader`), before its roles and slots go
            if me.is_group_leader && old_group < MAX_RAID_GROUPS {
                if let Some(next) = self.raid_group_successor(rid, old_group, &me.name) {
                    self.raid_set_group_leader(rid, name, false).await;
                    self.raid_set_group_leader(rid, &next, true).await;
                }
            }
            self.raid_set_new_leader(rid, &me).await;
            self.raid_remove_delegates(rid, name).await;
            self.update_raid_xtargets(rid);
        }
        self.send_raid_remove_all(rid, name);
        if let Some(mid) = mid {
            self.raid_queue_to(mid, OP_RaidUpdate, general(RAID_DISBAND, name, name, 0));
        }
        if let Some(r) = self.raids.raids.get_mut(&rid) {
            r.members.retain(|m| !m.name.eq_ignore_ascii_case(name));
        }
        self.raid_db_delete_where(format!("name = '{}'", escape(name)))
            .await;
        // Raid::RemoveMember: a bot follows its owner again
        self.bot_left_raid(name);
        // Client::LeaveRaidXTargets (raids.cpp:280)
        if let Some(mid) = mid {
            self.remove_auto_xtargets(mid);
        }
        self.raid_world_send(OP_RAID_REMOVE, rid, 0, name);
        // then the leaver's own group disband, or the world's when it is in another zone (12880-12889)
        match mid {
            Some(mid) => self.send_group_disband_to(mid),
            // (a bot leaving is no client's group disband: `Bot::RemoveBotFromRaid` sends none, bot.cpp:7243-7255)
            None if me.bot_id == 0 => self.raid_world_send(OP_RAID_GROUP_DISBAND, rid, 0, name),
            None => {}
        }
        self.raid_group_update(rid, old_group, true);
        if self.raids.raids.get(&rid).is_some_and(|r| r.count() == 0) {
            self.raid_disband(rid).await;
        }
    }

    /// `Raid::SetNewRaidLeader(leaver)` (raids.cpp:2238-2254) and what follows it, `UpdateRaidAAs` and
    /// `SendAllRaidLeadershipAA` (the leadership sync): a leaving raid leader is followed by the first member in the raid's
    /// order that is a client of this zone and no bot; nobody when there is none.
    async fn raid_set_new_leader(&mut self, rid: u32, leaver: &RaidMember) {
        if !leaver.is_raid_leader {
            return;
        }
        let pick = self.raids.raids.get(&rid).and_then(|r| {
            r.members
                .iter()
                .find(|m| {
                    !m.name.eq_ignore_ascii_case(&leaver.name)
                        && m.bot_id == 0
                        && self.entity.by_name(m.name.as_bytes()).is_some()
                })
                .map(|m| m.name.clone())
        });
        if let Some(n) = pick {
            self.raid_set_leader(rid, &n).await;
            self.raid_update_raid_aas(rid).await;
            self.raid_send_all_leadership_aa(rid);
        }
    }

    /// One column of the member's `raid_members` row, written alone as the C++ does (`UPDATE raid_members SET isgroupleader = ..
    /// WHERE name = ..`, raids.cpp:318-360, 379-392): another zone's write of the note or a role to the same row stays, and the
    /// row keeps its place.
    async fn raid_db_update(&self, rid: u32, name: &str, col: RaidCol) {
        let Some(m) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(name).cloned())
        else {
            return;
        };
        let (column, value) = match col {
            RaidCol::Group => ("groupid", m.group),
            RaidCol::GroupLeader => ("isgroupleader", u32::from(m.is_group_leader)),
            RaidCol::Looter => ("islooter", u32::from(m.is_looter)),
        };
        self.db
            .raw(&format!(
                "UPDATE `{}` SET `{column}` = {value} WHERE name = '{}'",
                self.db.t("raid_members"),
                escape(name)
            ))
            .await;
    }

    fn raid_send_make_leader_all(&mut self, rid: u32, who: &str) {
        let aa = self.raids.raids.get(&rid).map_or([0; 16], |r| r.raid_aa);
        self.raid_queue(rid, OP_RaidUpdate, &make_leader_packet(who, aa));
    }

    /// Raid::DisbandRaid
    pub async fn raid_disband(&mut self, rid: u32) {
        let Some(r) = self.raids.raids.remove(&rid) else {
            return;
        };
        let ids: Vec<u16> = r
            .members
            .iter()
            .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
            .collect();
        for &id in &ids {
            for ty in [
                crate::xtargets::kind::RAID_ASSIST1,
                crate::xtargets::kind::RAID_ASSIST2,
                crate::xtargets::kind::RAID_ASSIST3,
                crate::xtargets::kind::RAID_ASSIST1_TARGET,
                crate::xtargets::kind::RAID_ASSIST2_TARGET,
                crate::xtargets::kind::RAID_ASSIST3_TARGET,
                crate::xtargets::kind::RAID_MARK_TARGET1,
                crate::xtargets::kind::RAID_MARK_TARGET2,
                crate::xtargets::kind::RAID_MARK_TARGET3,
            ] {
                self.update_xtarget_type(id, ty, None, Some(b""));
            }
            self.raid_queue_to(
                id,
                OP_RaidUpdate,
                general(RAID_DISBAND, "RaidMember", "RaidMember", 0),
            );
        }
        self.raid_db_delete_where(format!("raidid = {rid}")).await;
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<RaidDetails>()
                    .delete_where(&mut conn, &format!("raidid = {rid}"))
                    .await,
                "raid details delete",
            );
        }
        self.raid_world_send(OP_RAID_DISBAND, rid, 0, " ");
    }

    /// `Raid::SetGroupLeader(who, flag)`: the flag, its row, and the world's `RaidGroupLeader` (group id 0)
    async fn raid_set_group_leader(&mut self, rid: u32, who: &str, flag: bool) {
        if let Some(m) = self
            .raids
            .raids
            .get_mut(&rid)
            .and_then(|r| r.member_mut(who))
        {
            m.is_group_leader = flag;
        }
        self.raid_db_update(rid, who, RaidCol::GroupLeader).await;
        self.raid_world_send(OP_RAID_GROUP_LEADER, rid, 0, who);
    }

    /// The first member of the raid group `grp` other than `but` (the order of the raid's members)
    fn raid_group_successor(&self, rid: u32, grp: u32, but: &str) -> Option<String> {
        self.raids
            .raids
            .get(&rid)?
            .members
            .iter()
            .find(|m| m.group == grp && !m.name.is_empty() && m.name != but)
            .map(|m| m.name.clone())
    }

    /// What `RaidCommandMoveGroup` sends the new leader of the group the mover leaves (client_packet.cpp:12932-12939,
    /// 13003-13010): its own row again, now as leader, between the raid's create, bulk and make-leader; the lock last.
    /// Moving to a group: remove, create, add, bulk, make-leader; to none: remove, create, make-leader, add, bulk.
    fn send_group_successor_rebuild(&mut self, rid: u32, id: u16, name: &str, to_group: bool) {
        let Some((m, leader, aa)) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| Some((r.member(name)?.clone(), r.leader.clone(), r.raid_aa)))
        else {
            return;
        };
        self.send_raid_remove_to(rid, name, id);
        self.send_raid_create(rid, id);
        if !to_group {
            self.raid_queue_to(id, OP_RaidUpdate, make_leader_packet(&leader, aa));
        }
        self.raid_queue_to(id, OP_RaidUpdate, add_packet(&m));
        self.send_bulk_raid(rid, id);
        if to_group {
            self.raid_queue_to(id, OP_RaidUpdate, make_leader_packet(&leader, aa));
        }
        if self.raids.raids.get(&rid).is_some_and(|r| r.locked) {
            self.send_raid_lock_to(rid, id);
        }
    }

    /// `RaidCommandMoveGroup` (client_packet.cpp:12900-13050): a group leader hands its group to the first other member
    /// (that member's raid window is made again, or the world is told when it is in another zone), the first member of
    /// an empty group becomes its leader, `Raid::MoveMember`, the member's own group disband (or the world's), the group
    /// updates of the new group and of the old one, and the HP of the moved client.
    /// shortcut: the leaders' ranks (`UpdateGroupAAs`) are brought up to date by the zone's leadership sync, not here.
    pub(crate) async fn raid_move_member(&mut self, rid: u32, name: &str, new_group: u32) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(name).cloned())
        else {
            return;
        };
        let old_group = me.group;
        let to_group = new_group < MAX_RAID_GROUPS;
        let mid = self.entity.by_name(name.as_bytes());
        // only a move to a group is refused: to the group it is in nothing happens at all (`break`), to a full one the move
        // is skipped and the HP of the client are sent all the same (12911-12912, 13052-13055)
        if to_group {
            // the full group is asked first (`if (group_count < 6)`, 12906): a member of a full group moved to its own group
            // is skipped with the HP sent; to a group that is not full, the group it is in is a `break` (no HP)
            if self
                .raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.group_count(new_group) >= 6)
            {
                if let Some(mid) = mid {
                    self.send_raid_hp_to(rid, mid);
                }
                return;
            }
            if old_group == new_group {
                return;
            }
        }
        if me.is_group_leader {
            self.raid_set_group_leader(rid, name, false).await;
            if !to_group || old_group < MAX_RAID_GROUPS {
                if let Some(next) = self.raid_group_successor(rid, old_group, &me.name) {
                    self.raid_set_group_leader(rid, &next, true).await;
                    if let Some(i) = self.entity.by_name(next.as_bytes()) {
                        self.send_group_successor_rebuild(rid, i, &next, to_group);
                    } else {
                        self.raid_world_send(OP_RAID_CHANGE_GROUP, rid, 0, &next);
                    }
                }
            }
        }
        if to_group
            && self
                .raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.group_count(new_group) == 0)
        {
            self.raid_set_group_leader(rid, name, true).await;
        }
        self.raid_move_member_core(rid, name, new_group).await;
        match mid {
            Some(mid) => self.send_group_disband_to(mid),
            None => self.raid_world_send(OP_RAID_GROUP_DISBAND, rid, 0, name),
        }
        self.raid_group_update(rid, new_group, true);
        if old_group < MAX_RAID_GROUPS {
            self.raid_group_update(rid, old_group, true);
        }
        if let Some(mid) = mid {
            self.send_raid_hp_to(rid, mid);
        }
    }

    /// `Client::GroupFollow` of a client that joins the inviter's raid (client.cpp:5086-5119): its raid window (create,
    /// make-leader), `AddMember` into the inviter's raid group (`Some`) or into none, the bulk, with a group the group update,
    /// and the lock.
    pub(crate) async fn raid_follow_join(&mut self, rid: u32, id: u16, group: Option<u32>) {
        self.send_raid_create(rid, id);
        self.send_raid_make_leader_to(rid, id);
        self.raid_add_member(
            rid,
            id,
            group.unwrap_or(RAID_GROUPLESS),
            false,
            false,
            false,
        )
        .await;
        self.send_bulk_raid(rid, id);
        if let Some(g) = group {
            self.raid_group_update(rid, g, true);
        }
        if self.raids.raids.get(&rid).is_some_and(|r| r.locked) {
            self.send_raid_lock_to(rid, id);
        }
    }

    /// `raid_add_member` with a raid window around it for the bot code: create, `AddMember`, the others, make-leader, lock.
    /// shortcut: the create and the others are sent twice here (`AddMember` has none, and the state follows), and the C++
    /// order of `Bot::ProcessRaidInvite`'s own sends is not ported; upgrade with the bot raid code.
    pub(crate) async fn raid_add_member_and_window(
        &mut self,
        rid: u32,
        id: u16,
        group: u32,
        rleader: bool,
        gleader: bool,
        looter: bool,
    ) {
        self.send_raid_create(rid, id);
        self.raid_add_member(rid, id, group, rleader, gleader, looter)
            .await;
        self.send_raid_state_to(rid, id);
    }

    /// `Client::GroupFollow` of a client that is in the inviter's raid already (client.cpp:5077-5081): only `MoveMember`, the
    /// client's own group disband and the new group's update; no group leader changes, no HP.
    pub(crate) async fn raid_follow_move(&mut self, rid: u32, name: &str, new_group: u32) {
        self.raid_move_member_core(rid, name, new_group).await;
        if let Some(id) = self.entity.by_name(name.as_bytes()) {
            self.send_group_disband_to(id);
        }
        self.raid_group_update(rid, new_group, true);
    }

    /// `Raid::MoveMember` with `SendRaidMoveAll` (raids.cpp:318-340, 1297-1315): the row, the mover's raid window made
    /// again (create, bulk, lock), everybody's remove and add of it, the make-leader to everybody, and the world's
    /// `RaidChangeGroup` for the moved name.
    async fn raid_move_member_core(&mut self, rid: u32, name: &str, new_group: u32) {
        let Some(m) = self
            .raids
            .raids
            .get_mut(&rid)
            .and_then(|r| r.member_mut(name))
        else {
            return;
        };
        m.group = new_group;
        self.raid_db_update(rid, name, RaidCol::Group).await;
        // SendRaidMoveAll
        let mid = self.entity.by_name(name.as_bytes());
        self.send_raid_remove_all(rid, name);
        if let Some(mid) = mid {
            self.send_raid_move_state_to(rid, mid);
        }
        self.send_raid_add_all(rid, name);
        let leader = self.raids.raids[&rid].leader.clone();
        self.raid_send_make_leader_all(rid, &leader);
        self.raid_world_send(OP_RAID_CHANGE_GROUP, rid, 0, name);
    }

    /// The raid branch of `Handle_OP_GroupDisband` for the member `name` of a raid group (client_packet.cpp:7226-7249),
    /// in its order: a group leader's flag goes (`SetGroupLeader(name, false)`) and the first other member of the
    /// group takes it (`SetGroupLeader(new)`), each a database write and a world `RaidGroupLeader`; `MoveMember` to
    /// no group; `GroupUpdate` of the group it left; and last the member's own group disband.
    pub(crate) async fn raid_disband_member(&mut self, rid: u32, name: &str) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(name).cloned())
        else {
            return;
        };
        let grp = me.group;
        if grp >= MAX_RAID_GROUPS {
            return;
        }
        if me.is_group_leader {
            self.raid_set_group_leader(rid, name, false).await;
            if let Some(next) = self.raid_group_successor(rid, grp, name) {
                self.raid_set_group_leader(rid, &next, true).await;
            }
        }
        self.raid_move_member_core(rid, name, RAID_GROUPLESS).await;
        self.raid_group_update(rid, grp, true);
        if let Some(id) = self.entity.by_name(name.as_bytes()) {
            self.send_group_disband_to(id);
        }
    }

    async fn raid_set_leader(&mut self, rid: u32, name: &str) {
        let Some(r) = self.raids.raids.get_mut(&rid) else {
            return;
        };
        if r.member(name).is_none() {
            return;
        }
        let old = r.leader.clone();
        for m in &mut r.members {
            m.is_raid_leader = m.name.eq_ignore_ascii_case(name);
        }
        r.leader = name.to_string();
        // one statement where the C++ has two (raids.cpp:379-392): a failure between them left no leader
        self.db
            .raw(&format!(
                "UPDATE `{}` SET `israidleader` = (name = '{new}') WHERE name IN ('{}', '{new}')",
                self.db.t("raid_members"),
                escape(&old),
                new = escape(name)
            ))
            .await;
        self.raid_send_make_leader_all(rid, name);
        self.raid_world_send(OP_RAID_LEADER, rid, 0, name);
    }

    async fn raid_set_lock(&mut self, rid: u32, lock: bool) {
        let Some(r) = self.raids.raids.get_mut(&rid) else {
            return;
        };
        r.locked = lock;
        let r = r.clone();
        self.raid_db_set_detail(rid, format!("locked = {}", u8::from(lock)))
            .await;
        self.raid_queue(
            rid,
            OP_RaidUpdate,
            &general(
                if lock { RAID_LOCK } else { RAID_UNLOCK },
                &r.leader,
                &r.leader,
                0,
            ),
        );
        self.raid_world_send(OP_RAID_LOCK_FLAG, rid, lock as u32, "");
    }

    // ---- the client's commands ----

    /// Client::Handle_OP_RaidCommand
    pub async fn handle_raid_command(&mut self, id: u16, d: &[u8]) {
        Box::pin(self.handle_raid_command_inner(id, d)).await;
        self.raid_sync_leadership().await;
    }

    async fn handle_raid_command_inner(&mut self, id: u16, d: &[u8]) {
        let Some(g) = pod::read::<RaidGeneral_Struct>(d) else {
            return;
        };
        let (action, parameter) = ({ g.action }, { g.parameter });
        let player = String::from_utf8_lossy(&cstr(&g.player_name)).to_string();
        let leader_name = String::from_utf8_lossy(&cstr(&g.leader_name)).to_string();
        let me = self.name_of(id);
        let my_raid = self.raid_id_of(&me);
        match action {
            CMD_INVITE_INTO_EXISTING | CMD_INVITE => {
                if self.rules.b("Bots:Enabled")
                    && let Some(bot) = self.bot_entity_by_name(&player)
                {
                    let in_group = self
                        .groups
                        .get_group_by_client_name(&player)
                        .is_some_and(|g| g.has_member(&me));
                    if in_group {
                        // ALREADY_IN_PARTY
                        if let Some(c) = self.cl(id) {
                            c.message_string(chat::RED, 12272);
                        }
                        return;
                    }
                    let bot_name = self.mob_latin1_name(bot).unwrap_or_default();
                    if self.entity.npcs[&bot]
                        .bot
                        .as_deref()
                        .is_some_and(|b| b.raid.grouped)
                    {
                        // ALREADY_IN_RAID, Chat::White
                        if let Some(c) = self.cl(id) {
                            c.message_string_args(0, 5060, &[bot_name.as_bytes()]);
                        }
                        return;
                    }
                    self.bot_process_raid_invite(bot, id, false).await;
                    return;
                }
                let Some(inv) = self.entity.by_name(player.as_bytes()) else {
                    return;
                };
                if let Some(m) = self.hooks.clone().can_group_with(self, id, inv) {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::RED, m);
                    }
                    return;
                }
                if self.raid_id_of(&player).is_some() {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::RED, &format!("{player} is already in a raid."));
                    }
                    return;
                }
                let inv_group = self.groups.get_group_by_client_name(&player).cloned();
                if let Some(g) = &inv_group {
                    if g.has_member(&me) {
                        // ALREADY_IN_PARTY
                        if let Some(c) = self.cl(id) {
                            c.message_string(chat::RED, 12272);
                        }
                        return;
                    }
                    if !g.is_leader(&player) {
                        if let Some(c) = self.cl(id) {
                            c.message(
                                chat::RED,
                                "You can only invite an ungrouped player or group leader to join your raid.",
                            );
                        }
                        return;
                    }
                }
                // the invitation names its real sender, and only it can be accepted
                let open = self
                    .raid_invites
                    .entry(player.to_ascii_lowercase())
                    .or_default();
                // a few stay open: a second inviter does not void the first
                open.retain(|(i, _)| !i.eq_ignore_ascii_case(&me));
                open.push((me.clone(), crate::timer::current_time()));
                if open.len() > OPEN_RAID_INVITES {
                    open.remove(0);
                }
                self.raid_queue_to(
                    inv,
                    OP_RaidUpdate,
                    general(RAID_SET_LEADER, &player, &me, 0),
                );
            }
            // the invited player's own answer to its open invitation (upstream takes anybody's, for anybody)
            CMD_ACCEPT_INVITE => {
                if !leader_name.eq_ignore_ascii_case(&me) {
                    return;
                }
                let invited = self
                    .raid_invites
                    .get(&me.to_ascii_lowercase())
                    .is_some_and(|open| {
                        let now = crate::timer::current_time();
                        open.iter().any(|(i, at)| {
                            i.eq_ignore_ascii_case(&player)
                                && now.wrapping_sub(*at) <= RAID_INVITE_MS
                        })
                    });
                if !invited {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::RED,
                            &format!("You have no open raid invitation from {player}."),
                        );
                    }
                    return;
                }
                // a refused accept (the raid is full, ...) leaves the invitation open
                if self.raid_accept(&player, &leader_name).await
                    && let Some(mut open) = self.raid_invites.remove(&me.to_ascii_lowercase())
                {
                    // and every other member's of the raid now joined
                    let joined = self.raid_id_of(&player);
                    open.retain(|(i, _)| {
                        !i.eq_ignore_ascii_case(&player)
                            && (joined.is_none() || self.raid_id_of(i) != joined)
                    });
                    self.raid_invites.insert(me.to_ascii_lowercase(), open);
                }
            }
            CMD_DISBAND => {
                let Some(rid) = my_raid else { return };
                // (a client of this zone leaving with bots enabled takes its bots along inside `raid_remove_member`)
                if self.rules.b("Bots:Enabled")
                    && self.entity.by_name(leader_name.as_bytes()).is_none()
                    && let Some(b) = self.bot_entity_by_name(&leader_name)
                {
                    let owner = self.bot_owner_cid(b);
                    let owns = self.cl(id).is_some_and(|c| c.character_id == owner);
                    if !owns && !self.raid_may_remove(rid, &me, &leader_name) {
                        return;
                    }
                    self.raid_disband_bot(rid, id, b).await;
                    return;
                }
                if !self.raid_may_remove(rid, &me, &leader_name) {
                    return;
                }
                self.raid_remove_member(rid, &leader_name).await;
            }
            CMD_MOVE_GROUP => {
                let Some(rid) = my_raid else { return };
                let target = if parameter < MAX_RAID_GROUPS {
                    parameter
                } else {
                    RAID_GROUPLESS
                };
                if !self.raid_may_move(rid, &me, &leader_name, target) {
                    return;
                }
                self.raid_move_member(rid, &leader_name, target).await;
            }
            CMD_LOCK | CMD_UNLOCK => {
                let Some(rid) = my_raid else { return };
                let want = action == CMD_LOCK;
                if self.raids.raids[&rid].locked != want {
                    self.raid_set_lock(rid, want).await;
                } else {
                    self.send_raid_lock_to(rid, id);
                }
            }
            CMD_LOOT_TYPE | CMD_LOOT_TYPE2 => {
                let Some(rid) = my_raid else { return };
                if let Some(c) = self.cl(id) {
                    c.message(chat::YELLOW, &format!("Loot type changed to: {parameter}."));
                }
                self.raid_set_loot_type(rid, parameter).await;
            }
            CMD_ADD_LOOTER | CMD_ADD_LOOTER2 | CMD_REMOVE_LOOTER | CMD_REMOVE_LOOTER2 => {
                let Some(rid) = my_raid else { return };
                let add = action == CMD_ADD_LOOTER || action == CMD_ADD_LOOTER2;
                if let Some(c) = self.cl(id) {
                    let m = format!(
                        "{} {leader_name} as a raid looter.",
                        if add { "Adding" } else { "Removing" }
                    );
                    c.message(chat::YELLOW, &m);
                }
                if let Some(m) = self
                    .raids
                    .raids
                    .get_mut(&rid)
                    .and_then(|r| r.member_mut(&leader_name))
                {
                    m.is_looter = add;
                }
                // Raid::AddRaidLooter / Raid::RemoveRaidLooter: the row, then ServerOP_DetailsChange so the
                // raid's other zones read it again
                self.raid_db_update(rid, &leader_name, RaidCol::Looter)
                    .await;
                self.raid_world_send(OP_DETAILS_CHANGE, rid, 0, "");
            }
            CMD_MAKE_LEADER => {
                let Some(rid) = my_raid else { return };
                if self.raids.raids[&rid].leader.eq_ignore_ascii_case(&me) {
                    self.raid_set_leader(rid, &leader_name).await;
                    // client_packet.cpp:13126-13128: UpdateRaidAAs, then SendAllRaidLeadershipAA: every member
                    // in the zone is sent its ranks again, whether they changed or not
                    self.raid_update_raid_aas(rid).await;
                    self.raid_send_all_leadership_aa(rid);
                }
            }
            CMD_SET_MOTD => {
                let Some(rid) = my_raid else { return };
                let at = core::mem::size_of::<RaidGeneral_Struct>();
                let mut motd = d.get(at..).map(pod::cstr_u8).unwrap_or_default();
                // char motd[1024] of RaidMOTD_Struct
                motd.truncate(1023);
                let motd = String::from_utf8_lossy(&motd).to_string();
                if let Some(r) = self.raids.raids.get_mut(&rid) {
                    let set = format!("motd = '{}'", escape(&motd));
                    r.motd = motd;
                    self.raid_db_set_detail(rid, set).await;
                }
                // every zone, this one too, shows what world sends back
                let mut w = rid.to_le_bytes().to_vec();
                w.resize(1028, 0);
                if let Some(r) = self.raids.raids.get(&rid) {
                    let m = r.motd.as_bytes();
                    let n = m.len().min(1023);
                    w[4..4 + n].copy_from_slice(&m[..n]);
                }
                self.world.send(OP_RAID_MOTD, &w);
            }
            CMD_SET_NOTE => {
                // Raid::SaveRaidNote (an empty name or note is ignored), SendRaidNotesToWorld
                let Some(rid) = my_raid else { return };
                let at = core::mem::size_of::<RaidGeneral_Struct>();
                let note = d.get(at..).map(pod::cstr_u8).unwrap_or_default();
                let note = String::from_utf8_lossy(&note[..note.len().min(63)]).to_string();
                if !leader_name.is_empty() && !note.is_empty() {
                    self.db
                        .raw(&format!(
                            "UPDATE `{}` SET `note` = '{}' WHERE raidid = '{rid}' AND name = '{}'",
                            self.db.t("raid_members"),
                            escape(&note),
                            escape(&leader_name)
                        ))
                        .await;
                }
                self.world.send(OP_RAID_NOTE, &rid.to_le_bytes());
            }
            _ => {
                if let Some(c) = self.cl(id) {
                    c.message(chat::RED, &format!("Raid command ({action}) NYI"));
                }
            }
        }
    }

    /// A member leaves by itself; another one is removed by the raid leader or by the leader of its raid
    /// group (upstream takes the request from any member).
    fn raid_may_remove(&self, rid: u32, me: &str, target: &str) -> bool {
        let Some(r) = self.raids.raids.get(&rid) else {
            return false;
        };
        let group = r.group_of(me);
        me.eq_ignore_ascii_case(target)
            || self.raid_deputy(r, me)
            || r.leader.eq_ignore_ascii_case(me)
            || (group < MAX_RAID_GROUPS
                && !r.leader.eq_ignore_ascii_case(target)
                && r.member(me).is_some_and(|m| m.is_group_leader)
                && r.group_of(target) == group)
    }

    /// The raid leader moves anyone between the groups; a member moves itself, and a group leader takes a
    /// member out of its own group (upstream takes the request from any member, and a move into an empty
    /// group makes the moved one its leader).
    fn raid_may_move(&self, rid: u32, me: &str, target: &str, to: u32) -> bool {
        let Some(r) = self.raids.raids.get(&rid) else {
            return false;
        };
        me.eq_ignore_ascii_case(target)
            || self.raid_deputy(r, me)
            || r.leader.eq_ignore_ascii_case(me)
            || (to == RAID_GROUPLESS && self.raid_may_remove(rid, me, target))
    }

    /// Whether `me` manages the raid in its leader's place: any member, once the leader is none of them. A
    /// leader in another zone keeps the raid (a member can make itself a group leader).
    fn raid_deputy(&self, r: &Raid, me: &str) -> bool {
        r.member(me).is_some() && r.member(&r.leader).is_none()
    }

    pub(crate) fn raid_local_ids(&self, rid: u32) -> Vec<u16> {
        self.raids.raids.get(&rid).map_or(vec![], |r| {
            r.members
                .iter()
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .collect()
        })
    }

    async fn raid_set_loot_type(&mut self, rid: u32, t: u32) {
        let Some(r) = self.raids.raids.get_mut(&rid) else {
            return;
        };
        r.loot_type = t;
        self.raid_db_set_detail(rid, format!("loottype = {t}"))
            .await;
        self.raid_world_send(OP_DETAILS_CHANGE, rid, 0, "");
    }

    /// the accepting half of RaidCommandAcceptInvite: `inviter` sent the invite to `invitee`
    /// Whether the invited player got in.
    async fn raid_accept(&mut self, inviter: &str, invitee: &str) -> bool {
        let (Some(inviter_id), Some(invitee_id)) = (
            self.entity.by_name(inviter.as_bytes()),
            self.entity.by_name(invitee.as_bytes()),
        ) else {
            return false;
        };
        if self.raid_id_of(invitee).is_some() {
            // ALREADY_IN_RAID, Chat::White: "%1 is already in a raid."
            if let Some(c) = self.cl(inviter_id) {
                c.message_string_args(0, 5060, &[invitee.as_bytes()]);
            }
            return false;
        }
        let g_invitee = self.groups.get_group_by_client_name(invitee).cloned();
        let g_inviter = self.groups.get_group_by_client_name(inviter).cloned();
        // two clients with one or both having groups with bots: the bot code invites
        if self.rules.b("Bots:Enabled") {
            let has_bot = |s: &Self, g: &Option<crate::groups::Group>, leader: &str| {
                g.as_ref().is_some_and(|g| {
                    g.is_leader(leader)
                        && g.members
                            .iter()
                            .any(|m| s.bot_entity_by_name(&m.name).is_some())
                })
            };
            // upstream sets `invitee_has_bot` for both groups (`invitor_has_bot` is never set)
            if has_bot(self, &g_inviter, inviter) || has_bot(self, &g_invitee, invitee) {
                self.bot_process_raid_invite(invitee_id, inviter_id, false)
                    .await;
                return true;
            }
        }
        let existing = self.raid_id_of(inviter);
        // a group that was joined before the raid invite was taken: INVITE_GROUP_LEADER (only when the inviter has no
        // raid yet)
        if existing.is_none()
            && let (Some(a), Some(b)) = (&g_invitee, &g_inviter)
            && a.id == b.id
        {
            if let Some(c) = self.cl(inviter_id) {
                c.message_string(chat::RED, 679);
            }
            return false;
        }
        // as at the invite: only an ungrouped player or a group leader joins (it may have joined a group since)
        if g_invitee.as_ref().is_some_and(|g| !g.is_leader(invitee)) {
            if let Some(c) = self.cl(inviter_id) {
                c.message(
                    chat::RED,
                    "You can only invite an ungrouped player or group leader to join your raid.",
                );
            }
            return false;
        }
        let join_count = g_invitee.as_ref().map_or(1, |g| g.count());
        let have = existing.map_or(g_inviter.as_ref().map_or(1, |g| g.count()), |r| {
            self.raids.raids[&r].count()
        });
        if have + join_count > MAX_RAID_MEMBERS {
            if let Some(c) = self.cl(inviter_id) {
                c.message(
                    chat::RED,
                    if g_invitee.is_some() {
                        "Invite failed, group invite would create a raid larger than the maximum number of members allowed."
                    } else {
                        "Invite failed, member invite would create a raid larger than the maximum number of members allowed."
                    },
                );
            }
            return false;
        }
        // the C++'s four ways to a new raid and its two to an existing one (client_packet.cpp:12473-12760)
        if let Some(rid) = existing {
            match &g_invitee {
                Some(g) => {
                    let group = self.raids.raids[&rid].free_group();
                    self.raid_join_group(rid, g, group, (false, true, false))
                        .await;
                }
                None => {
                    self.raid_join_client(rid, invitee_id, RAID_GROUPLESS, (false, false, false))
                        .await
                }
            }
            return true;
        }
        // a new raid: the inviter (and their group) found it
        let mut rid = self.raids.next_id();
        rid = rid.max(self.raid_db_next_id().await);
        let r = Raid::new(rid, inviter);
        self.raids.raids.insert(rid, r.clone());
        self.raid_db_save_details(&r).await;
        match (&g_inviter, &g_invitee) {
            (None, None) => {
                // neither has a group: the inviter's raid window, the invitee's, the inviter in, the invitee told the
                // others, in
                self.send_raid_create(rid, inviter_id);
                self.send_raid_create(rid, invitee_id);
                self.raid_add_member(rid, inviter_id, RAID_GROUPLESS, true, false, true)
                    .await;
                self.send_bulk_raid(rid, invitee_id);
                self.raid_add_member(rid, invitee_id, RAID_GROUPLESS, false, false, false)
                    .await;
                self.raid_join_tail_without_bulk(rid, invitee_id);
            }
            (Some(gi), None) => {
                // the inviter's group joins, the invitee's window follows, the group is disbanded after the invitee is in
                let group = self.raids.raids[&rid].free_group();
                self.raid_join_group_members(rid, gi, group, (true, true, true))
                    .await;
                self.send_raid_create(rid, invitee_id);
                self.send_bulk_raid(rid, invitee_id);
                self.raid_add_member(rid, invitee_id, RAID_GROUPLESS, false, false, false)
                    .await;
                self.disband_group(gi.id, true).await;
                self.raid_group_update(rid, group, true);
                self.raid_join_tail_without_bulk(rid, invitee_id);
            }
            (gi, Some(g)) => {
                match gi {
                    Some(gi) => {
                        let group = self.raids.raids[&rid].free_group();
                        self.raid_join_group(rid, gi, group, (true, true, true))
                            .await;
                    }
                    None => {
                        self.send_raid_create(rid, inviter_id);
                        self.raid_add_member(rid, inviter_id, RAID_GROUPLESS, true, false, true)
                            .await;
                    }
                }
                let group = self.raids.raids[&rid].free_group();
                self.raid_join_group(rid, g, group, (false, true, false))
                    .await;
            }
        }
        true
    }

    /// `SendMakeLeaderPacketTo(leader, c)`, the lock, `SendAssistTarget(c)`, `SendMarkTargets(c)`: what follows the add of a
    /// client that was sent the bulk before
    fn raid_join_tail_without_bulk(&mut self, rid: u32, id: u16) {
        self.send_raid_make_leader_to(rid, id);
        if self.raids.raids.get(&rid).is_some_and(|r| r.locked) {
            self.send_raid_lock_to(rid, id);
        }
        self.raid_send_assist_target_to(rid, id);
        self.raid_send_mark_targets(rid, id);
    }

    /// The clients of a group joining, in the group's slot order, as the C++ loops it: the first of them is made group leader
    /// (`SetGroupLeader`: the world is told), the group's leader is added with `leader_flags` (raid leader, group leader,
    /// looter) and the others plain.
    async fn raid_join_group_members(
        &mut self,
        rid: u32,
        g: &crate::groups::Group,
        group: u32,
        leader_flags: (bool, bool, bool),
    ) {
        let here: Vec<(String, u16)> = g
            .members
            .iter()
            .filter_map(|m| Some((m.name.clone(), self.entity.by_name(m.name.as_bytes())?)))
            .collect();
        // (the row it updates is not there yet; only the world's message is)
        if let Some((first, _)) = here.first() {
            self.raid_world_send(OP_RAID_GROUP_LEADER, rid, 0, first);
        }
        for (name, id) in here {
            let flags = if g.is_leader(&name) {
                leader_flags
            } else {
                (false, false, false)
            };
            self.raid_join_client(rid, id, group, flags).await;
        }
    }

    /// What the C++ does around `AddMember` for a client that joins (client_packet.cpp:12473-12760): `SendRaidCreate(c)`,
    /// `AddMember`, `SendBulkRaid(c)`, `SendMakeLeaderPacketTo(leader, c)`, the lock, `SendAssistTarget(c)` and
    /// `SendMarkTargets(c)`.
    async fn raid_join_client(&mut self, rid: u32, id: u16, group: u32, flags: (bool, bool, bool)) {
        self.send_raid_create(rid, id);
        self.raid_add_member(rid, id, group, flags.0, flags.1, flags.2)
            .await;
        self.raid_join_tail(rid, id);
    }

    /// `SendBulkRaid(c)`, then what follows it (`raid_join_tail_without_bulk`)
    fn raid_join_tail(&mut self, rid: u32, id: u16) {
        self.send_bulk_raid(rid, id);
        self.raid_join_tail_without_bulk(rid, id);
    }

    /// A group of clients joining the raid in `group`, then the group is disbanded and the raid group updated.
    async fn raid_join_group(
        &mut self,
        rid: u32,
        g: &crate::groups::Group,
        group: u32,
        leader_flags: (bool, bool, bool),
    ) {
        self.raid_join_group_members(rid, g, group, leader_flags)
            .await;
        self.disband_group(g.id, true).await;
        self.raid_group_update(rid, group, true);
    }

    // ---- zoning in ----

    /// the raid part of Client::CompleteConnect: pick the raid up from the database and tell the
    /// client (and the rest of the raid) it is here
    pub async fn client_connect_raid(&mut self, id: u16) {
        Box::pin(self.client_connect_raid_inner(id)).await;
        self.raid_sync_leadership().await;
    }

    async fn client_connect_raid_inner(&mut self, id: u16) {
        let name = self.name_of(id);
        // the rows are the raid: the copy this zone has misses what other zones changed without a message
        let cached = self.raid_id_of(&name);
        // read at zone entry on a task (zone_entry.rs) when nothing about raids changed since
        // None = the read failed (the copy stays), Some(None) = no raid row
        let read = if let Some(c) = self.fresh_connect(id) {
            c.raid_id
        } else if let Ok(mut conn) = self.db.conn().await {
            self.db
                .repo::<RaidMembers>()
                .get_where(&mut conn, &format!("name = '{}' LIMIT 1", escape(&name)))
                .await
                .ok()
                .map(|r| r.first().map(|m| m.raidid as u32))
        } else {
            None
        };
        // client_packet.cpp:574: without a row the character is in no raid
        if read == Some(None) {
            for r in self.raids.raids.values_mut() {
                r.members.retain(|m| !m.name.eq_ignore_ascii_case(&name));
            }
            return;
        }
        let rid = read.flatten();
        if let Some(rid) = rid
            && !self.raid_reload(rid).await
            && cached != Some(rid)
        {
            return;
        }
        let Some(rid) = self.raid_id_of(&name) else {
            return;
        };
        if self.rules.b("Bots:Enabled") {
            self.bot_spawn_raid_bots_on_connect(id, rid).await;
        }
        // MemberZoned: refresh our copy of the entry, then show everything to the client
        if let Some(c) = self.entity.clients.get(&id) {
            let (lvl, cls) = (c.level, c.class_);
            if let Some(m) = self
                .raids
                .raids
                .get_mut(&rid)
                .and_then(|r| r.member_mut(&name))
            {
                m.level = lvl;
                m.class = cls;
            }
        }
        self.send_raid_state_to(rid, id);
        // SendRaidAdd(GetName(), this): to the player alone, the others have the entry
        if let Some(m) = self.raids.raids[&rid].member(&name) {
            let add = add_packet(m);
            self.raid_queue_to(id, OP_RaidUpdate, add);
            self.raid_send_member_delegates_to(rid, &name, id);
        }
        self.send_raid_motd_to(rid, id);
        let gid = self.raids.raids[&rid].group_of(&name);
        self.raid_group_update(rid, gid, false);
        self.send_raid_hp_to(rid, id);
        // client_packet.cpp (zone-in): the assist target and the marks (the roles came with the bulk)
        self.raid_send_assist_target_to(rid, id);
        self.raid_send_mark_targets(rid, id);
    }

    /// Raid::UpdateLevel (Client::SetLevel of a raid member): the member's level here and in its
    /// `raid_members` row (written on a task: the callers run inside the level change, which is not async)
    pub fn raid_update_level(&mut self, name: &str, level: u8) {
        let mut found = false;
        for r in self.raids.raids.values_mut() {
            if let Some(m) = r.member_mut(name) {
                m.level = level;
                found = true;
            }
        }
        if found && tokio::runtime::Handle::try_current().is_ok() {
            let db = self.db.clone();
            let sql = format!(
                "UPDATE {} SET level = {level} WHERE name = '{}'",
                db.t("raid_members"),
                eq_db_repos::escape(name)
            );
            tokio::spawn(async move {
                let _ = db.raw(&sql).await;
            });
        }
    }

    // ---- hp ----

    /// Raid::SendHPManaEndPacketsTo + From: the client sees the health, mana and endurance percent of
    /// the members of its raid group and they see its
    pub fn send_raid_hp_to(&mut self, _rid: u32, id: u16) {
        self.send_hp_mana_end_packets_to(id);
        self.send_hp_packets_from(id);
    }

    // ---- chat ----

    /// /rs (ChatChannel_Raid) and the raid half of /gsay: one ServerOP_Raid*Say for every zone,
    /// ours included (the world sends it back to everybody)
    pub fn send_raid_chat(
        &mut self,
        id: u16,
        group_only: bool,
        language: u8,
        lang_skill: u8,
        msg: &[u8],
    ) {
        let name = self.name_of(id);
        // client.cpp:1372-1378: `if (raid) raid->RaidSay(..)`, nothing for a client that is in no raid
        let Some(r) = self.raids.by_member(&name) else {
            return;
        };
        let gid = if group_only {
            r.group_of(&name)
        } else {
            RAID_GROUPLESS
        };
        if group_only && gid >= MAX_RAID_GROUPS {
            return;
        }
        let rid = r.id;
        let mut m: ServerRaidMessage_Struct = pod::zeroed();
        m.rid = rid;
        m.gid = gid;
        m.language = language;
        m.lang_skill = lang_skill;
        strcpy(&mut m.from, name.as_bytes());
        let mut data = to_vec(&m);
        data.extend_from_slice(msg);
        data.push(0);
        self.world.send(
            if group_only {
                OP_RAID_GROUP_SAY
            } else {
                OP_RAID_SAY
            },
            &data,
        );
    }

    /// ServerOP_RaidSay / ServerOP_RaidGroupSay: the members here hear it unless they hide group chat.
    /// The return is the language lessons of a raid group say, for `Server::language_lesson`.
    fn raid_deliver_say(
        &mut self,
        op: u16,
        d: &[u8],
    ) -> Vec<(u16, Option<crate::chat::LanguageLesson>)> {
        let mut lessons = vec![];
        let hdr = core::mem::size_of::<ServerRaidMessage_Struct>();
        let Some(m) = pod::read::<ServerRaidMessage_Struct>(d) else {
            return lessons;
        };
        let from = String::from_utf8_lossy(&cstr(&m.from)).to_string();
        let text = d.get(hdr..).map(pod::cstr_u8).unwrap_or_default();
        let (rid, gid, language, lang_skill) = ({ m.rid }, { m.gid }, m.language, m.lang_skill);
        let group_say = op == OP_RAID_GROUP_SAY;
        let Some(r) = self.raids.raids.get(&rid) else {
            return lessons;
        };
        let to: Vec<String> = r
            .members
            .iter()
            .filter(|x| !x.name.eq_ignore_ascii_case(&from) && (!group_say || x.group == gid))
            .map(|x| x.name.clone())
            .collect();
        let chan = if group_say {
            crate::chat::CHAN_GROUP
        } else {
            CHAN_RAID
        };
        for n in to {
            if let Some(i) = self.entity.by_name(n.as_bytes())
                && let Some(c) = self.cl(i)
                && c.filters[crate::groups::FILTER_GROUP_CHAT] != crate::live_opcodes::HIDE
            {
                lessons.push((
                    i,
                    c.channel_message_send(
                        Some(from.as_bytes()),
                        Some(n.as_bytes()),
                        chan,
                        language,
                        lang_skill,
                        &text,
                    ),
                ));
            }
        }
        lessons
    }

    // ---- kills ----

    /// The corpse's loot slots after the killer's (attack.cpp `NPC::Death`): a grouped killer
    /// lets every member in the zone loot, slot = the member's place in the group (empty and
    /// out-of-zone places count); a raided killer lets the raid's members that the loot type
    /// names, in raid order from slot 0 (which overwrites the killer's slot, as in the C++).
    /// (slot, character id)
    pub fn corpse_group_raid_looters(&self, killer: &str) -> Vec<(usize, u32)> {
        let cid = |name: &str| {
            self.entity
                .by_name(name.as_bytes())
                .and_then(|id| self.entity.clients.get(&id))
                .map(|c| c.character_id)
        };
        if let Some(g) = self.groups.get_group_by_client_name(killer) {
            return g
                .members
                .iter()
                .enumerate()
                .filter_map(|(i, m)| cid(&m.name).map(|c| (i, c)))
                .collect();
        }
        self.raids.by_member(killer).map_or(vec![], |r| {
            r.looters()
                .iter()
                .filter_map(|m| cid(&m.name))
                .enumerate()
                .collect()
        })
    }

    /// Raid::SplitExp
    pub async fn split_raid_exp(
        &mut self,
        rid: u32,
        npc: &crate::npc::Npc,
        raw_exp: u64,
        source: u8,
    ) {
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        let member_count = r.count();
        let names: Vec<String> = r.members.iter().map(|m| m.name.clone()).collect();
        if member_count == 0 {
            return;
        }
        let ids: Vec<u16> = names
            .iter()
            .filter_map(|n| self.entity.by_name(n.as_bytes()))
            .collect();
        let highest = r.members.iter().map(|m| m.level).max().unwrap_or(1);
        let mut exp = raw_exp;
        if self.rules.b("Character:EnableRaidEXPModifier") {
            exp = (exp as f32 * (1.0 - self.rules.r("Character:RaidExpMultiplier"))) as u64;
        }
        exp = (exp as f32 * self.rules.r("Character:FinalRaidExpMultiplier")) as u64;
        let consider = self
            .rules
            .f()
            .level_con(&self.rules.formula, highest, npc.level);
        if consider == con::GRAY {
            return;
        }
        let modifier = if self.rules.b("Character:EnableRaidMemberEXPModifier") {
            member_count as u64
        } else {
            1
        };
        let Some(zone) = &self.zone else { return };
        let z = eq_formulas::exp::ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..eq_formulas::exp::ExpZone::default()
        };
        let bonus: Vec<(u16, u32)> = ids
            .iter()
            .map(|&i| (i, self.hooks.exp_bonus_percent(self, i)))
            .collect();
        let mods: Vec<(u16, crate::hooks::KillExpMods)> = ids
            .iter()
            .map(|&i| (i, self.hooks.kill_exp_mods(self, i, consider as u8)))
            .collect();
        let mut saved = vec![];
        let lead_ctx: std::collections::HashMap<u16, crate::leadership::LeadExpCtx> = ids
            .iter()
            .filter_map(|&i| self.leadership_exp_ctx(i).map(|l| (i, l)))
            .collect();
        for cid in ids {
            let Some(c) = self
                .entity
                .clients
                .get_mut(&cid)
                .filter(|c| c.exp_enabled && c.data_loaded)
            else {
                continue;
            };
            c.lead_exp = lead_ctx.get(&cid).copied();
            let lvl = c.level as i32;
            let diff = lvl - highest as i32;
            let max_diff = (-(lvl * 15 / 10 - lvl)).min(-5);
            if diff >= max_diff {
                let cap = (lvl as u64 + 3) * (lvl as u64 + 3) * 75 * 35 / 10;
                let share = exp / modifier + 1;
                let before = (c.level, c.pp.exp);
                if crate::death::apply_exp(
                    c,
                    &self.combat_data,
                    &self.rules,
                    &self
                        .zone
                        .as_ref()
                        .map_or(z.clone(), |zz| zz.exp_zone(&z, c.level)),
                    cap.min(share),
                    (source, consider as u8),
                    bonus.iter().find(|b| b.0 == cid).map_or(0, |b| b.1),
                    mods.iter()
                        .find(|b| b.0 == cid)
                        .map_or_else(Default::default, |b| b.1),
                ) {
                    saved.push((cid, before));
                }
            }
        }
        for (cid, (old_level, old_exp)) in saved {
            self.client_exp_changed(cid, old_level, old_exp).await;
            self.process_evolve_exp(cid, Some(npc)).await;
            self.pay_leadership_mentor(cid);
            self.flush_client_events(cid);
            self.client_save_character_data(cid).await;
        }
    }

    // ---- the world's raid messages ----

    pub async fn world_handle_raid_message(&mut self, op: u16, d: &[u8]) {
        Box::pin(self.world_handle_raid_message_inner(op, d)).await;
        self.raid_sync_leadership().await;
    }

    async fn world_handle_raid_message_inner(&mut self, op: u16, d: &[u8]) {
        match op {
            OP_RAID_SAY | OP_RAID_GROUP_SAY => {
                for (member, lesson) in self.raid_deliver_say(op, d) {
                    self.language_lesson(member, lesson).await;
                }
                return;
            }
            OP_RAID_GROUP_ADD | OP_RAID_GROUP_REMOVE => {
                let Some(g) = pod::read::<ServerRaidGroupAction_Struct>(d) else {
                    return;
                };
                let (rid, gid) = ({ g.rid }, { g.gid });
                let member = String::from_utf8_lossy(&cstr(&g.membername)).to_string();
                let Some(r) = self.raids.raids.get(&rid) else {
                    return;
                };
                let to: Vec<u16> = r
                    .members
                    .iter()
                    .filter(|m| m.group == gid && !m.name.eq_ignore_ascii_case(&member))
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect();
                for i in to {
                    if let Some(c) = self.cl(i) {
                        if op == OP_RAID_GROUP_ADD {
                            crate::groups::send_group_join_packet(c, &member, [0; 16]);
                        } else {
                            crate::groups::send_group_leave_packet(c, &member);
                        }
                    }
                }
                return;
            }
            OP_RAID_NOTE => {
                // ServerRaidNote_Struct { rid }: a note changed, learn the members and tell the raid
                let Some(rid) = d
                    .get(..4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .filter(|&r| r > 0)
                else {
                    return;
                };
                if self.raid_reload(rid).await {
                    self.send_raid_notes(rid);
                }
                return;
            }
            OP_RAID_MOTD => {
                // ServerRaidMOTD_Struct: rid + the text (the database has it too)
                let Some(rid) = d
                    .get(..4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                else {
                    return;
                };
                let motd = String::from_utf8_lossy(&pod::cstr_u8(&d[4..])).to_string();
                self.raid_reload(rid).await;
                if let Some(r) = self.raids.raids.get_mut(&rid) {
                    r.motd = motd;
                }
                for i in self.raid_local_ids(rid) {
                    self.send_raid_motd_to(rid, i);
                }
                return;
            }
            _ => {}
        }
        let Some(g) = pod::read::<ServerRaidGeneralAction_Struct>(d) else {
            return;
        };
        let (zid, inst) = self.zone_ident();
        if { g.zoneid } == zid && { g.instance_id } == inst && op != OP_RAID_GROUP_DISBAND {
            return;
        }
        let (rid, gid) = ({ g.rid }, { g.gid });
        let name = String::from_utf8_lossy(&cstr(&g.playername)).to_string();
        match op {
            OP_RAID_ADD => {
                if self.raid_reload(rid).await {
                    self.send_raid_add_all(rid, &name);
                }
            }
            OP_RAID_REMOVE => {
                self.raid_invites.remove(&name.to_ascii_lowercase());
                self.send_raid_remove_all(rid, &name);
                if let Some(i) = self.entity.by_name(name.as_bytes()) {
                    self.raid_queue_to(i, OP_RaidUpdate, general(RAID_DISBAND, &name, &name, 0));
                }
                self.raid_reload(rid).await;
            }
            OP_RAID_DISBAND => {
                if let Some(r) = self.raids.raids.remove(&rid) {
                    for m in r.members {
                        if let Some(i) = self.entity.by_name(m.name.as_bytes()) {
                            self.raid_queue_to(
                                i,
                                OP_RaidUpdate,
                                general(RAID_DISBAND, "RaidMember", "RaidMember", 0),
                            );
                        }
                    }
                }
            }
            OP_RAID_LOCK_FLAG => {
                if self.raid_reload(rid).await {
                    let lock = gid != 0;
                    let leader = self.raids.raids[&rid].leader.clone();
                    self.raid_queue(
                        rid,
                        OP_RaidUpdate,
                        &general(
                            if lock { RAID_LOCK } else { RAID_UNLOCK },
                            &leader,
                            &leader,
                            0,
                        ),
                    );
                }
            }
            // worldserver.cpp:1403-1432: a client of this zone is told its raid again (disband, remove, create,
            // make-leader, bulk, add, lock), the rest of the zone the remove and the add of the name
            OP_RAID_CHANGE_GROUP => {
                if self.raid_reload(rid).await {
                    if let Some(i) = self.entity.by_name(name.as_bytes()) {
                        let own = self.name_of(i);
                        self.raid_queue_to(i, OP_RaidUpdate, general(RAID_DISBAND, &own, &own, 0));
                        self.send_raid_remove_all(rid, &name);
                        self.send_raid_create(rid, i);
                        self.send_raid_make_leader_to(rid, i);
                        self.send_bulk_raid(rid, i);
                        self.send_raid_add_all(rid, &name);
                        if self.raids.raids.get(&rid).is_some_and(|r| r.locked) {
                            self.send_raid_lock_to(rid, i);
                        }
                    } else {
                        self.send_raid_remove_all(rid, &name);
                        self.send_raid_add_all(rid, &name);
                    }
                }
            }
            OP_UPDATE_GROUP => {
                if self.raid_reload(rid).await {
                    self.raid_group_update(rid, gid, false);
                }
            }
            OP_RAID_LEADER => {
                if self.raid_reload(rid).await {
                    self.raid_send_make_leader_all(rid, &name);
                }
            }
            OP_RAID_GROUP_LEADER | OP_DETAILS_CHANGE => {
                self.raid_reload(rid).await;
            }
            OP_RAID_GROUP_DISBAND => {
                if let Some(i) = self.entity.by_name(name.as_bytes()) {
                    self.send_group_disband_to(i);
                }
            }
            _ => log!(Info, "Unhandled raid servertalk message [{op:#06x}]"),
        }
    }

    /// is `a` in the same raid as `b`
    pub fn same_raid(&self, a: &str, b: &str) -> bool {
        self.raids
            .by_member(a)
            .is_some_and(|r| r.member(b).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture(n: usize) -> (Server, Vec<u16>) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for i in 0..n {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = format!("Raider{i}").into_bytes();
            c.character_id = 100 + i as u32;
            c.level = 20;
            ids.push(s.entity.add_client(c));
        }
        (s, ids)
    }

    fn cmd(action: u32, player: &str, leader: &str, parameter: u32) -> Vec<u8> {
        general(action, player, leader, parameter)
    }

    fn drain(s: &mut Server, id: u16) -> Vec<(EmuOp, Vec<u8>)> {
        std::mem::take(&mut s.entity.clients.get_mut(&id).unwrap().outbox)
    }

    /// `Client::Handle_OP_RaidCommand` (client_packet.cpp:12430-12480): a raid invite to a raid member answers
    /// "%1 is already in a raid." (ALREADY_IN_RAID) to the inviter when accepted, and "That person is already in
    /// your party." (ALREADY_IN_PARTY, 12272) when the invitee is in the inviter's group. Before, the texts were
    /// other words.
    #[tokio::test]
    async fn raid_invite_refusals_use_the_cpp_strings() {
        let (mut s, ids) = fixture(3);
        // Raider1 is in Raider0's group
        let mut g = crate::groups::Group::new(1, "Raider0".into());
        for (i, n) in ["Raider0", "Raider1"].iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).into(),
                character_id: 100 + i as u32,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        let told = |s: &mut Server, id: u16, sid: u32| {
            drain(s, id)
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == sid.to_le_bytes()))
        };
        s.handle_raid_command(ids[0], &cmd(CMD_INVITE, "Raider1", "Raider0", 0))
            .await;
        assert!(told(&mut s, ids[0], 12272), "ALREADY_IN_PARTY");
        // Raider2 is in a raid already: accepting a second invite tells the inviter
        let mut r = Raid::new(9, "Raider2");
        r.members.push(RaidMember {
            name: "Raider2".into(),
            ..Default::default()
        });
        s.raids.raids.insert(9, r);
        invited(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        assert!(told(&mut s, ids[0], 5060), "ALREADY_IN_RAID");
    }

    #[tokio::test]
    async fn accept_creates_a_raid_and_adds_the_invitee() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let r = s.raids.by_member("Raider0").unwrap();
        assert_eq!(r.leader, "Raider0");
        assert_eq!(r.count(), 2);
        assert!(r.member("Raider0").unwrap().is_raid_leader);
        assert_eq!(r.group_of("Raider1"), RAID_GROUPLESS);
        // the invitee got a create, a leader and an add for each member
        let ops: Vec<_> = drain(&mut s, ids[1]).iter().map(|p| p.0).collect();
        assert!(ops.contains(&OP_RaidJoin));
        assert!(ops.iter().filter(|&&o| o == OP_RaidUpdate).count() >= 3);
    }

    /// Raid::UpdateLevel: a raid member's new level (from Client::SetLevel) is the raid's. Before, nothing
    /// called it and the raid kept the level it was formed with.
    #[tokio::test]
    async fn a_member_level_change_reaches_the_raid() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        s.entity.clients.get_mut(&ids[1]).unwrap().level = 21;
        s.client_level_changed(ids[1]);
        let r = s.raids.by_member("Raider1").unwrap();
        assert_eq!(r.member("Raider1").unwrap().level, 21);
        assert_eq!(r.member("Raider0").unwrap().level, 20);
    }

    /// Raid::AddRaidLooter / RemoveRaidLooter end with ServerOP_DetailsChange to world. Before, the other zones
    /// of the raid kept the old looters.
    #[tokio::test]
    async fn a_looter_change_tells_world() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.handle_raid_command(ids[0], &cmd(CMD_ADD_LOOTER, "Raider0", "Raider1", 0))
            .await;
        let r = s.raids.by_member("Raider1").unwrap();
        assert!(r.member("Raider1").unwrap().is_looter);
        let ops: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| u16::from_le_bytes([f[9], f[10]]))
            .collect();
        assert!(ops.contains(&OP_DETAILS_CHANGE), "{ops:?}");
    }

    #[tokio::test]
    async fn groups_join_as_raid_groups_and_move_and_leave() {
        let (mut s, ids) = fixture(4);
        // two groups of two
        for (gid, (a, b)) in [(1u32, ("Raider0", "Raider1")), (2, ("Raider2", "Raider3"))] {
            let mut g = crate::groups::Group::new(gid, a.to_string());
            g.add_member(a.to_string(), 0, false);
            g.add_member(b.to_string(), 0, false);
            s.groups.groups.insert(gid, g);
        }
        invited(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        let r = s.raids.by_member("Raider0").unwrap().clone();
        assert_eq!(r.count(), 4);
        assert_eq!(r.group_of("Raider1"), 0);
        assert_eq!(r.group_of("Raider3"), 1);
        assert!(
            r.member("Raider0").unwrap().is_group_leader
                && r.member("Raider2").unwrap().is_group_leader
        );
        assert!(s.groups.groups.is_empty(), "the groups became raid groups");
        // move Raider3 to group 0, then to the ungrouped bank
        s.handle_raid_command(ids[0], &cmd(CMD_MOVE_GROUP, "Raider0", "Raider3", 0))
            .await;
        assert_eq!(s.raids.raids[&r.id].group_of("Raider3"), 0);
        // Raider2 was the leader of group 1... Raider3 was not; Raider2 stays leader
        s.handle_raid_command(ids[0], &cmd(CMD_MOVE_GROUP, "Raider0", "Raider2", 99))
            .await;
        let r2 = &s.raids.raids[&r.id];
        assert_eq!(r2.group_of("Raider2"), RAID_GROUPLESS);
        assert!(!r2.member("Raider2").unwrap().is_group_leader);
        // a leaving raid leader hands the raid on; the last one out ends the raid
        s.handle_raid_command(ids[0], &cmd(CMD_DISBAND, "Raider0", "Raider0", 0))
            .await;
        let r3 = &s.raids.raids[&r.id];
        assert_eq!(r3.count(), 3);
        assert_ne!(r3.leader, "Raider0");
        assert!(r3.member(&r3.leader).unwrap().is_raid_leader);
        for n in ["Raider1", "Raider2", "Raider3"] {
            s.raid_remove_member(r.id, n).await;
        }
        assert!(s.raids.raids.is_empty());
    }

    /// RaidCommandMoveGroup: a group leader moved out of its group hands the group on, and the
    /// new leader is sent its own row again (Raid::SendRaidRemove, then the add). Before, it
    /// got the raid state but its own row kept it as a plain member.
    #[tokio::test]
    async fn the_new_group_leader_gets_its_own_row_again() {
        let (mut s, ids) = fixture(4);
        for (gid, (a, b)) in [(1u32, ("Raider0", "Raider1")), (2, ("Raider2", "Raider3"))] {
            let mut g = crate::groups::Group::new(gid, a.to_string());
            g.add_member(a.to_string(), 0, false);
            g.add_member(b.to_string(), 0, false);
            s.groups.groups.insert(gid, g);
        }
        invited(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        drain(&mut s, ids[1]);
        s.handle_raid_command(ids[0], &cmd(CMD_MOVE_GROUP, "Raider0", "Raider0", 1))
            .await;
        let rid = s.raids.by_member("Raider1").unwrap().id;
        assert!(
            s.raids.raids[&rid]
                .member("Raider1")
                .unwrap()
                .is_group_leader
        );
        let own: Vec<u32> = drain(&mut s, ids[1])
            .iter()
            .filter(|(o, d)| {
                *o == OP_RaidUpdate && d.len() > 68 && d[4..68].starts_with(b"Raider1\0")
            })
            .map(|(_, d)| u32::from_le_bytes(d[..4].try_into().unwrap()))
            .collect();
        let rm = own.iter().position(|&a| a == RAID_REMOVE2).expect("remove");
        assert!(own[rm..].contains(&RAID_ADD), "{own:?}");
    }

    /// `RaidCommandSetMotd` only saves and sends to world (`SendRaidMOTDToWorld`); world's copy is what each zone,
    /// this one included, shows (worldserver.cpp:1611). Before, the setter's zone showed it twice.
    #[tokio::test]
    async fn a_new_raid_motd_is_shown_once() {
        // a live database: the echo is delivered only where the raid can be read again
        let tables = [
            ("raid_members", "1 = 0"),
            ("raid_details", "1 = 0"),
            ("raid_leaders", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db, vec![]);
            let mut ids = vec![];
            for i in 0..2 {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = ClientState::Connected;
                c.conn_state = ConnState::ClientConnectFinished;
                c.name = format!("Raider{i}").into_bytes();
                c.character_id = 100 + i as u32;
                c.level = 20;
                ids.push(s.entity.add_client(c));
            }
            let (link, mut rx) = crate::servertalk::test_link();
            s.world = link;
            invited(&mut s, ids[1]);
            s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
                .await;
            while rx.try_recv().is_ok() {}
            drain(&mut s, ids[1]);
            let mut d = cmd(CMD_SET_MOTD, "Raider0", "Raider0", 0);
            d.extend_from_slice(b"pull at nine\0");
            s.handle_raid_command(ids[0], &d).await;
            while let Ok(f) = rx.try_recv() {
                let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
                if op == OP_RAID_MOTD {
                    let b = b.to_vec();
                    s.world_handle_raid_message(op, &b).await;
                }
            }
            let shown = drain(&mut s, ids[1])
                .iter()
                .filter(|(op, p)| *op == OP_RaidUpdate && p[..4] == RAID_SET_MOTD.to_le_bytes())
                .count();
            assert_eq!(shown, 1);
        })
        .await;
    }

    /// Zone-in sends the add of the player to that player only (`SendRaidAdd(GetName(), this)`,
    /// client_packet.cpp:602). Before, everyone in the zone was sent an add for a member they already listed.
    #[tokio::test]
    async fn a_raider_zoning_in_is_not_added_again_to_the_others() {
        let (mut s, ids) = fixture(2);
        s.handle_raid_command(ids[0], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        drain(&mut s, ids[1]);
        s.client_connect_raid(ids[0]).await;
        let adds = drain(&mut s, ids[1])
            .iter()
            .filter(|(op, p)| *op == OP_RaidUpdate && p[..4] == RAID_ADD.to_le_bytes())
            .count();
        assert_eq!(adds, 0);
    }

    /// The old leader's flag and the new one's change together: with the second write refused, the raid keeps its leader.
    #[tokio::test]
    async fn a_failed_leader_change_keeps_the_old_leader() {
        crate::itest::with_scratch(&[("raid_members", "1 = 0")], |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut r = Raid::new(7, "Raider0");
            for (i, name) in ["Raider0", "Raider1"].iter().enumerate() {
                let mut c = db.conn().await.unwrap();
                c.query_drop(format!(
                    "INSERT INTO {} (raidid, charid, bot_id, groupid, _class, level, name, isgroupleader, israidleader, islooter, is_marker, is_assister, note) \
                     VALUES (7, {i}, 0, 0, 1, 50, '{name}', 0, {}, 0, 0, 0, '')",
                    db.t("raid_members"),
                    u8::from(i == 0)
                ))
                .await
                .unwrap();
            }
            s.raids.raids.insert(7, r.clone());
            s.raid_reload(7).await;
            r = s.raids.raids[&7].clone();
            assert_eq!(r.members.len(), 2);
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "CREATE TRIGGER {t}_refuse BEFORE UPDATE ON {t} FOR EACH ROW \
                 BEGIN IF NEW.name = 'Raider1' THEN SIGNAL SQLSTATE '45000'; END IF; END",
                t = db.t("raid_members")
            ))
            .await
            .unwrap();
            s.raid_set_leader(7, "Raider1").await;
            let leaders: Vec<String> = c
                .query(format!(
                    "SELECT name FROM {} WHERE israidleader = 1",
                    db.t("raid_members")
                ))
                .await
                .unwrap();
            assert_eq!(leaders, ["Raider0"]);
        })
        .await;
    }

    /// `Raid::LockRaid` writes the `locked` column alone. Before, the whole `raid_details` row was rewritten from the
    /// zone's copy, erasing NPCs marked in another zone.
    #[tokio::test]
    async fn locking_a_raid_keeps_the_marks_set_elsewhere() {
        let tables = [
            ("raid_members", ""),
            ("raid_details", "1 = 0"),
            ("raid_leaders", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.raids.raids.insert(7, Raid::new(7, "Raider0"));
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {} (raidid, loottype, locked, motd, marked_npc_1_entity_id) VALUES (7, 3, 0, '', 42)",
                db.t("raid_details")
            ))
            .await
            .unwrap();
            s.raid_set_lock(7, true).await;
            let row: Option<(u32, u8, u32)> = c
                .query_first(format!(
                    "SELECT loottype, locked, marked_npc_1_entity_id FROM {} WHERE raidid = 7",
                    db.t("raid_details")
                ))
                .await
                .unwrap();
            assert_eq!(row, Some((3, 1, 42)));
        })
        .await;
    }

    /// Zone-in reads the raid from its rows (client_packet.cpp:574-595, `LearnMembers`, `GetRaidDetails`). Before,
    /// a zone that had a copy kept it: roles assigned elsewhere were missing and member levels old.
    #[tokio::test]
    async fn a_raider_zoning_in_reads_the_raid_again() {
        let tables = [
            ("raid_members", "1 = 0"),
            ("raid_details", "1 = 0"),
            ("raid_leaders", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.name = b"Raider0".to_vec();
            let id = s.entity.add_client(c);
            let mut conn = db.conn().await.unwrap();
            conn.query_drop(format!(
                "INSERT INTO {} (raidid, charid, bot_id, groupid, _class, level, name, isgroupleader, israidleader, islooter, is_marker, is_assister, note) \
                 VALUES (7, 1, 0, 0, 1, 50, 'Raider0', 0, 1, 0, 0, 0, ''), (7, 2, 0, 0, 1, 50, 'Raider1', 0, 0, 0, 0, 1, '')",
                db.t("raid_members")
            ))
            .await
            .unwrap();
            // the copy from before Raider1 was made main assist
            s.raid_reload(7).await;
            s.raids.raids.get_mut(&7).unwrap().member_mut("Raider1").unwrap().main_assister = 0;
            s.client_connect_raid(id).await;
            assert_eq!(s.raids.raids[&7].member("Raider1").unwrap().main_assister, 1);
        })
        .await;
    }

    /// Raid::AddMember -> Database::SetRaidGroupLeaderInfo: forming a raid makes the raid's and
    /// the group leaders' `raid_leaders` rows (where the leadership AAs and mentors are saved).
    /// Before, no row was made and those saves updated nothing.
    #[tokio::test]
    async fn forming_a_raid_makes_its_raid_leaders_rows() {
        let tables = [
            ("raid_members", ""),
            ("raid_details", ""),
            ("raid_leaders", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut ids = vec![];
            for i in 0..4 {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = ClientState::Connected;
                c.conn_state = ConnState::ClientConnectFinished;
                c.name = format!("Raider{i}").into_bytes();
                c.character_id = 100 + i as u32;
                c.level = 20;
                ids.push(s.entity.add_client(c));
            }
            // a lone leader invites a group of two (Raider2 leads it)
            let mut g = crate::groups::Group::new(2, "Raider2".to_string());
            g.add_member("Raider2".to_string(), 0, false);
            g.add_member("Raider3".to_string(), 0, false);
            s.groups.groups.insert(2, g);
            invited(&mut s, ids[2]);
            s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
                .await;
            let rid = s.raids.by_member("Raider0").unwrap().id;
            let mut c = db.conn().await.unwrap();
            let rows: Vec<u32> = c
                .query(format!(
                    "SELECT gid FROM {} WHERE rid = {rid} ORDER BY gid",
                    db.t("raid_leaders")
                ))
                .await
                .unwrap();
            let g = s.raids.raids[&rid].group_of("Raider2");
            assert_eq!(rows, [g, RAID_GROUPLESS]);
        })
        .await;
    }

    /// Client::GroupFollow: a group invite from a raid member brings the invitee into the raid,
    /// in the inviter's raid group. Before, a separate group was formed outside the raid.
    #[tokio::test]
    async fn a_group_invite_from_a_raider_joins_the_raid() {
        let (mut s, ids) = fixture(3);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let rid = s.raids.by_member("Raider0").unwrap().id;
        let g = s.raids.raids[&rid].group_of("Raider0");
        s.cl(ids[2]).unwrap().pending_group_invite = Some("Raider0".into());
        let mut gg: GroupGeneric_Struct = pod::zeroed();
        strcpy(&mut gg.name1, b"Raider0");
        strcpy(&mut gg.name2, b"Raider2");
        s.handle_group_follow(ids[2], pod::bytes(&gg)).await;
        let r = &s.raids.raids[&rid];
        assert!(r.member("Raider2").is_some());
        assert_eq!(r.group_of("Raider2"), g);
        assert!(s.groups.get_group_by_client_name("Raider2").is_none());
    }

    #[tokio::test]
    async fn loot_types_pick_who_may_loot() {
        let (mut s, ids) = fixture(3);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        invited(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        let looters = |s: &Server| {
            let mut v: Vec<u32> = s
                .corpse_group_raid_looters("Raider1")
                .into_iter()
                .map(|(_, c)| c)
                .collect();
            v.sort();
            v
        };
        assert_eq!(looters(&s), vec![100, 101, 102], "entire raid by default");
        s.handle_raid_command(ids[0], &cmd(CMD_LOOT_TYPE, "", "", LOOT_LEADER_ONLY))
            .await;
        assert_eq!(looters(&s), vec![100]);
        s.handle_raid_command(ids[0], &cmd(CMD_LOOT_TYPE, "", "", LOOT_LEADER_SELECTED))
            .await;
        s.handle_raid_command(ids[0], &cmd(CMD_ADD_LOOTER, "", "Raider2", 0))
            .await;
        assert_eq!(looters(&s), vec![100, 102], "the founder is a looter too");
        s.handle_raid_command(
            ids[0],
            &cmd(CMD_LOOT_TYPE, "", "", LOOT_LEADER_AND_GROUP_LEADERS),
        )
        .await;
        assert_eq!(looters(&s), vec![100]);
    }

    #[tokio::test]
    async fn leader_commands_are_leader_only_and_lock_and_motd_reach_members() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        // a member cannot hand the raid over
        s.handle_raid_command(ids[1], &cmd(CMD_MAKE_LEADER, "", "Raider1", 0))
            .await;
        assert_eq!(s.raids.by_member("Raider0").unwrap().leader, "Raider0");
        s.handle_raid_command(ids[0], &cmd(CMD_MAKE_LEADER, "", "Raider1", 0))
            .await;
        assert_eq!(s.raids.by_member("Raider0").unwrap().leader, "Raider1");
        drain(&mut s, ids[0]);
        s.handle_raid_command(ids[1], &cmd(CMD_LOCK, "", "", 0))
            .await;
        assert!(s.raids.by_member("Raider0").unwrap().locked);
        let p = drain(&mut s, ids[0]);
        assert!(p.iter().any(|(o, d)| *o == OP_RaidUpdate
            && u32::from_le_bytes(d[0..4].try_into().unwrap()) == RAID_LOCK));
    }

    #[test]
    fn raid_notes_go_to_the_whole_raid_with_the_member_and_the_leader() {
        let (mut s, ids) = fixture(2);
        let mut r = Raid::new(7, "Raider0");
        for (i, n) in ["Raider0", "Raider1"].iter().enumerate() {
            r.members.push(RaidMember {
                name: n.to_string(),
                character_id: 100 + i as u32,
                ..Default::default()
            });
        }
        r.notes.push(("Raider1".into(), "tank adds".into()));
        s.raids.raids.insert(7, r);
        s.send_raid_notes(7);
        for &id in &ids {
            let p = drain(&mut s, id);
            assert_eq!(p.len(), 1);
            let (op, d) = &p[0];
            assert_eq!(*op, OP_RaidUpdate);
            assert_eq!(
                u32::from_le_bytes(d[0..4].try_into().unwrap()),
                CMD_SET_NOTE
            );
            let n: RaidNote_Struct = pod::read(d).unwrap();
            assert_eq!(pod::cstr(&n.general.leader_name), b"Raider1");
            assert_eq!(pod::cstr(&n.general.player_name), b"Raider0");
            assert_eq!(pod::cstr(&n.note), b"tank adds");
        }
        // a raid nobody has notes for stays quiet
        s.raids.raids.get_mut(&7).unwrap().notes.clear();
        s.send_raid_notes(7);
        assert!(drain(&mut s, ids[0]).is_empty());
    }

    #[test]
    fn raid_say_reaches_everybody_else() {
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(7, "Raider0");
        for (i, n) in ["Raider0", "Raider1", "Raider2"].iter().enumerate() {
            r.members.push(RaidMember {
                name: n.to_string(),
                character_id: 100 + i as u32,
                group: if i == 2 { 1 } else { 0 },
                class: 1,
                level: 20,
                is_group_leader: false,
                is_raid_leader: i == 0,
                is_looter: false,
                ..Default::default()
            });
        }
        s.raids.raids.insert(7, r);
        let mk = |op_gid: u32, msg: &[u8]| {
            let mut m: ServerRaidMessage_Struct = pod::zeroed();
            m.rid = 7;
            m.gid = op_gid;
            strcpy(&mut m.from, b"Raider0");
            let mut d = to_vec(&m);
            d.extend_from_slice(msg);
            d.push(0);
            d
        };
        s.raid_deliver_say(OP_RAID_SAY, &mk(RAID_GROUPLESS, b"hello"));
        assert!(
            drain(&mut s, ids[0]).is_empty(),
            "not echoed to the speaker"
        );
        assert_eq!(drain(&mut s, ids[1]).len(), 1);
        assert_eq!(drain(&mut s, ids[2]).len(), 1);
        s.raid_deliver_say(OP_RAID_GROUP_SAY, &mk(0, b"group"));
        assert_eq!(drain(&mut s, ids[1]).len(), 1);
        assert!(drain(&mut s, ids[2]).is_empty(), "other raid group");
    }

    #[test]
    fn a_grouped_killer_lets_the_members_in_the_zone_loot_by_their_place() {
        let (mut s, _ids) = fixture(3);
        let mut g = crate::groups::Group::new(1, "Raider0".to_string());
        g.add_member("Raider0".to_string(), 100, false);
        g.add_member("Away".to_string(), 7, false);
        g.add_member("Raider2".to_string(), 102, false);
        s.groups.groups.insert(1, g);
        // the member that is in another zone still takes its place in the list
        assert_eq!(
            s.corpse_group_raid_looters("Raider0"),
            vec![(0, 100), (2, 102)]
        );
        assert!(s.corpse_group_raid_looters("Nobody").is_empty());
    }

    /// `Raid::GroupUpdate` (raids.cpp:1449-1453): each member of the group is sent its group update and then its
    /// leadership abilities (`SendGroupLeadershipAA`), nobody of another group anything. Before, the abilities were left out.
    #[test]
    fn a_raid_group_update_sends_each_member_its_leadership_abilities() {
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(9, "Raider0");
        for (i, group) in [0, 0, 1].into_iter().enumerate() {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        for &id in &ids {
            drain(&mut s, id);
        }
        s.raid_group_update(9, 0, false);
        for &id in &ids[..2] {
            let got = drain(&mut s, id);
            let ops: Vec<EmuOp> = got.iter().map(|(o, _)| *o).collect();
            assert_eq!(ops, [OP_GroupUpdate, OP_RaidUpdate]);
            assert_eq!(
                u32::from_le_bytes(got[1].1[..4].try_into().unwrap()),
                RAID_SET_LEADER_ABILITIES
            );
        }
        assert!(drain(&mut s, ids[2]).is_empty());
    }

    /// `Raid::SendRaidMoveAll` (raids.cpp:1297-1315): the mover is sent the raid create, the bulk of members, the lock and
    /// the add of itself, and then the make-leader that goes to everybody, not one to itself between the create and the bulk.
    #[tokio::test]
    async fn a_raid_move_sends_the_mover_one_make_leader_after_the_add() {
        let (mut s, ids) = fixture(2);
        let mut r = Raid::new(9, "Raider0");
        for i in 0..2 {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group: 0,
                is_raid_leader: i == 0,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        drain(&mut s, ids[1]);
        s.raid_move_member(9, "Raider1", 1).await;
        let got = drain(&mut s, ids[1]);
        assert!(got.iter().any(|g| g.0 == OP_RaidJoin));
        let action = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap());
        let updates: Vec<u32> = got
            .iter()
            .filter(|(o, _)| *o == OP_RaidUpdate)
            .map(|(_, b)| action(b))
            .collect();
        assert_eq!(
            updates.iter().filter(|a| **a == RAID_MAKE_LEADER).count(),
            1,
            "{updates:?}"
        );
        let make = updates.iter().position(|a| *a == RAID_MAKE_LEADER);
        let last_add = updates.iter().rposition(|a| *a == RAID_ADD);
        assert!(make > last_add, "{updates:?}");
    }

    /// What a client was sent, as (opcode, raid action, name): the raid packets name their player after the action
    fn seen(s: &mut Server, id: u16) -> Vec<(EmuOp, u32, String)> {
        drain(s, id)
            .iter()
            .map(|(o, b)| {
                let act = b
                    .get(..4)
                    .map_or(0, |a| u32::from_le_bytes(a.try_into().unwrap()));
                let name = b.get(4..).map_or(String::new(), |n| {
                    let end = n.iter().position(|c| *c == 0).unwrap_or(0).min(64);
                    String::from_utf8_lossy(&n[..end]).to_string()
                });
                (*o, act, name)
            })
            .collect()
    }

    /// A raid of Raider0 (group leader of group 0, with Raider1), Raider2 leading the raid from group 3
    fn move_fixture() -> (
        Server,
        Vec<u16>,
        tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    ) {
        let (mut s, ids) = fixture(3);
        let (link, rx) = crate::servertalk::test_link();
        s.world = link;
        let mut r = Raid::new(9, "Raider2");
        for (i, (group, gl, rl)) in [(0, true, false), (0, false, false), (3, true, true)]
            .into_iter()
            .enumerate()
        {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group,
                is_group_leader: gl,
                is_raid_leader: rl,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        for &id in &ids {
            drain(&mut s, id);
        }
        (s, ids, rx)
    }

    fn world_ops(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> Vec<(u16, String, u32)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| (u16::from_le_bytes([f[9], f[10]]), f[11..].to_vec()))
            .filter(|(op, _)| (0x0100..0x0120).contains(op))
            .map(|(op, d)| {
                let r = pod::read::<ServerRaidGeneralAction_Struct>(&d).unwrap();
                (
                    op,
                    String::from_utf8_lossy(&cstr(&r.playername)).to_string(),
                    r.gid,
                )
            })
            .collect()
    }

    /// `RaidCommandMoveGroup` to a group (client_packet.cpp:12900-13050): the mover's group leadership goes to Raider1,
    /// which is sent its raid window again (remove, create, add, bulk, make-leader) before the move; the empty group's
    /// first member leads it. Everybody then hears of the move (remove, add, make-leader); the mover's own group
    /// disband comes after the make-leader, then the group updates of its new group and of the old one. The world is
    /// told three group leaders (the mover's flag off, Raider1, the mover on), the move, and the two group updates.
    #[tokio::test]
    async fn moving_a_group_leader_to_an_empty_group_sends_the_packets_in_order() {
        use eq_rof2::ops::{OP_GroupUpdate, OP_RaidJoin, OP_RaidUpdate};
        const REMOVE: u32 = 1;
        const GROUP_DISBAND: u32 = 6;
        const GROUP_FULL: u32 = 7;
        let (mut s, ids, mut rx) = move_fixture();
        s.raid_move_member(9, "Raider0", 1).await;
        let u = |a: u32, n: &str| (OP_RaidUpdate, a, n.to_string());
        let gu = |a: u32, n: &str| (OP_GroupUpdate, a, n.to_string());
        let join = (OP_RaidJoin, RAID_CREATE, "Raider2".to_string());
        // the mover: its own remove, the raid again (create, the others), the add, the make-leader, its group disband,
        // its new group (leader of it) and its abilities
        assert_eq!(
            seen(&mut s, ids[0]),
            [
                u(REMOVE, "Raider0"),
                join.clone(),
                u(RAID_ADD, "Raider1"),
                u(RAID_ADD, "Raider2"),
                u(RAID_ADD, "Raider0"),
                u(RAID_MAKE_LEADER, "Raider2"),
                gu(GROUP_DISBAND, "Raider0"),
                gu(GROUP_FULL, "Raider0"),
                u(RAID_SET_LEADER_ABILITIES, "Raider0"),
            ]
        );
        // the new leader of the old group: its row again before the move, then the move, then its group
        assert_eq!(
            seen(&mut s, ids[1]),
            [
                u(REMOVE, "Raider1"),
                join,
                u(RAID_ADD, "Raider1"),
                u(RAID_ADD, "Raider0"),
                u(RAID_ADD, "Raider2"),
                u(RAID_MAKE_LEADER, "Raider2"),
                u(REMOVE, "Raider0"),
                u(RAID_ADD, "Raider0"),
                u(RAID_MAKE_LEADER, "Raider2"),
                gu(GROUP_FULL, "Raider1"),
                u(RAID_SET_LEADER_ABILITIES, "Raider1"),
            ]
        );
        assert_eq!(
            seen(&mut s, ids[2]),
            [
                u(REMOVE, "Raider0"),
                u(RAID_ADD, "Raider0"),
                u(RAID_MAKE_LEADER, "Raider2")
            ]
        );
        assert_eq!(
            world_ops(&mut rx),
            [
                (OP_RAID_GROUP_LEADER, "Raider0".to_string(), 0),
                (OP_RAID_GROUP_LEADER, "Raider1".to_string(), 0),
                (OP_RAID_GROUP_LEADER, "Raider0".to_string(), 0),
                (OP_RAID_CHANGE_GROUP, "Raider0".to_string(), 0),
                (OP_UPDATE_GROUP, String::new(), 1),
                (OP_UPDATE_GROUP, String::new(), 0),
            ]
        );
    }

    /// `RaidCommandMoveGroup` to no group (13003-13050): the new leader of the old group is sent remove, create,
    /// make-leader, add, bulk; the world is told two group leaders, the move and the old group's update (the mover has
    /// no group to update).
    #[tokio::test]
    async fn moving_a_group_leader_out_of_its_group_sends_the_packets_in_order() {
        use eq_rof2::ops::{OP_GroupUpdate, OP_RaidJoin, OP_RaidUpdate};
        const REMOVE: u32 = 1;
        const GROUP_DISBAND: u32 = 6;
        const GROUP_FULL: u32 = 7;
        let (mut s, ids, mut rx) = move_fixture();
        s.raid_move_member(9, "Raider0", RAID_GROUPLESS).await;
        let u = |a: u32, n: &str| (OP_RaidUpdate, a, n.to_string());
        let gu = |a: u32, n: &str| (OP_GroupUpdate, a, n.to_string());
        let join = (OP_RaidJoin, RAID_CREATE, "Raider2".to_string());
        assert_eq!(
            seen(&mut s, ids[0]),
            [
                u(REMOVE, "Raider0"),
                join.clone(),
                u(RAID_ADD, "Raider1"),
                u(RAID_ADD, "Raider2"),
                u(RAID_ADD, "Raider0"),
                u(RAID_MAKE_LEADER, "Raider2"),
                gu(GROUP_DISBAND, "Raider0"),
            ]
        );
        assert_eq!(
            seen(&mut s, ids[1]),
            [
                u(REMOVE, "Raider1"),
                join,
                u(RAID_MAKE_LEADER, "Raider2"),
                u(RAID_ADD, "Raider1"),
                u(RAID_ADD, "Raider0"),
                u(RAID_ADD, "Raider2"),
                u(REMOVE, "Raider0"),
                u(RAID_ADD, "Raider0"),
                u(RAID_MAKE_LEADER, "Raider2"),
                gu(GROUP_FULL, "Raider1"),
                u(RAID_SET_LEADER_ABILITIES, "Raider1"),
            ]
        );
        assert_eq!(
            world_ops(&mut rx),
            [
                (OP_RAID_GROUP_LEADER, "Raider0".to_string(), 0),
                (OP_RAID_GROUP_LEADER, "Raider1".to_string(), 0),
                (OP_RAID_CHANGE_GROUP, "Raider0".to_string(), 0),
                (OP_UPDATE_GROUP, String::new(), 0),
            ]
        );
    }

    /// A group leader that leaves the raid (client_packet.cpp:12869-12870): the world is told its flag off and then the
    /// new leader, and its removal carries no group id.
    #[tokio::test]
    async fn a_group_leader_leaving_the_raid_tells_the_world_two_group_leaders() {
        let (mut s, _ids, mut rx) = move_fixture();
        s.raid_remove_member(9, "Raider0").await;
        let got = world_ops(&mut rx);
        assert_eq!(
            got[..3],
            [
                (OP_RAID_GROUP_LEADER, "Raider0".to_string(), 0),
                (OP_RAID_GROUP_LEADER, "Raider1".to_string(), 0),
                (OP_RAID_REMOVE, "Raider0".to_string(), 0),
            ],
            "{got:?}"
        );
    }

    /// `RaidCommandMoveGroup` to no group has no same-group check (client_packet.cpp:12911-12912 is in the move to a group):
    /// a member in no group is moved all the same.
    #[tokio::test]
    async fn moving_an_ungrouped_member_to_no_group_is_not_refused() {
        let (mut s, ids, mut rx) = move_fixture();
        s.raids
            .raids
            .get_mut(&9)
            .unwrap()
            .member_mut("Raider1")
            .unwrap()
            .group = RAID_GROUPLESS;
        s.raid_move_member(9, "Raider1", RAID_GROUPLESS).await;
        assert!(!seen(&mut s, ids[1]).is_empty());
        assert_eq!(
            world_ops(&mut rx),
            [(OP_RAID_CHANGE_GROUP, "Raider1".to_string(), 0)]
        );
    }

    /// A move to a group that is full changes nothing and tells nobody of a move, and the HP of the client are sent all the
    /// same (client_packet.cpp:12906, 13052-13055): also for a member of a full group moved to its own group. The group a
    /// member is in, when it is not full, is a `break` with no HP at all.
    #[tokio::test]
    async fn moving_to_a_full_group_changes_nothing() {
        use eq_rof2::ops::OP_MobHealth;
        for (target, fill, hp) in [(5u32, 5u32, true), (0, 0, true), (0, 5, false)] {
            let (mut s, ids, mut rx) = move_fixture();
            let r = s.raids.raids.get_mut(&9).unwrap();
            // Raider0 and Raider1 are in group 0: four more make it full
            for i in 0..(if fill == 0 { 4 } else { 6 }) {
                r.members.push(RaidMember {
                    name: format!("Full{i}"),
                    group: fill,
                    ..Default::default()
                });
            }
            s.raid_move_member(9, "Raider1", target).await;
            assert_eq!(s.raids.raids[&9].group_of("Raider1"), 0);
            assert!(world_ops(&mut rx).is_empty());
            let got = seen(&mut s, ids[1]);
            assert!(got.iter().all(|p| p.0 != OP_RaidJoin));
            assert_eq!(
                got.iter().any(|p| p.0 == OP_MobHealth),
                hp,
                "target {target}, filled {fill}: {got:?}"
            );
        }
    }

    /// A bot that leaves the raid is no client to send a group disband to, and upstream sends no RaidGroupDisband for it
    /// (`Bot::RemoveBotFromRaid`, bot.cpp:7243-7255)
    #[tokio::test]
    async fn a_bot_leaving_the_raid_sends_the_world_no_group_disband() {
        let (mut s, _ids, mut rx) = move_fixture();
        s.raids.raids.get_mut(&9).unwrap().members.push(RaidMember {
            name: "Botty".into(),
            group: 0,
            bot_id: 7,
            ..Default::default()
        });
        s.raid_remove_member(9, "Botty").await;
        let got = world_ops(&mut rx);
        assert!(got.iter().any(|g| g.0 == OP_RAID_REMOVE), "{got:?}");
        assert!(got.iter().all(|g| g.0 != OP_RAID_GROUP_DISBAND), "{got:?}");
    }

    /// With bots enabled, a group leader of this zone leaving takes the bots' branch (client_packet.cpp:12818-12832), which
    /// hands no group leader over; without them it does.
    #[tokio::test]
    async fn a_leaving_group_leader_hands_over_only_without_bots() {
        for (bots, handed) in [("false", true), ("true", false)] {
            let (mut s, _ids, mut rx) = move_fixture();
            s.rules.set("Bots:Enabled", bots);
            s.raid_remove_member(9, "Raider0").await;
            let leaders = world_ops(&mut rx)
                .iter()
                .filter(|g| g.0 == OP_RAID_GROUP_LEADER)
                .count();
            assert_eq!(leaders > 0, handed, "bots {bots}");
        }
    }

    /// A group leader that is not in this zone leaves the raid (client_packet.cpp:12862-12889): the world hears its flag off
    /// and the first other member of its group as leader, then its removal, then a RaidGroupDisband for it (no client
    /// here to send the disband to), then the update of the group.
    #[tokio::test]
    async fn a_group_leader_in_another_zone_leaving_tells_the_world_in_order() {
        let (mut s, _ids, mut rx) = move_fixture();
        s.raids.raids.get_mut(&9).unwrap().members.insert(
            0,
            RaidMember {
                name: "Far0".into(),
                group: 0,
                is_group_leader: true,
                ..Default::default()
            },
        );
        s.raids
            .raids
            .get_mut(&9)
            .unwrap()
            .member_mut("Raider0")
            .unwrap()
            .is_group_leader = false;
        s.raid_remove_member(9, "Far0").await;
        assert_eq!(
            world_ops(&mut rx),
            [
                (OP_RAID_GROUP_LEADER, "Far0".to_string(), 0),
                (OP_RAID_GROUP_LEADER, "Raider0".to_string(), 0),
                (OP_RAID_REMOVE, "Far0".to_string(), 0),
                (OP_RAID_GROUP_DISBAND, "Far0".to_string(), 0),
                (OP_UPDATE_GROUP, String::new(), 0),
            ]
        );
        assert!(s.raids.raids[&9].member("Raider0").unwrap().is_group_leader);
    }

    /// `Client::GroupFollow` of a client that is in the raid already (client.cpp:5077-5081): `MoveMember`, the client's group
    /// disband, the new group's update; a group leader keeps its flag (no handover), and the world hears no leader change.
    #[tokio::test]
    async fn following_into_a_group_of_the_same_raid_is_only_the_move() {
        use eq_rof2::ops::{OP_GroupUpdate, OP_RaidUpdate};
        let (mut s, ids, mut rx) = move_fixture();
        s.raid_follow_move(9, "Raider0", 3).await;
        let ops: Vec<EmuOp> = seen(&mut s, ids[0]).iter().map(|p| p.0).collect();
        assert_eq!(
            ops,
            [
                OP_RaidUpdate,
                OP_RaidJoin,
                OP_RaidUpdate,
                OP_RaidUpdate,
                OP_RaidUpdate,
                OP_RaidUpdate,
                OP_GroupUpdate,
                OP_GroupUpdate,
                OP_RaidUpdate,
            ]
        );
        assert_eq!(
            world_ops(&mut rx),
            [
                (OP_RAID_CHANGE_GROUP, "Raider0".to_string(), 0),
                (OP_UPDATE_GROUP, String::new(), 3)
            ]
        );
        assert!(s.raids.raids[&9].member("Raider0").unwrap().is_group_leader);
        assert!(!s.raids.raids[&9].member("Raider1").unwrap().is_group_leader);
    }

    /// `Client::ChannelMessageReceived` for `ChatChannel_Raid` (client.cpp:1372-1378): `/rs` from a client in no raid is
    /// ignored without a word; the client was told "You are not in a raid." before, which the C++ does not say.
    #[test]
    fn raid_say_from_a_client_in_no_raid_is_silent() {
        let (mut s, ids) = fixture(1);
        drain(&mut s, ids[0]);
        s.send_raid_chat(ids[0], false, 0, 100, b"hello");
        assert!(drain(&mut s, ids[0]).is_empty());
    }

    /// The raid action words a client was sent (the create is 8), in order
    fn words(s: &mut Server, id: u16) -> Vec<u32> {
        seen(s, id)
            .iter()
            .filter(|p| p.0 == OP_RaidJoin || p.0 == OP_RaidUpdate)
            .map(|p| p.1)
            .collect()
    }

    /// A leader that has two ungrouped players accept its invites (client_packet.cpp:12473-12575 and 12776-12795): it is
    /// sent the create of its own raid, its leadership abilities, and the add of each member (itself, then each joiner);
    /// the joiner is the one sent a create, the others, its abilities, the add of itself and the make-leader. Before, the
    /// leader was sent a second create and a make-leader, and its abilities after the adds.
    #[tokio::test]
    async fn two_solo_players_joining_a_raid_send_its_leader_only_the_adds() {
        let (mut s, ids) = fixture(3);
        for &id in &ids {
            drain(&mut s, id);
        }
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let first = words(&mut s, ids[1]);
        invited(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        assert_eq!(
            words(&mut s, ids[0]),
            [
                RAID_CREATE,
                RAID_SET_LEADER_ABILITIES,
                RAID_ADD,
                RAID_ADD,
                RAID_ADD
            ]
        );
        // the first joiner: its create, the leader (the bulk), its abilities, the add of itself, the make-leader
        assert_eq!(
            first,
            [
                RAID_CREATE,
                RAID_ADD,
                RAID_SET_LEADER_ABILITIES,
                RAID_ADD,
                RAID_MAKE_LEADER
            ]
        );
    }

    /// `Client::GroupFollow` into the inviter's raid group (client.cpp:5086-5119): create, make-leader, `AddMember` (the
    /// group's update and abilities, the add of itself), the bulk, the group update again; no lock here.
    #[tokio::test]
    async fn following_a_raid_member_into_its_group_sends_the_joiner_the_c_plus_plus_packets() {
        use eq_rof2::ops::{
            OP_GroupUpdate, OP_MobEnduranceUpdate, OP_MobHealth, OP_MobManaUpdate, OP_RaidJoin,
            OP_RaidUpdate,
        };
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(9, "Raider0");
        for i in 0..2 {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group: 0,
                is_raid_leader: i == 0,
                is_group_leader: i == 0,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        for &id in &ids {
            drain(&mut s, id);
        }
        s.raid_follow_join(9, ids[2], Some(0)).await;
        let got: Vec<(EmuOp, u32)> = seen(&mut s, ids[2]).iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(
            got,
            [
                (OP_RaidJoin, RAID_CREATE),
                (OP_RaidUpdate, RAID_MAKE_LEADER),
                (OP_GroupUpdate, 7),
                (OP_RaidUpdate, RAID_SET_LEADER_ABILITIES),
                (OP_RaidUpdate, RAID_ADD),
                // the HP, mana and endurance of the group (`AddMember`'s `SendHPManaEndPacketsTo` and `From`)
                (OP_MobHealth, 0),
                (OP_MobManaUpdate, 0),
                (OP_MobEnduranceUpdate, 0),
                (OP_MobHealth, 0),
                (OP_MobManaUpdate, 0),
                (OP_MobEnduranceUpdate, 0),
                (OP_RaidUpdate, RAID_ADD),
                (OP_RaidUpdate, RAID_ADD),
                (OP_GroupUpdate, 7),
                (OP_RaidUpdate, RAID_SET_LEADER_ABILITIES),
            ]
        );
    }

    /// `Raid::SetNewRaidLeader` (raids.cpp:2238-2254): the first member in the raid's order that is a client of this zone,
    /// whatever its group duties; a member of another zone is not picked. Before, a group leader came first.
    #[tokio::test]
    async fn a_leaving_raid_leader_is_followed_by_the_first_member_in_this_zone() {
        let (mut s, _ids) = fixture(2);
        let mut r = Raid::new(9, "Raider0");
        for (name, group_leader, raid_leader) in [
            ("Raider0", false, true),
            ("Far0", true, false),
            ("Raider1", false, false),
        ] {
            r.members.push(RaidMember {
                name: name.into(),
                group: if group_leader { 0 } else { RAID_GROUPLESS },
                is_group_leader: group_leader,
                is_raid_leader: raid_leader,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        s.raid_remove_member(9, "Raider0").await;
        assert_eq!(s.raids.raids[&9].leader, "Raider1");
        assert!(s.raids.raids[&9].member("Raider1").unwrap().is_raid_leader);
    }

    /// `Raid::SetNewRaidLeader` (raids.cpp:2246-2248) goes on with `UpdateRaidAAs` and `SendAllRaidLeadershipAA` at once: the
    /// raid's ranks are the new leader's and every member of the zone, the leaver (still a member) too, is sent them.
    #[tokio::test]
    async fn a_new_raid_leader_brings_its_ranks_to_every_member_at_once() {
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(9, "Raider0");
        for i in 0..3 {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group: RAID_GROUPLESS,
                is_raid_leader: i == 0,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        s.cl(ids[1]).unwrap().pp.leader_abilities.ranks[16] = 2;
        for &id in &ids {
            drain(&mut s, id);
        }
        s.raid_remove_member(9, "Raider0").await;
        assert_eq!(s.raids.raids[&9].leader, "Raider1");
        assert_eq!(s.raids.raids[&9].raid_aa[0], 2);
        for &id in &ids {
            let got = seen(&mut s, id);
            let ranks: Vec<_> = got
                .iter()
                .filter(|p| p.0 == OP_RaidUpdate && p.1 == RAID_SET_LEADER_ABILITIES)
                .collect();
            assert_eq!(ranks.len(), 1, "member {id}: {got:?}");
        }
    }

    /// `SendBulkRaid` sends each member's assister and marker role after its add (`SendRaidAdd`, raids.cpp:1163-1170, 1317-1328),
    /// and `AddMember` sends no role: a joiner is not told of a role before it has the member.
    #[tokio::test]
    async fn a_joiner_is_sent_the_roles_after_the_members_add() {
        use eq_rof2::ops::{OP_RaidDelegateAbility, OP_RaidUpdate};
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(9, "Raider0");
        for i in 0..2 {
            r.members.push(RaidMember {
                name: format!("Raider{i}"),
                group: RAID_GROUPLESS,
                is_raid_leader: i == 0,
                main_assister: u8::from(i == 0),
                main_marker: u8::from(i == 1),
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        for &id in &ids {
            drain(&mut s, id);
        }
        s.raid_join_client(9, ids[2], RAID_GROUPLESS, (false, false, false))
            .await;
        let got = seen(&mut s, ids[2]);
        let roles: Vec<usize> = got
            .iter()
            .enumerate()
            .filter(|(_, p)| p.0 == OP_RaidDelegateAbility)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(roles.len(), 2, "{got:?}");
        for i in roles {
            let before = &got[i - 1];
            assert!(
                before.0 == OP_RaidUpdate && before.1 == RAID_ADD && before.2 != "Raider2",
                "a role follows the add of its member: {got:?}"
            );
        }
    }

    /// A group joining the raid is added in its slot order, its leader with the leader flags (client_packet.cpp:12535-12552):
    /// not the invited player first. Before, the invitee came first, whatever its slot.
    #[tokio::test]
    async fn a_group_joins_the_raid_in_its_slot_order() {
        let (mut s, ids) = fixture(3);
        let mut r = Raid::new(9, "Raider0");
        r.members.push(RaidMember {
            name: "Raider0".into(),
            group: RAID_GROUPLESS,
            is_raid_leader: true,
            ..Default::default()
        });
        s.raids.raids.insert(9, r);
        // Raider1 leads the group, Raider2 holds the first slot
        let mut g = crate::groups::Group::new(1, "Raider1".into());
        g.add_member("Raider2".into(), 102, false);
        g.add_member("Raider1".into(), 101, false);
        s.groups.groups.insert(1, g);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let r = &s.raids.raids[&9];
        let order: Vec<&str> = r.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(order, ["Raider0", "Raider2", "Raider1"]);
        assert!(!r.member("Raider2").unwrap().is_group_leader);
        assert!(r.member("Raider1").unwrap().is_group_leader);
    }

    /// A bot that leaves the raid only goes: no group leader handover, no roles taken, no extended targets updated
    /// (`Bot::RemoveBotFromRaid`, bot.cpp:7243-7255)
    #[tokio::test]
    async fn a_bot_group_leader_leaving_hands_nothing_over() {
        let (mut s, _ids, mut rx) = move_fixture();
        s.raids.raids.get_mut(&9).unwrap().members.push(RaidMember {
            name: "Botty".into(),
            group: 0,
            bot_id: 7,
            is_group_leader: true,
            ..Default::default()
        });
        s.raid_remove_member(9, "Botty").await;
        let got = world_ops(&mut rx);
        assert!(got.iter().all(|g| g.0 != OP_RAID_GROUP_LEADER), "{got:?}");
    }

    /// `Raid::AddMember` and the accept paths both send the assist target (raids.cpp:203; client_packet.cpp:12583, 12785, 12801):
    /// a joiner is told of the assister's target twice when it joins through an accept, once through `GroupFollow`, which
    /// sends none of its own after `AddMember` (client.cpp:5099-5122).
    #[tokio::test]
    async fn the_assist_target_goes_to_a_joiner_as_upstream_sends_it() {
        use eq_rof2::ops::OP_SetGroupTarget;
        for (follow, times) in [(false, 2), (true, 1)] {
            let (mut s, ids) = fixture(3);
            let npc = s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(crate::npc_types::NpcType::default()),
                0,
                [0.0; 4],
                None,
            ));
            let mut r = Raid::new(9, "Raider0");
            for i in 0..2 {
                r.members.push(RaidMember {
                    name: format!("Raider{i}"),
                    group: RAID_GROUPLESS,
                    is_raid_leader: i == 0,
                    main_assister: u8::from(i == 1),
                    ..Default::default()
                });
            }
            s.raids.raids.insert(9, r);
            s.cl(ids[1]).unwrap().combat.target = Some(npc);
            for &id in &ids {
                drain(&mut s, id);
            }
            if follow {
                s.raid_follow_join(9, ids[2], None).await;
            } else {
                s.raid_join_client(9, ids[2], RAID_GROUPLESS, (false, false, false))
                    .await;
            }
            let got = seen(&mut s, ids[2]);
            let sent = got.iter().filter(|p| p.0 == OP_SetGroupTarget).count();
            assert_eq!(sent, times, "follow {follow}: {got:?}");
        }
    }

    /// `Raid::AddMember` brings the raid leader's and the group leader's ranks in at once (raids.cpp:143-155), and
    /// `UpdateRaidAAs` wipes them when the leader is in no zone we have (raids.cpp:465-477).
    #[tokio::test]
    async fn adding_the_leaders_reads_their_ranks_and_a_leader_elsewhere_has_none() {
        let (mut s, ids) = fixture(2);
        s.cl(ids[0]).unwrap().pp.leader_abilities.ranks[0] = 4;
        s.cl(ids[0]).unwrap().pp.leader_abilities.ranks[16] = 3;
        let r = Raid::new(9, "Raider0");
        s.raids.raids.insert(9, r);
        s.raid_add_member(9, ids[0], 0, true, true, true).await;
        assert_eq!(s.raids.raids[&9].raid_aa[0], 3);
        assert_eq!(s.raids.raids[&9].group_aa[0][0], 4);
        // the leader goes to another zone: its ranks go with it
        s.raids.raids.get_mut(&9).unwrap().leader = "Far0".into();
        s.raid_update_raid_aas(9).await;
        assert_eq!(s.raids.raids[&9].raid_aa, [0; 16]);
    }

    /// `Raider0`'s invitation is open at this client.
    fn invited(s: &mut Server, id: u16) {
        let name = s.name_of(id).to_ascii_lowercase();
        s.raid_invites
            .insert(name, vec![("Raider0".into(), crate::timer::current_time())]);
    }

    /// `RaidCommandAcceptInvite` is the invited player's own answer to an invitation: nobody answers for
    /// another, and there is nothing to accept without an invitation.
    #[tokio::test]
    async fn a_raid_invite_is_accepted_only_by_the_player_invited() {
        let (mut s, ids) = fixture(3);
        // nobody was invited: neither the player itself nor a third one gets anybody into a raid
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        assert!(s.raids.raids.is_empty());
        // Raider0 invites Raider1: the third one cannot accept for it, and it cannot take another's name
        s.handle_raid_command(ids[0], &cmd(CMD_INVITE, "Raider1", "Raider0", 0))
            .await;
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider2", "Raider1", 0))
            .await;
        assert!(s.raids.raids.is_empty());
        s.handle_raid_command(ids[0], &cmd(CMD_INVITE, "Raider1", "Raider0", 0))
            .await;
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        assert_eq!(s.raids.by_member("Raider1").unwrap().count(), 2);
    }

    /// A raid member is removed by itself, by the raid leader or by its group's leader.
    #[tokio::test]
    async fn a_raid_member_does_not_remove_the_others() {
        let (mut s, ids) = fixture(3);
        for k in [1, 2] {
            invited(&mut s, ids[k]);
            let name = format!("Raider{k}");
            s.handle_raid_command(ids[k], &cmd(CMD_ACCEPT_INVITE, "Raider0", &name, 0))
                .await;
        }
        for target in ["Raider0", "Raider2"] {
            s.handle_raid_command(ids[1], &cmd(CMD_DISBAND, "Raider1", target, 0))
                .await;
        }
        assert_eq!(s.raids.by_member("Raider1").unwrap().count(), 3);
        s.handle_raid_command(ids[0], &cmd(CMD_DISBAND, "Raider0", "Raider2", 0))
            .await;
        assert_eq!(s.raids.by_member("Raider1").unwrap().count(), 2);
        s.handle_raid_command(ids[1], &cmd(CMD_DISBAND, "Raider1", "Raider1", 0))
            .await;
        assert!(s.raids.by_member("Raider1").is_none());
    }

    /// The raid's message of the day is as long as the packet that shows it holds (char motd[1024]).
    #[tokio::test]
    async fn a_raid_motd_is_cut_to_what_its_packet_holds() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let mut p = cmd(CMD_SET_MOTD, "Raider0", "Raider0", 0);
        p.extend([b'a'; 5000]);
        s.handle_raid_command(ids[0], &p).await;
        assert_eq!(s.raids.by_member("Raider0").unwrap().motd.len(), 1023);
    }

    /// Only the raid leader moves others between the groups; a member moves itself, and a group leader lets
    /// its own group's members go.
    #[tokio::test]
    async fn a_raid_member_does_not_move_the_others() {
        let (mut s, ids) = fixture(3);
        for k in [1, 2] {
            invited(&mut s, ids[k]);
            let name = format!("Raider{k}");
            s.handle_raid_command(ids[k], &cmd(CMD_ACCEPT_INVITE, "Raider0", &name, 0))
                .await;
        }
        let group = |s: &Server, n: &str| s.raids.by_member("Raider0").unwrap().group_of(n);
        let free = group(&s, "Raider2");
        // Raider1 moves itself to an empty group, and leads it: it cannot pull the others in
        s.handle_raid_command(ids[1], &cmd(CMD_MOVE_GROUP, "Raider1", "Raider1", 5))
            .await;
        assert_eq!(group(&s, "Raider1"), 5);
        for target in ["Raider0", "Raider2"] {
            s.handle_raid_command(ids[1], &cmd(CMD_MOVE_GROUP, "Raider1", target, 5))
                .await;
        }
        assert_eq!((group(&s, "Raider0"), group(&s, "Raider2")), (free, free));
        // nor while the leader is in another zone, where it cannot kick either
        let here = s.entity.clients.remove(&ids[0]).unwrap();
        s.handle_raid_command(ids[1], &cmd(CMD_MOVE_GROUP, "Raider1", "Raider2", 5))
            .await;
        assert_eq!(group(&s, "Raider2"), free);
        s.handle_raid_command(ids[1], &cmd(CMD_DISBAND, "Raider1", "Raider2", 0))
            .await;
        assert!(s.raids.by_member("Raider2").is_some());
        s.entity.clients.insert(ids[0], here);
        // the leader moves anyone
        s.handle_raid_command(ids[0], &cmd(CMD_MOVE_GROUP, "Raider0", "Raider2", 5))
            .await;
        assert_eq!(group(&s, "Raider2"), 5);
        // the group leader lets its member go
        s.handle_raid_command(
            ids[1],
            &cmd(CMD_MOVE_GROUP, "Raider1", "Raider2", RAID_GROUPLESS),
        )
        .await;
        assert_eq!(group(&s, "Raider2"), free);
    }

    /// Two open invitations: the second voids neither, and an answer to none is told.
    #[tokio::test]
    async fn a_second_raid_invite_does_not_void_the_first() {
        let (mut s, ids) = fixture(3);
        for k in [0, 1] {
            let name = format!("Raider{k}");
            s.handle_raid_command(ids[k], &cmd(CMD_INVITE, "Raider2", &name, 0))
                .await;
        }
        drain(&mut s, ids[2]);
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Nobody", "Raider2", 0))
            .await;
        assert!(!drain(&mut s, ids[2]).is_empty(), "told");
        s.handle_raid_command(ids[2], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider2", 0))
            .await;
        assert_eq!(s.raids.by_member("Raider2").unwrap().leader, "Raider0");
    }

    /// One accept ends the player's other invitations to that raid, a kick ends all of them, and an
    /// invitation ends by itself after some minutes and with the zone.
    #[tokio::test]
    async fn a_raid_invite_does_not_outlive_its_use() {
        let (mut s, ids) = fixture(4);
        macro_rules! run {
            ($k:expr, $action:expr, $player:expr, $target:expr) => {
                s.handle_raid_command(ids[$k], &cmd($action, $player, $target, 0))
                    .await
            };
        }
        let member = |s: &Server, n: &str| s.raids.by_member(n).is_some();
        crate::timer::set_for_test(10_000);
        run!(0, CMD_INVITE, "Raider2", "Raider0");
        run!(2, CMD_ACCEPT_INVITE, "Raider0", "Raider2");
        // two members of the raid invite, and one player who is not in it yet
        for k in [0, 2, 3] {
            run!(k, CMD_INVITE, "Raider1", &format!("Raider{k}"));
        }
        run!(1, CMD_ACCEPT_INVITE, "Raider0", "Raider1");
        assert!(member(&s, "Raider1"));
        let open: Vec<&str> = s.raid_invites["raider1"]
            .iter()
            .map(|i| i.0.as_str())
            .collect();
        assert_eq!(
            open,
            ["Raider3"],
            "the other member's ended with the accept"
        );
        run!(0, CMD_DISBAND, "Raider0", "Raider1");
        run!(1, CMD_ACCEPT_INVITE, "Raider2", "Raider1");
        assert!(!member(&s, "Raider1"), "all ended with the kick");
        run!(0, CMD_INVITE, "Raider3", "Raider0");
        run!(3, CMD_ACCEPT_INVITE, "Raider0", "Raider3");
        run!(1, CMD_ACCEPT_INVITE, "Raider3", "Raider1");
        assert!(!member(&s, "Raider1"), "the outsider's ended with the kick");
        run!(0, CMD_INVITE, "Raider1", "Raider0");
        crate::timer::set_for_test(10_000 + 6 * 60_000);
        run!(1, CMD_ACCEPT_INVITE, "Raider0", "Raider1");
        assert!(!member(&s, "Raider1"), "too old");
        run!(0, CMD_INVITE, "Raider1", "Raider0");
        s.reset_zone_state();
        assert!(s.raid_invites.is_empty());
    }

    /// A player that joined a group after the invitation, and does not lead it, is not taken out of it.
    #[tokio::test]
    async fn a_group_member_does_not_accept_a_raid_invite() {
        let (mut s, ids) = fixture(3);
        s.handle_raid_command(ids[0], &cmd(CMD_INVITE, "Raider1", "Raider0", 0))
            .await;
        let mut g = crate::groups::Group::new(1, "Raider2".into());
        for n in ["Raider2", "Raider1"] {
            g.add_member(n.into(), 0, false);
        }
        s.groups.groups.insert(1, g);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        assert!(s.raids.raids.is_empty());
    }

    /// A group leader who is not the raid leader does not take the raid leader out, of its group or of the raid.
    #[tokio::test]
    async fn a_group_leader_does_not_remove_the_raid_leader() {
        let (mut s, ids) = fixture(2);
        invited(&mut s, ids[1]);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        let rid = s.raid_id_of("Raider0").unwrap();
        for n in ["Raider0", "Raider1"] {
            let m = s.raids.raids.get_mut(&rid).unwrap().member_mut(n).unwrap();
            (m.group, m.is_group_leader) = (0, n == "Raider1");
        }
        for (action, parameter) in [(CMD_DISBAND, 0), (CMD_MOVE_GROUP, RAID_GROUPLESS)] {
            s.handle_raid_command(ids[1], &cmd(action, "Raider1", "Raider0", parameter))
                .await;
            assert_eq!(s.raids.raids[&rid].group_of("Raider0"), 0, "{action}");
        }
    }

    /// While the leader is away a group leader manages its own group; once the leader is no member of the
    /// raid, any member manages it, as upstream.
    #[tokio::test]
    async fn a_raid_without_its_leader_is_managed_by_any_member() {
        let (mut s, ids) = fixture(4);
        let mut r = Raid::new(9, "Raider0");
        for n in 0..4u32 {
            r.members.push(RaidMember {
                name: format!("Raider{n}"),
                group: u32::from(n >= 2),
                is_group_leader: n == 2,
                is_raid_leader: n == 0,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        let group = |s: &Server, n: &str| s.raids.raids[&9].group_of(n);
        // the leader is here: a group leader does not move a member of another group
        s.handle_raid_command(ids[2], &cmd(CMD_MOVE_GROUP, "Raider2", "Raider1", 3))
            .await;
        assert_eq!(group(&s, "Raider1"), 0);
        s.entity.clients.remove(&ids[0]);
        // the leader is gone from the zone: the group leader still manages its own group only
        for (action, parameter) in [(CMD_MOVE_GROUP, 1), (CMD_DISBAND, 0)] {
            s.handle_raid_command(ids[2], &cmd(action, "Raider2", "Raider1", parameter))
                .await;
            assert_eq!(group(&s, "Raider1"), 0, "{action}");
        }
        s.handle_raid_command(ids[2], &cmd(CMD_DISBAND, "Raider2", "Raider3", 0))
            .await;
        assert!(s.raids.raids[&9].member("Raider3").is_none());
        // no member leads it: any member manages it
        s.raids.raids.get_mut(&9).unwrap().leader = "Nobody".into();
        s.handle_raid_command(ids[1], &cmd(CMD_DISBAND, "Raider1", "Raider2", 0))
            .await;
        assert!(s.raids.raids[&9].member("Raider2").is_none());
    }

    /// A refused accept (here: the raid would be too large) leaves the invitation open for another try, and
    /// it stays for a player who leaves the zone and returns.
    #[tokio::test]
    async fn a_refused_raid_accept_leaves_the_invitation_open() {
        let (mut s, ids) = fixture(2);
        let mut r = Raid::new(9, "Raider0");
        for n in 0..MAX_RAID_MEMBERS {
            r.members.push(RaidMember {
                name: if n == 0 {
                    "Raider0".into()
                } else {
                    format!("Far{n}")
                },
                group: RAID_GROUPLESS,
                ..Default::default()
            });
        }
        s.raids.raids.insert(9, r);
        s.handle_raid_command(ids[0], &cmd(CMD_INVITE, "Raider1", "Raider0", 0))
            .await;
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        assert!(s.raids.raids[&9].member("Raider1").is_none(), "full");
        s.raids.raids.get_mut(&9).unwrap().members.pop();
        let away = s.entity.clients.remove(&ids[1]).unwrap();
        s.entity.clients.insert(ids[1], away);
        s.handle_raid_command(ids[1], &cmd(CMD_ACCEPT_INVITE, "Raider0", "Raider1", 0))
            .await;
        assert!(s.raids.raids[&9].member("Raider1").is_some());
        assert!(s.raid_invites["raider1"].is_empty(), "taken");
    }
}
