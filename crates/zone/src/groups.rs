#![allow(clippy::collapsible_if, clippy::manual_range_contains)]
//! Player groups (zone/groups.cpp, client_packet.cpp group handlers, world/zone servertalk, exp.cpp):
//! invite, accept (follow), decline (cancel invite), disband, leave, group chat (/gsay),
//! group XP split on kill, and group HP updates.

use std::collections::HashMap;

use eq_db_repos::escape;
use eq_db_repos::tables::group_id::GroupId;
use eq_db_repos::tables::group_leaders::GroupLeaders;
use eq_formulas::exp::con;
use eq_rof2::EmuOp;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::*;

use crate::chat::CHAN_GROUP;
use crate::db::{R, ok};
/// `FilterGroupChat` (eq_constants.h): the client's filter of group chat, 0 hides it
pub(crate) const FILTER_GROUP_CHAT: usize = 3;
use crate::pod::{self, cstr, strcpy, to_vec};
use crate::raids::RAID_GROUPLESS;
use crate::servertalk::*;
use crate::worldserver::chat;
use crate::{Server, log};

pub const MAX_GROUP_MEMBERS: usize = 6;

pub const GROUP_ACT_JOIN: u32 = 0;
pub const GROUP_ACT_LEAVE: u32 = 1;
pub const GROUP_ACT_DISBAND: u32 = 6;
pub const GROUP_ACT_UPDATE: u32 = 7;
pub const GROUP_ACT_MAKE_LEADER: u32 = 8;
pub const GROUP_ACT_INVITE_INITIAL: u32 = 9;
pub const GROUP_ACT_AA_UPDATE: u32 = 10;

crate::pod::pod!(GroupLeadershipAA_Struct { ranks });
crate::pod::pod!(GroupGeneric_Struct { name1, name2 });
crate::pod::pod!(GroupJoin_Struct {
    action,
    yourname,
    membername,
    leader_aas,
    unknown196,
    NPCMarkerID,
    unknown396
});
crate::pod::pod!(GroupCancel_Struct {
    name1,
    name2,
    toggle
});
crate::pod::pod!(GroupUpdate2_Struct {
    action,
    yourname,
    membername,
    leadersname,
    leader_aas,
    unknown580,
    NPCMarkerID,
    unknown780
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GroupLeaderChange_Struct {
    pub unknown000: [i8; 64],
    pub leader_name: [i8; 64],
    pub unknown128: [i8; 20],
}
const _: () = {
    assert!(core::mem::size_of::<GroupLeaderChange_Struct>() == 148);
};
crate::pod::pod!(GroupLeaderChange_Struct {
    unknown000,
    leader_name,
    unknown128
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupIDReply_Struct {
    pub start: u32,
    pub end: u32,
}
crate::pod::pod!(ServerGroupIDReply_Struct { start, end });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupLeave_Struct {
    pub zoneid: u32,
    pub instance_id: u16,
    pub gid: u32,
    pub member_name: [i8; 64],
}
crate::pod::pod!(ServerGroupLeave_Struct {
    zoneid,
    instance_id,
    gid,
    member_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupJoin_Struct {
    pub zoneid: u32,
    pub instance_id: u16,
    pub gid: u32,
    pub member_name: [i8; 64],
}
crate::pod::pod!(ServerGroupJoin_Struct {
    zoneid,
    instance_id,
    gid,
    member_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerForceGroupUpdate_Struct {
    pub orig_zone_id: u32,
    pub instance_id: u16,
    pub gid: u32,
}
crate::pod::pod!(ServerForceGroupUpdate_Struct {
    orig_zone_id,
    instance_id,
    gid
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerDisbandGroup_Struct {
    pub zoneid: u32,
    pub instance_id: u16,
    pub groupid: u32,
}
crate::pod::pod!(ServerDisbandGroup_Struct {
    zoneid,
    instance_id,
    groupid
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupInvite_Struct {
    pub invitee_name: [i8; 64],
    pub inviter_name: [i8; 64],
}
crate::pod::pod!(ServerGroupInvite_Struct {
    invitee_name,
    inviter_name
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupFollow_Struct {
    pub character_id: u32,
    pub gf: GroupGeneric_Struct,
}
crate::pod::pod!(ServerGroupFollow_Struct { character_id, gf });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupFollowAck_Struct {
    pub name: [i8; 64],
}
crate::pod::pod!(ServerGroupFollowAck_Struct { name });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ServerGroupChannelMessage_Struct {
    pub zoneid: u32,
    pub instanceid: u16,
    pub groupid: u32,
    pub from: [i8; 64],
}
crate::pod::pod!(ServerGroupChannelMessage_Struct {
    zoneid,
    instanceid,
    groupid,
    from
});

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct MobManaUpdate_Struct {
    pub spawn_id: u16,
    pub mana: u8,
}
crate::pod::pod!(MobManaUpdate_Struct { spawn_id, mana });

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct MobEnduranceUpdate_Struct {
    pub spawn_id: u16,
    pub endurance: u8,
}
crate::pod::pod!(MobEnduranceUpdate_Struct {
    spawn_id,
    endurance
});

const _: () = {
    assert!(core::mem::size_of::<ServerGroupIDReply_Struct>() == 8);
    assert!(core::mem::size_of::<ServerGroupLeave_Struct>() == 74);
    assert!(core::mem::size_of::<ServerGroupJoin_Struct>() == 74);
    assert!(core::mem::size_of::<ServerForceGroupUpdate_Struct>() == 10);
    assert!(core::mem::size_of::<ServerDisbandGroup_Struct>() == 10);
    assert!(core::mem::size_of::<ServerGroupInvite_Struct>() == 128);
    assert!(core::mem::size_of::<ServerGroupFollow_Struct>() == 132);
    assert!(core::mem::size_of::<ServerGroupFollowAck_Struct>() == 64);
    assert!(core::mem::size_of::<ServerGroupChannelMessage_Struct>() == 74);
    assert!(core::mem::size_of::<MobManaUpdate_Struct>() == 3);
    assert!(core::mem::size_of::<MobEnduranceUpdate_Struct>() == 3);
};

#[derive(Clone, Debug, PartialEq)]
pub struct GroupMember {
    pub name: String,
    pub character_id: u32,
    pub is_merc: bool,
    pub roles: u8,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub id: u32,
    pub leader_name: String,
    pub members: Vec<GroupMember>,
    /// main tank, main assist, puller, NPC marker and the marked NPCs (group_roles.rs)
    pub roles: crate::group_roles::GroupRoles,
    /// the leader's group leadership AA ranks (`LeaderAbilities`)
    pub leader_aas: [u32; 16],
    /// `mentoree_name` and `mentor_percent` (OP_GroupMentor)
    pub mentor_name: String,
    pub mentor_percent: i32,
}

impl Group {
    pub fn new(id: u32, leader_name: String) -> Self {
        Self {
            id,
            leader_name,
            members: Vec::new(),
            roles: Default::default(),
            leader_aas: [0; 16],
            mentor_name: String::new(),
            mentor_percent: 0,
        }
    }

    pub fn count(&self) -> usize {
        self.members.len()
    }

    pub fn is_leader(&self, name: &str) -> bool {
        self.leader_name.eq_ignore_ascii_case(name)
    }

    pub fn has_member(&self, name: &str) -> bool {
        self.members
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(name))
    }

    pub fn add_member(&mut self, name: String, character_id: u32, is_merc: bool) -> bool {
        if self.members.len() >= MAX_GROUP_MEMBERS || self.has_member(&name) {
            return false;
        }
        self.members.push(GroupMember {
            name,
            character_id,
            is_merc,
            roles: 0,
        });
        true
    }

    pub fn remove_member(&mut self, name: &str) -> Option<GroupMember> {
        if let Some(pos) = self
            .members
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(name))
        {
            Some(self.members.remove(pos))
        } else {
            None
        }
    }
}

/// What changed in the groups this zone knows of, newest last. A client that zones in has its group rows read
/// on a task a moment before `complete_connect` shows them; they are stale when a change in between named
/// its group, its character or everybody (`ALL`). Other groups' changes do not matter, so 50 bots forming
/// groups do not throw the prefetched reads away.
#[derive(Default)]
pub struct GroupLog {
    inner: std::sync::Mutex<GroupLogInner>,
}

#[derive(Default)]
struct GroupLogInner {
    seq: u64,
    /// the newest sequence number that is no longer in `events`
    dropped: u64,
    events: std::collections::VecDeque<GroupEvent>,
}

struct GroupEvent {
    seq: u64,
    gid: u32,
    char_id: u32,
    name: String,
}

impl GroupLog {
    /// Every group id, for a change that touches all of them.
    pub const ALL: u32 = u32::MAX;
    const KEPT: usize = 4096;

    fn lock(&self) -> std::sync::MutexGuard<'_, GroupLogInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where the log is now: the point a prefetch is read at.
    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// A change of group `gid` (0: unknown), of character `char_id` (0: unknown) or of `name` ("": unknown).
    pub fn note(&self, gid: u32, char_id: u32, name: &str) {
        let mut g = self.lock();
        g.seq += 1;
        let seq = g.seq;
        if g.events.len() >= Self::KEPT
            && let Some(old) = g.events.pop_front()
        {
            g.dropped = old.seq;
        }
        g.events.push_back(GroupEvent {
            seq,
            gid,
            char_id,
            name: name.to_string(),
        });
    }

    /// Did a change after `since` touch this group (0: none), this character (0: unknown) or this name?
    pub fn touched_since(&self, since: u64, gid: u32, char_id: u32, name: &str) -> bool {
        let g = self.lock();
        if since < g.dropped {
            return true;
        }
        g.events
            .iter()
            .rev()
            .take_while(|e| e.seq > since)
            .any(|e| {
                e.gid == Self::ALL
                    || (gid != 0 && e.gid == gid)
                    || (char_id != 0 && e.char_id == char_id)
                    || (!name.is_empty() && e.name.eq_ignore_ascii_case(name))
            })
    }
}

#[derive(Default)]
pub struct GroupManager {
    pub groups: HashMap<u32, Group>,
    pub cur_groupid: u32,
    pub last_groupid: u32,
}

impl GroupManager {
    /// (`EntityList::AddGroup`)
    pub fn next_group_id(&mut self, world: &mut crate::servertalk::Link) -> u32 {
        if self.cur_groupid == 0 || self.cur_groupid >= self.last_groupid {
            world.send(OP_GROUP_ID_REQ, &[]);
            if self.cur_groupid == 0 {
                self.cur_groupid = 1;
                self.last_groupid = 1000;
            }
        }
        if self.cur_groupid > self.last_groupid.saturating_sub(995) {
            world.send(OP_GROUP_ID_REQ, &[]);
        }
        let id = self.cur_groupid;
        self.cur_groupid += 1;
        id
    }

    pub fn get_group(&self, id: u32) -> Option<&Group> {
        self.groups.get(&id)
    }

    pub fn get_group_mut(&mut self, id: u32) -> Option<&mut Group> {
        self.groups.get_mut(&id)
    }

    pub fn get_group_by_client_name(&self, name: &str) -> Option<&Group> {
        self.groups.values().find(|g| g.has_member(name))
    }

    pub fn get_group_by_client_name_mut(&mut self, name: &str) -> Option<&mut Group> {
        self.groups.values_mut().find(|g| g.has_member(name))
    }

    pub fn get_group_by_char_id(&self, char_id: u32) -> Option<&Group> {
        self.groups
            .values()
            .find(|g| g.members.iter().any(|m| m.character_id == char_id))
    }

    pub fn remove_group(&mut self, id: u32) -> Option<Group> {
        self.groups.remove(&id)
    }
}

pub fn send_group_update_packet(client: &mut crate::client::Client, group: &Group) {
    let mut gu: GroupUpdate2_Struct = pod::zeroed();
    gu.action = GROUP_ACT_UPDATE;
    strcpy(&mut gu.yourname, &client.name);
    strcpy(&mut gu.leadersname, group.leader_name.as_bytes());
    let mut idx = 0;
    for m in &group.members {
        if !m
            .name
            .eq_ignore_ascii_case(&String::from_utf8_lossy(&client.name))
            && idx < 5
        {
            strcpy(&mut gu.membername[idx], m.name.as_bytes());
            idx += 1;
        }
    }
    gu.leader_aas = GroupLeadershipAA_Struct {
        ranks: group.leader_aas,
    };
    client.queue(OP_GroupUpdate, to_vec(&gu));
}

/// `Group::AddMember`'s join packet (groups.cpp:278: `gj->leader_aas = LeaderAbilities`).
pub fn send_group_join_packet(
    client: &mut crate::client::Client,
    member_name: &str,
    leader_aas: [u32; 16],
) {
    let mut gj: GroupJoin_Struct = pod::zeroed();
    gj.action = GROUP_ACT_JOIN;
    gj.leader_aas = GroupLeadershipAA_Struct { ranks: leader_aas };
    strcpy(&mut gj.yourname, &client.name);
    strcpy(&mut gj.membername, member_name.as_bytes());
    client.queue(OP_GroupUpdate, to_vec(&gj));
}

pub fn send_group_leave_packet(client: &mut crate::client::Client, member_name: &str) {
    let mut gj: GroupJoin_Struct = pod::zeroed();
    gj.action = GROUP_ACT_LEAVE;
    strcpy(&mut gj.yourname, &client.name);
    strcpy(&mut gj.membername, member_name.as_bytes());
    client.queue(OP_GroupUpdate, to_vec(&gj));
}

pub fn send_group_disband_packet(client: &mut crate::client::Client) {
    let mut gj: GroupJoin_Struct = pod::zeroed();
    gj.action = GROUP_ACT_DISBAND;
    strcpy(&mut gj.yourname, &client.name);
    client.queue(OP_GroupUpdate, to_vec(&gj));
}

pub fn send_group_leader_change(client: &mut crate::client::Client, leader_name: &str) {
    let mut gl: GroupLeaderChange_Struct = pod::zeroed();
    strcpy(&mut gl.leader_name, leader_name.as_bytes());
    client.queue(OP_GroupLeaderChange, to_vec(&gl));
}

/// Client::SendGroupCreatePacket: OP_GroupUpdateB to the leader of a new group, with itself as
/// its only member (no leader name, its level, no roles).
pub fn send_group_create_packet(client: &mut crate::client::Client) {
    let mut b = Vec::with_capacity(32 + client.name.len());
    b.extend(0u32.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.push(0);
    b.extend(0u32.to_le_bytes());
    b.extend(&client.name);
    b.push(0);
    b.extend(0u16.to_le_bytes());
    b.push(0);
    b.extend(u32::from(client.level).to_le_bytes());
    b.extend([0u8; 3]);
    b.extend(0u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    client.queue(OP_GroupUpdateB, b);
}

pub fn send_group_acknowledge(client: &mut crate::client::Client) {
    client.queue(OP_GroupAcknowledge, vec![0u8; 4]);
}

// Database operations. These run as jobs of the save queue: a failure, no connection included, is
// counted (`ok`), so the job waits for the database and runs again.
async fn db_add_member(db: &crate::db::Db, gid: u32, name: &str, char_id: u32) {
    let row = GroupId {
        group_id: gid,
        name: name.to_string(),
        character_id: char_id,
        bot_id: 0,
        merc_id: 0,
    };
    let r = async {
        let mut c = db.conn().await?;
        db.repo::<GroupId>().replace_one(&mut c, &row).await
    }
    .await;
    ok(r, "GroupAddMember");
}

async fn db_remove_member(db: &crate::db::Db, char_id: u32, name: &str) {
    let r = async {
        let mut c = db.conn().await?;
        // every bot and merc row has character_id 0: without an id the row is the one of the name
        let which = if char_id == 0 {
            format!("name = '{}' AND bot_id = 0 AND merc_id = 0", escape(name))
        } else {
            format!("character_id = {char_id}")
        };
        db.repo::<GroupId>().delete_where(&mut c, &which).await
    }
    .await;
    ok(r, "GroupRemoveMember");
}

async fn db_clear_group(db: &crate::db::Db, gid: u32) {
    let r: R<()> = async {
        let mut c = db.conn().await?;
        // both or neither; READ COMMITTED: a delete takes no gap locks
        let mut opts = mysql_async::TxOpts::default();
        opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
        let mut tx = c.start_transaction(opts).await?;
        db.repo::<GroupId>()
            .delete_where(&mut tx, &format!("group_id = {gid}"))
            .await?;
        db.repo::<GroupLeaders>()
            .delete_where(&mut tx, &format!("gid = {gid}"))
            .await?;
        tx.commit().await
    }
    .await;
    ok(r, "ClearGroup");
}

/// Database::SetGroupLeaderName
async fn db_set_leader(db: &crate::db::Db, gid: u32, leader_name: &str) {
    use mysql_async::prelude::Queryable;
    let r: R<()> = async {
        let mut c = db.conn().await?;
        // update the row when there is one: a REPLACE would drop the roles kept in it
        let t = db.t("group_leaders");
        let esc = escape(leader_name);
        c.query_drop(format!(
            "UPDATE {t} SET leadername = '{esc}' WHERE gid = {gid} LIMIT 1"
        ))
        .await?;
        if c.affected_rows() == 0 {
            let row = GroupLeaders {
                gid: gid as i32,
                leadername: leader_name.to_string(),
                ..Default::default()
            };
            db.repo::<GroupLeaders>().replace_one(&mut c, &row).await?;
        }
        Ok(())
    }
    .await;
    ok(r, "SetGroupLeaderName");
}

/// `Database::GetGroupID`: 0 = no group, None = the read failed
pub async fn db_get_client_group_id(db: &crate::db::Db, name: &str) -> Option<u32> {
    let mut conn = db.pool.as_ref()?.get_conn().await.ok()?;
    let esc = escape(name);
    let rows = db
        .repo::<GroupId>()
        .get_where(&mut conn, &format!("name = '{esc}' LIMIT 1"))
        .await
        .inspect_err(crate::db::note_err)
        .ok()?;
    Some(rows.first().map_or(0, |r| r.group_id))
}

/// None = the read failed
pub async fn db_load_members(db: &crate::db::Db, gid: u32) -> Option<Vec<GroupId>> {
    let mut conn = db.pool.as_ref()?.get_conn().await.ok()?;
    db.repo::<GroupId>()
        .get_where(&mut conn, &format!("group_id = {gid}"))
        .await
        .inspect_err(crate::db::note_err)
        .ok()
}

/// Database::GetGroupLeaderName
pub async fn db_get_leader(db: &crate::db::Db, gid: u32) -> Option<String> {
    db_get_leader_row(db, gid).await.map(|r| r.leadername)
}

/// The `group_leaders` row: the leader, and the roles (Database::GetGroupLeadershipInfo).
pub async fn db_get_leader_row(db: &crate::db::Db, gid: u32) -> Option<GroupLeaders> {
    if let Some(pool) = &db.pool {
        if let Ok(mut conn) = pool.get_conn().await {
            if let Ok(rows) = db
                .repo::<GroupLeaders>()
                .get_where(&mut conn, &format!("gid = {gid} LIMIT 1"))
                .await
            {
                return rows.into_iter().next();
            }
        }
    }
    None
}

impl Server {
    pub fn client_max_hp(&self, id: u16) -> i32 {
        if let Some(c) = self.entity.clients.get(&id) {
            let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
            let hp = self
                .rules
                .f()
                .calc_max_hp(&m, &self.rules.formula, &self.combat_data.base);
            (hp.max - m.itembonuses.hp).max(1) as i32
        } else {
            100
        }
    }

    pub async fn handle_group_invite(&mut self, id: u16, _op: EmuOp, d: &[u8]) {
        let Some(gg) = pod::read::<GroupGeneric_Struct>(d) else {
            return;
        };
        let mut invitee_name = String::from_utf8_lossy(&cstr(&gg.name1)).to_string();
        let sender_name = self.name_of(id);
        if self.rules.b("Character:GroupInvitesRequireTarget") {
            // only the current target can be invited
            let target = self.cl(id).and_then(|c| c.combat.target);
            match target {
                None => {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            "You must target a player first to invite to join your group.",
                        );
                    }
                    return;
                }
                Some(t) if self.entity.clients.contains_key(&t) => invitee_name = self.name_of(t),
                // GetTarget() is any mob: a bot can be invited
                Some(t)
                    if self.rules.b("Bots:Enabled")
                        && self.entity.npcs.get(&t).is_some_and(|n| n.bot.is_some()) =>
                {
                    invitee_name = self.mob_latin1_name(t).unwrap_or_default()
                }
                Some(_) => return,
            }
        }
        if invitee_name.is_empty() {
            return;
        }
        if invitee_name.eq_ignore_ascii_case(&sender_name) {
            // GROUP_INVITEE_SELF, Chat::LightGray
            if let Some(c) = self.cl(id) {
                c.message_string(7, 12270);
            }
            return;
        }
        if self.rules.b("Bots:Enabled")
            && let Some(bot) = self.bot_entity_by_name(&invitee_name)
        {
            // `invitee->IsBot()` (client_packet.cpp:7495): a raid-grouped inviter takes the bot into its raid
            // group, a bot in a raid is refused
            let inviter = self.entity.by_name(&cstr(&gg.name2));
            let bot_in_raid = self.raid_id_of(&invitee_name).is_some();
            let inviter_in_raid = inviter.is_some_and(|i| {
                let n = self.name_of(i);
                self.raid_id_of(&n).is_some()
            });
            if let (Some(inviter), true, false) = (inviter, inviter_in_raid, bot_in_raid) {
                self.bot_process_raid_invite(bot, inviter, true).await;
            } else if bot_in_raid {
                // ALREADY_IN_RAID, Chat::LightGray
                if let Some(c) = self.cl(id) {
                    c.message_string_args(7, 5060, &[invitee_name.as_bytes()]);
                }
            } else if !bot_in_raid {
                self.bot_process_group_invite(id, &invitee_name).await;
            }
            return;
        }
        if let Some(invitee_id) = self.entity.by_name(invitee_name.as_bytes()) {
            if let Some(m) = self.hooks.clone().can_group_with(self, id, invitee_id) {
                for who in [id, invitee_id] {
                    if let Some(c) = self.cl(who) {
                        c.message(chat::RED, m);
                    }
                }
                return;
            }
            // Client::Handle_OP_GroupInvite2: a raid member is refused (ALREADY_IN_GRP_RAID when the inviter is not in
            // that raid or the invitee leads a raid group, else TARGET_ALREADY_IN_GROUP), a grouped player is refused
            // with TARGET_ALREADY_IN_GROUP when the rule asks for the message
            let invitee_raid = self.raids.by_member(&invitee_name).map(|r| {
                (
                    r.id,
                    r.member(&invitee_name).is_some_and(|m| m.is_group_leader),
                )
            });
            let message = if let Some((raid, leader)) = invitee_raid {
                let inviter_raid = self.raids.by_member(&sender_name).map(|r| r.id);
                Some(if inviter_raid != Some(raid) || leader {
                    5088
                } else {
                    12265
                })
            } else if !self.merc_only_or_no_group(invitee_id) {
                self.rules
                    .b("Character:OnInviteReceiveAlreadyinGroupMessage")
                    .then_some(12265)
            } else {
                None
            };
            let refused = invitee_raid.is_some() || !self.merc_only_or_no_group(invitee_id);
            if refused {
                if let Some(m) = message
                    && let Some(c) = self.cl(id)
                {
                    c.message_string_args(1, m, &[invitee_name.as_bytes()]);
                }
                return;
            }
            let mut invite_pkt: GroupGeneric_Struct = pod::zeroed();
            strcpy(&mut invite_pkt.name1, invitee_name.as_bytes());
            strcpy(&mut invite_pkt.name2, sender_name.as_bytes());
            if let Some(invitee) = self.cl(invitee_id) {
                invitee.pending_group_invite = Some(sender_name.clone());
                invitee.queue(OP_GroupInvite, to_vec(&invite_pkt));
            }
        } else {
            // Cross-zone invite
            let mut sgi: ServerGroupInvite_Struct = pod::zeroed();
            strcpy(&mut sgi.invitee_name, invitee_name.as_bytes());
            strcpy(&mut sgi.inviter_name, sender_name.as_bytes());
            self.world.send(OP_SERVER_GROUP_INVITE, pod::bytes(&sgi));
        }
    }

    pub async fn handle_group_follow(&mut self, id: u16, d: &[u8]) {
        let Some(gg) = pod::read::<GroupGeneric_Struct>(d) else {
            return;
        };
        let inviter_name = String::from_utf8_lossy(&cstr(&gg.name1)).to_string();
        let invitee_name = self.name_of(id);
        let invitee_char_id = self.cl(id).map_or(0, |c| c.character_id);
        if inviter_name.is_empty() || invitee_name.is_empty() {
            return;
        }
        // only an invite that is open (upstream has no such token: Handle_OP_GroupFollow joins
        // whoever the packet names) and only for a player who is not in a group
        let invited = self
            .cl(id)
            .and_then(|c| c.pending_group_invite.take())
            .is_some_and(|p| p.eq_ignore_ascii_case(&inviter_name));
        if !invited || !self.merc_only_or_no_group(id) {
            return;
        }
        // client_packet.cpp:7390: joining another group ends your own Looking For Players
        if self.cl(id).is_some_and(|c| c.lfp) {
            self.stop_lfp(id);
            if let Some(c) = self.cl(id) {
                c.lfp = false;
            }
            self.set_lfg_flag(invitee_char_id, None, Some(false)).await;
        }
        // Client::GroupFollow: an inviter in a raid takes the invitee into its raid group (the
        // ungrouped when that group is full); within the same raid it is a move. (The auto
        // XTarget haters are not merged into the raid's.)
        if let Some(inviter_id) = self.entity.by_name(inviter_name.as_bytes())
            && let Some(rid) = self.raid_of_client(inviter_id)
        {
            // suspend the merc while in a raid (Client::GroupFollow, client.cpp:5062)
            if let Some(m) = self.get_merc(id) {
                self.merc_suspend(m).await;
            }
            let Some(r) = self.raids.raids.get(&rid) else {
                return;
            };
            let g = r.group_of(&inviter_name);
            let room = r.group_count(g) < crate::groups::MAX_GROUP_MEMBERS;
            if self.raid_of_client(id) == Some(rid) {
                if room {
                    self.raid_follow_move(rid, &invitee_name, g).await;
                }
                return;
            }
            if r.count() < crate::raids::MAX_RAID_MEMBERS {
                self.raid_follow_join(rid, id, room.then_some(g)).await;
                return;
            }
        }
        if let Some(inviter_id) = self.entity.by_name(inviter_name.as_bytes()) {
            // the merc leaves its old group before the client joins the new one (client.cpp:5183)
            let merc = self.get_merc(id);
            if let Some(m) = merc {
                self.merc_leave_group(m).await;
            }
            let inviter_char_id = self.cl(inviter_id).map_or(0, |c| c.character_id);
            let gid = if let Some(g) = self.groups.get_group_by_client_name(&inviter_name) {
                g.id
            } else {
                let new_id = self.groups.next_group_id(&mut self.world);
                let mut g = Group::new(new_id, inviter_name.clone());
                g.add_member(inviter_name.clone(), inviter_char_id, false);
                self.groups.groups.insert(new_id, g);
                self.q_add_member(new_id, &inviter_name, inviter_char_id)
                    .await;
                self.q_set_leader(new_id, &inviter_name).await;
                if let Some(inviter) = self.cl(inviter_id) {
                    send_group_create_packet(inviter);
                    send_group_leader_change(inviter, &inviter_name);
                    send_group_acknowledge(inviter);
                }
                new_id
            };
            if let Some(group) = self.groups.get_group_mut(gid) {
                if !group.add_member(invitee_name.clone(), invitee_char_id, false) {
                    // if the client could not join the new group it regroups with its merc
                    if let Some(m) = merc {
                        self.merc_join_client_group(m).await;
                    }
                    return;
                }
            }
            self.q_add_member(gid, &invitee_name, invitee_char_id).await;

            // Notify inviter
            if let Some(inviter) = self.cl(inviter_id) {
                let mut gf: GroupGeneric_Struct = pod::zeroed();
                strcpy(&mut gf.name1, inviter_name.as_bytes());
                strcpy(&mut gf.name2, invitee_name.as_bytes());
                inviter.queue(OP_GroupFollow, to_vec(&gf));
            }
            // Acknowledge to invitee
            if let Some(invitee) = self.cl(id) {
                send_group_acknowledge(invitee);
            }
            // Group::AddMember (groups.cpp:288): the join packet to every member that was there
            if let Some(group) = self.groups.get_group(gid).cloned() {
                for m in &group.members {
                    if m.name.eq_ignore_ascii_case(&invitee_name) {
                        continue;
                    }
                    if let Some(mid) = self.entity.by_name(m.name.as_bytes())
                        && let Some(c) = self.cl(mid)
                    {
                        send_group_join_packet(c, &invitee_name, group.leader_aas);
                    }
                }
            }
            // Group::AddMember: both ways
            self.send_hp_mana_end_packets_to(id);
            self.send_hp_packets_from(id);
            // Group::AddMember: the marks, the roles
            self.group_member_joined(gid, id);
            // no OP_GroupLeadershipAAUpdate here: SendLeadershipAAUpdate is not on the join path (client.cpp:5151
            // only UpdateGroupAAs)
            self.update_group_aas(gid).await;
            self.refresh_lead_bonuses();
            // Client::GroupFollow (client.cpp:5210-5226): the inviter and the invitee are sent the group as the
            // database has it (with OP_SetGroupTarget), and the invitee the others' percents again
            self.refresh_group_from_memory(inviter_id, gid);
            self.refresh_group_from_memory(id, gid);
            self.send_hp_mana_end_packets_to(id);
            // an inviter who is looking for players tells world the group as it is now
            self.update_lfp(inviter_id).await;
            // Inform world about the join
            let (zid, inst) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
            let mut sj: ServerGroupJoin_Struct = pod::zeroed();
            sj.zoneid = zid;
            sj.instance_id = inst;
            sj.gid = gid;
            strcpy(&mut sj.member_name, invitee_name.as_bytes());
            self.world.send(OP_GROUP_JOIN, pod::bytes(&sj));
            // the merc joins the client's new group
            if let Some(m) = self.get_merc(id) {
                self.merc_join_client_group(m).await;
            }
        } else {
            // Cross-zone follow: out of the merc's group first (client_packet.cpp:7413 LeaveGroup)
            if let Some(m) = self.get_merc(id) {
                self.merc_leave_group(m).await;
            }
            let mut sgf: ServerGroupFollow_Struct = pod::zeroed();
            sgf.character_id = invitee_char_id;
            strcpy(&mut sgf.gf.name1, inviter_name.as_bytes());
            strcpy(&mut sgf.gf.name2, invitee_name.as_bytes());
            self.world.send(OP_SERVER_GROUP_FOLLOW, pod::bytes(&sgf));
        }
    }

    pub async fn handle_group_cancel_invite(&mut self, id: u16, d: &[u8]) {
        if let Some(c) = self.cl(id) {
            c.pending_group_invite = None;
        }
        let Some(gc) = pod::read::<GroupCancel_Struct>(d) else {
            return;
        };
        let inviter_name = cstr(&gc.name1);
        if let Some(inviter_id) = self.entity.by_name(&inviter_name) {
            if let Some(inviter) = self.cl(inviter_id) {
                inviter.queue(OP_GroupCancelInvite, to_vec(&gc));
            }
        } else {
            self.world
                .send(OP_SERVER_GROUP_CANCEL_INVITE, pod::bytes(&gc));
        }
    }

    pub async fn handle_group_disband(&mut self, id: u16, d: &[u8]) {
        // client_packet.cpp:7197: "Invalid size for GroupGeneric_Struct"
        if d.len() != std::mem::size_of::<GroupGeneric_Struct>() {
            return;
        }
        let client_name = self.name_of(id);
        // client_packet.cpp:7207: a raid-grouped client's Disband is the raid's, whatever its group
        if let Some(rid) = self.raid_id_of(&client_name) {
            self.raid_group_disband(id, rid, &client_name, d).await;
            return;
        }
        let Some(mut gid) = self
            .groups
            .get_group_by_client_name(&client_name)
            .map(|g| g.id)
        else {
            return;
        };
        // GetTarget(): a target that is gone is no target
        let target_id = self
            .cl(id)
            .and_then(|c| c.combat.target)
            .filter(|t| self.group_mob_name(*t).is_some());
        // client_packet.cpp:7257: more control over how the bots of a group are zoned or camped
        if self.rules.b("Bots:Enabled") && self.bot_group_has_bot(gid) {
            let group = self.groups.get_group(gid).cloned();
            if let Some(group) = group.filter(|g| g.is_leader(&client_name)) {
                if target_id.is_none_or(|t| t == id) || group.count() < 3 {
                    self.bot_process_group_disband(id, "").await;
                } else {
                    // Name1 is the target being disbanded
                    let name1 = pod::read::<GroupGeneric_Struct>(d)
                        .map(|g| String::from_utf8_lossy(&cstr(&g.name1)).to_string())
                        .unwrap_or_default();
                    if let Some(b) = self.bot_entity_by_name(&name1) {
                        self.bot_remove_from_group(b, gid).await;
                        // a leader that is looking for players is listed alone from here
                        self.update_lfp(id).await;
                        return;
                    }
                }
            }
            // group = GetGroup(): the group may be gone
            match self
                .groups
                .get_group_by_client_name(&client_name)
                .map(|g| g.id)
            {
                Some(g) => gid = g,
                None => return,
            }
        }
        let Some(group) = self.groups.get_group(gid).cloned() else {
            return;
        };
        let is_leader = group.is_leader(&client_name);
        let member_count = group.count();
        // `memberToDisband = GetTarget()`, else `entity_list.GetMob(gd->name2)`; a mob that is not in our group (a corpse
        // has no group at all) is us
        let name2 = pod::read::<GroupGeneric_Struct>(d)
            .map(|g| String::from_utf8_lossy(&cstr(&g.name2)).to_string())
            .unwrap_or_default();
        let member_to_disband = match target_id {
            Some(t) => self.group_mob_name(t),
            None => self.group_mob_by_name(&name2),
        }
        .map(|n| {
            if !n.is_empty() && group.has_member(&n) {
                n
            } else {
                client_name.clone()
            }
        });

        if member_count < 3 {
            self.disband_group(gid, true).await;
            if let Some(m) = self.get_merc(id) {
                self.merc_suspend(m).await;
            }
        } else if is_leader && target_id.is_none() {
            // three or more: the leader's mercenary starts the group again
            self.disband_group(gid, true).await;
            self.merc_follow_owner(id).await;
        } else if is_leader
            && (target_id == Some(id) || member_to_disband.as_deref() == Some(&client_name))
        {
            // LeaveGroup: the leader going takes the group with it (Group::DelMember disbands for its leader)
            self.client_leave_group(id).await;
            self.merc_follow_owner(id).await;
        } else if let Some(member) = member_to_disband {
            if is_leader {
                // the group leader can kick other members out of the group: a client (`memberToDisband->IsClient()`);
                // a bot stays, and a merc is only suspended (mercs are not ported)
                if let Some(kicked) = self.entity.by_name(member.as_bytes()) {
                    self.remove_group_member(gid, &member).await;
                    self.merc_follow_owner(kicked).await;
                }
            } else {
                // other members can only remove themselves
                self.remove_group_member(gid, &client_name).await;
                self.merc_follow_owner(id).await;
            }
        } else {
            log!(
                Error,
                "Failed to remove player from group. Unable to find player named [{name2}] in player group"
            );
        }
        // a player that looks for players is listed alone from here
        self.update_lfp(id).await;
    }

    /// `Merc::MercJoinClientGroup` for a client whose group changed: its merc leaves the group it was in and
    /// joins the owner's.
    async fn merc_follow_owner(&mut self, owner: u16) {
        if let Some(m) = self.get_merc(owner) {
            self.merc_leave_group(m).await;
            self.merc_join_client_group(m).await;
        }
    }

    /// `Handle_OP_GroupDisband`'s raid branch (client_packet.cpp:7207-7253): the member to disband is the player, or, for a raid
    /// group leader, its target (else the mob `name2` names, else the player); only a client or a bot can be disbanded; it
    /// leaves its raid group for none (`raid_disband_member`: a group leader hands the group over to the first
    /// other member, the raid is told, the group's members get their group update, the player its group disband), the raid
    /// itself stays whole. Nothing else happens, in or out of the raid.
    async fn raid_group_disband(&mut self, id: u16, rid: u32, client_name: &str, d: &[u8]) {
        let is_group_leader = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(client_name))
            .is_some_and(|m| m.is_group_leader);
        let target = self
            .cl(id)
            .and_then(|c| c.combat.target)
            .filter(|t| self.group_mob_name(*t).is_some());
        let name2 = pod::read::<GroupGeneric_Struct>(d)
            .map(|g| String::from_utf8_lossy(&cstr(&g.name2)).to_string())
            .unwrap_or_default();
        let named = |s: &Self| {
            // `entity_list.GetMob(gd->name2)`: a client, an NPC, else a corpse (none of the three is no mob)
            let raw = name2.as_bytes();
            s.entity.by_name(raw).or_else(|| {
                s.entity
                    .npcs
                    .values()
                    .find(|n| !raw.is_empty() && n.name.eq_ignore_ascii_case(raw))
                    .map(|n| n.id)
            })
        };
        let member = if !is_group_leader { Some(id) } else { target }.or_else(|| named(self));
        let member = match member {
            Some(m) => m,
            // only a corpse of that name is left: not a client or a bot
            None if self.group_mob_by_name(&name2).is_some() => return,
            None => id,
        };
        // `IsOfClientBot()`
        if !self.entity.clients.contains_key(&member)
            && !self
                .entity
                .npcs
                .get(&member)
                .is_some_and(|n| n.bot.is_some())
        {
            return;
        }
        let Some(member_name) = self.group_mob_name(member) else {
            return;
        };
        let in_group = self
            .raids
            .raids
            .get(&rid)
            .map_or(RAID_GROUPLESS, |r| r.group_of(&member_name))
            < crate::raids::MAX_RAID_GROUPS;
        if in_group {
            self.raid_disband_member(rid, &member_name).await;
        }
    }

    /// The name a group knows the mob `id` by (a client's name, an NPC's clean name: a bot or a merc), when it exists.
    /// A corpse exists and has no group (`Corpse::GetGroup()` is null): the empty name, which no group holds.
    fn group_mob_name(&self, id: u16) -> Option<String> {
        if let Some(c) = self.entity.clients.get(&id) {
            return Some(String::from_utf8_lossy(&c.name).to_string());
        }
        if let Some(n) = self.entity.npcs.get(&id) {
            return Some(
                String::from_utf8_lossy(&crate::chat::clean_mob_name(&n.name)).to_string(),
            );
        }
        self.entity.corpses.contains_key(&id).then(String::new)
    }

    /// `entity_list.GetMob(name)` (strcasecmp over the clients, the NPCs and the corpses): the name a group knows the
    /// mob of that name by
    fn group_mob_by_name(&self, name: &str) -> Option<String> {
        let raw = name.as_bytes();
        if let Some(id) = self.entity.by_name(raw) {
            return self.group_mob_name(id);
        }
        if raw.is_empty() {
            return None;
        }
        if let Some(n) = self
            .entity
            .npcs
            .values()
            .find(|n| n.name.eq_ignore_ascii_case(raw))
        {
            return self.group_mob_name(n.id);
        }
        self.entity
            .corpses
            .values()
            .any(|c| cstr(&c.spawn.spawn.name).eq_ignore_ascii_case(raw))
            .then(String::new)
    }

    pub async fn handle_group_update(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if action == GROUP_ACT_MAKE_LEADER && d.len() >= 68 {
            let client_name = self.name_of(id);
            let Some(gid) = self
                .groups
                .get_group_by_client_name(&client_name)
                .map(|g| g.id)
            else {
                return;
            };
            let group = self.groups.get_group(gid).cloned().unwrap();
            if !group.is_leader(&client_name) {
                return;
            }
            // Membername begins at offset 4
            let new_leader_bytes = &d[4..68.min(d.len())];
            let new_leader = String::from_utf8_lossy(&cstr(
                &pod::read::<[i8; 64]>(new_leader_bytes).unwrap_or([0; 64]),
            ))
            .to_string();
            // the new leader must be a client in this zone (`entity_list.GetClientByName`)
            if group.has_member(&new_leader) && self.entity.by_name(new_leader.as_bytes()).is_some()
            {
                if let Some(g) = self.groups.get_group_mut(gid) {
                    g.leader_name = new_leader.clone();
                }
                self.q_set_leader(gid, &new_leader).await;
                for m in &group.members {
                    if let Some(mid) = self.entity.by_name(m.name.as_bytes()) {
                        if let Some(c) = self.cl(mid) {
                            send_group_leader_change(c, &new_leader);
                        }
                    }
                }
                self.group_aas_changed(gid).await;
            }
        }
    }

    pub async fn disband_group(&mut self, gid: u32, send_world: bool) {
        // Group::DisbandGroup: the members' marks go (and the pointers to the marked NPCs)
        self.group_clear_all_marks(gid);
        let Some(group) = self.groups.remove_group(gid) else {
            return;
        };
        for m in &group.members {
            if let Some(mid) = self.entity.by_name(m.name.as_bytes()) {
                if let Some(c) = self.cl(mid) {
                    send_group_disband_packet(c);
                }
                self.remove_group_xtargets(mid);
                // Client::LeaveGroupXTargets (groups.cpp:948)
                self.remove_auto_xtargets(mid);
            }
        }
        if send_world {
            let (zid, inst) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
            let sd = ServerDisbandGroup_Struct {
                zoneid: zid,
                instance_id: inst,
                groupid: gid,
            };
            self.world.send(OP_DISBAND_GROUP, pod::bytes(&sd));
            self.q_clear_group(gid).await;
            // Group::DisbandGroup: a leader who is looking for players is listed alone from here
            if let Some(leader) = self.entity.by_name(group.leader_name.as_bytes()) {
                self.update_lfp(leader).await;
            }
        }
        self.refresh_lead_bonuses();
    }

    pub async fn remove_group_member(&mut self, gid: u32, member_name: &str) {
        self.remove_group_member_row(gid, member_name, None).await;
    }

    /// `Group::DelMember` for an NPC member (a merc or a bot): the same, but its `group_id` row is the one
    /// of `(bot_id, merc_id)` (`Group::RemoveFromGroup`, groups.cpp:2596), not the row of a character.
    pub async fn remove_group_npc_member(
        &mut self,
        gid: u32,
        member_name: &str,
        bot_id: u32,
        merc_id: u32,
    ) {
        self.remove_group_member_row(gid, member_name, Some((bot_id, merc_id)))
            .await;
    }

    async fn remove_group_member_row(
        &mut self,
        gid: u32,
        member_name: &str,
        npc_row: Option<(u32, u32)>,
    ) {
        let (char_id, remaining_members, new_leader, should_disband) = {
            let Some(group) = self.groups.get_group_mut(gid) else {
                return;
            };
            let Some(removed) = group.remove_member(member_name) else {
                return;
            };
            let char_id = removed.character_id;
            let mut new_leader = None;
            if group.is_leader(member_name) {
                if let Some(leader) = group.members.first().map(|m| m.name.clone()) {
                    group.leader_name = leader.clone();
                    new_leader = Some(leader);
                }
            }
            let remaining: Vec<String> = group.members.iter().map(|m| m.name.clone()).collect();
            let should_disband = group.count() < 2;
            (char_id, remaining, new_leader, should_disband)
        };

        // Send leave packet to removed member
        let leaver = self.entity.by_name(member_name.as_bytes());
        if let Some(mid) = leaver {
            if let Some(c) = self.cl(mid) {
                send_group_leave_packet(c, member_name);
            }
        }
        if let Some(mid) = leaver {
            self.remove_group_xtargets(mid);
            // Client::LeaveGroupXTargets (groups.cpp:794)
            self.remove_auto_xtargets(mid);
        }
        self.group_member_leaving(gid, member_name, leaver).await;
        self.group_check_small(gid).await;
        self.group_clear_mentor_of(gid, member_name).await;

        if let Some(leader) = &new_leader {
            self.q_set_leader(gid, leader).await;
            for m in &remaining_members {
                if let Some(mid) = self.entity.by_name(m.as_bytes()) {
                    if let Some(c) = self.cl(mid) {
                        send_group_leader_change(c, leader);
                    }
                }
            }
        }

        // Send leave packet to remaining members
        for m in &remaining_members {
            if let Some(mid) = self.entity.by_name(m.as_bytes()) {
                if let Some(c) = self.cl(mid) {
                    send_group_leave_packet(c, member_name);
                }
            }
        }

        // Send to world
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
        let mut sl: ServerGroupLeave_Struct = pod::zeroed();
        sl.zoneid = zid;
        sl.instance_id = inst;
        sl.gid = gid;
        strcpy(&mut sl.member_name, member_name.as_bytes());
        self.world.send(OP_GROUP_LEAVE, pod::bytes(&sl));

        match npc_row {
            Some((bot_id, merc_id)) => self.q_remove_npc_member(bot_id, merc_id).await,
            None => self.q_remove_member(char_id, member_name).await,
        }

        if should_disband {
            self.disband_group(gid, true).await;
        } else {
            // Group::DelMember (groups.cpp:649) sends the others no leadership update, only the leave packet
            self.update_group_aas(gid).await;
        }
        self.refresh_lead_bonuses();
    }

    pub async fn client_leave_group(&mut self, id: u16) {
        let client_name = self.name_of(id);
        if let Some(gid) = self
            .groups
            .get_group_by_client_name(&client_name)
            .map(|g| g.id)
        {
            let Some(group) = self.groups.get_group(gid).cloned() else {
                return;
            };
            // Client::LeaveGroup: the leaver's own bots do not count, and go with it (`RemoveClientsBots`)
            let bots = self.bots_in_group_of(id, &group).await;
            if group.count() - bots.len() < 3 || group.is_leader(&client_name) {
                self.disband_group(gid, true).await;
            } else {
                self.remove_group_member(gid, &client_name).await;
                for (name, bot_id) in bots {
                    self.remove_group_npc_member(gid, &name, bot_id, 0).await;
                }
            }
        }
    }

    /// The bots of the client among the group's members, in a zone or not: (name, bot id)
    async fn bots_in_group_of(&mut self, id: u16, group: &Group) -> Vec<(String, u32)> {
        if !self.rules.b("Bots:Enabled") {
            return vec![];
        }
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        let sql = format!(
            "SELECT name, bot_id FROM {} WHERE owner_id = {cid}",
            self.db.t("bot_data")
        );
        self.db
            .raw(&sql)
            .await
            .iter()
            .filter_map(|r| {
                let text = |i: usize| r.get(i)?.as_deref().map(eq_db_repos::latin1_decode);
                Some((text(0)?, text(1)?.parse().ok()?))
            })
            .filter(|(name, _)| group.has_member(name))
            .collect()
    }

    pub async fn client_connect_group(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let name = String::from_utf8_lossy(&c.name).to_string();
        // the rows were read at zone entry on a task (zone_entry.rs); a client that got here another way reads them now
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // a prefetch whose read failed counts as none: read again
        let prefetched = self.zone_in_connect.get(&id).and_then(|c| {
            let group = c.group.as_ref()?;
            let gid = group.as_ref().map_or(0, |g| g.gid);
            // a change of its group or of the character since the read: read again
            (!self.group_log.touched_since(c.group_seq, gid, cid, &name)).then(|| {
                group
                    .as_ref()
                    .map(|g| (g.gid, g.rows.clone(), g.leader.clone()))
            })
        });
        let (gid, rows, row) = match prefetched {
            Some(Some(g)) => g,
            // read at zone entry: the character is in no group, so none of this zone's either
            Some(None) => {
                for g in self.groups.groups.values_mut() {
                    g.remove_member(&name);
                }
                return;
            }
            None => {
                // the rows read here include the group writes still queued (a join just before the zone-in)
                if self.writer.flush_at(GROUP_KEY, "group_load").await.is_err() {
                    return;
                }
                let Some(gid) = db_get_client_group_id(&self.db, &name).await else {
                    return;
                };
                if gid == 0 {
                    return;
                }
                let Some(rows) = db_load_members(&self.db, gid).await else {
                    return;
                };
                if rows.is_empty() {
                    return;
                }
                (gid, rows, db_get_leader_row(&self.db, gid).await)
            }
        };
        if gid == 0 || rows.is_empty() {
            return;
        }
        let marker = row.as_ref().map(|r| r.marknpc.clone()).unwrap_or_default();
        let leader_name = row
            .as_ref()
            .map(|r| r.leadername.clone())
            .unwrap_or_default();
        let group = self
            .groups
            .groups
            .entry(gid)
            .or_insert_with(|| Group::new(gid, leader_name.clone()));
        // Group::LearnMembers: the rows are the group, the leader of another zone's change included
        if !leader_name.is_empty() {
            group.leader_name = leader_name;
        }
        group
            .members
            .retain(|m| rows.iter().any(|r| r.name.eq_ignore_ascii_case(&m.name)));
        for r in rows {
            match group
                .members
                .iter_mut()
                .find(|m| m.name.eq_ignore_ascii_case(&r.name))
            {
                Some(m) => m.character_id = r.character_id,
                None => {
                    group.add_member(r.name, r.character_id, r.merc_id != 0);
                }
            }
        }
        let (mut mentor_name, mut mentor_percent, mut leader_aas) = (String::new(), 0, [0u32; 16]);
        // Group::SetMainTank etc. from the group_leaders row (kept there so they follow the group)
        if let Some(row) = row {
            mentor_name = row.mentoree.clone();
            mentor_percent = row.mentor_percent;
            leader_aas = crate::leadership::decode_group_aas(&row.leadershipaa);
            group.roles.main_tank = row.maintank;
            group.roles.main_assist = row.assist;
            group.roles.puller = row.puller;
        }
        if let Some(g) = self.groups.get_group_mut(gid) {
            g.mentor_name = mentor_name;
            g.mentor_percent = mentor_percent;
            g.leader_aas = leader_aas;
        }
        self.group_set_marker(gid, &marker);
        if let Some(group) = self.groups.get_group(gid).cloned() {
            if let Some(c) = self.cl(id) {
                send_group_update_packet(c, &group);
            }
            // Group::AddMember / the zone-in: both ways
            self.send_hp_mana_end_packets_to(id);
            self.send_hp_packets_from(id);
            // a leader zoning in tells the group in this zone (it may have bought one out of zone)
            if group.is_leader(&name) {
                self.group_aas_changed(gid).await;
            } else {
                self.refresh_lead_bonuses();
            }
        }
    }

    /// `Group::GroupMessage`: the members in this zone hear it in the speaker's language (and may learn
    /// the language from it, the speaker too), unless they hide group chat; the other zones get it by world.
    pub async fn send_group_chat(&mut self, id: u16, language: u8, lang_skill: u8, message: &[u8]) {
        let sender_name = self.name_of(id);
        self.group_chat_from(sender_name, language, lang_skill, message)
            .await;
    }

    /// [`Self::send_group_chat`] for a speaker that is no client (a merc's `MercGroupSay`): the name is the speaker's.
    pub(crate) async fn group_chat_from(
        &mut self,
        sender_name: String,
        language: u8,
        lang_skill: u8,
        message: &[u8],
    ) {
        let Some(gid) = self
            .groups
            .get_group_by_client_name(&sender_name)
            .map(|g| g.id)
        else {
            // `ChatChannel_Group` (client.cpp:1359) does nothing for a client who has no group
            return;
        };
        let Some(group) = self.groups.get_group(gid).cloned() else {
            return;
        };
        let mut lessons = vec![];
        for m in &group.members {
            if let Some(member_id) = self.entity.by_name(m.name.as_bytes())
                && let Some(member) = self.cl(member_id)
                && member.filters[FILTER_GROUP_CHAT] != crate::live_opcodes::HIDE
            {
                lessons.push((
                    member_id,
                    member.channel_message_send(
                        Some(sender_name.as_bytes()),
                        Some(m.name.as_bytes()),
                        CHAN_GROUP,
                        language,
                        lang_skill,
                        message,
                    ),
                ));
            }
        }
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
        let mut msg_packet: ServerGroupChannelMessage_Struct = pod::zeroed();
        msg_packet.zoneid = zone_id;
        msg_packet.instanceid = instance_id;
        msg_packet.groupid = gid;
        strcpy(&mut msg_packet.from, sender_name.as_bytes());
        let mut data = to_vec(&msg_packet);
        data.extend_from_slice(message);
        data.push(0);
        self.world.send(OP_OOZ_GROUP_MESSAGE, &data);
        for (member, lesson) in lessons {
            self.language_lesson(member, lesson).await;
        }
    }

    /// `EntityList::GroupMessage`: a group message from another zone, which arrives in Common Tongue.
    pub async fn handle_remote_ooz_group_message(&mut self, d: &[u8]) {
        if d.len() < core::mem::size_of::<ServerGroupChannelMessage_Struct>() {
            return;
        }
        let Some(msg) = pod::read::<ServerGroupChannelMessage_Struct>(d) else {
            return;
        };
        let from = String::from_utf8_lossy(&cstr(&msg.from)).to_string();
        let message_bytes = &d[core::mem::size_of::<ServerGroupChannelMessage_Struct>()..];
        let message = pod::cstr_u8(message_bytes);
        let mut lessons = vec![];
        if let Some(group) = self.groups.get_group(msg.groupid).cloned() {
            for m in &group.members {
                if let Some(member_id) = self.entity.by_name(m.name.as_bytes())
                    && let Some(member) = self.cl(member_id)
                {
                    lessons.push((
                        member_id,
                        member.channel_message_send(
                            Some(from.as_bytes()),
                            Some(m.name.as_bytes()),
                            CHAN_GROUP,
                            0,
                            100,
                            &message,
                        ),
                    ));
                }
            }
        }
        for (member, lesson) in lessons {
            self.language_lesson(member, lesson).await;
        }
    }

    pub async fn split_group_exp(
        &mut self,
        gid: u32,
        npc: &crate::npc::Npc,
        raw_exp: u64,
        source: u8,
    ) {
        let Some(group) = self.groups.get_group(gid) else {
            return;
        };
        let member_count = group.count();
        if member_count == 0 {
            return;
        }
        let member_names: Vec<String> = group.members.iter().map(|m| m.name.clone()).collect();

        let in_zone_ids: Vec<u16> = group
            .members
            .iter()
            .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
            .collect();

        if in_zone_ids.is_empty() {
            return;
        }

        let mut highest_level: u8 = 1;
        for &cid in &in_zone_ids {
            if let Some(c) = self.cl(cid) {
                highest_level = highest_level.max(c.level);
            }
        }
        // Group::GetHighestLevel: every member of the zone, a bot too (it takes no experience itself)
        for name in &member_names {
            if let Some(b) = self
                .entity
                .npcs
                .values()
                .find(|b| b.bot.is_some() && b.name.eq_ignore_ascii_case(name.as_bytes()))
            {
                highest_level = highest_level.max(b.level);
            }
        }

        let mut group_modifier = 1.0f32;
        if self.rules.b("Character:EnableGroupMemberEXPModifier") {
            if member_count >= 2 && member_count <= 5 {
                group_modifier = 1.0
                    + self.rules.r("Character:GroupMemberEXPModifier") * (member_count - 1) as f32;
            } else if member_count == 6 {
                group_modifier = self.rules.r("Character:FullGroupEXPModifier");
            }
        }

        let mut group_experience = raw_exp;
        if member_count >= 2 && member_count <= 6 {
            if self.rules.b("Character:EnableGroupEXPModifier") {
                group_experience = group_experience.saturating_add(
                    (raw_exp as f32 * group_modifier * self.rules.r("Character:GroupExpMultiplier"))
                        as u64,
                );
            } else {
                group_experience =
                    group_experience.saturating_add((raw_exp as f32 * group_modifier) as u64);
            }
        }

        let consider = self
            .rules
            .f()
            .level_con(&self.rules.formula, highest_level, npc.level);
        if consider == con::GRAY {
            return;
        }

        let Some(zone) = &self.zone else { return };
        let z = eq_formulas::exp::ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..eq_formulas::exp::ExpZone::default()
        };

        let mut saved_ids = vec![];
        let mut paid_ids = vec![];
        let lead_ctx: HashMap<u16, crate::leadership::LeadExpCtx> = in_zone_ids
            .iter()
            .filter_map(|&i| self.leadership_exp_ctx(i).map(|l| (i, l)))
            .collect();
        let bonus: Vec<(u16, u32)> = in_zone_ids
            .iter()
            .map(|&i| (i, self.hooks.exp_bonus_percent(self, i)))
            .collect();
        let mods: Vec<(u16, crate::hooks::KillExpMods)> = in_zone_ids
            .iter()
            .map(|&i| (i, self.hooks.kill_exp_mods(self, i, consider as u8)))
            .collect();
        for cid in in_zone_ids {
            let Some(c) = self
                .entity
                .clients
                .get_mut(&cid)
                .filter(|c| c.exp_enabled && c.data_loaded)
            else {
                continue;
            };
            c.lead_exp = lead_ctx.get(&cid).copied();
            let diff = c.level as i32 - highest_level as i32;
            let mut max_diff = -(c.level as i32 * 15 / 10 - c.level as i32);
            if max_diff > -5 {
                max_diff = -5;
            }
            if diff >= max_diff {
                let tmp = (c.level as u64 + 3) * (c.level as u64 + 3) * 75 * 35 / 10;
                let tmp2 = group_experience / member_count as u64;
                let award = tmp.min(tmp2);
                paid_ids.push(cid);
                let before = (c.level, c.pp.exp);
                if crate::death::apply_exp(
                    c,
                    &self.combat_data,
                    &self.rules,
                    &self
                        .zone
                        .as_ref()
                        .map_or(z.clone(), |zz| zz.exp_zone(&z, c.level)),
                    award,
                    (source, consider as u8),
                    bonus.iter().find(|b| b.0 == cid).map_or(0, |b| b.1),
                    mods.iter()
                        .find(|b| b.0 == cid)
                        .map_or_else(Default::default, |b| b.1),
                ) {
                    saved_ids.push((cid, before));
                }
            }
        }

        for (cid, (old_level, old_exp)) in saved_ids {
            self.client_exp_changed(cid, old_level, old_exp).await;
            self.process_evolve_exp(cid, Some(npc)).await;
            self.pay_leadership_mentor(cid);
            self.flush_client_events(cid);
            self.client_save_character_data(cid).await;
        }
        for cid in paid_ids {
            Box::pin(self.kill_exp_hook(cid, consider as u8)).await;
        }
    }

    pub async fn world_handle_group_message(&mut self, op: u16, d: &[u8]) {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));

        match op {
            OP_GROUP_ID_REPLY => {
                if let Some(r) = pod::read::<ServerGroupIDReply_Struct>(d) {
                    self.groups.cur_groupid = r.start;
                    self.groups.last_groupid = r.end;
                }
            }
            OP_GROUP_LEAVE => {
                let Some(gl) = pod::read::<ServerGroupLeave_Struct>(d) else {
                    return;
                };
                if gl.zoneid == zid && gl.instance_id == inst {
                    return;
                }
                let member_name = String::from_utf8_lossy(&cstr(&gl.member_name)).to_string();
                self.group_log.note(gl.gid, 0, &member_name);
                // Group::DelMemberOOZ: the name, the marks of a small group, the mentoree
                let removed = self
                    .groups
                    .get_group_mut(gl.gid)
                    .and_then(|g| g.remove_member(&member_name))
                    .is_some();
                if removed {
                    self.group_check_small(gl.gid).await;
                    self.group_clear_mentor_of(gl.gid, &member_name).await;
                }
                for c in self.entity.clients.values_mut() {
                    let cname = String::from_utf8_lossy(&c.name).to_string();
                    if let Some(group) = self.groups.get_group(gl.gid) {
                        if group.has_member(&cname) {
                            send_group_leave_packet(c, &member_name);
                        }
                    }
                }
                // EntityList::SendGroupLeave: a leader who is looking for players lists the group again
                let leader = self
                    .groups
                    .get_group(gl.gid)
                    .and_then(|g| self.entity.by_name(g.leader_name.as_bytes()));
                if let Some(leader) = leader {
                    self.update_lfp(leader).await;
                }
                self.refresh_lead_bonuses();
            }
            OP_GROUP_JOIN => {
                let Some(gj) = pod::read::<ServerGroupJoin_Struct>(d) else {
                    return;
                };
                if gj.zoneid == zid && gj.instance_id == inst {
                    return;
                }
                let member_name = String::from_utf8_lossy(&cstr(&gj.member_name)).to_string();
                self.group_log.note(gj.gid, 0, &member_name);
                if self.groups.get_group(gj.gid).is_some() {
                    // Database::GetCharacterID; a merc or a bot has no character
                    let row = self
                        .db
                        .raw(&format!(
                            "SELECT id FROM {} WHERE name = '{}'",
                            self.db.t("character_data"),
                            escape(&member_name)
                        ))
                        .await;
                    let cid = row
                        .first()
                        .and_then(|r| r.first()?.as_deref())
                        .and_then(|v| std::str::from_utf8(v).ok()?.parse().ok())
                        .unwrap_or(0);
                    if let Some(group) = self.groups.get_group_mut(gj.gid) {
                        group.add_member(member_name.clone(), cid, false);
                    }
                }
                for c in self.entity.clients.values_mut() {
                    let cname = String::from_utf8_lossy(&c.name).to_string();
                    if let Some(group) = self.groups.get_group(gj.gid) {
                        if group.has_member(&cname) {
                            send_group_join_packet(c, &member_name, group.leader_aas);
                        }
                    }
                }
                self.refresh_lead_bonuses();
            }
            OP_FORCE_GROUP_UPDATE => {
                let Some(fgu) = pod::read::<ServerForceGroupUpdate_Struct>(d) else {
                    return;
                };
                if fgu.orig_zone_id == zid && fgu.instance_id == inst {
                    return;
                }
                // everybody's group is read again: what was prefetched for a client that is still loading is stale
                self.group_log.note(GroupLog::ALL, 0, "");
                let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
                for id in ids {
                    self.client_connect_group(id).await;
                }
            }
            OP_OOZ_GROUP_MESSAGE => {
                if let Some(msg) = pod::read::<ServerGroupChannelMessage_Struct>(d) {
                    if msg.zoneid == zid && msg.instanceid == inst {
                        return;
                    }
                }
                self.handle_remote_ooz_group_message(d).await;
            }
            OP_DISBAND_GROUP => {
                let Some(dg) = pod::read::<ServerDisbandGroup_Struct>(d) else {
                    return;
                };
                if dg.zoneid == zid && dg.instance_id == inst {
                    return;
                }
                self.group_log.note(dg.groupid, 0, "");
                self.disband_group(dg.groupid, false).await;
            }
            OP_SERVER_GROUP_INVITE => {
                let Some(gi) = pod::read::<ServerGroupInvite_Struct>(d) else {
                    return;
                };
                let invitee_name = cstr(&gi.invitee_name);
                if let Some(invitee_id) = self.entity.by_name(&invitee_name)
                    && self.merc_only_or_no_group(invitee_id)
                    && self.raid_of_client(invitee_id).is_none()
                {
                    let gg = GroupGeneric_Struct {
                        name1: gi.invitee_name,
                        name2: gi.inviter_name,
                    };
                    let inviter = String::from_utf8_lossy(&cstr(&gi.inviter_name)).to_string();
                    if let Some(invitee) = self.cl(invitee_id) {
                        invitee.pending_group_invite = Some(inviter);
                        invitee.queue(OP_GroupInvite, to_vec(&gg));
                    }
                }
            }
            OP_SERVER_GROUP_FOLLOW => {
                let Some(gf) = pod::read::<ServerGroupFollow_Struct>(d) else {
                    return;
                };
                let inviter_name = String::from_utf8_lossy(&cstr(&gf.gf.name1)).to_string();
                let invitee_name = String::from_utf8_lossy(&cstr(&gf.gf.name2)).to_string();
                if let Some(inviter_id) = self.entity.by_name(inviter_name.as_bytes()) {
                    let gid = if let Some(g) = self.groups.get_group_by_client_name(&inviter_name) {
                        g.id
                    } else {
                        let new_id = self.groups.next_group_id(&mut self.world);
                        let mut g = Group::new(new_id, inviter_name.clone());
                        let inviter_char_id = self.cl(inviter_id).map_or(0, |c| c.character_id);
                        g.add_member(inviter_name.clone(), inviter_char_id, false);
                        self.groups.groups.insert(new_id, g);
                        self.q_add_member(new_id, &inviter_name, inviter_char_id)
                            .await;
                        self.q_set_leader(new_id, &inviter_name).await;
                        if let Some(inviter) = self.cl(inviter_id) {
                            send_group_create_packet(inviter);
                            send_group_leader_change(inviter, &inviter_name);
                            send_group_acknowledge(inviter);
                        }
                        new_id
                    };
                    if let Some(inviter) = self.cl(inviter_id) {
                        inviter.queue(OP_GroupFollow, to_vec(&gf.gf));
                    }
                    // worldserver.cpp:1149: a full group takes nobody
                    if !self
                        .groups
                        .get_group_mut(gid)
                        .is_some_and(|g| g.add_member(invitee_name.clone(), gf.character_id, false))
                    {
                        return;
                    }
                    self.q_add_member(gid, &invitee_name, gf.character_id).await;
                    // Group::AddMember (groups.cpp:283): the join packet to every member here
                    if let Some(group) = self.groups.get_group(gid).cloned() {
                        for m in &group.members {
                            if !m.name.eq_ignore_ascii_case(&invitee_name)
                                && let Some(mid) = self.entity.by_name(m.name.as_bytes())
                                && let Some(c) = self.cl(mid)
                            {
                                send_group_join_packet(c, &invitee_name, group.leader_aas);
                            }
                        }
                    }
                    self.update_lfp(inviter_id).await;

                    let mut sj: ServerGroupJoin_Struct = pod::zeroed();
                    sj.zoneid = zid;
                    sj.instance_id = inst;
                    sj.gid = gid;
                    strcpy(&mut sj.member_name, invitee_name.as_bytes());
                    self.world.send(OP_GROUP_JOIN, pod::bytes(&sj));

                    // the invitee's zone reads the rows on the ack (worldserver.cpp:1219): they are written first
                    let _ = self.writer.flush_at(GROUP_KEY, "group_ack").await;
                    let mut ack: ServerGroupFollowAck_Struct = pod::zeroed();
                    strcpy(&mut ack.name, invitee_name.as_bytes());
                    self.world
                        .send(OP_SERVER_GROUP_FOLLOW_ACK, pod::bytes(&ack));
                }
            }
            OP_SERVER_GROUP_FOLLOW_ACK => {
                let Some(ack) = pod::read::<ServerGroupFollowAck_Struct>(d) else {
                    return;
                };
                let invitee_name = String::from_utf8_lossy(&cstr(&ack.name)).to_string();
                if let Some(invitee_id) = self.entity.by_name(invitee_name.as_bytes()) {
                    self.client_connect_group(invitee_id).await;
                    // the merc joins its owner's new group (worldserver.cpp:1219)
                    if let Some(m) = self.get_merc(invitee_id) {
                        self.merc_join_client_group(m).await;
                    }
                }
            }
            OP_SERVER_GROUP_CANCEL_INVITE => {
                let Some(gc) = pod::read::<GroupCancel_Struct>(d) else {
                    return;
                };
                let inviter_name = cstr(&gc.name1);
                if let Some(inviter_id) = self.entity.by_name(&inviter_name) {
                    if let Some(inviter) = self.cl(inviter_id) {
                        inviter.queue(OP_GroupCancelInvite, to_vec(&gc));
                    }
                }
            }
            _ => log!(Info, "Unhandled group servertalk message [{op:#06x}]"),
        }
    }
}
/// The key group table writes queue under: one queue, so the rows change in the order the C++ made them.
pub(crate) const GROUP_KEY: u32 = 0x4000_0000;

impl Server {
    async fn q_add_member(&self, gid: u32, name: &str, char_id: u32) {
        self.group_log.note(gid, char_id, name);
        let name = name.to_string();
        self.writer
            .submit(GROUP_KEY, move |db| {
                let name = name.clone();
                async move { db_add_member(&db, gid, &name, char_id).await }
            })
            .await;
    }

    /// `Group::RemoveFromGroup(Mob*)` of a bot or a merc
    async fn q_remove_npc_member(&self, bot_id: u32, merc_id: u32) {
        self.group_log.note(0, 0, "");
        self.writer
            .submit(GROUP_KEY, move |db| async move {
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<GroupId>()
                        .delete_where(
                            &mut c,
                            &format!(
                                "`character_id` = 0 AND `bot_id` = {bot_id} AND `merc_id` = {merc_id}"
                            ),
                        )
                        .await
                }
                .await;
                ok(r, "GroupRemoveNpcMember");
            })
            .await;
    }

    async fn q_remove_member(&self, char_id: u32, name: &str) {
        self.group_log.note(0, char_id, name);
        let name = name.to_string();
        self.writer
            .submit(GROUP_KEY, move |db| {
                let name = name.clone();
                async move { db_remove_member(&db, char_id, &name).await }
            })
            .await;
    }

    async fn q_clear_group(&self, gid: u32) {
        self.group_log.note(gid, 0, "");
        self.writer
            .submit(GROUP_KEY, move |db| async move {
                db_clear_group(&db, gid).await
            })
            .await;
    }

    /// `Group::SaveGroupLeaderAA` (`UpdateLeadershipAA`: the row must be there, the bytes get `'0'` added)
    pub(crate) async fn q_save_group_aa(&self, gid: u32, ranks: [u32; 16]) {
        self.group_log.note(gid, 0, "");
        self.writer
            .submit(GROUP_KEY, move |db| async move {
                let mut blob: Vec<u8> = ranks.iter().flat_map(|r| r.to_le_bytes()).collect();
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<GroupLeaders>()
                        .update_leadership_aa(&mut c, &mut blob, gid)
                        .await
                }
                .await;
                ok(r, "SaveGroupLeaderAA");
            })
            .await;
    }

    pub(crate) async fn q_set_leader(&self, gid: u32, leader: &str) {
        self.group_log.note(gid, 0, "");
        let leader = leader.to_string();
        self.writer
            .submit(GROUP_KEY, move |db| {
                let leader = leader.clone();
                async move { db_set_leader(&db, gid, &leader).await }
            })
            .await;
    }
}

#[cfg(test)]
mod invite_tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::{Server, itest};

    /// Group chat in the zone goes out in the speaker's language (before: always Common Tongue), a member
    /// who hides group chat gets none, and a member who knows the language less well than the speaker may
    /// learn from it (`CheckLanguageSkillIncrease`): the speaker too, by `Skills:SelfLanguageLearning`.
    #[tokio::test(flavor = "current_thread")]
    async fn group_chat_keeps_its_language_and_teaches_it() {
        use eq_rof2::ops::{OP_ChannelMessage, OP_SimpleMessage, OP_SkillUpdate};
        // Language::DarkElvish
        const DARK_ELVISH: u8 = 4;
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for (name, skill) in [("Speaker", 60u8), ("Pupil", 30), ("Deaf", 30)] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.character_id = ids.len() as u32 + 1;
            c.max_hp = 100;
            c.set_combat_hp(100);
            c.pp.languages[usize::from(DARK_ELVISH)] = skill;
            c.pp.languages[0] = 100;
            c.data_loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let (speaker, pupil, deaf) = (ids[0], ids[1], ids[2]);
        s.cl(deaf).unwrap().filters[FILTER_GROUP_CHAT] = crate::live_opcodes::HIDE;
        let mut g = Group::new(1, "Speaker".into());
        for (i, n) in ["Speaker", "Pupil", "Deaf"].iter().enumerate() {
            g.members.push(GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        // (language, skill in the language) of the group message a client got, and its skill updates
        type Heard = (Vec<(u32, u32)>, Vec<(u32, u32)>, usize);
        let heard = |s: &mut Server, who: u16| -> Heard {
            let le =
                |d: &[u8], at: usize| u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
            let out = std::mem::take(&mut s.cl(who).unwrap().outbox);
            (
                out.iter()
                    .filter(|(op, _)| *op == OP_ChannelMessage)
                    .map(|(_, d)| (le(d, 128), le(d, 144)))
                    .collect(),
                out.iter()
                    .filter(|(op, _)| *op == OP_SkillUpdate)
                    .map(|(_, d)| (le(d, 0), le(d, 4)))
                    .collect(),
                out.iter()
                    .filter(|(op, d)| *op == OP_SimpleMessage && le(d, 0) == 449)
                    .count(),
            )
        };
        let skill =
            |s: &Server, who: u16| s.entity.clients[&who].pp.languages[usize::from(DARK_ELVISH)];

        // no chance at all: the message, in Dark Elvish at the lower of the two skills, and nothing learned
        s.rules.set("Character:SkillUpModifier", "0");
        s.send_group_chat(speaker, DARK_ELVISH, 60, b"mae govannen")
            .await;
        assert_eq!(heard(&mut s, speaker), (vec![(4, 60)], vec![], 0));
        assert_eq!(heard(&mut s, pupil), (vec![(4, 30)], vec![], 0));
        assert_eq!(
            heard(&mut s, deaf),
            (vec![], vec![], 0),
            "group chat hidden"
        );

        // a certain chance: the pupil and the speaker learn, the member who hides group chat does not
        s.rules.set("Character:SkillUpModifier", "100000");
        s.send_group_chat(speaker, DARK_ELVISH, 60, b"mae govannen")
            .await;
        assert_eq!(heard(&mut s, pupil), (vec![(4, 30)], vec![(104, 31)], 1));
        assert_eq!(heard(&mut s, speaker), (vec![(4, 60)], vec![(104, 61)], 1));
        assert_eq!(
            (skill(&s, pupil), skill(&s, speaker), skill(&s, deaf)),
            (31, 61, 30)
        );

        // without the rule the speaker's own words teach the speaker nothing
        s.rules.set("Skills:SelfLanguageLearning", "false");
        s.send_group_chat(speaker, DARK_ELVISH, 61, b"mae govannen")
            .await;
        assert_eq!((skill(&s, pupil), skill(&s, speaker)), (32, 61));

        // a listener who knows the language better than the speaker learns nothing, nor do the dead
        s.cl(pupil).unwrap().pp.languages[usize::from(DARK_ELVISH)] = 90;
        s.send_group_chat(speaker, DARK_ELVISH, 61, b"mae govannen")
            .await;
        assert_eq!(skill(&s, pupil), 90);
        s.cl(pupil).unwrap().pp.languages[usize::from(DARK_ELVISH)] = 10;
        s.cl(pupil).unwrap().combat.dead = true;
        s.send_group_chat(speaker, DARK_ELVISH, 61, b"mae govannen")
            .await;
        assert_eq!(skill(&s, pupil), 10);

        // a group message from another zone arrives in Common Tongue
        s.cl(pupil).unwrap().combat.dead = false;
        heard(&mut s, pupil);
        let mut m: ServerGroupChannelMessage_Struct = pod::zeroed();
        (m.zoneid, m.groupid) = (99, 1);
        strcpy(&mut m.from, b"Faraway");
        let mut d = to_vec(&m);
        d.extend_from_slice(b"hail\0");
        s.handle_remote_ooz_group_message(&d).await;
        assert_eq!(heard(&mut s, pupil).0, [(0, 100)]);
    }

    /// `/group` with no group says nothing: `ChatChannel_Group` (client.cpp:1359) only calls `GroupMessage` for a client
    /// that has a group (the Rust zone told the speaker "You are not in a group.").
    #[tokio::test(flavor = "current_thread")]
    async fn group_chat_of_a_client_with_no_group_is_silent() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        let id = add(&mut s, b"Loner");
        s.send_group_chat(id, 0, 100, b"anybody?").await;
        assert!(s.cl(id).unwrap().outbox.is_empty());
    }

    fn add(s: &mut Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.to_vec();
        c.level = 10;
        s.entity.add_client(c)
    }

    fn packet(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut g: GroupGeneric_Struct = pod::zeroed();
        strcpy(&mut g.name1, a);
        strcpy(&mut g.name2, b);
        pod::bytes(&g).to_vec()
    }

    /// `Handle_OP_GroupMakeLeader` (client_packet.cpp:7519) takes only a member whose client is in this zone.
    #[tokio::test]
    async fn leadership_is_not_given_to_a_member_in_another_zone() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let _third = add(&mut s, b"Third");
        let mut g = Group::new(7, "Host".into());
        for (i, name) in ["Host", "Third", "Faraway"].into_iter().enumerate() {
            g.add_member(name.into(), i as u32 + 1, false);
        }
        s.groups.groups.insert(7, g);
        for (name, leader) in [("Faraway", "Host"), ("Third", "Third")] {
            let mut d = GROUP_ACT_MAKE_LEADER.to_le_bytes().to_vec();
            d.extend_from_slice(name.as_bytes());
            d.resize(68, 0);
            s.handle_group_update(host, &d).await;
            assert_eq!(s.groups.get_group(7).unwrap().leader_name, leader);
        }
    }

    /// `ServerOP_GroupFollow` (worldserver.cpp:1149) adds the member with `Group::AddMember`, which sends the join
    /// packet to every member in the zone (groups.cpp:283). Before, only the inviter heard of a member in another zone.
    #[tokio::test]
    async fn an_accept_from_another_zone_reaches_every_member_here() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let third = add(&mut s, b"Third");
        let mut g = Group::new(7, "Host".into());
        g.add_member("Host".into(), 1, false);
        g.add_member("Third".into(), 3, false);
        s.groups.groups.insert(7, g);
        let mut sgf: ServerGroupFollow_Struct = pod::zeroed();
        sgf.character_id = 2;
        strcpy(&mut sgf.gf.name1, b"Host");
        strcpy(&mut sgf.gf.name2, b"Faraway");
        s.world_handle_group_message(OP_SERVER_GROUP_FOLLOW, pod::bytes(&sgf))
            .await;
        assert_eq!(queued(&s, third, OP_GroupUpdate), 1);
        assert_eq!(queued(&s, host, OP_GroupUpdate), 1);
    }

    /// `Handle_OP_GroupFollow2` (client_packet.cpp:7390): accepting an invite ends your own Looking For Players.
    /// Before, the listing stayed and searches still found you.
    #[tokio::test]
    async fn accepting_an_invite_ends_looking_for_players() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let _host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        let c = s.entity.clients.get_mut(&guest).unwrap();
        c.lfp = true;
        c.pending_group_invite = Some("Host".into());
        s.handle_group_follow(guest, &packet(b"Host", b"Guest"))
            .await;
        assert!(!s.entity.clients[&guest].lfp);
    }

    /// F-GRP-1: OP_GroupFollow joins only the player whose invite is open.
    #[tokio::test]
    async fn group_follow_needs_an_open_invite() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        // never invited: nothing happens, not even a group for the host
        s.handle_group_follow(guest, &packet(b"Host", b"Guest"))
            .await;
        assert!(s.groups.get_group_by_client_name("Host").is_none());
        assert!(s.groups.get_group_by_client_name("Guest").is_none());
        // invited by someone else: the same
        s.entity
            .clients
            .get_mut(&guest)
            .unwrap()
            .pending_group_invite = Some("Other".into());
        s.handle_group_follow(guest, &packet(b"Host", b"Guest"))
            .await;
        assert!(s.groups.get_group_by_client_name("Guest").is_none());
        // invited by the host: it works once
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert_eq!(
            s.entity.clients[&guest].pending_group_invite.as_deref(),
            Some("Host")
        );
        s.handle_group_follow(guest, &packet(b"Host", b"Guest"))
            .await;
        assert_eq!(
            s.groups
                .get_group_by_client_name("Guest")
                .map(|g| g.count()),
            Some(2)
        );
        assert!(s.entity.clients[&guest].pending_group_invite.is_none());
        // Client::SendGroupCreatePacket: the host, leader of the new group, got its create
        // packet. Before, none
        let create = s.entity.clients[&host]
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_GroupUpdateB)
            .map(|(_, d)| d.clone())
            .expect("the create packet");
        assert_eq!(create.len(), 32 + 4);
        assert_eq!(&create[13..18], b"Host\0");
    }

    /// How many packets of `op` a client has queued.
    fn queued(s: &Server, id: u16, op: EmuOp) -> usize {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    /// Client::GroupFollow (client.cpp:5052) and Group::AddMember (groups.cpp:288): the joining client gets no join
    /// packet about itself and the inviter gets one; `RefreshGroupFromDB` (client.cpp:5210, 5225) sends both of them
    /// the group (OP_GroupUpdate in the emu struct, OP_GroupUpdateB on the wire) and OP_SetGroupTarget; and no
    /// OP_GroupLeadershipAAUpdate-only update goes out (SendLeadershipAAUpdate is not on the join path). A third member
    /// reaches the second member with its join packet only. Before, every member got the full group again and
    /// nobody an OP_SetGroupTarget.
    #[tokio::test]
    async fn a_join_sends_what_add_member_and_the_group_refresh_send() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let (a, b, c) = (
            add(&mut s, b"Aaa"),
            add(&mut s, b"Bbb"),
            add(&mut s, b"Ccc"),
        );
        s.handle_group_invite(a, eq_rof2::EmuOp(0), &packet(b"Bbb", b"Aaa"))
            .await;
        s.handle_group_follow(b, &packet(b"Aaa", b"Bbb")).await;
        // the inviter: the create packet (UpdateB), the join of Bbb, the refresh; the joiner: the refresh
        assert_eq!(queued(&s, a, OP_SetGroupTarget), 1);
        assert_eq!(queued(&s, b, OP_SetGroupTarget), 1);
        assert_eq!(queued(&s, a, OP_GroupUpdate), 2, "join of Bbb + refresh");
        assert_eq!(queued(&s, b, OP_GroupUpdate), 1, "the refresh only");
        s.handle_group_invite(a, eq_rof2::EmuOp(0), &packet(b"Ccc", b"Aaa"))
            .await;
        s.handle_group_follow(c, &packet(b"Aaa", b"Ccc")).await;
        // the member that was there and did not invite: the join packet, no refresh, no SetGroupTarget
        assert_eq!(queued(&s, b, OP_SetGroupTarget), 1);
        assert_eq!(queued(&s, b, OP_GroupUpdate), 2, "the join of Ccc");
        assert_eq!(queued(&s, a, OP_SetGroupTarget), 2);
        assert_eq!(queued(&s, c, OP_SetGroupTarget), 1);
    }

    /// Handle_OP_GroupDisband (client_packet.cpp:7195-7371): the target (or `name2`) that is not in our group is us.
    /// A group of three, A (leader), B, C, and what A's Disband does with each target; and what B's does.
    #[tokio::test]
    async fn disband_falls_back_to_the_player_when_the_target_is_not_in_the_group() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        enum T {
            None,
            Npc,
            Corpse,
            Own,
            Member(&'static str),
        }
        // (who presses it, its target, who is left in the group, None when the group is gone)
        type Case<'a> = (&'a [u8], T, Option<&'a [&'a str]>);
        let cases: [Case; 9] = [
            // the leader with a target that is no member: it is the leader that leaves, and the group goes with it
            (b"Aaa", T::Npc, None),
            (b"Aaa", T::Own, None),
            // a corpse has no group: it is the player too
            (b"Aaa", T::Corpse, None),
            (b"Aaa", T::None, None),
            (b"Aaa", T::Member("Bbb"), Some(&["Aaa", "Ccc"])),
            // a member can only remove itself
            (b"Bbb", T::None, Some(&["Aaa", "Ccc"])),
            (b"Bbb", T::Npc, Some(&["Aaa", "Ccc"])),
            (b"Bbb", T::Corpse, Some(&["Aaa", "Ccc"])),
            (b"Bbb", T::Member("Ccc"), Some(&["Aaa", "Ccc"])),
        ];
        for (n, (who, target, left)) in cases.into_iter().enumerate() {
            let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
            let ids = [
                add(&mut s, b"Aaa"),
                add(&mut s, b"Bbb"),
                add(&mut s, b"Ccc"),
            ];
            let mut g = Group::new(9, "Aaa".into());
            for (i, name) in ["Aaa", "Bbb", "Ccc"].into_iter().enumerate() {
                g.add_member(name.into(), i as u32 + 1, false);
            }
            s.groups.groups.insert(9, g);
            let npc = s.add_npc(Npc::new(
                Arc::new(NpcType {
                    name: "a_rodent".into(),
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            ));
            let corpse = 4000;
            s.entity.corpses.insert(
                corpse,
                crate::death::Corpse {
                    position: [0.0; 4],
                    spawn: pod::zeroed(),
                    decay: crate::timer::Timer::new(60_000),
                    loot: crate::corpse::CorpseLoot::empty(10, 0),
                    player: None,
                },
            );
            let me = ids[usize::from(who != b"Aaa")];
            let target = match target {
                T::None => None,
                T::Npc => Some(npc),
                T::Corpse => Some(corpse),
                T::Own => Some(me),
                T::Member(m) => {
                    Some(ids[["Aaa", "Bbb", "Ccc"].iter().position(|x| *x == m).unwrap()])
                }
            };
            s.entity.clients.get_mut(&me).unwrap().combat.target = target;
            s.handle_group_disband(me, &packet(b"", who)).await;
            let now: Option<Vec<String>> = s
                .groups
                .get_group(9)
                .map(|g| g.members.iter().map(|m| m.name.clone()).collect());
            let want = left.map(|l| l.iter().map(|x| x.to_string()).collect::<Vec<_>>());
            assert_eq!(now, want, "case {n}");
        }
    }

    /// Handle_OP_GroupDisband in a raid (client_packet.cpp:7207-7253): the player leaves its raid group for none, the raid stays
    /// whole; a raid group leader hands the group over and disbands its target (a client or a bot, else nobody) or, with no
    /// target, the mob `name2` names (itself, as the client sends it).
    #[tokio::test]
    async fn a_raid_members_disband_moves_it_out_of_its_raid_group() {
        use crate::raids::{MAX_RAID_GROUPS, Raid, RaidMember};
        enum T {
            None,
            Own,
            Other(&'static str),
            Name(&'static str),
            Npc,
        }
        // (who presses it, its target, group of each of Aaa Bbb Ccc Ddd Eee after, the group leaders after)
        let g = RAID_GROUPLESS;
        #[allow(clippy::type_complexity)]
        let cases: [(&[u8], T, [u32; 5], [&str; 2]); 8] = [
            // a member: it alone leaves; a group leader's group keeps its leader
            (b"Bbb", T::None, [0, g, 0, 1, 1], ["Aaa", "Ddd"]),
            (b"Bbb", T::Other("Ccc"), [0, g, 0, 1, 1], ["Aaa", "Ddd"]),
            // the raid leader who leads no group is a member as any other
            (b"Eee", T::None, [0, 0, 0, 1, g], ["Aaa", "Ddd"]),
            // a raid group leader (and the raid's): with no target or itself it is the one that leaves, the first other member
            // of its group takes the group over
            (b"Aaa", T::None, [g, 0, 0, 1, 1], ["Bbb", "Ddd"]),
            (b"Aaa", T::Own, [g, 0, 0, 1, 1], ["Bbb", "Ddd"]),
            // a group leader disbands the member it targets, and no NPC
            (b"Ddd", T::Other("Eee"), [0, 0, 0, 1, g], ["Aaa", "Ddd"]),
            (b"Aaa", T::Npc, [0, 0, 0, 1, 1], ["Aaa", "Ddd"]),
            // no target: the mob the packet's name2 names
            (b"Ddd", T::Name("Eee"), [0, 0, 0, 1, g], ["Aaa", "Ddd"]),
        ];
        for (n, (who, target, groups, leaders)) in cases.into_iter().enumerate() {
            let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
            let names = ["Aaa", "Bbb", "Ccc", "Ddd", "Eee"];
            let ids: Vec<u16> = names.iter().map(|n| add(&mut s, n.as_bytes())).collect();
            let mut r = Raid::new(3, "Aaa");
            for (i, name) in names.iter().enumerate() {
                r.members.push(RaidMember {
                    name: (*name).into(),
                    group: u32::from(i >= 3),
                    is_group_leader: matches!(*name, "Aaa" | "Ddd"),
                    is_raid_leader: *name == "Aaa",
                    ..Default::default()
                });
            }
            s.raids.raids.insert(3, r);
            let npc = s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(crate::npc_types::NpcType::default()),
                0,
                [0.0; 4],
                None,
            ));
            let pos = |name: &[u8]| names.iter().position(|x| x.as_bytes() == name).unwrap();
            let me = ids[pos(who)];
            let name2: &[u8] = match &target {
                T::Name(m) => m.as_bytes(),
                _ => who,
            };
            let target = match target {
                T::None => None,
                T::Own => Some(me),
                T::Other(m) => Some(ids[pos(m.as_bytes())]),
                T::Name(_) => None,
                T::Npc => Some(npc),
            };
            s.entity.clients.get_mut(&me).unwrap().combat.target = target;
            s.handle_group_disband(me, &packet(b"", name2)).await;
            let r = &s.raids.raids[&3];
            let got: Vec<u32> = names.iter().map(|n| r.member(n).unwrap().group).collect();
            assert_eq!(got, groups, "case {n}: the raid groups");
            let leading: Vec<&str> = r
                .members
                .iter()
                .filter(|m| m.is_group_leader && m.group < MAX_RAID_GROUPS)
                .map(|m| m.name.as_str())
                .collect();
            assert_eq!(leading, leaders, "case {n}: the group leaders");
            assert_eq!(r.members.len(), 5, "case {n}: the raid stays whole");
            assert!(s.raids.raids[&3].member("Aaa").unwrap().is_raid_leader);
        }
    }

    /// `Handle_OP_GroupDisband` in a raid (client_packet.cpp:7230-7249) sends, in order: `SetGroupLeader(name, false)`,
    /// `SetGroupLeader(new)` (a world `RaidGroupLeader` each), `MoveMember` (`SendRaidMoveAll`, a world `RaidChangeGroup` for
    /// the moved name only), `GroupUpdate(group)` (a world `UpdateGroup`) and last the member's own group disband. The
    /// new leader gets its group update and no rebuild of its raid window; nobody gets the HP of `RaidCommandMoveGroup`.
    #[tokio::test]
    async fn a_raid_disband_sends_the_packets_of_the_disband_and_no_move_group_extras() {
        use crate::raids::{
            OP_RAID_CHANGE_GROUP, OP_RAID_GROUP_LEADER, OP_UPDATE_GROUP, Raid, RaidMember,
        };
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let names = ["Aaa", "Bbb", "Ccc"];
        let ids: Vec<u16> = names.iter().map(|n| add(&mut s, n.as_bytes())).collect();
        let mut r = Raid::new(3, "Aaa");
        for name in names {
            r.members.push(RaidMember {
                name: name.into(),
                group: 2,
                is_group_leader: name == "Aaa",
                is_raid_leader: name == "Aaa",
                ..Default::default()
            });
        }
        s.raids.raids.insert(3, r);
        for id in &ids {
            s.entity.clients.get_mut(id).unwrap().outbox.clear();
        }
        while rx.try_recv().is_ok() {}
        s.handle_group_disband(ids[0], &packet(b"", b"Aaa")).await;
        let ops = |id: u16| -> Vec<EmuOp> {
            s.entity.clients[&id]
                .outbox
                .iter()
                .map(|(o, _)| *o)
                .collect()
        };
        // the new leader: the raid-wide remove, add and make-leader of `SendRaidMoveAll`, then its group update and its
        // leadership abilities (raids.cpp:1449-1453); no rebuild of its raid window
        let bbb = ops(ids[1]);
        assert_eq!(
            bbb,
            [
                OP_RaidUpdate,
                OP_RaidUpdate,
                OP_RaidUpdate,
                OP_GroupUpdate,
                OP_RaidUpdate
            ],
            "{bbb:?}"
        );
        let abilities = &s.entity.clients[&ids[1]].outbox[4].1;
        assert_eq!(
            u32::from_le_bytes(abilities[..4].try_into().unwrap()),
            crate::raids::RAID_SET_LEADER_ABILITIES
        );
        // the moved client: its group disband is the last of its packets, after the raid's
        let aaa = ops(ids[0]);
        assert_eq!(aaa.last(), Some(&OP_GroupUpdate), "{aaa:?}");
        assert_eq!(aaa.iter().filter(|o| **o == OP_GroupUpdate).count(), 1);
        assert!(aaa.contains(&OP_RaidUpdate));
        assert!(!aaa.contains(&OP_MobHealth), "no HP packets: {aaa:?}");
        // the world: two group leader changes, the move of the one name, the group update
        let world: Vec<(u16, String, u32)> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| (u16::from_le_bytes([f[9], f[10]]), f[11..].to_vec()))
            .filter(|(op, _)| {
                [OP_RAID_GROUP_LEADER, OP_RAID_CHANGE_GROUP, OP_UPDATE_GROUP].contains(op)
            })
            .map(|(op, d)| {
                let r = pod::read::<crate::raids::ServerRaidGeneralAction_Struct>(&d).unwrap();
                (
                    op,
                    String::from_utf8_lossy(&cstr(&r.playername)).to_string(),
                    r.gid,
                )
            })
            .collect();
        let ops: Vec<u16> = world.iter().map(|(o, ..)| *o).collect();
        assert_eq!(
            ops,
            [
                OP_RAID_GROUP_LEADER,
                OP_RAID_GROUP_LEADER,
                OP_RAID_CHANGE_GROUP,
                OP_UPDATE_GROUP
            ],
            "{world:?}"
        );
        // the group is told as it is (2); the leader and move packets leave their group id 0 (raids.cpp:331-338, 353-360)
        let gids: Vec<u32> = world.iter().map(|w| w.2).collect();
        assert_eq!(gids, [0, 0, 0, 2], "{world:?}");
        assert_eq!(world[0].1, "Aaa");
        assert_eq!(world[1].1, "Bbb");
        assert_eq!(world[2].1, "Aaa");
    }

    /// Group::DelMember / DisbandGroup -> Client::LeaveGroupXTargets -> RemoveAutoXTargets (client.cpp:7725): the
    /// client that leaves gets an OP_XTargetResponse for each of its five auto slots, empty or not. Before, none.
    #[tokio::test]
    async fn leaving_a_group_clears_every_auto_xtarget_slot_on_the_wire() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let (a, b) = (add(&mut s, b"Aaa"), add(&mut s, b"Bbb"));
        s.handle_group_invite(a, eq_rof2::EmuOp(0), &packet(b"Bbb", b"Aaa"))
            .await;
        s.handle_group_follow(b, &packet(b"Aaa", b"Bbb")).await;
        let before = queued(&s, b, OP_XTargetResponse);
        s.handle_group_disband(b, &packet(b"Bbb", b"Bbb")).await;
        assert_eq!(queued(&s, b, OP_XTargetResponse) - before, 5);
        assert_eq!(queued(&s, a, OP_XTargetResponse), 5);
    }

    /// `Client::Handle_OP_GroupInvite2` (client_packet.cpp:7471): a player in a raid cannot be invited to a group:
    /// ALREADY_IN_GRP_RAID (5088) when the inviter is not in that raid. Before, a raid member (in no group) got
    /// the invite.
    #[tokio::test]
    async fn a_raid_member_cannot_be_invited_to_a_group() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        let mut r = crate::raids::Raid::new(3, "Guest");
        r.members.push(crate::raids::RaidMember {
            name: "Guest".into(),
            ..Default::default()
        });
        s.raids.raids.insert(3, r);
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert!(s.entity.clients[&guest].pending_group_invite.is_none());
        let told = s.entity.clients[&host]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == 5088u32.to_le_bytes()));
        assert!(told, "ALREADY_IN_GRP_RAID");
    }

    /// `Client::Handle_OP_GroupInvite2` has no leader check: a member who is not the leader invites, the invitee
    /// accepts and joins the group (`Client::GroupFollow` takes the inviter's group). Before, the invite was refused
    /// with a message.
    #[tokio::test]
    async fn a_member_who_is_not_the_leader_can_invite() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        let third = add(&mut s, b"Third");
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        s.handle_group_follow(guest, &packet(b"Host", b"Guest"))
            .await;
        s.handle_group_invite(guest, eq_rof2::EmuOp(0), &packet(b"Third", b"Guest"))
            .await;
        assert!(s.entity.clients[&third].pending_group_invite.is_some());
        s.handle_group_follow(third, &packet(b"Guest", b"Third"))
            .await;
        assert_eq!(
            s.groups
                .get_group_by_client_name("Third")
                .map(|g| g.count()),
            Some(3)
        );
    }

    /// `Character:GroupInvitesRequireTarget`: the invite goes to the target, whatever the packet names.
    #[tokio::test]
    async fn group_invites_require_target_rule() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        let other = add(&mut s, b"Other");
        s.rules.set("Character:GroupInvitesRequireTarget", "true");
        // no target: nothing
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert!(s.entity.clients[&guest].pending_group_invite.is_none());
        s.entity.clients.get_mut(&host).unwrap().combat.target = Some(other);
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert!(s.entity.clients[&guest].pending_group_invite.is_none());
        assert!(s.entity.clients[&other].pending_group_invite.is_some());
        // rule off: the packet's name decides
        s.rules.set("Character:GroupInvitesRequireTarget", "false");
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert!(s.entity.clients[&guest].pending_group_invite.is_some());
    }

    /// ZoneHooks::can_group_with refuses the invite: no pending invite on the invitee.
    #[tokio::test]
    async fn a_hook_can_refuse_a_group_invite() {
        struct No;
        impl crate::hooks::ZoneHooks for No {
            fn can_group_with(&self, _: &Server, _: u16, _: u16) -> Option<&'static str> {
                Some("no")
            }
        }
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        s.hooks = std::sync::Arc::new(No);
        let host = add(&mut s, b"Host");
        let guest = add(&mut s, b"Guest");
        s.handle_group_invite(host, eq_rof2::EmuOp(0), &packet(b"Guest", b"Host"))
            .await;
        assert!(s.entity.clients[&guest].pending_group_invite.is_none());
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn a_change_is_stale_only_for_what_it_names() {
        let log = GroupLog::default();
        let s0 = log.seq();
        log.note(5, 0, "Alice");
        assert!(log.touched_since(s0, 5, 0, ""), "the group");
        assert!(log.touched_since(s0, 0, 0, "alice"), "the name, any case");
        assert!(!log.touched_since(s0, 6, 9, "Bob"), "somebody else");
        assert!(!log.touched_since(s0, 0, 0, ""), "a character in no group");
        log.note(0, 9, "");
        assert!(log.touched_since(s0, 0, 9, ""), "the character id");
        log.note(GroupLog::ALL, 0, "");
        assert!(log.touched_since(s0, 6, 7, "Bob"), "everybody");
        let s1 = log.seq();
        assert!(
            !log.touched_since(s1, 5, 9, "alice"),
            "only what came after"
        );
    }

    #[test]
    fn a_log_that_forgot_the_start_says_stale() {
        let log = GroupLog::default();
        let s0 = log.seq();
        for i in 0..=GroupLog::KEPT as u32 {
            log.note(1000 + i, 0, "");
        }
        assert!(
            log.touched_since(s0, 3, 0, ""),
            "history lost: assume stale"
        );
        assert!(!log.touched_since(log.seq(), 3, 0, ""));
    }

    /// Group::DisbandGroup (zone/groups.cpp:920) names only the receiver: the other name stays empty, so the
    /// RoF2 OP_GroupDisbandYou it becomes carries no second name.
    #[test]
    fn the_disband_packet_has_no_member_name() {
        let rules = Default::default();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.name = b"Alice".to_vec();
        send_group_disband_packet(&mut c);
        let (op, d) = c.outbox.pop().unwrap();
        assert_eq!(op, OP_GroupUpdate);
        let gj: GroupJoin_Struct = pod::read(&d).unwrap();
        assert_eq!(gj.yourname[0], b'A' as i8);
        assert!(gj.membername.iter().all(|b| *b == 0));
    }
}

/// The jobs of the save queue that once took "no connection" or a failed statement for written.
#[cfg(test)]
mod save_tests {
    use std::time::Duration;

    use mysql_async::prelude::Queryable;

    use super::*;
    use crate::client::Client;
    use crate::db::Db;
    use crate::itest::{server, with_scratch};
    use crate::task_manager::TaskManager;

    const CASES: u32 = 10;

    async fn queue(s: &mut Server, case: u32) {
        match case {
            0 => s.q_add_member(1, "a", 7).await,
            1 => s.q_remove_npc_member(1, 0).await,
            2 => s.q_remove_member(7, "Zz").await,
            3 => s.q_clear_group(1).await,
            4 => s.q_save_group_aa(1, [0; 16]).await,
            5 => s.q_set_leader(1, "a").await,
            6 => s.group_add_to_group_row(1, "a", 7, 0, 0).await,
            7 => {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.character_id = 7;
                c.ptimers.start(1, 100_000, 50);
                let id = s.entity.add_client(c);
                s.queue_ptimer_save(id).await;
            }
            8 => {
                s.writer
                    .submit(7, |db| async move {
                        TaskManager::queued_delete_client_tasks(&db, 7, &[1]).await;
                    })
                    .await;
            }
            _ => {
                s.writer
                    .submit(7, |db| async move {
                        db.set_instance_safe_return(7, (1, 2), None).await;
                    })
                    .await;
            }
        }
    }

    /// With no connection to be had every one of them waits: none is taken as written.
    #[tokio::test]
    async fn queued_saves_wait_for_a_database_that_cannot_be_reached() {
        for case in 0..CASES {
            let dead = Db::connect(&crate::config::DbCfg {
                host: "127.0.0.1".into(),
                port: 1,
                user: "nobody".into(),
                name: "none".into(),
                ..Default::default()
            });
            let (mut s, _rx) = server(0, dead, vec![]);
            s.writer.set_sync(false);
            queue(&mut s, case).await;
            let done = tokio::time::timeout(Duration::from_millis(300), s.writer.hold_all()).await;
            assert!(done.is_err(), "case {case} was taken as written");
        }
    }

    async fn rows(db: &Db, table: &str) -> u32 {
        let mut c = db.conn().await.unwrap();
        c.query_first(format!("SELECT COUNT(*) FROM {}", db.t(table)))
            .await
            .unwrap()
            .unwrap()
    }

    /// A job of several statements that fails part way leaves the rows as they were.
    #[tokio::test]
    async fn a_save_that_fails_part_way_changes_nothing() {
        let tables: &[(&str, &str)] = &[
            ("group_id", ""),
            ("group_leaders", ""),
            ("timers", ""),
            ("character_tasks", ""),
            ("character_activities", ""),
        ];
        with_scratch(tables, |db| async move {
            let fail = |table: &str, when: &str| {
                let t = db.t(table);
                format!(
                    "CREATE TRIGGER {t}_fail BEFORE {when} ON {t} FOR EACH ROW SIGNAL SQLSTATE '45000'"
                )
            };
            for sql in [
                format!(
                    "INSERT INTO {} (group_id, name, character_id) VALUES (3, 'a', 7)",
                    db.t("group_id")
                ),
                format!(
                    "INSERT INTO {} (gid, leadername, mentoree) VALUES (3, 'a', '')",
                    db.t("group_leaders")
                ),
                format!(
                    "INSERT INTO {} (char_id, type, start, duration, enable) VALUES (7, 1, 1, 1, 1)",
                    db.t("timers")
                ),
                format!(
                    "INSERT INTO {} (charid, taskid, slot) VALUES (7, 1, 0)",
                    db.t("character_tasks")
                ),
                format!(
                    "INSERT INTO {} (charid, taskid, activityid) VALUES (7, 1, 0)",
                    db.t("character_activities")
                ),
                fail("group_leaders", "DELETE"),
                fail("timers", "INSERT"),
                fail("character_activities", "DELETE"),
            ] {
                db.conn().await.unwrap().query_drop(sql).await.unwrap();
            }
            db_clear_group(&db, 3).await;
            assert_eq!(rows(&db, "group_id").await, 1, "the member stays");
            let timer = eq_db_repos::tables::timers::Timers {
                char_id: 7,
                r#type: 2,
                ..Default::default()
            };
            crate::ptimer::PTimers::write_store(&db, 7, vec![1], vec![timer]).await;
            assert_eq!(rows(&db, "timers").await, 1, "the old timer stays");
            TaskManager::queued_delete_client_tasks(&db, 7, &[1]).await;
            assert_eq!(rows(&db, "character_tasks").await, 1, "the task stays");
        })
        .await;
    }
}
