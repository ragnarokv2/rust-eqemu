//! Dynamic zones and expeditions in the zone (zone/dynamic_zone.cpp, expedition_request.cpp and the DZ
//! handlers of client_packet.cpp).
//!
//! `Server::dzs` caches the dynamic zones (dz_db.rs loads them). A change is written to the database and
//! announced to the other zones with the `ServerOP_Dz*` code that fits it, with a fixed header (dz id,
//! sender zone, sender instance): they reload that dynamic zone from the database and refresh the
//! expedition windows of their clients. World has no cache of dynamic zones either; its expiry pass, expire
//! warnings and leader check run against the database (world's dz_process.rs).
//!
//! Entity ids are never held here (members are character ids), so nothing needs scrubbing.

use std::collections::HashMap;

use eq_rof2::ops::{
    OP_DzCompass, OP_DzExpeditionEndsWarning, OP_DzExpeditionInfo, OP_DzExpeditionInvite,
    OP_DzExpeditionLockoutTimers, OP_DzMemberList, OP_DzMemberListName, OP_DzMemberListStatus,
    OP_DzSetLeaderName,
};
use eq_rof2::structs::emu::{
    DynamicZoneInfo_Struct, DynamicZoneLeaderName_Struct, DynamicZoneMemberEntry_Struct,
    DynamicZoneMemberListName_Struct, ExpeditionInvite_Struct, ExpeditionLockoutTimerEntry_Struct,
};

use crate::db::Db;
use crate::dz_db::{
    DZ_TYPE_EXPEDITION, Dz, DzLoc, DzLockout, DzMember, Party, RequestMessage, status, str_id,
};
use crate::instances::unix_now;
use crate::pod::{self, strcpy, to_vec};
use crate::worldserver::chat::{RED, YELLOW};
use crate::{Server, log};

crate::pod::pod!(DynamicZoneInfo_Struct {
    client_id,
    unknown004,
    assigned,
    max_players,
    dz_name,
    leader_name
});
crate::pod::pod!(DynamicZoneLeaderName_Struct {
    client_id,
    unknown004,
    leader_name
});
crate::pod::pod!(DynamicZoneMemberEntry_Struct {
    name,
    online_status
});
crate::pod::pod!(DynamicZoneMemberListName_Struct {
    client_id,
    unknown004,
    add_name,
    name
});
crate::pod::pod!(ExpeditionInvite_Struct {
    client_id,
    unknown004,
    inviter_name,
    expedition_name,
    swapping,
    swap_name,
    padding,
    dz_zone_id,
    dz_instance_id
});
crate::pod::pod!(ExpeditionLockoutTimerEntry_Struct {
    expedition_name,
    seconds_remaining,
    event_type,
    event_name
});

/// Chat::System
pub const SYSTEM: u32 = 335;

// ServerOP_Dz*
pub const OP_DZ_ADD_REMOVE_MEMBER: u16 = 0x0450;
pub const OP_DZ_REMOVE_ALL_MEMBERS: u16 = 0x0451;
pub const OP_DZ_SET_SECONDS_REMAINING: u16 = 0x0452;
pub const OP_DZ_SET_COMPASS: u16 = 0x0454;
pub const OP_DZ_SET_SAFE_RETURN: u16 = 0x0455;
pub const OP_DZ_SET_ZONE_IN: u16 = 0x0456;
pub const OP_DZ_SWAP_MEMBERS: u16 = 0x0457;
pub const OP_DZ_GET_MEMBER_STATUSES: u16 = 0x0458;
pub const OP_DZ_UPDATE_MEMBER_STATUS: u16 = 0x0459;
pub const OP_DZ_SAVE_INVITE: u16 = 0x0466;
pub const OP_DZ_REQUEST_INVITE: u16 = 0x0467;
pub const OP_DZ_SET_SWITCH_ID: u16 = 0x045e;
pub const OP_DZ_MOVE_PC: u16 = 0x045f;
pub const OP_DZ_LOCK: u16 = 0x0460;
pub const OP_DZ_REPLAY_ON_JOIN: u16 = 0x0461;
pub const OP_DZ_LOCKOUT: u16 = 0x0462;
pub const OP_DZ_LOCKOUT_DURATION: u16 = 0x0463;
pub const OP_DZ_CHARACTER_LOCKOUT: u16 = 0x0464;
pub const OP_DZ_ADD_PLAYER: u16 = 0x0465;
pub const OP_DZ_DURATION_UPDATE: u16 = 0x0453;
pub const OP_DZ_EXPIRE_WARNING: u16 = 0x045b;
pub const OP_DZ_DELETED: u16 = 0x045d;
pub const OP_DZ_MAKE_LEADER: u16 = 0x0468;

/// a client's invitation to an expedition (Client::SetPendingDzInvite)
#[derive(Clone, Debug, Default)]
pub struct PendingDzInvite {
    pub dz_id: u32,
    pub inviter: String,
    pub swap_name: String,
}

fn text(c: &mut crate::client::Client, color: u32, id: u32, args: &[&str]) {
    let a: Vec<&[u8]> = args.iter().map(|s| s.as_bytes()).collect();
    c.message_string_args(color, id, &a);
}

/// `FormatName` (common/strings.cpp): lower case with a capital first letter, as world names a character.
fn dz_format_name(name: &str) -> String {
    let mut c = name.chars();
    // ::tolower / ::toupper are per byte (ASCII)
    c.next()
        .map(|f| f.to_ascii_uppercase().to_string() + &c.as_str().to_ascii_lowercase())
        .unwrap_or_default()
}

/// `DynamicZone::ChooseNewLeader`: the first member other than the leader that is online or in the dynamic
/// zone (`DynamicZoneMember::IsOnline`), else the first other member
fn dz_next_leader(dz: &Dz) -> Option<u32> {
    let others = || dz.members.iter().filter(|m| m.id != dz.leader.id);
    others()
        .find(|m| matches!(m.status, status::ONLINE | status::IN_DZ))
        .or_else(|| others().next())
        .map(|m| m.id)
}

/// The lockout a change gives (None: not a lockout change, a removal, or an update of an event without one)
fn dz_op_lockout(dz: &Dz, mult: f32, op: &eq_quest_lua::DzOpKind) -> Option<DzLockout> {
    use eq_quest_lua::DzOpKind::*;
    let new = |event: &str, seconds: u32| {
        let now = unix_now() as i64;
        DzLockout::create(&dz.name, event, seconds, &dz.uuid, mult, now)
    };
    match op {
        AddLockout { event, seconds } => Some(new(event, *seconds)),
        AddLockoutDuration { event, seconds, .. } => Some(new(event, (*seconds).max(0) as u32)),
        // DynamicZone::UpdateLockoutDuration: an existing lockout keeps its start and lasts `seconds`
        // (times the duration multiplier)
        UpdateLockoutDuration { event, seconds, .. } => {
            let old = dz.lockouts.iter().find(|l| l.event == *event)?;
            let seconds = (*seconds as f32 * mult) as u32;
            Some(DzLockout {
                expedition: dz.name.clone(),
                event: event.clone(),
                expire_time: old.expire_time - i64::from(old.duration) + i64::from(seconds),
                duration: seconds,
                uuid: dz.uuid.clone(),
            })
        }
        _ => None,
    }
}

/// The kinds of a lockout change in the message to the other zones (ServerDzLockout_Struct remove, members_only)
const LOCKOUT_SET: u8 = 1;
const LOCKOUT_REMOVED: u8 = 2;
const LOCKOUT_MEMBERS_ONLY: u8 = 3;

/// A change of `dz_write` as that message says it: the kind, the lockout, the seconds of a duration change
fn dz_lockout_change(
    op: &eq_quest_lua::DzOpKind,
    lockout: Option<&DzLockout>,
) -> Option<(u8, DzLockout, Option<i32>)> {
    use eq_quest_lua::DzOpKind::*;
    let kind = |members_only: bool| {
        if members_only {
            LOCKOUT_MEMBERS_ONLY
        } else {
            LOCKOUT_SET
        }
    };
    Some(match op {
        AddLockout { .. } => (LOCKOUT_SET, lockout?.clone(), None),
        AddLockoutDuration {
            seconds,
            members_only,
            ..
        } => (kind(*members_only), lockout?.clone(), Some(*seconds)),
        UpdateLockoutDuration { members_only, .. } => (kind(*members_only), lockout?.clone(), None),
        RemoveLockout(event) => {
            let l = DzLockout {
                event: event.clone(),
                ..Default::default()
            };
            (LOCKOUT_REMOVED, l, None)
        }
        _ => return None,
    })
}

/// DynamicZoneBase::HandleLockoutUpdate / HandleLockoutDuration on the expedition's own lockouts: `longer`
/// seconds (scaled) on the event's one, which is `l` when there is none; without `longer`, `l` in its place
fn dz_change_list(list: &mut Vec<DzLockout>, kind: u8, l: &DzLockout, longer: Option<i32>) {
    if kind == LOCKOUT_MEMBERS_ONLY {
        return;
    }
    if kind == LOCKOUT_REMOVED {
        list.retain(|x| !x.is_event(&l.event));
        return;
    }
    match (list.iter_mut().find(|x| x.is_event(&l.event)), longer) {
        (Some(x), Some(seconds)) => {
            // AddLockoutTime: less than nothing left ends it at its start
            let duration =
                (i64::from(x.duration) + i64::from(seconds)).clamp(0, i64::from(u32::MAX));
            x.expire_time += duration - i64::from(x.duration);
            x.duration = duration as u32;
        }
        (Some(x), None) => x.clone_from(l),
        (None, _) => list.push(l.clone()),
    }
}

/// The rows of one change (`dz`: as it was before; `zone_id`: see `Server::dz_op_zone`). None: nothing to
/// write; else the lockout written, if the change has one.
pub(crate) async fn dz_write(
    db: &Db,
    dz: &Dz,
    mult: f32,
    zone_id: u32,
    op: &eq_quest_lua::DzOpKind,
) -> Option<Option<DzLockout>> {
    use eq_quest_lua::DzOpKind::*;
    // DynamicZoneBase::GetMemberIds
    let ids: Vec<u32> = dz.members.iter().map(|m| m.id).collect();
    let lockout = dz_op_lockout(dz, mult, op);
    match op {
        // DynamicZone::AddLockout: an event lockout for the expedition and every member
        AddLockout { .. } => {
            let l = lockout.as_ref()?;
            db.dz_save_lockouts(dz.id, std::slice::from_ref(l)).await;
            db.dz_add_character_lockout(&ids, l).await;
        }
        // DynamicZone::AddLockoutDuration: `seconds` more on the event's lockout (a new one when there
        // is none), for the expedition (unless members_only) and every member
        AddLockoutDuration {
            event,
            seconds,
            members_only,
        } => {
            let fresh = lockout.as_ref()?;
            // DynamicZoneLockout::AddLockoutTime scales by the multiplier, for every row
            let seconds = (*seconds as f32 * mult) as i32;
            db.dz_add_character_lockout_duration(&ids, fresh, seconds)
                .await;
            if !members_only {
                let mut all = dz.lockouts.clone();
                dz_change_list(&mut all, LOCKOUT_SET, fresh, Some(seconds));
                if let Some(l) = all.iter().find(|l| l.is_event(event)) {
                    db.dz_save_lockouts(dz.id, std::slice::from_ref(l)).await;
                }
            }
        }
        // DynamicZone::RemoveLockout: the event's lockout of the expedition and of every member ("" is an event
        // like any other, not all of them)
        RemoveLockout(event) => {
            db.dz_remove_lockout(dz.id, event).await;
            for id in ids {
                db.dz_remove_character_lockout(id, &dz.name, event).await;
            }
        }
        // DynamicZone::UpdateLockoutDuration: nothing happens for an event without a lockout
        UpdateLockoutDuration { members_only, .. } => {
            let l = lockout.as_ref()?;
            if !members_only {
                db.dz_save_lockouts(dz.id, std::slice::from_ref(l)).await;
            }
            db.dz_add_character_lockout(&ids, l).await;
        }
        SetCompass { x, y, z, .. } => {
            let loc = DzLoc {
                zone_id,
                x: *x,
                y: *y,
                z: *z,
                heading: 0.0,
            };
            db.dz_set_compass(dz.id, &loc).await;
        }
        SetSafeReturn {
            x, y, z, heading, ..
        } => {
            let loc = DzLoc {
                zone_id,
                x: *x,
                y: *y,
                z: *z,
                heading: *heading,
            };
            db.dz_set_safe_return(dz.id, &loc).await;
        }
        SetZoneIn { x, y, z, heading } => {
            let loc = DzLoc {
                zone_id: 0,
                x: *x,
                y: *y,
                z: *z,
                heading: *heading,
            };
            db.dz_set_zone_in(dz.id, &loc, true).await;
        }
        SetLocked(v, ..) => db.dz_set_locked(dz.id, *v).await,
        SetReplayOnJoin(v) => db.dz_set_replay_on_join(dz.id, *v).await,
        SetSwitchId(v) => db.dz_set_switch_id(dz.id, *v).await,
        RemoveAllMembers => db.dz_remove_all_members(dz).await,
        SetDuration(_) | SetLootEvent { .. } => return None,
    }
    Some(lockout)
}

impl Server {
    fn dz_zone_ident(&self) -> (u32, u16) {
        self.zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16))
    }

    /// The entity id of a character that is in this zone
    pub fn dz_client_by_char(&self, char_id: u32) -> Option<u16> {
        self.entity
            .clients
            .iter()
            .find(|(_, c)| c.character_id == char_id)
            .map(|(&id, _)| id)
    }

    /// Zone boot: every live dynamic zone (DynamicZone::CacheAllFromDatabase)
    pub async fn dz_cache_all(&mut self) {
        // as AllWithInstanceNotExpired: a failed read is an empty list, and the cache is cleared
        let all = self.db.dz_load_all().await;
        log!(Info, "Loaded [{}] dynamic zone(s)", all.len());
        self.dzs = all.into_iter().map(|d| (d.id, d)).collect();
        // DynamicZone::RequestMemberStatuses: world has no dynamic zone cache to answer the bulk form
        // (ServerOP_DzGetBulkMemberStatuses), so each one asks the DynamicZone::UpdateMembers way
        let ids: Vec<u32> = self.dzs.keys().copied().collect();
        for id in ids {
            self.dz_request_member_statuses(id);
        }
    }

    /// ServerOP_DzGetMemberStatuses {dz_id, dz zone u16, dz instance u16, sender zone u32, sender instance u16}:
    /// world answers with the online status of every member.
    fn dz_request_member_statuses(&mut self, dz_id: u32) {
        let Some(d) = self.dzs.get(&dz_id) else {
            return;
        };
        let (zone, inst) = self.dz_zone_ident();
        let mut b = dz_id.to_le_bytes().to_vec();
        b.extend((d.zone_id as u16).to_le_bytes());
        b.extend((d.instance_id as u16).to_le_bytes());
        b.extend(zone.to_le_bytes());
        b.extend(inst.to_le_bytes());
        self.world.send(OP_DZ_GET_MEMBER_STATUSES, &b);
    }

    /// The expedition a character belongs to (Client::GetExpeditionID)
    pub fn dz_of_character(&self, char_id: u32) -> Option<&Dz> {
        self.dzs
            .values()
            .find(|d| d.kind == DZ_TYPE_EXPEDITION && d.has_member(char_id))
    }

    /// The dynamic zone this zone is the instance of (Zone::GetDynamicZone)
    pub fn dz_here(&self) -> Option<&Dz> {
        let z = self.zone.as_ref().filter(|z| z.instance_id != 0)?;
        self.dzs
            .values()
            .find(|d| d.zone_id == z.zone_id && d.instance_id == z.instance_id)
    }

    // ---- hooks of instance_zone.rs ----

    pub(crate) async fn dz_instance_expired(&mut self, _instance_id: u32) {
        if let Some(id) = self.dz_here().map(|d| d.id) {
            self.dz_remove_all_members(id).await;
        }
    }

    pub(crate) fn dz_has_expedition_here(&self) -> bool {
        self.dz_here().is_some_and(|d| d.kind == DZ_TYPE_EXPEDITION)
    }

    pub(crate) fn dz_safe_return_here(&self) -> Option<(u32, f32, f32, f32, f32)> {
        self.dz_here()
            .filter(|d| d.safe_return.zone_id != 0)
            .map(|d| {
                (
                    d.safe_return.zone_id,
                    d.safe_return.x,
                    d.safe_return.y,
                    d.safe_return.z,
                    d.safe_return.heading,
                )
            })
    }

    // ---- packets ----

    pub fn dz_info_packet(dz: Option<&Dz>) -> Vec<u8> {
        let mut p: DynamicZoneInfo_Struct = pod::zeroed();
        if let Some(dz) = dz {
            p.assigned = 1;
            strcpy(&mut p.dz_name, dz.name.as_bytes());
            strcpy(&mut p.leader_name, dz.leader.name.as_bytes());
            p.max_players = dz.max_players;
        }
        to_vec(&p)
    }

    /// OP_DzMemberList: {client_id u32, member_count u32, entries {name[64], status u8}}
    pub fn dz_member_list_packet(dz: Option<&Dz>) -> Vec<u8> {
        let members: &[DzMember] = dz.map_or(&[], |d| &d.members);
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend((members.len() as u32).to_le_bytes());
        for m in members {
            let mut e: DynamicZoneMemberEntry_Struct = pod::zeroed();
            strcpy(&mut e.name, m.name.as_bytes());
            e.online_status = m.status;
            b.extend(to_vec(&e));
        }
        b
    }

    /// `DynamicZone::CreateMemberStatusPacket`: the member list with the one member whose status changed
    pub fn dz_member_status_packet(name: &str, status: u8) -> Vec<u8> {
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend(1u32.to_le_bytes());
        let mut e: DynamicZoneMemberEntry_Struct = pod::zeroed();
        strcpy(&mut e.name, name.as_bytes());
        e.online_status = status;
        b.extend(to_vec(&e));
        b
    }

    fn dz_member_name_packet(name: &str, remove: bool) -> Vec<u8> {
        let mut p: DynamicZoneMemberListName_Struct = pod::zeroed();
        p.add_name = u32::from(!remove);
        strcpy(&mut p.name, name.as_bytes());
        to_vec(&p)
    }

    fn dz_leader_name_packet(dz: &Dz) -> Vec<u8> {
        let mut p: DynamicZoneLeaderName_Struct = pod::zeroed();
        strcpy(&mut p.leader_name, dz.leader.name.as_bytes());
        to_vec(&p)
    }

    fn dz_invite_packet(dz: &Dz, inviter: &str, swap: &str) -> Vec<u8> {
        let mut p: ExpeditionInvite_Struct = pod::zeroed();
        strcpy(&mut p.inviter_name, inviter.as_bytes());
        strcpy(&mut p.expedition_name, dz.name.as_bytes());
        strcpy(&mut p.swap_name, swap.as_bytes());
        p.swapping = u8::from(!swap.is_empty());
        p.dz_zone_id = dz.zone_id as u16;
        p.dz_instance_id = dz.instance_id as u16;
        to_vec(&p)
    }

    /// OP_DzExpeditionLockoutTimers of one character's lockouts (Client::SendDzLockoutTimers)
    pub fn dz_lockout_timers_packet(lockouts: &[DzLockout], now: i64) -> Vec<u8> {
        let live: Vec<&DzLockout> = lockouts.iter().filter(|l| !l.is_expired(now)).collect();
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend((live.len() as u32).to_le_bytes());
        for l in live {
            let mut e: ExpeditionLockoutTimerEntry_Struct = pod::zeroed();
            strcpy(&mut e.expedition_name, l.expedition.as_bytes());
            // the client shows minutes rounded down: 60 s are added (live does too)
            e.seconds_remaining = (l.expire_time - now).max(0) as u32 + 60;
            // DynamicZone::ReplayTimerID = -1, EventTimerID = 1 (dynamic_zone.h:49)
            e.event_type = if l.is_replay() { -1 } else { 1 };
            strcpy(&mut e.event_name, l.event.as_bytes());
            b.extend(to_vec(&e));
        }
        b
    }

    /// OP_DzCompass (Client::SendDzCompassUpdate): the compass of every dynamic zone the client
    /// belongs to whose compass is in this zone, and for one with a switch id the first door
    /// (lowest door id) here with that switch
    pub fn dz_compass_packet(&self, char_id: u32, quest: Option<[f32; 3]>) -> Vec<u8> {
        let cur = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let mut entries = vec![];
        let entry = |d: &Dz, switch_id: i32, [x, y, z]: [f32; 3]| {
            let mut e = vec![];
            e.extend((d.zone_id as u16).to_le_bytes());
            e.extend((d.instance_id as u16).to_le_bytes());
            e.extend(u32::from(d.kind).to_le_bytes());
            e.extend(switch_id.to_le_bytes());
            for v in [y, x, z] {
                e.extend(v.to_le_bytes());
            }
            e
        };
        for d in self.dzs.values().filter(|d| d.has_member(char_id)) {
            if d.compass.zone_id != 0 && d.compass.zone_id == cur {
                entries.push(entry(d, 0, [d.compass.x, d.compass.y, d.compass.z]));
            }
            if d.switch_id != 0
                && let Some(door) = self
                    .entity
                    .doors
                    .values()
                    .filter(|o| o.row.dz_switch_id == d.switch_id)
                    .min_by_key(|o| o.door_id)
            {
                let r = &door.row;
                entries.push(entry(d, d.switch_id, [r.pos_x, r.pos_y, r.pos_z]));
            }
        }
        // the compass set by `MarkSingleCompassLoc`: no dynamic zone ids
        if let Some([x, y, z]) = quest {
            let mut e = vec![0u8; 12];
            for v in [y, x, z] {
                e.extend(v.to_le_bytes());
            }
            entries.push(e);
        }
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend((entries.len() as u32).to_le_bytes());
        for e in entries {
            b.extend(e);
        }
        b
    }

    /// The expedition window of a client: info, member list, leader, compass (Client::SendDzInfo...)
    pub fn dz_send_window(&mut self, id: u16) {
        let Some(char_id) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let dz = self.dz_of_character(char_id).cloned();
        let quest = self.entity.clients.get(&id).and_then(|c| c.quest_compass);
        let compass = self.dz_compass_packet(char_id, quest);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // SendUpdatesToZoneMembers / CompleteConnect: the compass first (dynamic_zone.cpp:1229)
        c.queue(OP_DzCompass, compass);
        // only an expedition has the window (SendDynamicZoneUpdates: `if (GetExpedition())`, client.cpp:10175)
        if let Some(d) = dz.as_ref().filter(|d| d.kind == DZ_TYPE_EXPEDITION) {
            c.queue(OP_DzExpeditionInfo, Self::dz_info_packet(Some(d)));
            c.queue(OP_DzMemberList, Self::dz_member_list_packet(Some(d)));
        }
    }

    /// Client::SendDynamicZoneUpdates: everything a client who zones in needs about its
    /// expeditions: the compass and window, its member status, the lockout timers (inside its
    /// expedition's instance the expedition's event lockouts are synchronized to it first),
    /// and world asked for a pending invite.
    pub async fn dz_client_connect(&mut self, id: u16) {
        let Some(char_id) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        self.dz_set_member_status(char_id, status::ONLINE);
        self.dz_send_window(id);
        self.dz_send_lockout_timers_synced(id, true).await;
        // Client::RequestPendingDzInvite: world resends an invite saved when the character zoned
        self.world
            .send(OP_DZ_REQUEST_INVITE, &char_id.to_le_bytes());
    }

    pub async fn dz_send_lockout_timers(&mut self, id: u16) {
        self.dz_send_lockout_timers_synced(id, false).await;
    }

    async fn dz_send_lockout_timers_synced(&mut self, id: u16, sync: bool) {
        let Some(char_id) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        // read at zone entry on a task (zone_entry.rs) when nothing about dynamic zones changed since
        let mut l = match self.fresh_connect(id).map(|c| c.dz_lockouts.clone()) {
            Some(l) => l,
            None => self.db.dz_character_lockouts(char_id).await,
        };
        let now = unix_now() as i64;
        let inst = self.dz_zone_ident().1;
        let here = self
            .dz_of_character(char_id)
            .filter(|d| inst != 0 && d.instance_id == u32::from(inst))
            .cloned();
        if sync
            && let Some(dz) = here
            && sync_character_lockouts(&dz, &mut l, now)
        {
            for x in &l {
                self.db.dz_add_character_lockout(&[char_id], x).await;
            }
        }
        let p = Self::dz_lockout_timers_packet(&l, now);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_DzExpeditionLockoutTimers, p);
        }
    }

    /// `Client::SetDynamicZoneMemberStatus`: the character's status in every dynamic zone it is a member of
    /// ("in the dynamic zone" for the one this zone is the instance of), told to the other zones too
    /// (`DynamicZoneBase::SetMemberStatus`).
    pub(crate) fn dz_set_member_status(&mut self, char_id: u32, status: u8) {
        let here = self.zone.as_ref().map_or(0, |z| z.instance_id);
        let (zone, inst) = self.dz_zone_ident();
        let dzs: Vec<(u32, u32)> = self
            .dzs
            .values()
            .filter(|d| d.has_member(char_id))
            .map(|d| (d.id, d.instance_id))
            .collect();
        for (dz_id, instance) in dzs {
            // IsCurrentZoneDz
            let st = if status == status::ONLINE && here != 0 && instance == here {
                status::IN_DZ
            } else {
                status
            };
            self.dz_member_status_change(dz_id, char_id, st);
            // CreateServerMemberStatusPacket: ServerDzMemberStatus_Struct
            let mut b = dz_id.to_le_bytes().to_vec();
            b.extend(zone.to_le_bytes());
            b.extend(inst.to_le_bytes());
            b.push(st);
            b.extend(char_id.to_le_bytes());
            self.world.send(OP_DZ_UPDATE_MEMBER_STATUS, &b);
        }
    }

    /// `DynamicZoneBase::SetInternalMemberStatus`: false when nothing changed
    fn dz_set_internal_member_status(&mut self, dz_id: u32, char_id: u32, status: u8) -> bool {
        let status =
            if status == status::IN_DZ && !self.rules.b("DynamicZone:EnableInDynamicZoneStatus") {
                status::ONLINE
            } else {
                status
            };
        let Some(d) = self.dzs.get_mut(&dz_id) else {
            return false;
        };
        if d.leader.id == char_id {
            d.leader.status = status;
        }
        match d.members.iter_mut().find(|m| m.id == char_id) {
            Some(m) if m.status != status => {
                m.status = status;
                true
            }
            _ => false,
        }
    }

    /// `DynamicZone::ProcessMemberStatusChange`: an expedition's members here see the new status
    /// (`DynamicZone::SendMemberStatusToZoneMembers`).
    pub(crate) fn dz_member_status_change(&mut self, dz_id: u32, char_id: u32, status: u8) -> bool {
        if !self.dz_set_internal_member_status(dz_id, char_id, status) {
            return false;
        }
        let Some(d) = self
            .dzs
            .get(&dz_id)
            .filter(|d| d.kind == DZ_TYPE_EXPEDITION)
        else {
            return true;
        };
        let Some(m) = d.members.iter().find(|m| m.id == char_id) else {
            return true;
        };
        let packet = Self::dz_member_status_packet(&m.name, m.status);
        let members: Vec<u32> = d.members.iter().map(|m| m.id).collect();
        for m in members {
            if let Some(c) = self.dz_client_by_char(m).and_then(|id| self.cl(id)) {
                c.queue(OP_DzMemberListStatus, packet.clone());
            }
        }
        true
    }

    // ---- change announcements ----

    /// Tell the other zones a dynamic zone changed (they reload it from the database)
    pub(crate) fn dz_announce(&mut self, op: u16, dz_id: u32) {
        self.dz_announce_member(op, dz_id, (0, status::UNKNOWN));
    }

    /// `dz_announce` with the (character id, status) of the member it is about
    fn dz_announce_member(&mut self, op: u16, dz_id: u32, member: (u32, u8)) {
        self.dz_announce_with(op, dz_id, member, &[]);
    }

    fn dz_announce_with(&mut self, op: u16, dz_id: u32, member: (u32, u8), tail: &[u8]) {
        let (zone, inst) = self.dz_zone_ident();
        let mut b = dz_id.to_le_bytes().to_vec();
        b.extend(zone.to_le_bytes());
        b.extend(inst.to_le_bytes());
        b.extend(member.0.to_le_bytes());
        b.push(member.1);
        b.extend(tail);
        b.resize(b.len().max(200), 0);
        self.world.send(op, &b);
    }

    /// DynamicZone::SetLocked: in the dynamic zone's own instance, everybody is told of a lock that has a message
    fn dz_lock_message(&mut self, dz_id: u32, msg: u8, color: u32) {
        let text = match msg {
            0 => return,
            1 => {
                "Your expedition is nearing its close. You cannot bring any additional people into your expedition at this time."
            }
            _ => {
                "The trial has begun. You cannot bring any additional people into your expedition at this time."
            }
        };
        let here = self.dz_zone_ident();
        if self
            .dzs
            .get(&dz_id)
            .is_some_and(|dz| (dz.zone_id, dz.instance_id) == (here.0, u32::from(here.1)))
        {
            for c in self.entity.clients.values_mut() {
                c.message(color, text);
            }
        }
    }

    /// Reload one dynamic zone from the database into the cache and refresh the windows of everybody
    /// in this zone it concerns (its old and new members).
    pub async fn dz_reload(&mut self, dz_id: u32) {
        self.dz_reload_with(dz_id, None, false).await;
    }

    /// `keep_members`: the cached members stay, whatever the rows say by now. The cached lockouts always do
    /// (C++ m_lockouts: only a lockout change moves them), so a change whose write failed still holds here.
    async fn dz_reload_with(&mut self, dz_id: u32, member: Option<(u32, u8)>, keep_members: bool) {
        // a failed read keeps the cached dynamic zone: dropping it would take the expedition away from every member here
        // until the next message about it
        // one the zone holds stays when its instance expires, until world deletes it (C++ never rereads it)
        let read = if self.dzs.contains_key(&dz_id) {
            let row = self.db.dz_load_rows(Some(dz_id)).await;
            row.map(|mut v| v.pop())
        } else {
            self.db.dz_load_checked(dz_id).await
        };
        let Some(mut loaded) = read else {
            return;
        };
        if let (Some(new), Some(old)) = (&mut loaded, self.dzs.get(&dz_id)) {
            new.lockouts.clone_from(&old.lockouts);
            if keep_members {
                new.members.clone_from(&old.members);
            }
        }
        self.dz_apply_with(dz_id, loaded, member);
    }

    /// `ServerOP_DzDeleted` (dynamic_zone.cpp:673): world deleted the dynamic zone, so it leaves the cache and its members
    /// here are cleared silently. No database read: world drops the rows right after it sends this.
    pub(crate) fn dz_deleted(&mut self, dz_id: u32) {
        self.dz_apply(dz_id, None);
    }

    /// The cache and the windows of this zone after a dynamic zone changed: `loaded` is its new state (None = gone).
    fn dz_apply(&mut self, dz_id: u32, loaded: Option<Dz>) {
        self.dz_apply_with(dz_id, loaded, None);
    }

    /// `member`: the (character id, status) the message about the change came with
    fn dz_apply_with(&mut self, dz_id: u32, loaded: Option<Dz>, member: Option<(u32, u8)>) {
        let before = self.dzs.get(&dz_id).cloned();
        let old: Vec<u32> = before
            .as_ref()
            .map(|d| d.members.iter().map(|m| m.id).collect())
            .unwrap_or_default();
        let mut old_status: HashMap<u32, u8> = before
            .as_ref()
            .map(|d| d.members.iter().map(|m| (m.id, m.status)).collect())
            .unwrap_or_default();
        old_status.extend(member);
        match loaded {
            Some(mut d) => {
                // a link-dead client is still in the entity list, but not online
                let online_here = |id| {
                    self.dz_client_by_char(id)
                        .is_some_and(|c| !self.entity.clients[&c].is_ld())
                };
                // one first seen that is not online here: its status is world's to say
                let unseen = d
                    .members
                    .iter()
                    .any(|m| !old_status.contains_key(&m.id) && !online_here(m.id));
                for m in &mut d.members {
                    m.status = old_status.get(&m.id).copied().unwrap_or(status::UNKNOWN);
                    if online_here(m.id) {
                        m.status = status::ONLINE;
                    }
                }
                if let Some(m) = d.members.iter().find(|m| m.id == d.leader.id) {
                    d.leader.name = m.name.clone();
                }
                self.dzs.insert(dz_id, d);
                if unseen {
                    self.dz_request_member_statuses(dz_id);
                }
            }
            None => {
                self.dzs.remove(&dz_id);
            }
        }
        let after = self.dzs.get(&dz_id).cloned();
        let new: Vec<u32> = after
            .as_ref()
            .map(|d| d.members.iter().map(|m| m.id).collect())
            .unwrap_or_default();
        match (&before, &after) {
            // a dynamic zone this zone has not had: `SendUpdatesToZoneMembers`, the whole window of every member here
            (None, Some(_)) => {
                for char_id in new {
                    if let Some(cid) = self.dz_client_by_char(char_id) {
                        self.dz_send_window(cid);
                    }
                }
            }
            // gone (expired or emptied): every member is cleared, silently (`SendUpdatesToZoneMembers(true, true)`)
            (Some(b), None) => {
                // the clear info also clears the member list (dynamic_zone.cpp:1215-1218): no list is sent
                for char_id in old {
                    if let Some(cid) = self.dz_client_by_char(char_id) {
                        let compass = self.dz_compass_packet(char_id, None);
                        if let Some(c) = self.cl(cid) {
                            c.queue(OP_DzCompass, compass);
                            if b.kind == DZ_TYPE_EXPEDITION {
                                c.queue(OP_DzExpeditionInfo, Self::dz_info_packet(None));
                            }
                        }
                    }
                }
            }
            (Some(b), Some(a)) => self.dz_member_changes(b, a, &old, &new),
            (None, None) => {}
        }
    }

    /// `DynamicZone::ProcessMemberAddRemove` for each member that came or went between two states of a dynamic zone
    /// (dynamic_zone.cpp:1255): the affected client gets its compass, a window info (cleared for a removed one) and
    /// DZ_ADDED / DZ_REMOVED; when adding, every member gets the member list, when removing the others get the name
    /// to take out. A compass that changed is sent to the members (`SendCompassUpdateToZoneMembers`).
    fn dz_member_changes(&mut self, before: &Dz, after: &Dz, old: &[u32], new: &[u32]) {
        let expedition = after.kind == DZ_TYPE_EXPEDITION;
        let dz_name = after.name.clone();
        if expedition && before.leader.id != after.leader.id {
            let p = Self::dz_leader_name_packet(after);
            let always = self.rules.b("Expedition:AlwaysNotifyNewLeaderOnChange");
            for m in &after.members {
                let cid = self.dz_client_by_char(m.id);
                if let Some(c) = cid.and_then(|id| self.cl(id)) {
                    c.queue(OP_DzSetLeaderName, p.clone());
                    if always && m.id == after.leader.id {
                        c.message_string(YELLOW, str_id::DZ_LEADER_YOU);
                    }
                }
            }
        }
        // the instance zone sends a removed member out whoever removed it (dynamic_zone.cpp:743-751)
        for m in before.members.iter().filter(|m| !new.contains(&m.id)) {
            self.dz_kick_if_inside(after, m.id);
            if let Some(cid) = self.dz_client_by_char(m.id) {
                let compass = self.dz_compass_packet(m.id, None);
                let own = self
                    .cl(cid)
                    .map(|c| String::from_utf8_lossy(&c.name).to_string());
                if let Some(c) = self.cl(cid) {
                    c.queue(OP_DzCompass, compass);
                    if expedition {
                        c.queue(OP_DzExpeditionInfo, Self::dz_info_packet(None));
                        text(
                            c,
                            YELLOW,
                            str_id::DZ_REMOVED,
                            &[&own.unwrap_or_default(), &dz_name],
                        );
                    }
                }
            }
            if expedition {
                let p = Self::dz_member_name_packet(&m.name, true);
                let ids: Vec<u16> = after
                    .members
                    .iter()
                    .filter_map(|k| self.dz_client_by_char(k.id))
                    .collect();
                for k in ids {
                    if let Some(c) = self.cl(k) {
                        c.queue(OP_DzMemberListName, p.clone());
                    }
                }
            }
        }
        for m in after.members.iter().filter(|m| !old.contains(&m.id)) {
            if let Some(cid) = self.dz_client_by_char(m.id) {
                self.set_dz_removal_timer(cid, false);
                let compass = self.dz_compass_packet(m.id, None);
                let own = self
                    .cl(cid)
                    .map(|c| String::from_utf8_lossy(&c.name).to_string());
                if let Some(c) = self.cl(cid) {
                    c.queue(OP_DzCompass, compass);
                    if expedition {
                        c.queue(OP_DzExpeditionInfo, Self::dz_info_packet(Some(after)));
                        text(
                            c,
                            YELLOW,
                            str_id::DZ_ADDED,
                            &[&own.unwrap_or_default(), &dz_name],
                        );
                    }
                }
            }
            if expedition {
                let p = Self::dz_member_list_packet(Some(after));
                let ids: Vec<u16> = after
                    .members
                    .iter()
                    .filter_map(|k| self.dz_client_by_char(k.id))
                    .collect();
                for k in ids {
                    if let Some(c) = self.cl(k) {
                        c.queue(OP_DzMemberList, p.clone());
                    }
                }
            }
        }
        if before.compass != after.compass || before.switch_id != after.switch_id {
            for m in &after.members {
                if let Some(cid) = self.dz_client_by_char(m.id) {
                    let compass = self.dz_compass_packet(m.id, None);
                    if let Some(c) = self.cl(cid) {
                        c.queue(OP_DzCompass, compass);
                    }
                }
            }
        }
    }

    // ---- creating an expedition ----

    /// The raid (leader first, then by raid group) or group (leader first) of `name`, or just `name`
    /// (`ExpeditionRequest::CanRaidRequest`, `ExpeditionRequest::CanGroupRequest`)
    pub(crate) fn dz_party(&self, name: &str) -> Party {
        let min_status = self
            .rules
            .i("Expedition:MinStatusToBypassPlayerCountRequirements");
        let gm_bypass = self
            .entity
            .by_name(name.as_bytes())
            .and_then(|id| self.entity.clients.get(&id))
            .is_some_and(|c| c.get_gm() && i64::from(c.admin) >= i64::from(min_status));
        if let Some(raid) = self.raids.by_member(name) {
            let mut members: Vec<_> = raid.members.iter().collect();
            members.sort_by_key(|m| (!m.is_raid_leader, m.group));
            return Party {
                is_raid: true,
                leader: raid.leader.clone(),
                names: members.iter().map(|m| m.name.clone()).collect(),
                leader_group: None,
                gm_bypass,
            };
        }
        let Some(group) = self.groups.get_group_by_client_name(name) else {
            return Party {
                gm_bypass,
                ..Party::solo(name)
            };
        };
        // another zone's make-leader or leave does not rename the leader here
        let member = group.has_member(&group.leader_name);
        let here = member
            && self
                .entity
                .by_name(group.leader_name.as_bytes())
                .is_some_and(|id| self.entity.clients.contains_key(&id));
        let leader = if member {
            group.leader_name.clone()
        } else {
            name.to_string()
        };
        let mut names = vec![leader.clone()];
        names.extend(
            group
                .members
                .iter()
                .map(|m| m.name.clone())
                .filter(|n| !n.eq_ignore_ascii_case(&leader)),
        );
        Party {
            is_raid: false,
            leader,
            names,
            leader_group: (!here).then_some(group.id),
            gm_bypass,
        }
    }

    /// Create an expedition for the requester (DynamicZone::TryCreate): the request is validated, the
    /// instance, the row, the members and the inherited lockouts are written, the zones are told.
    /// Returns the new dynamic zone's id (0 = refused, the leader was told why).
    pub async fn dz_try_create(&mut self, requester: u16, mut dz: Dz) -> u32 {
        let Some(c) = self.entity.clients.get(&requester) else {
            return 0;
        };
        let (char_id, name) = (c.character_id, String::from_utf8_lossy(&c.name).to_string());
        let bypass = c.get_gm()
            && i64::from(c.admin)
                >= i64::from(
                    self.rules
                        .i("Expedition:MinStatusToBypassPlayerCountRequirements"),
                );
        let now = unix_now() as i64;
        let party = self.dz_party(&name);
        let req = self
            .db
            .dz_request(&dz, char_id, &name, bypass, now, party)
            .await;
        let leader_client = self.dz_client_by_char(req.leader_id);
        self.dz_tell_leader(leader_client, &req.messages);
        if !req.allowed {
            log!(Info, "[{}] request by [{name}] denied", dz.name);
            return 0;
        }
        if bypass && let Some(c) = self.cl(requester) {
            c.message(
                crate::worldserver::chat::WHITE,
                "Your GM Status allows you to bypass expedition minimum and maximum player restrictions.",
            );
        }
        dz.kind = DZ_TYPE_EXPEDITION;
        dz.leader = DzMember {
            id: req.leader_id,
            name: req.leader_name.clone(),
            status: status::ONLINE,
        };
        let id = self.db.dz_create(&mut dz, &self.rules).await;
        if id == 0 {
            if let Some(c) = self.cl(requester) {
                c.message_string(RED, str_id::DZ_PREVENT_ENTERING);
            }
            return 0;
        }
        for m in &req.members {
            self.db.dz_add_member(&dz, m.id).await;
        }
        dz.members = req.members.clone();
        let lockouts: Vec<DzLockout> = req
            .lockouts
            .iter()
            .map(|l| DzLockout {
                expedition: dz.name.clone(),
                ..l.clone()
            })
            .collect();
        self.db.dz_save_lockouts(id, &lockouts).await;
        dz.lockouts = lockouts;
        if let Some(c) = leader_client.and_then(|l| self.entity.clients.get_mut(&l)) {
            text(c, SYSTEM, str_id::DZ_AVAILABLE, &[&dz.name]);
        }
        self.dzs.insert(id, dz);
        self.dz_announce(OP_DZ_ADD_REMOVE_MEMBER, id);
        self.dz_reload(id).await;
        log!(Info, "Created new dz [{id}]");
        id
    }

    fn dz_tell_leader(&mut self, leader: Option<u16>, msgs: &[RequestMessage]) {
        let Some(c) = leader.and_then(|l| self.entity.clients.get_mut(&l)) else {
            return;
        };
        for m in msgs {
            match m {
                RequestMessage::Str(id, args) => {
                    let a: Vec<&str> = args.iter().map(String::as_str).collect();
                    text(c, RED, *id, &a);
                }
                RequestMessage::Text(t) => c.message(RED, t),
            }
        }
    }

    /// `DynamicZone::SendLeaderMessage`: the leader here (`local`), else by name through world
    fn dz_leader_message(
        &mut self,
        dz: &Dz,
        local: Option<u16>,
        color: u32,
        id: u32,
        args: &[&str],
    ) {
        match local.and_then(|l| self.entity.clients.get_mut(&l)) {
            Some(c) => text(c, color, id, args),
            None => {
                let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                self.world_tell_by_name(color, &dz.leader.name, id, &args);
            }
        }
    }

    // ---- what scripts do to a dynamic zone ----

    /// A script made an expedition (the backend wrote it): load it here and tell the zones
    pub async fn dz_announce_created(&mut self, dz_id: u32) {
        self.dz_announce(OP_DZ_ADD_REMOVE_MEMBER, dz_id);
        self.dz_reload(dz_id).await;
    }

    /// What a request tells its leader (`Client::SendCrossZoneMessageString`, `Client::SendCrossZoneMessage`
    /// for a plain text): a leader in another zone hears it through world by name (`ServerOP_CZClientMessageString`,
    /// `ServerOP_CZMessage`). Fixed vs C++: its CZMessage names the character by update type 0 (by character id)
    /// with id 0, which no zone finds; here it is the character name type (5).
    pub async fn dz_tell_character(&mut self, char_id: u32, msgs: &[(u32, u32, Vec<String>)]) {
        let Some(c) = self
            .dz_client_by_char(char_id)
            .and_then(|id| self.entity.clients.get_mut(&id))
        else {
            let name = self
                .db
                .raw(&format!(
                    "SELECT name FROM {} WHERE id = {char_id}",
                    self.db.t("character_data")
                ))
                .await
                .first()
                .and_then(|r| r.first().cloned().flatten())
                .map(|b| eq_db_repos::latin1_decode(&b))
                .unwrap_or_default();
            if name.is_empty() {
                return;
            }
            for (color, id, args) in msgs {
                self.world_tell_by_name(*color, &name, *id, args);
            }
            return;
        };
        for (color, id, args) in msgs {
            if *id == 0 {
                c.message(*color, args.first().map_or("", String::as_str));
            } else {
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                text(c, *color, *id, &a);
            }
        }
    }

    /// One leader message through world: a text (`id` 0) as CZMessage_Struct, a string id as
    /// CZClientMessageString_Struct (both packed: see czww.rs)
    fn world_tell_by_name(&mut self, color: u32, name: &str, id: u32, args: &[String]) {
        let n = name.len().min(63);
        if id == 0 {
            let text = args.first().map_or("", String::as_str);
            let mut b = vec![0u8; 585];
            b[0] = 5;
            b[5..9].copy_from_slice(&color.to_le_bytes());
            let t = text.len().min(511);
            b[9..9 + t].copy_from_slice(&text.as_bytes()[..t]);
            b[521..521 + n].copy_from_slice(&name.as_bytes()[..n]);
            self.world.send(crate::czww::OP_CZ_MESSAGE, &b);
        } else {
            let mut a = vec![];
            for s in args {
                a.extend_from_slice(s.as_bytes());
                a.push(0);
            }
            let mut b = id.to_le_bytes().to_vec();
            b.extend((color as u16).to_le_bytes());
            let mut nm = [0u8; 64];
            nm[..n].copy_from_slice(&name.as_bytes()[..n]);
            b.extend(nm);
            b.extend((a.len() as u32).to_le_bytes());
            b.extend(a);
            self.world.send(0x4509, &b);
        }
    }

    fn dz_zone_arg(&self, zone: &str) -> u32 {
        zone.parse::<u32>()
            .ok()
            .or_else(|| {
                self.store
                    .zones
                    .iter()
                    .find(|z| z.short_name.eq_ignore_ascii_case(zone))
                    .map(|z| z.zoneidnumber as u32)
            })
            .unwrap_or(0)
    }

    /// The zone id of a compass or safe return change (0 for the other changes).
    pub(crate) fn dz_op_zone(&self, op: &eq_quest_lua::DzOpKind) -> u32 {
        use eq_quest_lua::DzOpKind::*;
        match op {
            SetCompass { zone, .. } | SetSafeReturn { zone, .. } => self.dz_zone_arg(zone),
            _ => 0,
        }
    }

    /// The zone's own lockouts of a dz take a change at once, whether or not the rows took it
    pub(crate) fn dz_keep_change(
        &mut self,
        dz_id: u32,
        op: &eq_quest_lua::DzOpKind,
        lockout: Option<&DzLockout>,
    ) {
        if let Some((kind, l, longer)) = dz_lockout_change(op, lockout) {
            self.dz_keep_lockout(dz_id, kind, &l, longer);
        }
    }

    /// `longer`: as the script gave it, not yet scaled
    fn dz_keep_lockout(&mut self, dz_id: u32, kind: u8, l: &DzLockout, longer: Option<i32>) {
        let mult = self.rules.r("Expedition:LockoutDurationMultiplier");
        if let Some(dz) = self.dzs.get_mut(&dz_id) {
            let longer = longer.map(|s| (s as f32 * mult) as i32);
            dz_change_list(&mut dz.lockouts, kind, l, longer);
        }
    }

    pub async fn dz_apply_op(&mut self, dz_id: u32, op: eq_quest_lua::DzOpKind) {
        if let eq_quest_lua::DzOpKind::SetLootEvent { id, kind, event } = op {
            self.dz_set_loot_event(dz_id, id, kind, event);
            return;
        }
        // DynamicZone::SetSecondsRemaining: only world is told; it shortens the instance, never lengthens it,
        // and answers with OP_DZ_DURATION_UPDATE
        if let eq_quest_lua::DzOpKind::SetDuration(seconds) = op {
            let b = [dz_id.to_le_bytes(), seconds.to_le_bytes()].concat();
            self.world.send(OP_DZ_SET_SECONDS_REMAINING, &b);
            return;
        }
        let Some(dz) = self.dzs.get(&dz_id).cloned() else {
            return;
        };
        let mult = self.rules.r("Expedition:LockoutDurationMultiplier");
        if let Some(l) = dz_write(&self.db, &dz, mult, self.dz_op_zone(&op), &op).await {
            self.dz_keep_change(dz_id, &op, l.as_ref());
            self.dz_written(&dz, &op, l).await;
        }
    }

    /// The zone's half of a change whose rows are written: the other zones, this zone's copy (its lockouts are
    /// `dz_keep_change`'s) and the players here. `dz` is as it was before the change, `lockout` what `dz_write` wrote.
    pub(crate) async fn dz_written(
        &mut self,
        dz: &Dz,
        op: &eq_quest_lua::DzOpKind,
        lockout: Option<DzLockout>,
    ) {
        use eq_quest_lua::DzOpKind::*;
        // a zone entry's earlier read of the dz is stale
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let code = match op {
            AddLockout { .. } | RemoveLockout(_) | UpdateLockoutDuration { .. } => OP_DZ_LOCKOUT,
            AddLockoutDuration { .. } => OP_DZ_LOCKOUT_DURATION,
            SetLocked(..) => OP_DZ_LOCK,
            SetReplayOnJoin(_) => OP_DZ_REPLAY_ON_JOIN,
            SetCompass { .. } => OP_DZ_SET_COMPASS,
            SetSafeReturn { .. } => OP_DZ_SET_SAFE_RETURN,
            SetZoneIn { .. } => OP_DZ_SET_ZONE_IN,
            SetSwitchId(_) => OP_DZ_SET_SWITCH_ID,
            RemoveAllMembers => OP_DZ_REMOVE_ALL_MEMBERS,
            SetDuration(_) | SetLootEvent { .. } => return,
        };
        let change = dz_lockout_change(op, lockout.as_ref());
        let longer = change.as_ref().and_then(|c| c.2);
        // ServerDzLockout_Struct: the other zones change their own lockouts by it, and give it to those in the
        // instance who are no members
        match &change {
            Some((kind, l, _)) => {
                let mut tail = vec![*kind];
                tail.extend(longer.unwrap_or(0).to_le_bytes());
                tail.extend(l.expire_time.to_le_bytes());
                tail.extend(l.duration.to_le_bytes());
                tail.extend(l.event.as_bytes());
                self.dz_announce_with(code, dz.id, (0, status::UNKNOWN), &tail);
            }
            None => match op {
                // ServerDzLock_Struct's lock_msg and color, for the other zones
                SetLocked(true, msg, color) => {
                    let tail = [&[*msg][..], &color.to_le_bytes()].concat();
                    self.dz_announce_with(code, dz.id, (0, status::UNKNOWN), &tail);
                    self.dz_lock_message(dz.id, *msg, *color);
                }
                _ => self.dz_announce(code, dz.id),
            },
        }
        self.dz_reload(dz.id).await;
        match op {
            AddLockout { .. }
            | AddLockoutDuration { .. }
            | RemoveLockout(_)
            | UpdateLockoutDuration { .. } => {
                for m in &dz.members {
                    if let Some(cid) = self.dz_client_by_char(m.id) {
                        self.dz_send_lockout_timers(cid).await;
                    }
                }
                if let Some(l) = &lockout {
                    for cid in self.dz_lockout_non_members(dz, l, longer).await {
                        self.dz_send_lockout_timers(cid).await;
                    }
                }
            }
            RemoveAllMembers => {
                for m in &dz.members {
                    self.dz_kick_if_inside(dz, m.id);
                }
            }
            _ => {}
        }
    }

    /// The non-member half of DynamicZone::HandleLockoutUpdate / HandleLockoutDuration: in the dz's own instance an
    /// added lockout (or `longer` seconds on one) goes to everybody, so that quitting before the kick does not
    /// avoid it. The clients written.
    async fn dz_lockout_non_members(
        &mut self,
        dz: &Dz,
        l: &DzLockout,
        longer: Option<i32>,
    ) -> Vec<u16> {
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
        if instance == 0 || dz.instance_id != instance {
            return vec![];
        }
        let (ids, chars): (Vec<u16>, Vec<u32>) = self
            .entity
            .clients
            .iter()
            .map(|(&id, c)| (id, c.character_id))
            .filter(|&(_, cid)| cid != 0 && !dz.members.iter().any(|m| m.id == cid))
            .unzip();
        match longer {
            Some(seconds) => {
                let mult = self.rules.r("Expedition:LockoutDurationMultiplier");
                let secs = (seconds as f32 * mult) as i32;
                self.db
                    .dz_add_character_lockout_duration(&chars, l, secs)
                    .await;
            }
            None => self.db.dz_add_character_lockout(&chars, l).await,
        }
        ids
    }

    /// DynamicZone::IsCurrentZoneDz: this zone is an instance and the dz's
    fn dz_is_current_zone(&self, dz_id: u32) -> bool {
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
        instance != 0
            && self
                .dzs
                .get(&dz_id)
                .is_some_and(|d| d.instance_id == instance)
    }

    /// DynamicZone::SetLootEvent (type 0 npc type id, 1 entity id)
    pub(crate) fn dz_set_loot_event(&mut self, dz_id: u32, id: u32, kind: u8, event: String) {
        if id == 0 || !self.dz_is_current_zone(dz_id) {
            return;
        }
        let e = &mut self.dz_loot_events;
        match e
            .iter_mut()
            .find(|l| l.0 == dz_id && l.1 == id && l.2 == kind)
        {
            Some(l) => l.3 = event,
            None => e.push((dz_id, id, kind, event)),
        }
    }

    /// DynamicZone::GetLootEvent ("" when none)
    pub(crate) fn dz_loot_event(&self, dz_id: u32, id: u32, kind: u8) -> String {
        if id == 0 || !self.dz_is_current_zone(dz_id) {
            return String::new();
        }
        self.dz_loot_events
            .iter()
            .find(|l| l.0 == dz_id && l.1 == id && l.2 == kind)
            .map_or(String::new(), |l| l.3.clone())
    }

    /// DynamicZone::CanClientLootCorpse for an NPC corpse in this zone's dynamic zone: members only,
    /// and in an expedition a corpse with a loot event needs the client's lockout of that event
    /// from this expedition (by its uuid).
    pub(crate) async fn dz_can_client_loot_corpse(
        &self,
        id: u16,
        npc_type_id: u32,
        entity_id: u16,
    ) -> bool {
        let Some(dz) = self.dz_here() else {
            return true;
        };
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if !dz.has_member(char_id) {
            return false;
        }
        if dz.kind != DZ_TYPE_EXPEDITION {
            return true;
        }
        let mut event = self.dz_loot_event(dz.id, u32::from(entity_id), 1);
        if event.is_empty() {
            event = self.dz_loot_event(dz.id, npc_type_id, 0);
        }
        if event.is_empty() {
            return true;
        }
        self.db
            .dz_character_lockouts(char_id)
            .await
            .iter()
            .any(|l| l.expedition == dz.name && l.event == event && l.uuid == dz.uuid)
    }

    /// `ClientTaskState::CreateTaskDynamicZone` (Client:CreateTaskDynamicZone): the shared task's dynamic zone is made
    /// in world, which gets the request as a cereal archive of the `DynamicZone` (named like the zone, as long as
    /// the task still runs). World fills the player limits from the task.
    pub fn quest_create_task_dz(
        &mut self,
        client: u16,
        task_id: i32,
        zone: &str,
        version: u32,
        locs: [Option<eq_quest_lua::DzLocArg>; 3],
        switch_id: Option<i32>,
    ) {
        use crate::tasks::TaskType;
        let zone_id = self.dz_zone_arg(zone);
        let Some(task) = self.tasks.get_task(task_id as u32) else {
            return;
        };
        if task.type_ != TaskType::Shared {
            return;
        }
        let name = self
            .store
            .zone_long_name(zone_id)
            .filter(|n| !n.is_empty())
            .map_or_else(|| task.title.clone(), str::to_string);
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        let shared = &c.tasks.active_shared_task;
        // TaskTimeLeft: the rest of the task's time; no limit (or a past one) is capped at a day
        let now = unix_now() as i64;
        let left = if shared.task_id == task_id as u32 && task.duration != 0 {
            (i64::from(shared.accepted_time) + i64::from(task.duration) - now).max(0)
        } else {
            -1
        };
        let duration = if left < 0 { 86_400 } else { left };
        let char_id = c.character_id;
        let loc = |l: &Option<eq_quest_lua::DzLocArg>| {
            l.as_ref().map(|l| DzLoc {
                zone_id: self.dz_zone_arg(&l.zone),
                x: l.x,
                y: l.y,
                z: l.z,
                heading: l.h,
            })
        };
        let req = TaskDzRequest {
            zone_id,
            version,
            switch_id: switch_id.unwrap_or(0),
            name,
            compass: loc(&locs[0]),
            safe_return: loc(&locs[1]),
            zone_in: loc(&locs[2]),
            duration,
        };
        let blob = req.cereal();
        let mut p = char_id.to_le_bytes().to_vec();
        p.extend((task_id as u32).to_le_bytes());
        p.extend((blob.len() as u32).to_le_bytes());
        p.extend(blob);
        self.world.send(0x0311, &p);
    }

    /// Client::MovePCDynamicZone (Lua Client:MovePCDynamicZone): the client's dynamic zones of
    /// that zone (and version, -1 any): none is DZ_WAY_IS_BLOCKED when asked, one takes the
    /// client in, several make it choose (CreateDzSwitchListPacket).
    pub fn quest_move_pc_dynamic_zone(
        &mut self,
        client: u16,
        zone: &str,
        version: i32,
        msg_if_invalid: bool,
    ) {
        let zone_id = self.dz_zone_arg(zone);
        if zone_id == 0 {
            return;
        }
        let Some(char_id) = self.entity.clients.get(&client).map(|c| c.character_id) else {
            return;
        };
        let mut found: Vec<&Dz> = self
            .dzs
            .values()
            .filter(|d| {
                d.has_member(char_id)
                    && d.zone_id == zone_id
                    && (version < 0 || d.version == version as u32)
            })
            .collect();
        found.sort_by_key(|d| d.id);
        match found.len() {
            0 => {
                if msg_if_invalid && let Some(c) = self.cl(client) {
                    c.message_string(RED, str_id::DZ_WAY_IS_BLOCKED);
                }
            }
            1 => {
                let dz_id = found[0].id;
                self.dz_move_pc_into(client, dz_id);
            }
            _ => {
                let p = Self::dz_choose_zone_packet(&found);
                if let Some(c) = self.cl(client) {
                    c.queue(eq_rof2::ops::OP_DzChooseZone, p);
                }
            }
        }
    }

    // ---- members, leader, settings ----

    /// DynamicZoneBase::AddMember
    pub async fn dz_add_member(&mut self, dz_id: u32, add: DzMember) -> bool {
        let Some(dz) = self.dzs.get(&dz_id).cloned() else {
            return false;
        };
        if dz.has_member(add.id) {
            return false;
        }
        self.db.dz_add_member(&dz, add.id).await;
        // ServerDzMember_Struct carries the status, so the other zones list the member with it
        let status = if self.dz_client_by_char(add.id).is_some() {
            status::ONLINE
        } else {
            add.status
        };
        self.dz_announce_member(OP_DZ_ADD_REMOVE_MEMBER, dz_id, (add.id, status));
        self.dz_reload(dz_id).await;
        // a member added back does not get sent out
        if let Some(id) = self.dz_client_by_char(add.id) {
            self.set_dz_removal_timer(id, false);
        }
        true
    }

    /// DynamicZoneBase::RemoveMember: the character leaves; a client in the instance goes to the safe return
    pub async fn dz_remove_member(&mut self, dz_id: u32, char_id: u32) -> bool {
        let Some(dz) = self.dzs.get(&dz_id).cloned() else {
            return false;
        };
        if !dz.has_member(char_id) {
            return false;
        }
        self.db.dz_remove_member(&dz, char_id).await;
        // world's DynamicZone::ProcessMemberAddRemove: the leader went, an expedition takes a new one
        // (DynamicZone::ChooseNewLeader: the first member online, else any member)
        if dz.leader.id == char_id
            && let Some(next) = dz_next_leader(&dz)
        {
            self.db.dz_set_leader(dz_id, next).await;
        }
        self.dz_announce(OP_DZ_ADD_REMOVE_MEMBER, dz_id);
        self.dz_reload(dz_id).await;
        self.dz_kick_if_inside(&dz, char_id);
        true
    }

    /// DynamicZoneBase::RemoveAllMembers
    pub async fn dz_remove_all_members(&mut self, dz_id: u32) {
        self.dz_apply_op(dz_id, eq_quest_lua::DzOpKind::RemoveAllMembers)
            .await;
    }

    /// A removed member who is inside the instance leaves it after `DynamicZone:ClientRemovalDelayMS`
    /// (`Client::SetDzRemovalTimer(true)`; `process_dz_removal_timers` sends it out).
    fn dz_kick_if_inside(&mut self, dz: &Dz, char_id: u32) {
        let inside = self
            .zone
            .as_ref()
            .is_some_and(|z| z.zone_id == dz.zone_id && z.instance_id == dz.instance_id);
        if !inside {
            return;
        }
        if let Some(id) = self.dz_client_by_char(char_id) {
            self.set_dz_removal_timer(id, true);
        }
    }

    /// `Client::SetDzRemovalTimer(enable_timer)`
    pub(crate) fn set_dz_removal_timer(&mut self, id: u16, enable: bool) {
        let delay = self.rules.i("DynamicZone:ClientRemovalDelayMS").max(0) as u32;
        if let Some(c) = self.cl(id) {
            if enable {
                c.dz_removal_timer.start(delay);
            } else {
                c.dz_removal_timer.disable();
            }
        }
    }

    /// The removal timer of `Client::Process`: a member whose delay is over leaves the instance
    /// (`GoToDzSafeReturnOrBind`).
    pub(crate) fn process_dz_removal_timers(&mut self) {
        let in_instance = self.zone.as_ref().is_some_and(|z| z.instance_id != 0);
        let due: Vec<u16> = self
            .entity
            .clients
            .values_mut()
            .filter_map(|c| {
                c.dz_removal_timer.check().then(|| {
                    c.dz_removal_timer.disable();
                    c.id
                })
            })
            .collect();
        if !in_instance {
            return;
        }
        let here = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id));
        let safe = self
            .dzs
            .values()
            .find(|d| Some((d.zone_id, d.instance_id)) == here)
            .map(|d| d.safe_return.clone());
        for id in due {
            match &safe {
                Some(s) if s.zone_id != 0 => {
                    self.move_pc(id, s.zone_id, 0, [s.x, s.y, s.z, s.heading])
                }
                _ => self.go_to_bind(id),
            }
        }
    }

    pub async fn dz_set_leader(&mut self, dz_id: u32, char_id: u32) {
        if !self.dzs.get(&dz_id).is_some_and(|d| d.has_member(char_id)) {
            return;
        }
        self.db.dz_set_leader(dz_id, char_id).await;
        self.dz_announce(OP_DZ_SET_COMPASS, dz_id);
        self.dz_reload(dz_id).await;
        // the members here got the name in `dz_member_changes`
        if !self.rules.b("Expedition:AlwaysNotifyNewLeaderOnChange")
            && let Some(c) = self.dz_client_by_char(char_id).and_then(|id| self.cl(id))
        {
            c.message_string(YELLOW, str_id::DZ_LEADER_YOU);
        }
    }

    pub async fn dz_set_locked(&mut self, dz_id: u32, locked: bool) {
        self.dz_apply_op(dz_id, eq_quest_lua::DzOpKind::SetLocked(locked, 0, 0))
            .await;
    }

    /// ServerOP_InstanceUpdateTime: the zone running the instance restarts its timer
    pub fn send_instance_update_time(&mut self, instance_id: u32, seconds: u32) {
        let mut b = (instance_id as u16).to_le_bytes().to_vec();
        b.extend(seconds.to_le_bytes());
        self.world
            .send(crate::servertalk::OP_INSTANCE_UPDATE_TIME, &b);
        if self
            .zone
            .as_ref()
            .is_some_and(|z| z.instance_id == instance_id)
        {
            self.set_instance_timer(seconds);
        }
    }

    // ---- lockouts ----

    // ---- the client's commands ----

    /// DynamicZone::ConfirmLeaderCommand
    fn dz_leader_check(&mut self, id: u16, dz: &Dz) -> bool {
        if dz.leader.id == 0 || dz.leader.name.is_empty() {
            if let Some(c) = self.cl(id) {
                text(c, RED, 3512, &[]); // DZ_NO_LEADER_INFO
            }
            return false;
        }
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if dz.leader.id != char_id {
            let leader = dz.leader.name.clone();
            if let Some(c) = self.cl(id) {
                text(c, SYSTEM, str_id::DZ_NOT_LEADER, &[&leader]);
            }
            return false;
        }
        true
    }

    fn dz_command_name(d: &[u8]) -> String {
        // ExpeditionCommand_Struct {unknown000, unknown004, name[64]}
        d.get(8..72)
            .map(|b| String::from_utf8_lossy(&pod::cstr_u8(b)).to_string())
            .unwrap_or_default()
    }

    fn dz_of_client(&self, id: u16) -> Option<Dz> {
        let cid = self.entity.clients.get(&id)?.character_id;
        self.dz_of_character(cid).cloned()
    }

    /// Handle_OP_DzAddPlayer (and the swap with `swap`)
    pub async fn handle_dz_add_player(&mut self, id: u16, add_name: &str, swap: &str) {
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        if !self.dz_leader_check(id, &dz) {
            return;
        }
        let fail = |s: &mut Self, msg: Option<u32>| {
            if let Some(c) = s.entity.clients.get_mut(&id) {
                match msg {
                    // DZADD_NOT_ALLOWING takes no argument (dynamic_zone.cpp:447): a plain string message
                    Some(3585) => c.message_string(RED, 3585),
                    Some(m) => text(c, RED, m, &[add_name]),
                    None => {}
                }
                // DZADD_INVITE_FAIL names the character as `FormatName` does
                text(c, RED, 3511, &[&dz_format_name(add_name)]);
            }
        };
        if dz.locked {
            fail(self, Some(3585));
            return;
        }
        if add_name.is_empty() {
            fail(self, Some(3586));
            return;
        }
        if let Some(m) = dz.member_by_name(add_name) {
            // "live prioritizes offline message before already a member message"
            let msg = if m.status == status::OFFLINE {
                3586
            } else {
                3588
            };
            fail(self, Some(msg));
            return;
        }
        let inviter = self.name_of(id);
        if let Some(target) = self.entity.by_name(add_name.as_bytes()) {
            self.dz_try_add_client(target, &dz, &inviter, swap, Some(id))
                .await;
        } else {
            // DynamicZone::SendWorldPlayerInvite
            // another zone: world finds the character and sends ServerOP_DzAddPlayer to its zone
            let mut b = dz.id.to_le_bytes().to_vec();
            b.push(0);
            for n in [inviter.as_str(), add_name, swap] {
                let mut f = [0u8; 64];
                f[..n.len().min(63)].copy_from_slice(&n.as_bytes()[..n.len().min(63)]);
                b.extend(f);
            }
            self.world.send(OP_DZ_ADD_PLAYER, &b);
        }
    }

    /// `DynamicZone::ProcessAddConflicts`: what keeps `target` out of the dynamic zone, each told to the leader
    async fn dz_add_conflicts(
        &mut self,
        target: u16,
        dz: &Dz,
        swapping: bool,
        leader: Option<u16>,
    ) -> bool {
        let Some(tc) = self.entity.clients.get(&target) else {
            return true;
        };
        let (tname, tchar) = (
            String::from_utf8_lossy(&tc.name).to_string(),
            tc.character_id,
        );
        let pending = tc.pending_dz_invite.as_ref().map(|p| p.dz_id);
        let mut problems: Vec<(u32, Vec<String>)> = vec![];
        if self
            .zone
            .as_ref()
            .is_some_and(|z| z.zone_id == dz.zone_id && z.instance_id == dz.instance_id)
        {
            problems.push((3589, vec![tname.clone()]));
        }
        if let Some(other) = self.dz_of_character(tchar) {
            let id = if other.id == dz.id { 3588 } else { 3590 };
            problems.push((id, vec![tname.clone()]));
        }
        let now = unix_now() as i64;
        for l in self.db.dz_character_lockouts(tchar).await {
            if l.expedition != dz.name || l.is_expired(now) {
                continue;
            }
            let (d, h, m) = l.time_remaining(now);
            if l.is_replay() && l.uuid != dz.uuid {
                problems.push((
                    3591,
                    vec![tname.clone(), d.to_string(), h.to_string(), m.to_string()],
                ));
            } else if !l.is_replay() && !dz.has_lockout(&l.event) {
                problems.push((
                    3592,
                    vec![
                        tname.clone(),
                        l.event.clone(),
                        d.to_string(),
                        h.to_string(),
                        m.to_string(),
                    ],
                ));
            }
        }
        // DynamicZoneBase::GetDatabaseMemberCount (the cached member list); swapping integrity is the response's
        let no_members = !swapping && dz.members.is_empty();
        if !swapping && !no_members && dz.members.len() as u32 >= dz.max_players {
            problems.push((3587, vec![dz.max_players.to_string()]));
        }
        if let Some(p) = pending {
            problems.push((if p == dz.id { 3593 } else { 3594 }, vec![tname.clone()]));
        }
        for (id, args) in &problems {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            self.dz_leader_message(dz, leader, RED, *id, &a);
        }
        no_members || !problems.is_empty()
    }

    /// DynamicZone::TryAddClient: the conflicts, then the invitation
    async fn dz_try_add_client(
        &mut self,
        target: u16,
        dz: &Dz,
        inviter: &str,
        swap: &str,
        leader: Option<u16>,
    ) {
        let leader = leader.or_else(|| self.entity.by_name(inviter.as_bytes()));
        let Some(tc) = self.entity.clients.get(&target) else {
            return;
        };
        let tname = String::from_utf8_lossy(&tc.name).to_string();
        let tc_char = tc.character_id;
        if self
            .dz_add_conflicts(target, dz, !swap.is_empty(), leader)
            .await
        {
            if swap.is_empty() {
                self.dz_leader_message(dz, leader, RED, 3511, &[&tname]);
            }
            return;
        }
        let sent = if swap.is_empty() { 3508 } else { 3517 };
        self.dz_leader_message(dz, leader, YELLOW, sent, &[&tname]);
        // DynamicZone::SendClientInvite, with its warning for the event lockouts entering would give
        let packet = Self::dz_invite_packet(dz, inviter, swap);
        let now = unix_now() as i64;
        let has = self.db.dz_character_lockouts(tc_char).await;
        let events: String = dz
            .lockouts
            .iter()
            .filter(|l| !l.is_replay() && !l.is_expired(now) && l.uuid == dz.uuid)
            .filter(|l| {
                !has.iter()
                    .any(|m| !m.is_expired(now) && m.expedition == dz.name && m.event == l.event)
            })
            .map(|l| {
                let (d, h, m) = l.time_remaining(now);
                format!("\n{} - {d}D:{h}H:{m}M", l.event)
            })
            .collect();
        let warning = format!(
            "Warning! You will be given replay timers for the following events if you enter {}:{events}",
            dz.name
        );
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.pending_dz_invite = Some(PendingDzInvite {
                dz_id: dz.id,
                inviter: inviter.to_string(),
                swap_name: swap.to_string(),
            });
            text(c, SYSTEM, str_id::DZ_INVITED, &[&dz.leader.name, &dz.name]);
            // Client::SendColoredText drops a message over 512 bytes
            if !events.is_empty() && warning.len() <= 512 {
                let mut b = SYSTEM.to_le_bytes().to_vec();
                b.extend(eq_db_repos::latin1_encode(&warning));
                b.push(0);
                c.queue(eq_rof2::ops::OP_ColoredText, b);
            }
            c.queue(OP_DzExpeditionInvite, packet);
        }
    }

    /// `DynamicZone::SendWorldPendingInvite`: a client zoning with an unanswered invite has world keep it
    /// (ServerOP_DzSaveInvite, a ServerDzCommand_Struct) for the next zone to ask for.
    pub(crate) fn dz_save_pending_invite(&mut self, id: u16) {
        let Some((inv, name)) = self
            .cl(id)
            .and_then(|c| c.pending_dz_invite.take().map(|p| (p, c.name.clone())))
        else {
            return;
        };
        if !self
            .dzs
            .get(&inv.dz_id)
            .is_some_and(|d| d.kind == DZ_TYPE_EXPEDITION)
        {
            return;
        }
        let mut b = inv.dz_id.to_le_bytes().to_vec();
        b.push(0);
        for n in [
            inv.inviter.as_bytes(),
            &pod::cstr_u8(&name),
            inv.swap_name.as_bytes(),
        ] {
            let mut f = [0u8; 64];
            let l = n.len().min(63);
            f[..l].copy_from_slice(&n[..l]);
            b.extend(f);
        }
        self.world.send(OP_DZ_SAVE_INVITE, &b);
    }

    /// Handle_OP_DzExpeditionInviteResponse (DynamicZone::DzInviteResponse)
    pub async fn handle_dz_invite_response(&mut self, id: u16, d: &[u8]) {
        // ExpeditionInviteResponse_Struct {u32, u32, dz_zone u16, dz_inst u16, accepted u8, swapping u8, swap_name[64]}
        if d.len() < 80 {
            return;
        }
        let accepted = d[12] != 0;
        let Some(invite) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.pending_dz_invite.take())
        else {
            return;
        };
        let Some(dz) = self.dzs.get(&invite.dz_id).cloned() else {
            return;
        };
        let name = self.name_of(id);
        let leader = self.dz_client_by_char(dz.leader.id);
        let tell = |s: &mut Self, color: u32, sid: u32, args: &[&str]| {
            s.dz_leader_message(&dz, leader, color, sid, args);
        };
        if !accepted {
            tell(self, RED, str_id::DZ_INVITE_DECLINED, &[&name]);
            return;
        }
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let swap = invite.swap_name;
        let mut conflicts = dz.locked;
        if dz.locked {
            tell(self, RED, 3585, &[]);
        } else {
            conflicts = self
                .dz_add_conflicts(id, &dz, !swap.is_empty(), leader)
                .await;
        }
        // DynamicZoneBase::HasDatabaseMember
        if !swap.is_empty() && dz.member_by_name(&swap).is_none() {
            conflicts = true;
        }
        if conflicts {
            tell(self, RED, 3524, &[&name]);
            return;
        }
        tell(self, YELLOW, str_id::DZ_INVITE_ACCEPTED, &[&name]);
        // `AddDzLockout(replay_timer, true)` (dynamic_zone.cpp:545-553) when the character has no replay timer of the
        // expedition yet: stored with a fresh time and sent to the client at once (client.cpp:10267)
        let mut replay_added = false;
        if dz.replay_on_join
            && let Some(l) = dz
                .lockouts
                .iter()
                .find(|l| l.is_replay() && l.uuid == dz.uuid)
        {
            let now = unix_now() as i64;
            let has = self
                .db
                .dz_character_lockouts(char_id)
                .await
                .iter()
                .any(|x| x.expedition == dz.name && x.is_replay() && !x.is_expired(now));
            if !has {
                let mut fresh = l.clone();
                fresh.expire_time = now + i64::from(l.duration);
                self.db.dz_add_character_lockout(&[char_id], &fresh).await;
                replay_added = true;
            }
        }
        if replay_added {
            self.dz_send_lockout_timers(id).await;
        }
        let add = DzMember {
            id: char_id,
            name: name.clone(),
            status: status::ONLINE,
        };
        // DzInviteResponse (dynamic_zone.cpp:560): the leader is told DZ_ADDED
        let added = self.dz_add_member(dz.id, add).await;
        // the new member first (dynamic_zone_manager.cpp:349): a leader who leaves hands on to it
        if added
            && !swap.is_empty()
            && let Some(old) = dz.member_by_name(&swap).map(|m| m.id)
        {
            self.dz_remove_member(dz.id, old).await;
        }
        if added {
            tell(self, YELLOW, str_id::DZ_ADDED, &[&name, &dz.name]);
        }
    }

    pub async fn handle_dz_remove_player(&mut self, id: u16, d: &[u8]) {
        let name = Self::dz_command_name(d);
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        if !self.dz_leader_check(id, &dz) {
            return;
        }
        let target = dz.member_by_name(&name).map(|m| m.id);
        let removed = match target {
            Some(t) => self.dz_remove_member(dz.id, t).await,
            None => false,
        };
        let name = dz_format_name(&name);
        if let Some(c) = self.cl(id) {
            if removed {
                text(c, YELLOW, str_id::DZ_REMOVED, &[&name, &dz.name]);
            } else {
                text(c, RED, str_id::DZ_NOT_MEMBER, &[&name]);
            }
        }
    }

    /// `DynamicZone::DzKickPlayers` (/kickplayers expedition): the leader removes everyone.
    pub(crate) async fn dz_kick_players(&mut self, id: u16) {
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        if !self.dz_leader_check(id, &dz) {
            return;
        }
        self.dz_remove_all_members(dz.id).await;
        if let Some(c) = self.cl(id) {
            text(c, RED, str_id::DZ_REMOVED, &["Everyone", &dz.name]);
        }
    }

    pub async fn handle_dz_quit(&mut self, id: u16) {
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        self.dz_remove_member(dz.id, char_id).await;
    }

    /// `DynamicZone::DzMakeLeader`: only world changes the leader (`SendWorldMakeLeaderRequest`), it knows where
    /// every member is; its answer is in `world_handle_dz_message`.
    pub async fn handle_dz_make_leader(&mut self, id: u16, d: &[u8]) {
        let name = Self::dz_command_name(d);
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        if !self.dz_leader_check(id, &dz) {
            return;
        }
        if name.is_empty() {
            if let Some(c) = self.cl(id) {
                text(c, RED, str_id::DZ_LEADER_OFFLINE, &[&name]);
            }
            return;
        }
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        // ServerDzCommandMakeLeader_Struct {dz_id, requester_id, is_online u8, is_success u8, name[64]}
        let mut b = dz.id.to_le_bytes().to_vec();
        b.extend(char_id.to_le_bytes());
        b.resize(74, 0);
        let new = dz_format_name(&name);
        let n = new.len().min(63);
        b[10..10 + n].copy_from_slice(&new.as_bytes()[..n]);
        self.world.send(OP_DZ_MAKE_LEADER, &b);
    }

    pub async fn handle_dz_swap_player(&mut self, id: u16, d: &[u8]) {
        // ExpeditionCommandSwap_Struct {u32, u32, add[64], rem[64]}
        if d.len() < 136 {
            return;
        }
        let add = String::from_utf8_lossy(&pod::cstr_u8(&d[8..72])).to_string();
        let rem = String::from_utf8_lossy(&pod::cstr_u8(&d[72..136])).to_string();
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        if !self.dz_leader_check(id, &dz) {
            return;
        }
        if rem.is_empty() || dz.member_by_name(&rem).is_none() {
            if let Some(c) = self.cl(id) {
                text(c, RED, 3595, &[&dz_format_name(&rem)]);
            }
            return;
        }
        self.handle_dz_add_player(id, &add, &rem).await;
    }

    pub fn handle_dz_player_list(&mut self, id: u16) {
        let Some(dz) = self.dz_of_client(id) else {
            return;
        };
        let names: Vec<&str> = dz.members.iter().map(|m| m.name.as_str()).collect();
        if let Some(c) = self.cl(id) {
            text(c, YELLOW, 3552, &[&dz.leader.name]);
            text(c, YELLOW, 3553, &[&names.join(", ")]);
        }
    }

    /// Handle_OP_DzListTimers -> Client::DzListTimers: the character's replay timers only (not
    /// the event lockouts), one DZ_TIMER line each, or DZ_NO_TIMERS.
    pub async fn handle_dz_list_timers(&mut self, id: u16) {
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let l = self.db.dz_character_lockouts(char_id).await;
        let now = unix_now() as i64;
        let live = replay_timers(&l, now);
        if let Some(c) = self.cl(id) {
            if live.is_empty() {
                c.message_string(YELLOW, str_id::DZ_NO_TIMERS);
            }
            for t in live {
                let (d, h, m) = t.time_remaining(now);
                text(
                    c,
                    YELLOW,
                    str_id::DZ_TIMER,
                    &[
                        &d.to_string(),
                        &h.to_string(),
                        &m.to_string(),
                        &t.expedition,
                    ],
                );
            }
        }
    }

    /// DynamicZone::MovePCInto: the client enters the dynamic zone's instance
    pub fn dz_move_pc_into(&mut self, id: u16, dz_id: u32) {
        let Some(dz) = self.dzs.get(&dz_id) else {
            return;
        };
        let (zone, inst) = (dz.zone_id, dz.instance_id);
        let (pos, mode) = if dz.has_zone_in {
            (
                [dz.zone_in.x, dz.zone_in.y, dz.zone_in.z, dz.zone_in.heading],
                crate::client::ZoneMode::ZoneSolicited,
            )
        } else {
            ([0.0; 4], crate::client::ZoneMode::ZoneToSafeCoords)
        };
        self.move_pc_mode(id, zone, inst, pos, mode);
    }

    /// `Client::TryMovePCDynamicZoneSwitch`: one dynamic zone of the character with the switch id takes them in, several
    /// make the client choose (`OP_DzChooseZone`). True when the character has any.
    pub fn try_move_pc_dz_switch(&mut self, id: u16, switch_id: i32) -> bool {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return false;
        };
        let mut found: Vec<&Dz> = self
            .dzs
            .values()
            .filter(|d| d.has_member(char_id) && d.switch_id == switch_id)
            .collect();
        found.sort_by_key(|d| d.id);
        match found.len() {
            0 => return false,
            1 => {
                let dz_id = found[0].id;
                self.dz_move_pc_into(id, dz_id);
            }
            _ => {
                let p = Self::dz_choose_zone_packet(&found);
                if let Some(c) = self.cl(id) {
                    c.queue(eq_rof2::ops::OP_DzChooseZone, p);
                }
            }
        }
        true
    }

    /// `Client::CreateDzSwitchListPacket`: DynamicZoneChooseZone_Struct {client_id, count, entries[]}
    fn dz_choose_zone_packet(dzs: &[&Dz]) -> Vec<u8> {
        let mut p = vec![0u8; 8];
        p[4..8].copy_from_slice(&(dzs.len() as u32).to_le_bytes());
        for d in dzs {
            let mut e = vec![0u8; 208];
            e[0..2].copy_from_slice(&(d.zone_id as u16).to_le_bytes());
            e[2..4].copy_from_slice(&(d.instance_id as u16).to_le_bytes());
            e[8..12].copy_from_slice(&u32::from(d.kind).to_le_bytes());
            let put = |e: &mut [u8], at: usize, len: usize, s: &str| {
                let n = s.len().min(len - 1);
                e[at..at + n].copy_from_slice(&s.as_bytes()[..n]);
            };
            put(&mut e, 16, 128, &d.name);
            put(&mut e, 144, 64, &d.leader.name);
            p.extend(e);
        }
        p
    }

    // ---- the world's messages ----

    pub async fn world_handle_dz_message(&mut self, op: u16, d: &[u8]) {
        let (zone, inst) = self.dz_zone_ident();
        let dz_id = d
            .get(..4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        match op {
            OP_DZ_ADD_PLAYER => {
                // ServerDzCommand_Struct {dz_id, is_char_online u8, requester[64], target[64], remove[64]}
                if d.len() < 197 {
                    return;
                }
                let n =
                    |o: usize| String::from_utf8_lossy(&pod::cstr_u8(&d[o..o + 64])).to_string();
                let (inviter, target, swap) = (n(5), n(69), n(133));
                if d[4] != 0 {
                    // DzAddPlayerContinue: only the target's zone answers
                    if let Some(dz) = self.dzs.get(&dz_id).cloned()
                        && let Some(t) = self.entity.by_name(target.as_bytes())
                    {
                        self.dz_try_add_client(t, &dz, &inviter, &swap, None).await;
                    }
                } else if let Some(l) = self.entity.by_name(inviter.as_bytes())
                    && let Some(c) = self.cl(l)
                {
                    // world found nobody: DZADD_NOT_ONLINE and DZADD_INVITE_FAIL
                    let target = dz_format_name(&target);
                    text(c, RED, 3586, &[&target]);
                    text(c, RED, 3511, &[&target]);
                }
            }
            OP_DZ_MOVE_PC => {
                // ServerDzMovePC_Struct {dz_id, sender zone u16, instance u16, character_id}
                if d.len() < 12 {
                    return;
                }
                let char_id = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
                if let Some(id) = self.dz_client_by_char(char_id) {
                    self.dz_move_pc_into(id, dz_id);
                }
            }
            OP_DZ_EXPIRE_WARNING => {
                // ServerDzExpireWarning_Struct { dz_id, minutes_remaining }: the members in this zone hear it
                let Some(minutes) = d
                    .get(4..8)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                else {
                    return;
                };
                let members: Vec<u32> = self
                    .dzs
                    .get(&dz_id)
                    .map(|dz| dz.members.iter().map(|m| m.id).collect())
                    .unwrap_or_default();
                for m in members {
                    if let Some(c) = self.dz_client_by_char(m).and_then(|id| self.cl(id)) {
                        // ExpeditionExpireWarning { minutes_remaining }, then the chat line (live sends only the packet)
                        c.queue(OP_DzExpeditionEndsWarning, minutes.to_le_bytes().to_vec());
                        text(
                            c,
                            YELLOW,
                            str_id::DZ_MINUTES_REMAIN,
                            &[&minutes.to_string()],
                        );
                    }
                }
            }
            OP_DZ_DELETED => self.dz_deleted(dz_id),
            OP_DZ_MAKE_LEADER => {
                if d.len() < 74 {
                    return;
                }
                let requester = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
                let (online, success) = (d[8] != 0, d[9] != 0);
                let name = String::from_utf8_lossy(&pod::cstr_u8(&d[10..74])).to_string();
                if let Some(c) = self.dz_client_by_char(requester).and_then(|id| self.cl(id)) {
                    let (color, sid) = if success {
                        (YELLOW, str_id::DZ_LEADER_NAME)
                    } else if online {
                        (RED, str_id::DZ_NOT_MEMBER)
                    } else {
                        (RED, str_id::DZ_LEADER_OFFLINE)
                    };
                    text(c, color, sid, &[&name]);
                }
                if success
                    && !self.rules.b("Expedition:AlwaysNotifyNewLeaderOnChange")
                    && let Some(id) = self.entity.by_name(name.as_bytes())
                    && let Some(c) = self.cl(id)
                {
                    c.message_string(YELLOW, str_id::DZ_LEADER_YOU);
                }
            }
            OP_DZ_DURATION_UPDATE => {
                // DynamicZone::SetUpdatedDuration, ServerDzSetDuration_Struct { dz_id, seconds }: the new duration
                // from the original start time
                let Some(seconds) = d
                    .get(4..8)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                else {
                    return;
                };
                if let Some(dz) = self.dzs.get_mut(&dz_id) {
                    dz.duration = seconds;
                    let (here, instance) =
                        (self.zone.as_ref().map(|z| z.instance_id), dz.instance_id);
                    let left = dz.seconds_remaining(unix_now() as i64);
                    if here == Some(instance) && instance != 0 {
                        self.set_instance_timer(left);
                    }
                }
            }
            OP_DZ_UPDATE_MEMBER_STATUS => {
                // ServerDzMemberStatus_Struct {dz_id, sender zone u32, sender instance u16, status u8, char_id}
                if d.len() < 15 {
                    return;
                }
                let sz = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
                let si = u16::from_le_bytes([d[8], d[9]]);
                if sz == zone && si == inst {
                    return;
                }
                let char_id = u32::from_le_bytes([d[11], d[12], d[13], d[14]]);
                self.dz_member_status_change(dz_id, char_id, d[10]);
            }
            OP_DZ_GET_MEMBER_STATUSES => {
                // ServerDzMemberStatuses_Struct {dz_id, count, entries {character_id u32, online_status u8}}
                let count = d
                    .get(4..8)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                if !self.dzs.contains_key(&dz_id) {
                    return;
                }
                for e in d
                    .get(8..)
                    .unwrap_or(&[])
                    .as_chunks::<5>()
                    .0
                    .iter()
                    .take(count as usize)
                {
                    let char_id = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
                    self.dz_set_internal_member_status(dz_id, char_id, e[4]);
                }
                // SendUpdatesToZoneMembers(false, true): the members here get the window again
                let here: Vec<u16> = self.dzs[&dz_id]
                    .members
                    .iter()
                    .filter_map(|m| self.dz_client_by_char(m.id))
                    .collect();
                for id in here {
                    self.dz_send_window(id);
                }
            }
            OP_DZ_CHARACTER_LOCKOUT => {
                // ServerDzCharacterLockout_Struct {remove u8, char_id u32, ...}
                if d.len() < 5 {
                    return;
                }
                let char_id = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
                if let Some(id) = self.dz_client_by_char(char_id) {
                    self.dz_send_lockout_timers(id).await;
                }
            }
            _ => {
                // the sender zone already did it
                let sz = d
                    .get(4..8)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                let si = d.get(8..10).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                if sz == zone && si == inst {
                    return;
                }
                // HandleLockoutUpdate asks the cached dz who is a member; the dz may be gone from the database by now
                let cached = self.dzs.get(&dz_id).cloned();
                // one first seen with this message has the change from the rows already
                let had = cached.is_some();
                // only a member message changes the members (C++ m_members): the rows can be ahead of the messages
                let keep = !matches!(op, OP_DZ_ADD_REMOVE_MEMBER | OP_DZ_REMOVE_ALL_MEMBERS);
                self.dz_reload_with(dz_id, announced_member(op, d), keep)
                    .await;
                if op == OP_DZ_LOCK
                    && let Some(&[msg, a, b, c, e]) = d.get(15..20)
                {
                    self.dz_lock_message(dz_id, msg, u32::from_le_bytes([a, b, c, e]));
                }
                if op == OP_DZ_LOCKOUT || op == OP_DZ_LOCKOUT_DURATION {
                    if let Some(dz) = cached.or_else(|| self.dzs.get(&dz_id).cloned())
                        && let Some((kind, l, seconds)) = announced_lockout(&dz, d)
                    {
                        let longer = (op == OP_DZ_LOCKOUT_DURATION).then_some(seconds);
                        if had {
                            self.dz_keep_lockout(dz_id, kind, &l, longer);
                        }
                        if kind != LOCKOUT_REMOVED {
                            self.dz_lockout_non_members(&dz, &l, longer).await;
                        }
                    }
                    let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
                    for id in ids {
                        self.dz_send_lockout_timers(id).await;
                    }
                }
            }
        }
    }
}

/// The change `dz_written` wrote into the message: the kind, the lockout and the seconds of a duration change.
/// The event name ends at the first NUL of the padding.
fn announced_lockout(dz: &Dz, d: &[u8]) -> Option<(u8, DzLockout, i32)> {
    let b = d.get(15..)?;
    let kind = *b
        .first()
        .filter(|k| (LOCKOUT_SET..=LOCKOUT_MEMBERS_ONLY).contains(k))?;
    let l = DzLockout {
        expedition: dz.name.clone(),
        event: String::from_utf8_lossy(&pod::cstr_u8(b.get(17..)?)).into_owned(),
        expire_time: i64::from_le_bytes(b.get(5..13)?.try_into().ok()?),
        duration: u32::from_le_bytes(b.get(13..17)?.try_into().ok()?),
        uuid: dz.uuid.clone(),
    };
    Some((kind, l, i32::from_le_bytes(b.get(1..5)?.try_into().ok()?)))
}

/// The member `dz_announce_member` wrote into the message
fn announced_member(op: u16, d: &[u8]) -> Option<(u32, u8)> {
    d.get(10..15)
        .filter(|b| op == OP_DZ_ADD_REMOVE_MEMBER && b[4] != status::UNKNOWN)
        .map(|b| (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), b[4]))
}

/// What `Client::CreateTaskDynamicZone` asks world for.
pub struct TaskDzRequest {
    pub zone_id: u32,
    pub version: u32,
    pub switch_id: i32,
    pub name: String,
    pub compass: Option<DzLoc>,
    pub safe_return: Option<DzLoc>,
    pub zone_in: Option<DzLoc>,
    pub duration: i64,
}

impl TaskDzRequest {
    /// `DynamicZoneBase::serialize` through cereal's binary archive (a `DynamicZoneType::Mission`): little endian
    /// numbers, a string is a u64 length and its bytes, `chrono` values are their 64 bit counts.
    pub fn cereal(&self) -> Vec<u8> {
        let mut b = vec![];
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        };
        for v in [0u32, self.zone_id, 0, self.version, 0, 0] {
            b.extend(v.to_le_bytes()); // id, zone, instance, version, min and max players (world's)
        }
        b.extend(self.switch_id.to_le_bytes());
        // never expires, has zone in, has member statuses, locked, add replay
        b.extend([0u8, u8::from(self.zone_in.is_some()), 0, 0, 0]);
        s(&mut b, &self.name);
        s(&mut b, "");
        b.extend(0u32.to_le_bytes()); // leader: id, name, status
        s(&mut b, "");
        b.extend(0u32.to_le_bytes());
        b.extend(4u32.to_le_bytes()); // DynamicZoneType::Mission
        for l in [&self.compass, &self.safe_return, &self.zone_in] {
            let l = l.clone().unwrap_or_default();
            b.extend(l.zone_id.to_le_bytes());
            for f in [l.x, l.y, l.z, l.heading] {
                b.extend(f.to_le_bytes());
            }
        }
        b.extend(self.duration.to_le_bytes());
        b.extend([0u8; 16]); // start and expire time: world sets them
        b.extend([0u8; 16]); // no members, no lockouts
        b
    }
}

/// DynamicZoneBase::SyncCharacterLockouts: the expedition's live event lockouts the character
/// lacks are added, and a shorter one from another expedition takes the expedition's time (not
/// its uuid). True when something changed.
fn sync_character_lockouts(dz: &Dz, lockouts: &mut Vec<DzLockout>, now: i64) -> bool {
    let mut modified = false;
    for lock in &dz.lockouts {
        if lock.is_replay() || lock.is_expired(now) || lock.uuid != dz.uuid {
            continue;
        }
        let same = lockouts
            .iter_mut()
            .find(|l| l.expedition == lock.expedition && l.event == lock.event);
        match same {
            None => {
                modified = true;
                lockouts.push(lock.clone());
            }
            Some(l) if l.expire_time < lock.expire_time && l.uuid != dz.uuid => {
                modified = true;
                l.duration = lock.duration;
                l.expire_time = lock.expire_time;
            }
            _ => {}
        }
    }
    modified
}

/// The lockouts Client::DzListTimers lists: the live replay timers.
fn replay_timers(l: &[DzLockout], now: i64) -> Vec<&DzLockout> {
    l.iter()
        .filter(|l| l.is_replay() && !l.is_expired(now))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_formatted_with_a_capital_and_lower_case() {
        assert_eq!(super::dz_format_name("nObodyHERE"), "Nobodyhere");
        assert_eq!(super::dz_format_name(""), "");
    }

    /// DynamicZoneBase::SyncCharacterLockouts: a member entering the expedition's instance gets
    /// the expedition's event lockouts it lacks, and a shorter one from elsewhere is lengthened.
    /// Before, the character kept only the lockouts it had earned itself.
    #[test]
    fn sync_adds_missing_event_lockouts_and_lengthens_shorter_ones() {
        let lock = |event: &str, expire_time, uuid: &str| DzLockout {
            expedition: "Exp".into(),
            event: event.into(),
            expire_time,
            uuid: uuid.into(),
            ..Default::default()
        };
        let mut d = dz();
        d.uuid = "U".into();
        d.lockouts = vec![
            lock("Boss", 900, "U"),
            lock("Mini", 900, "U"),
            lock(crate::dz_db::REPLAY_TIMER, 900, "U"),
            lock("Old", 50, "U"),
        ];
        let mut mine = vec![lock("Mini", 300, "Other")];
        assert!(sync_character_lockouts(&d, &mut mine, 100));
        assert_eq!(mine.len(), 2, "Boss added, no replay timer, no expired one");
        assert_eq!((mine[0].expire_time, mine[0].uuid.as_str()), (900, "Other"));
        assert_eq!(mine[1].event, "Boss");
        assert!(!sync_character_lockouts(&d, &mut mine, 100), "nothing more");
    }

    /// Client::DzListTimers lists the replay timers, not the event lockouts. Before, every live
    /// lockout was listed (and the lockout window sent again).
    #[test]
    fn list_timers_names_only_the_replay_timers() {
        let lock = |event: &str, expire_time| DzLockout {
            expedition: "Exp".into(),
            event: event.into(),
            expire_time,
            ..Default::default()
        };
        let l = [
            lock(crate::dz_db::REPLAY_TIMER, 500),
            lock("Boss", 500),
            lock(crate::dz_db::REPLAY_TIMER, 50),
        ];
        let got = replay_timers(&l, 100);
        assert_eq!(got, [&l[0]]);
    }

    fn dz() -> Dz {
        Dz {
            id: 5,
            name: "Test Exp".into(),
            max_players: 6,
            leader: DzMember {
                id: 1,
                name: "Lead".into(),
                status: 1,
            },
            members: vec![
                DzMember {
                    id: 1,
                    name: "Lead".into(),
                    status: 1,
                },
                DzMember {
                    id: 2,
                    name: "Two".into(),
                    status: 2,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn info_and_member_list_packets_carry_the_names() {
        let d = dz();
        let info = Server::dz_info_packet(Some(&d));
        assert_eq!(
            u32::from_le_bytes(info[8..12].try_into().unwrap()),
            1,
            "assigned"
        );
        assert!(info.windows(8).any(|w| w == b"Test Exp"));
        let empty = Server::dz_info_packet(None);
        assert_eq!(u32::from_le_bytes(empty[8..12].try_into().unwrap()), 0);
        let list = Server::dz_member_list_packet(Some(&d));
        assert_eq!(u32::from_le_bytes(list[4..8].try_into().unwrap()), 2);
        assert_eq!(list.len(), 8 + 2 * 65);
        assert_eq!(list[8 + 64], 1);
        assert_eq!(list[8 + 65 + 64], 2);
        assert_eq!(Server::dz_member_list_packet(None).len(), 8);
    }

    #[test]
    fn lockout_timers_skip_expired_and_add_the_rounding_minute() {
        let now = 1000;
        let live = DzLockout {
            expedition: "Exp".into(),
            event: "Boss".into(),
            expire_time: now + 300,
            ..Default::default()
        };
        let replay = DzLockout {
            event: crate::dz_db::REPLAY_TIMER.into(),
            expire_time: now + 10,
            ..live.clone()
        };
        let dead = DzLockout {
            expire_time: now - 1,
            ..live.clone()
        };
        let p = Server::dz_lockout_timers_packet(&[live, replay, dead], now);
        assert_eq!(u32::from_le_bytes(p[4..8].try_into().unwrap()), 2);
        let first = &p[8..8 + 392];
        assert_eq!(u32::from_le_bytes(first[128..132].try_into().unwrap()), 360);
        assert_eq!(
            i32::from_le_bytes(first[132..136].try_into().unwrap()),
            1,
            "event"
        );
        let second = &p[8 + 392..8 + 784];
        assert_eq!(
            i32::from_le_bytes(second[132..136].try_into().unwrap()),
            -1,
            "replay (DynamicZone::ReplayTimerID)"
        );
    }

    #[test]
    fn a_task_dz_request_is_a_cereal_archive_of_a_mission() {
        let r = TaskDzRequest {
            zone_id: 7,
            version: 3,
            switch_id: -2,
            name: "Hall".into(),
            compass: Some(DzLoc {
                zone_id: 4,
                x: 1.0,
                y: 2.0,
                z: 3.0,
                heading: 0.0,
            }),
            safe_return: None,
            zone_in: Some(DzLoc {
                zone_id: 0,
                x: 9.0,
                y: 8.0,
                z: 7.0,
                heading: 6.0,
            }),
            duration: 7200,
        };
        let b = r.cereal();
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        // id, zone, instance, version, min, max, switch, five flags, then the name
        assert_eq!((u32_at(4), u32_at(12)), (7, 3));
        assert_eq!(u32_at(24) as i32, -2);
        assert_eq!(&b[28..33], &[0, 1, 0, 0, 0], "only the zone in flag");
        assert_eq!(&b[33..41], &4u64.to_le_bytes());
        assert_eq!(&b[41..45], b"Hall");
        // uuid "", leader id, leader name "", status, then the type: Mission
        let after_name = 45 + 8 + 4 + 8 + 4;
        assert_eq!(u32_at(after_name), 4);
        // compass, safe return, zone in (20 bytes each), then the duration and the rest
        assert_eq!(u32_at(after_name + 4), 4);
        let zone_in = after_name + 4 + 40;
        assert_eq!(
            f32::from_le_bytes(b[zone_in + 4..zone_in + 8].try_into().unwrap()),
            9.0
        );
        let end = zone_in + 20;
        assert_eq!(&b[end..end + 8], &7200i64.to_le_bytes());
        assert_eq!(b.len(), end + 8 + 16 + 16);
    }

    /// eq.end_dz_task: TaskManager::EndCurrentDzTask sends ServerOP_SharedTaskEndByDz for the zone's dynamic
    /// zone, with the task system on; eq.get_dz_task_id reads the same dz id. Before, neither existed.
    #[tokio::test]
    async fn end_dz_task_tells_world_the_zone_dz() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let end = eq_quest_lua::HostAction::ZoneSet {
            key: "end_dz_task",
            value: 1,
        };
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        // not an instance: no dz
        assert_eq!(s.quest_mob_get(0, "DzHereId", [0.0; 2]), Some(0.0));
        let (zone_id, inst) = {
            let z = s.zone.as_mut().unwrap();
            z.instance_id = 21;
            (z.zone_id, z.instance_id)
        };
        let mut d = dz();
        d.zone_id = zone_id;
        d.instance_id = inst;
        s.dzs.insert(d.id, d);
        assert_eq!(s.quest_mob_get(0, "DzHereId", [0.0; 2]), Some(5.0));
        while rx.try_recv().is_ok() {}
        s.quest_do(end.clone()).await;
        let sent: Vec<(u16, Vec<u8>)> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| (u16::from_le_bytes([f[9], f[10]]), f[11..].to_vec()))
            .filter(|(op, _)| *op == 0x0318)
            .collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            (&sent[0].1[8..12], sent[0].1[12]),
            (&5u32.to_le_bytes()[..], 1)
        );
        // the task system off: nothing
        s.rules.set("TaskSystem:EnableTaskSystem", "false");
        s.quest_do(end).await;
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok())
                .all(|f| u16::from_le_bytes([f[9], f[10]]) != 0x0318)
        );
    }

    fn switch_fixture() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 2;
        let id = s.entity.add_client(c);
        let mut a = dz();
        a.id = 10;
        a.switch_id = 9;
        a.zone_id = 3;
        a.instance_id = 21;
        let mut b = dz();
        b.id = 11;
        b.switch_id = 9;
        b.zone_id = 3;
        b.instance_id = 22;
        let mut c = dz();
        c.id = 12;
        c.switch_id = 5;
        c.members.retain(|m| m.id == 1);
        for d in [a, b, c] {
            s.dzs.insert(d.id, d);
        }
        (s, id)
    }

    /// Expedition:Set/GetLootEvent* keep the events of this zone's expedition only, and
    /// DynamicZone::CanClientLootCorpse refuses a non-member, and a member without the event's
    /// lockout from this expedition. Before, the methods were missing and any client could loot.
    #[tokio::test]
    async fn loot_events_guard_the_corpses_of_the_expedition() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 21, 0, "qeynos2", 0, 0,
        ));
        let mut d = dz();
        d.kind = DZ_TYPE_EXPEDITION;
        d.zone_id = 2;
        d.instance_id = 21;
        s.dzs.insert(d.id, d);
        let mut other = dz();
        other.id = 6;
        other.instance_id = 22;
        s.dzs.insert(6, other);
        let mut client = |char_id| {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = char_id;
            s.entity.add_client(c)
        };
        let (member, stranger) = (client(2), client(9));
        let set = |id, kind, event: &str| eq_quest_lua::DzOpKind::SetLootEvent {
            id,
            kind,
            event: event.into(),
        };
        s.dz_apply_op(5, set(1001, 0, "Boss")).await;
        s.dz_apply_op(5, set(1001, 0, "Boss2")).await;
        s.dz_apply_op(6, set(1001, 0, "Elsewhere")).await;
        assert_eq!(s.dz_loot_event(5, 1001, 0), "Boss2");
        assert_eq!(s.dz_loot_event(5, 1001, 1), "");
        assert_eq!(s.dz_loot_event(6, 1001, 0), "");
        assert!(!s.dz_can_client_loot_corpse(stranger, 7, 40).await);
        assert!(s.dz_can_client_loot_corpse(member, 7, 40).await);
        // the event needs a lockout (none without a database)
        assert!(!s.dz_can_client_loot_corpse(member, 1001, 40).await);
    }

    #[tokio::test]
    async fn a_dz_switch_moves_a_member_in_or_lists_the_choices() {
        let (mut s, id) = switch_fixture();
        // no dynamic zone with that switch
        assert!(!s.try_move_pc_dz_switch(id, 77));
        // the switch 5 dynamic zone does not have this character
        assert!(!s.try_move_pc_dz_switch(id, 5));
        assert!(s.cl(id).unwrap().outbox.is_empty());
        // two dynamic zones with the switch: the client chooses
        assert!(s.try_move_pc_dz_switch(id, 9));
        let out = &s.cl(id).unwrap().outbox;
        let (op, p) = out.last().unwrap();
        assert_eq!(*op, eq_rof2::ops::OP_DzChooseZone);
        assert_eq!(p.len(), 8 + 2 * 208);
        assert_eq!(&p[4..8], &2u32.to_le_bytes());
        assert_eq!(&p[8..10], &3u16.to_le_bytes());
        assert_eq!(&p[10..12], &21u16.to_le_bytes());
        assert!(p[8 + 16..].starts_with(b"Test Exp"));
        assert_eq!(&p[8 + 208 + 2..8 + 208 + 4], &22u16.to_le_bytes());
        // one left: the character is moved in (no list)
        s.dzs.remove(&11);
        s.cl(id).unwrap().outbox.clear();
        assert!(s.try_move_pc_dz_switch(id, 9));
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .all(|o| o.0 != eq_rof2::ops::OP_DzChooseZone)
        );
    }

    /// Client::MovePCDynamicZone: two dynamic zones of the zone make the client choose, a
    /// version filters them, none tells DZ_WAY_IS_BLOCKED only when asked. Before, the first
    /// found was entered and the version was ignored.
    #[tokio::test]
    async fn move_pc_dynamic_zone_chooses_filters_and_blocks() {
        let (mut s, id) = switch_fixture();
        s.dzs.get_mut(&11).unwrap().version = 1;
        s.quest_move_pc_dynamic_zone(id, "3", -1, false);
        assert_eq!(
            s.cl(id).unwrap().outbox.last().unwrap().0,
            eq_rof2::ops::OP_DzChooseZone
        );
        s.cl(id).unwrap().outbox.clear();
        // version 1: only dz 11, entered (no list)
        s.quest_move_pc_dynamic_zone(id, "3", 1, false);
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .all(|o| o.0 != eq_rof2::ops::OP_DzChooseZone)
        );
        s.cl(id).unwrap().outbox.clear();
        s.quest_move_pc_dynamic_zone(id, "3", 7, false);
        assert!(
            s.cl(id).unwrap().outbox.is_empty(),
            "no message unless asked"
        );
        s.quest_move_pc_dynamic_zone(id, "3", 7, true);
        let (_, p) = s.cl(id).unwrap().outbox.last().unwrap().clone();
        assert_eq!(&p[..4], &str_id::DZ_WAY_IS_BLOCKED.to_le_bytes());
    }

    /// Client::SendDzCompassUpdate: a dynamic zone with a switch id points the compass at the
    /// lowest door here with that switch. Before, only the dynamic zone's own compass was sent.
    #[tokio::test]
    async fn the_compass_points_at_the_dz_switch_door() {
        let (mut s, _) = switch_fixture();
        for (eid, doorid, x) in [(40u16, 7, 70.0), (41, 3, 30.0)] {
            let row = eq_db_repos::tables::doors::Doors {
                doorid,
                dz_switch_id: 9,
                pos_x: x,
                pos_y: 1.0,
                pos_z: 2.0,
                ..Default::default()
            };
            let mut d = crate::doors::Door::new(row);
            d.entity_id = eid;
            s.entity.doors.insert(eid, d);
        }
        let p = s.dz_compass_packet(2, None);
        // dz 10 and 11 both have switch 9: one entry each, at door 3
        assert_eq!(&p[4..8], &2u32.to_le_bytes());
        let e = &p[8..32];
        assert_eq!(&e[8..12], &9i32.to_le_bytes());
        assert_eq!(&e[12..16], &1.0f32.to_le_bytes(), "y");
        assert_eq!(&e[16..20], &30.0f32.to_le_bytes(), "x");
    }

    #[tokio::test]
    async fn world_expire_warning_and_duration_update_reach_the_members() {
        let (mut s, id) = switch_fixture();
        // dz 12 has member 1 only; this client is character 2: nothing for it
        let mut warn = 12u32.to_le_bytes().to_vec();
        warn.extend(5u32.to_le_bytes());
        s.world_handle_dz_message(OP_DZ_EXPIRE_WARNING, &warn).await;
        assert!(s.cl(id).unwrap().outbox.is_empty());
        // dz 10 has character 2 among its members: warned with the packet and the line
        let mut warn = 10u32.to_le_bytes().to_vec();
        warn.extend(15u32.to_le_bytes());
        s.world_handle_dz_message(OP_DZ_EXPIRE_WARNING, &warn).await;
        let ops: Vec<_> = s.cl(id).unwrap().outbox.iter().map(|o| o.0).collect();
        assert_eq!(ops[0], OP_DzExpeditionEndsWarning);
        assert_eq!(s.cl(id).unwrap().outbox[0].1, 15u32.to_le_bytes());
        assert_eq!(ops.len(), 2);
        // a short message is ignored
        s.world_handle_dz_message(OP_DZ_EXPIRE_WARNING, &warn[..6])
            .await;
        assert_eq!(s.cl(id).unwrap().outbox.len(), 2);
        // the new duration lands in the cache (the zone is not that dz's instance: no timer change)
        let mut upd = 10u32.to_le_bytes().to_vec();
        upd.extend(90u32.to_le_bytes());
        s.world_handle_dz_message(OP_DZ_DURATION_UPDATE, &upd).await;
        assert_eq!(s.dzs[&10].duration, 90);
    }

    /// `DynamicZone::ProcessMemberAddRemove` (dynamic_zone.cpp:1255): the member that is added gets its compass, the window
    /// info and DZ_ADDED, then everybody the member list; one that is removed gets the compass, a cleared info and DZ_REMOVED.
    #[test]
    fn a_member_added_or_removed_gets_the_compass_info_and_a_message() {
        use eq_rof2::ops::OP_FormattedMessage;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 2;
        let full = Dz {
            kind: DZ_TYPE_EXPEDITION,
            ..dz()
        };
        let mut lone = full.clone();
        lone.members.retain(|m| m.id == 1);
        s.cl(client).unwrap().outbox.clear();
        s.dz_member_changes(&lone, &full, &[1], &[1, 2]);
        let ops: Vec<_> = s.cl(client).unwrap().outbox.iter().map(|o| o.0).collect();
        assert_eq!(
            ops,
            [
                OP_DzCompass,
                OP_DzExpeditionInfo,
                OP_FormattedMessage,
                OP_DzMemberList
            ]
        );
        s.cl(client).unwrap().outbox.clear();
        s.dz_member_changes(&full, &lone, &[1, 2], &[1]);
        let ops: Vec<_> = s.cl(client).unwrap().outbox.iter().map(|o| o.0).collect();
        assert_eq!(
            ops,
            [OP_DzCompass, OP_DzExpeditionInfo, OP_FormattedMessage]
        );
    }

    /// A locked expedition refuses an invite with DZADD_NOT_ALLOWING (a message without an argument) and then
    /// DZADD_INVITE_FAIL naming the player the way `FormatName` does (dynamic_zone.cpp:441-478).
    #[tokio::test]
    async fn an_invite_to_a_locked_expedition_is_refused_with_two_messages() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 1;
        s.dzs.insert(
            5,
            Dz {
                locked: true,
                kind: DZ_TYPE_EXPEDITION,
                ..dz()
            },
        );
        s.cl(client).unwrap().outbox.clear();
        s.handle_dz_add_player(client, "nobodyHERE", "").await;
        let sent: Vec<_> = s.cl(client).unwrap().outbox.iter().map(|o| o.0).collect();
        use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};
        assert_eq!(sent, [OP_SimpleMessage, OP_FormattedMessage]);
    }

    /// `DynamicZone::DzAddPlayer` / ServerOP_DzAddPlayer: an offline member is "not online" before "already a
    /// member", and a name world finds nowhere gets the leader both messages. Before, the member was always
    /// "already a member" and the leader never heard that the invite failed.
    #[tokio::test]
    async fn an_offline_invitee_is_refused_the_upstream_way() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 1;
        let mut d = Dz {
            kind: DZ_TYPE_EXPEDITION,
            ..dz()
        };
        d.members.push(DzMember {
            id: 9,
            name: "Gone".into(),
            status: status::OFFLINE,
        });
        s.dzs.insert(5, d);
        let ids = |s: &mut Server| -> Vec<u32> {
            std::mem::take(&mut s.cl(client).unwrap().outbox)
                .iter()
                .map(|o| u32::from_le_bytes(o.1[4..8].try_into().unwrap()))
                .collect()
        };
        ids(&mut s);
        s.handle_dz_add_player(client, "Gone", "").await;
        assert_eq!(ids(&mut s), [3586, 3511]);

        let mut b = [0u8; 197];
        let name = s.cl(client).unwrap().name.clone();
        b[5..5 + name.len()].copy_from_slice(&name);
        b[69..75].copy_from_slice(b"nobody");
        s.world_handle_dz_message(OP_DZ_ADD_PLAYER, &b).await;
        assert_eq!(ids(&mut s), [3586, 3511]);
    }

    /// `DynamicZone::DzRemovePlayer` / `DzSwapPlayer`: the name in the answer is `FormatName`'s, and an expedition
    /// with no leader refuses the command with `DZ_NO_LEADER_INFO`. Before, the name came back as typed and the
    /// caller was told they are not the leader.
    #[tokio::test]
    async fn leader_commands_answer_as_upstream_words_them() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 1;
        let expedition = Dz {
            kind: DZ_TYPE_EXPEDITION,
            ..dz()
        };
        s.dzs.insert(5, expedition);
        s.cl(client).unwrap().outbox.clear();
        let mut d = [0u8; 72];
        d[8..14].copy_from_slice(b"nOBODY");
        s.handle_dz_remove_player(client, &d).await;
        let said = std::mem::take(&mut s.cl(client).unwrap().outbox);
        assert!(String::from_utf8_lossy(&said[0].1).contains("Nobody"));

        s.dzs.get_mut(&5).unwrap().leader.name.clear();
        s.handle_dz_remove_player(client, &d).await;
        let said = std::mem::take(&mut s.cl(client).unwrap().outbox);
        assert_eq!(said[0].1[..4], 3512u32.to_le_bytes()); // no arguments: a SimpleMessage
    }

    /// `DynamicZone::SendClientInvite`: the invitee is warned of the expedition's event lockouts they would get by
    /// entering (not its replay timer, an expired one or one from another expedition). Before, no warning.
    #[tokio::test]
    async fn an_invite_warns_of_the_lockouts_entering_would_give() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 99;
        let at = unix_now() as i64 + 90061 + 30;
        let lock = |event: &str, expire_time, uuid: &str| DzLockout {
            expedition: "Vault".into(),
            event: event.into(),
            expire_time,
            duration: 1,
            uuid: uuid.into(),
        };
        let d = Dz {
            kind: DZ_TYPE_EXPEDITION,
            name: "Vault".into(),
            uuid: "U".into(),
            zone_id: 999,
            max_players: 6,
            lockouts: vec![
                lock("Boss", at, "U"),
                lock(crate::dz_db::REPLAY_TIMER, at, "U"),
                lock("Old", 1, "U"),
                lock("Theirs", at, "V"),
            ],
            ..dz()
        };
        s.cl(client).unwrap().outbox.clear();
        s.dz_try_add_client(client, &d, "Lead", "", None).await;
        let out = std::mem::take(&mut s.cl(client).unwrap().outbox);
        let text = out
            .iter()
            .find(|o| o.0 == eq_rof2::ops::OP_ColoredText)
            .expect("a warning");
        assert_eq!(
            String::from_utf8_lossy(&pod::cstr_u8(&text.1[4..])),
            "Warning! You will be given replay timers for the following events if you enter Vault:\nBoss - 1D:1H:1M"
        );
    }

    /// `DynamicZone::SetLocked`: `expedition:SetLocked(true, ExpeditionLockMessage.Begin)` tells everybody in the
    /// instance, whether the lock was made here or in another zone. Before, nobody was told.
    #[tokio::test]
    async fn a_lock_with_a_message_tells_everybody_in_the_instance() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().instance_id = 5;
        let (zone_id, instance_id) = s.dz_zone_ident();
        s.dzs.insert(
            5,
            Dz {
                zone_id,
                instance_id: instance_id.into(),
                ..dz()
            },
        );
        let d = s.dzs[&5].clone();
        s.cl(client).unwrap().outbox.clear();
        s.dz_written(&d, &eq_quest_lua::DzOpKind::SetLocked(true, 2, 15), None)
            .await;
        assert_eq!(s.cl(client).unwrap().outbox.len(), 1);

        let mut b = [0u8; 200];
        b[..4].copy_from_slice(&5u32.to_le_bytes());
        b[4..8].copy_from_slice(&999u32.to_le_bytes());
        b[15..20].copy_from_slice(&[1, 15, 0, 0, 0]);
        s.world_handle_dz_message(OP_DZ_LOCK, &b).await;
        assert_eq!(s.cl(client).unwrap().outbox.len(), 2);
    }

    /// `DynamicZone:EnableInDynamicZoneStatus`: in the dynamic zone's instance a member is online, not "in the
    /// dynamic zone", unless the rule says so.
    #[test]
    fn a_member_in_the_instance_is_in_dz_only_under_the_rule() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 2;
        s.zone.as_mut().unwrap().instance_id = 5;
        s.dzs.insert(
            5,
            Dz {
                instance_id: 5,
                ..dz()
            },
        );
        s.dz_set_member_status(2, status::ONLINE);
        assert_eq!(s.dzs[&5].members[1].status, status::ONLINE);
        s.rules.set("DynamicZone:EnableInDynamicZoneStatus", "true");
        s.dz_set_member_status(2, status::ONLINE);
        assert_eq!(s.dzs[&5].members[1].status, status::IN_DZ);
        s.dz_set_member_status(2, status::OFFLINE);
        assert_eq!(s.dzs[&5].members[1].status, status::OFFLINE);
    }

    /// What world is left with for a member whose link drops: a link that dies under Client::Process is
    /// LinkDead() then OnDisconnect(true), so Offline is the last word (client_process.cpp:671-673); so is
    /// the end of the linkdead time (:159-176). World keeps anything else "in the game".
    #[tokio::test]
    async fn a_lost_link_ends_offline_for_the_dynamic_zone() {
        use crate::servertalk::LinkEvent;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let mut told = || {
            let mut v = vec![];
            while let Ok(f) = rx.try_recv() {
                if let Some((op, b)) = eq_servertalk::parse_message(&f[5..])
                    && op == OP_DZ_UPDATE_MEMBER_STATUS
                {
                    v.push(b[10]);
                }
            }
            v
        };
        s.entity.clients.get_mut(&client).unwrap().character_id = 1;
        s.dzs.insert(5, dz());
        let addr = s.cl(client).unwrap().addr;
        s.cl(client).unwrap().client_state = crate::client::ClientState::Error;
        assert!(s.client_after_packets(client, addr).await, "linkdead");
        assert_eq!(told(), [status::LINKDEAD, status::OFFLINE]);
        s.cl(client).unwrap().linkdead_timer.start(1);
        crate::timer::set_for_test(crate::timer::current_time() + 10);
        assert!(!s.client_process(client).await, "the linkdead time ends it");
        assert_eq!(told(), [status::OFFLINE]);
    }

    /// A member's status change: world hears it (ServerOP_DzUpdateMemberStatus), the expedition's members here
    /// get OP_DzMemberListStatus; another zone's change lands the same way, this zone's own echo does not;
    /// world's statuses reply fills the list and resends the window.
    #[tokio::test]
    async fn member_statuses_travel_through_world() {
        use crate::servertalk::LinkEvent;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let world = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>| {
            let mut v = vec![];
            while let Ok(f) = rx.try_recv() {
                if let Some((op, b)) = eq_servertalk::parse_message(&f[5..]) {
                    v.push((op, b.to_vec()));
                }
            }
            v
        };
        s.entity.clients.get_mut(&client).unwrap().character_id = 1;
        s.dzs.insert(
            5,
            Dz {
                kind: DZ_TYPE_EXPEDITION,
                ..dz()
            },
        );
        let statuses = |s: &mut Server| -> Vec<Vec<u8>> {
            let c = s.cl(client).unwrap();
            let v = c
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_DzMemberListStatus)
                .map(|(_, b)| b.clone())
                .collect();
            c.outbox.clear();
            v
        };
        // "Two" goes linkdead in this zone
        s.dz_set_member_status(2, status::LINKDEAD);
        let sent = statuses(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0],
            Server::dz_member_status_packet("Two", status::LINKDEAD)
        );
        assert_eq!(u32::from_le_bytes(sent[0][4..8].try_into().unwrap()), 1);
        let told = world(&mut rx);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, OP_DZ_UPDATE_MEMBER_STATUS);
        assert_eq!(
            (told[0].1[10], &told[0].1[11..15]),
            (status::LINKDEAD, &2u32.to_le_bytes()[..])
        );
        // the same status again: no news
        s.dz_set_member_status(2, status::LINKDEAD);
        assert!(statuses(&mut s).is_empty());
        // (world still hears it, as SetMemberStatus always sends)
        assert_eq!(world(&mut rx).len(), 1);

        // another zone says "Two" is online; this zone's own echo is ignored
        let (zone, inst) = s.dz_zone_ident();
        let update = |sz: u32, si: u16, st: u8| {
            let mut b = 5u32.to_le_bytes().to_vec();
            b.extend(sz.to_le_bytes());
            b.extend(si.to_le_bytes());
            b.push(st);
            b.extend(2u32.to_le_bytes());
            b
        };
        s.world_handle_dz_message(
            OP_DZ_UPDATE_MEMBER_STATUS,
            &update(zone, inst, status::OFFLINE),
        )
        .await;
        assert_eq!(s.dzs[&5].members[1].status, status::LINKDEAD);
        s.world_handle_dz_message(
            OP_DZ_UPDATE_MEMBER_STATUS,
            &update(zone + 1, 0, status::ONLINE),
        )
        .await;
        assert_eq!(s.dzs[&5].members[1].status, status::ONLINE);
        assert_eq!(
            statuses(&mut s),
            [Server::dz_member_status_packet("Two", status::ONLINE)]
        );

        // world's reply to ServerOP_DzGetMemberStatuses
        let mut reply = 5u32.to_le_bytes().to_vec();
        reply.extend(2u32.to_le_bytes());
        for (id, st) in [(1u32, status::ONLINE), (2, status::OFFLINE)] {
            reply.extend(id.to_le_bytes());
            reply.push(st);
        }
        s.world_handle_dz_message(OP_DZ_GET_MEMBER_STATUSES, &reply)
            .await;
        assert_eq!(s.dzs[&5].members[1].status, status::OFFLINE);
        let list = Server::dz_member_list_packet(s.dzs.get(&5));
        let c = s.cl(client).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == OP_DzMemberList && b == &list)
        );

        // the boot asks world for each dynamic zone's statuses
        s.dz_request_member_statuses(5);
        let asked = world(&mut rx);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, OP_DZ_GET_MEMBER_STATUSES);
        assert_eq!(&asked[0].1[..4], &5u32.to_le_bytes());
    }

    /// `DynamicZone::ChooseNewLeader`: an online member before an offline one; with nobody online, any member.
    #[test]
    fn the_new_leader_is_online_if_anyone_is() {
        let mut d = dz();
        // members: 1 (leader), 2 (offline)
        assert_eq!(dz_next_leader(&d), Some(2));
        d.members.push(DzMember {
            id: 3,
            name: "Three".into(),
            status: status::ONLINE,
        });
        assert_eq!(dz_next_leader(&d), Some(3));
        d.members.retain(|m| m.id == 1);
        assert_eq!(dz_next_leader(&d), None);
    }

    /// A leader in another zone hears a request's messages through world by name; the receiving zone's
    /// handler finds the character by that name.
    #[tokio::test]
    async fn a_leader_elsewhere_hears_through_world() {
        use crate::servertalk::LinkEvent;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        s.world_tell_by_name(RED, "Lead", 0, &["plain text".into()]);
        s.world_tell_by_name(
            RED,
            "Lead",
            str_id::DZ_EVENT_TIMER,
            &["Two".into(), "Boss".into()],
        );
        let mut got = vec![];
        while let Ok(f) = rx.try_recv() {
            let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
            got.push((op, b.to_vec()));
        }
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, crate::czww::OP_CZ_MESSAGE);
        assert_eq!(got[1].0, 0x4509);
        // played back to a zone where "Lead" is: the client gets both
        let name = s.cl(client).unwrap().name.clone();
        let rename = |b: &[u8], at: usize| {
            let mut b = b.to_vec();
            b[at..at + 64].fill(0);
            b[at..at + name.len()].copy_from_slice(&name);
            b
        };
        s.cl(client).unwrap().outbox.clear();
        s.world_cz_ww(got[0].0, &rename(&got[0].1, 521)).await;
        s.world_cz_ww(got[1].0, &rename(&got[1].1, 6)).await;
        assert_eq!(s.cl(client).unwrap().outbox.len(), 2);
    }

    /// `DynamicZone::SendWorldPendingInvite`: zoning with an unanswered invite has world keep it; a client
    /// that zones in asks for it (Client::RequestPendingDzInvite).
    #[tokio::test]
    async fn a_pending_invite_survives_zoning() {
        use crate::servertalk::LinkEvent;
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        s.dzs.insert(
            5,
            Dz {
                kind: DZ_TYPE_EXPEDITION,
                ..dz()
            },
        );
        let name = s.cl(client).unwrap().name.clone();
        s.cl(client).unwrap().pending_dz_invite = Some(PendingDzInvite {
            dz_id: 5,
            inviter: "Lead".into(),
            swap_name: String::new(),
        });
        s.dz_save_pending_invite(client);
        assert!(s.cl(client).unwrap().pending_dz_invite.is_none());
        let f = rx.try_recv().unwrap();
        let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!((op, b.len()), (OP_DZ_SAVE_INVITE, 197));
        assert_eq!(&b[..5], &[5, 0, 0, 0, 0]);
        assert_eq!(pod::cstr_u8(&b[5..69]), b"Lead");
        assert_eq!(pod::cstr_u8(&b[69..133]), pod::cstr_u8(&name));
        // nothing pending: nothing saved
        s.dz_save_pending_invite(client);
        assert!(rx.try_recv().is_err());

        s.cl(client).unwrap().character_id = 9;
        s.dz_client_connect(client).await;
        let mut asked = false;
        while let Ok(f) = rx.try_recv() {
            let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
            asked |= op == OP_DZ_REQUEST_INVITE && b == 9u32.to_le_bytes();
        }
        assert!(asked);
    }

    /// `DynamicZone:ClientRemovalDelayMS`: a removed member leaves when the delay is over, and not if added back.
    #[test]
    fn a_removed_member_leaves_after_the_delay() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        crate::timer::set_for_test(1_000);
        s.rules.set("DynamicZone:ClientRemovalDelayMS", "5000");
        s.set_dz_removal_timer(client, true);
        s.process_dz_removal_timers();
        assert!(
            s.entity.clients[&client].dz_removal_timer.enabled(),
            "not yet"
        );
        crate::timer::set_for_test(6_001);
        s.process_dz_removal_timers();
        assert!(
            !s.entity.clients[&client].dz_removal_timer.enabled(),
            "it went off"
        );
        // added back: no timer
        s.set_dz_removal_timer(client, true);
        s.set_dz_removal_timer(client, false);
        crate::timer::set_for_test(20_000);
        s.process_dz_removal_timers();
        assert!(!s.entity.clients[&client].dz_removal_timer.enabled());
    }
    /// The party of a request is the group the zone holds, whatever the tables say by now.
    #[tokio::test]
    async fn an_expedition_request_takes_the_group_from_memory_leader_first() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        assert_eq!(s.dz_party("Aa").names, ["Aa"]);
        let mut g = crate::groups::Group::new(3, "Bb".into());
        g.add_member("Aa".into(), 1, false);
        g.add_member("Bb".into(), 2, false);
        s.groups.groups.insert(3, g);
        let p = s.dz_party("Aa");
        assert!(!p.is_raid);
        assert_eq!(p.leader, "Bb");
        assert_eq!(p.names, ["Bb", "Aa"]);
        // Bb is not in this zone: the database is asked who leads
        assert_eq!(p.leader_group, Some(3));
        // Bb left from another zone, which leaves the name behind
        s.groups.get_group_mut(3).unwrap().remove_member("Bb");
        let p = s.dz_party("Aa");
        assert_eq!((p.leader.as_str(), p.names), ("Aa", vec!["Aa".to_string()]));
    }

    #[tokio::test]
    async fn an_expedition_request_in_a_raid_takes_the_raid_leader_first() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        let mut r = crate::raids::Raid::new(7, "Bb");
        for (name, group, is_raid_leader) in [("Aa", 0, false), ("Cc", 1, false), ("Bb", 1, true)] {
            r.members.push(crate::raids::RaidMember {
                name: name.into(),
                group,
                is_raid_leader,
                ..Default::default()
            });
        }
        s.raids.raids.insert(7, r);
        let p = s.dz_party("Aa");
        assert!(p.is_raid);
        assert_eq!((p.leader.as_str(), p.leader_group), ("Bb", None));
        assert_eq!(p.names, ["Bb", "Aa", "Cc"]);
    }

    /// The expedition of the character, the way the map window's expedition button finds it.
    fn expedition_of_client() -> (Server, u16) {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().character_id = 2;
        s.dzs.insert(
            5,
            Dz {
                kind: DZ_TYPE_EXPEDITION,
                ..dz()
            },
        );
        assert!(s.dz_of_character(2).is_some());
        (s, client)
    }

    /// A message about a dynamic zone from another zone reloads it from the database. A read that FAILED
    /// (here: no database) is not "the dynamic zone is gone": the expedition stays, and the character keeps it.
    /// Before, the failed read emptied the cache entry, silently clearing the expedition of every member in the zone
    /// until the next message about it (the map's expedition button then did nothing).
    #[tokio::test]
    async fn a_failed_reload_keeps_the_cached_expedition() {
        let (mut s, client) = expedition_of_client();
        let (zone, inst) = s.dz_zone_ident();
        let mut m = 5u32.to_le_bytes().to_vec();
        m.extend((zone + 1).to_le_bytes());
        m.extend(inst.to_le_bytes());
        m.resize(200, 0);
        s.cl(client).unwrap().outbox.clear();
        s.world_handle_dz_message(OP_DZ_ADD_REMOVE_MEMBER, &m).await;
        assert!(s.dz_of_character(2).is_some());
        // no window was cleared either
        assert!(s.cl(client).unwrap().outbox.is_empty());
    }

    /// OP_DZ_LOCKOUT from another zone: dz id 5, the lockout tail after the 15 byte header, padded to 200 bytes
    fn lockout_message(zone: u32, inst: u16) -> Vec<u8> {
        let mut m = 5u32.to_le_bytes().to_vec();
        m.extend((zone + 1).to_le_bytes());
        m.extend(inst.to_le_bytes());
        m.extend([0, 0, 0, 0, status::UNKNOWN, 1]);
        m.extend(0i32.to_le_bytes());
        m.extend(1234i64.to_le_bytes());
        m.extend(600u32.to_le_bytes());
        m.extend(b"Last");
        m.resize(200, 0);
        m
    }

    /// A message that ends inside the lockout's fixed fields names no lockout.
    #[tokio::test]
    async fn a_cut_off_lockout_message_names_no_lockout() {
        let (mut s, _) = expedition_of_client();
        let (zone, inst) = s.dz_zone_ident();
        let m = lockout_message(zone, inst);
        let (kind, l, seconds) = announced_lockout(&dz(), &m).unwrap();
        assert_eq!(
            (kind, l.event.as_str(), l.expire_time, l.duration, seconds),
            (LOCKOUT_SET, "Last", 1234, 600, 0)
        );
        // 15 header bytes, then the kind, seconds, expire time and duration
        for len in 0..32 {
            assert!(announced_lockout(&dz(), &m[..len]).is_none(), "{len} bytes");
            s.world_handle_dz_message(OP_DZ_LOCKOUT, &m[..len]).await;
        }
        assert!(s.dz_of_character(2).is_some());
    }

    /// A zone without the lockout tail sends the header and padding only: nothing is read as a lockout.
    #[tokio::test]
    async fn an_old_lockout_message_names_no_lockout() {
        let (mut s, _) = expedition_of_client();
        let (zone, inst) = s.dz_zone_ident();
        let mut m = lockout_message(zone, inst);
        m[15..].fill(0);
        for len in [14, 15, 200] {
            assert!(announced_lockout(&dz(), &m[..len]).is_none(), "{len} bytes");
            s.world_handle_dz_message(OP_DZ_LOCKOUT, &m[..len]).await;
        }
        assert!(s.dz_of_character(2).is_some());
    }

    /// ServerOP_DzDeleted (dynamic_zone.cpp:673): the dynamic zone leaves the cache at once and its members here are
    /// cleared, with no database read (world drops the rows right after it sends the message).
    #[tokio::test]
    async fn a_deleted_dynamic_zone_leaves_the_cache() {
        let (mut s, client) = expedition_of_client();
        s.cl(client).unwrap().outbox.clear();
        // world's ServerDzID_Struct: only the id is read
        let mut m = 5u32.to_le_bytes().to_vec();
        m.resize(14, 0);
        s.world_handle_dz_message(OP_DZ_DELETED, &m).await;
        assert!(s.dz_of_character(2).is_none());
        assert!(s.dzs.is_empty());
        let out = &s.cl(client).unwrap().outbox;
        assert!(out.iter().any(|(op, _)| *op == OP_DzCompass));
        assert!(out.iter().any(|(op, _)| *op == OP_DzExpeditionInfo));
    }

    /// ServerOP_DzAddRemoveMember in the instance (dynamic_zone.cpp:743-751): a member removed from another zone or
    /// by world is sent out, and not once added back. Before, only the zone that made the change sent them out.
    #[test]
    fn a_member_removed_elsewhere_is_sent_out_of_the_instance() {
        let (mut s, id) = expedition_of_client();
        let (zone, _) = s.dz_zone_ident();
        s.zone.as_mut().unwrap().instance_id = 9;
        let full = Dz {
            kind: DZ_TYPE_EXPEDITION,
            zone_id: zone,
            instance_id: 9,
            ..dz()
        };
        let mut lone = full.clone();
        lone.members.retain(|m| m.id == 1);
        s.dzs.insert(5, full.clone());
        s.dz_apply(5, Some(lone));
        assert!(s.entity.clients[&id].dz_removal_timer.enabled());
        s.dz_apply(5, Some(full));
        assert!(!s.entity.clients[&id].dz_removal_timer.enabled());
    }

    /// `DynamicZone::SendLeaderMessage` (dynamic_zone.cpp:326): the leader hears the answer to an invitation from any
    /// zone. Before, a leader elsewhere heard nothing.
    #[tokio::test]
    async fn a_leader_elsewhere_hears_a_declined_invite() {
        let (mut s, client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.cl(client).unwrap().pending_dz_invite = Some(PendingDzInvite {
            dz_id: 5,
            inviter: "Lead".into(),
            swap_name: String::new(),
        });
        s.handle_dz_invite_response(client, &[0; 80]).await;
        let f = rx.try_recv().expect("sent through world");
        let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!(op, 0x4509);
        assert_eq!(pod::cstr_u8(&b[6..70]), b"Lead");
    }

    /// `DynamicZone::DzInviteResponse` (dynamic_zone.cpp:527) runs ProcessAddConflicts again on accept. Before, a
    /// character who had since walked into the instance was added all the same.
    #[tokio::test]
    async fn an_accepted_invite_is_checked_again() {
        let (mut s, client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let (zone, inst) = s.dz_zone_ident();
        let d = s.dzs.get_mut(&5).unwrap();
        (d.zone_id, d.instance_id) = (zone, inst.into());
        s.cl(client).unwrap().character_id = 9;
        s.cl(client).unwrap().pending_dz_invite = Some(PendingDzInvite {
            dz_id: 5,
            inviter: "Lead".into(),
            swap_name: String::new(),
        });
        let mut d = [0; 80];
        d[12] = 1;
        s.handle_dz_invite_response(client, &d).await;
        let mut told = vec![];
        while let Ok(f) = rx.try_recv() {
            let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
            if op == 0x4509 {
                told.push(u32::from_le_bytes(b[..4].try_into().unwrap()));
            }
        }
        assert_eq!(told, [3589, 3524]);
    }

    /// `DynamicZone::SendWorldMakeLeaderRequest` (dynamic_zone.cpp:585) and its answer (704): world knows every zone.
    /// Before, a member in another zone was answered as offline and nobody could be made leader across zones.
    #[tokio::test]
    async fn leadership_is_handed_to_a_member_elsewhere_through_world() {
        let (mut s, client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.dzs.get_mut(&5).unwrap().leader = dz().members[1].clone();
        s.cl(client).unwrap().outbox.clear();
        let mut cmd = vec![0u8; 72];
        cmd[8..12].copy_from_slice(b"LEAD");
        s.handle_dz_make_leader(client, &cmd).await;
        let f = rx.try_recv().expect("sent to world");
        let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!((op, b.len()), (0x0468, 74));
        assert_eq!(pod::cstr_u8(&b[10..]), b"Lead");
        assert!(s.cl(client).unwrap().outbox.is_empty(), "world answers");
        let mut reply = b.to_vec();
        reply[8] = 1;
        reply[9] = 1;
        s.world_handle_dz_message(0x0468, &reply).await;
        assert_eq!(s.cl(client).unwrap().outbox.len(), 1);
    }

    /// `DynamicZone::ProcessLeaderChanged` (dynamic_zone.cpp:1332): a leader world picked, or one set from another
    /// zone, reaches the members' windows. Before, only the zone that set the leader sent the name.
    #[test]
    fn a_leader_changed_elsewhere_is_shown_to_the_members() {
        let (mut s, client) = expedition_of_client();
        let mut new = s.dzs[&5].clone();
        new.leader = new.members[1].clone();
        s.cl(client).unwrap().outbox.clear();
        s.dz_apply(5, Some(new));
        let out = &s.cl(client).unwrap().outbox;
        assert!(out.iter().any(|(op, _)| *op == OP_DzSetLeaderName));
    }

    /// `ServerOP_DzAddRemoveMember` carries the member's status: the list is sent once with it
    /// (dynamic_zone.cpp:1255), not again after asking world.
    #[test]
    fn a_member_added_elsewhere_is_listed_once() {
        let (mut s, client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut new = s.dzs[&5].clone();
        new.members.push(DzMember {
            id: 3,
            name: "Three".into(),
            status: status::UNKNOWN,
        });
        s.cl(client).unwrap().outbox.clear();
        // as the other zone sends it
        s.dz_announce_member(OP_DZ_ADD_REMOVE_MEMBER, 5, (3, status::ONLINE));
        let f = rx.try_recv().expect("announced");
        let (op, d) = eq_servertalk::parse_message(&f[5..]).unwrap();
        let member = announced_member(op, d);
        assert_eq!(member, Some((3, status::ONLINE)));
        s.dz_apply_with(5, Some(new), member);
        assert!(rx.try_recv().is_err(), "nothing to ask world");
        assert_eq!(s.dzs[&5].members.last().unwrap().status, status::ONLINE);
        let out = &s.cl(client).unwrap().outbox;
        assert_eq!(
            out.iter().filter(|(op, _)| *op == OP_DzMemberList).count(),
            1
        );
    }

    /// A reload does not put a link-dead member back online, and asks world about one it has not seen.
    #[test]
    fn a_reload_leaves_a_linkdead_member_linkdead() {
        let (mut s, client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.cl(client).unwrap().client_state = crate::client::ClientState::LinkDead;
        let mut new = s.dzs[&5].clone();
        s.dzs.get_mut(&5).unwrap().members[1].status = status::LINKDEAD;
        s.dz_apply(5, Some(new.clone()));
        assert_eq!(s.dzs[&5].members[1].status, status::LINKDEAD);
        assert!(rx.try_recv().is_err(), "nothing to ask world");
        s.dzs.clear();
        new.members[1].status = status::UNKNOWN;
        s.dz_apply(5, Some(new));
        assert_eq!(s.dzs[&5].members[1].status, status::UNKNOWN);
        let f = rx.try_recv().expect("asked");
        let (op, _) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!(op, OP_DZ_GET_MEMBER_STATUSES);
    }

    /// `DynamicZone::UpdateMembers` (dynamic_zone.cpp:1297): a member first seen from another zone has its status
    /// asked of world. Before, it showed as unknown until the status next changed.
    #[test]
    fn a_new_member_elsewhere_has_its_status_asked() {
        let (mut s, _client) = expedition_of_client();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut new = s.dzs[&5].clone();
        new.members.push(DzMember {
            id: 3,
            name: "Three".into(),
            status: status::UNKNOWN,
        });
        s.dz_apply(5, Some(new));
        let f = rx.try_recv().expect("asked");
        let (op, _) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!(op, OP_DZ_GET_MEMBER_STATUSES);
    }
}
