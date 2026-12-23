//! Dynamic zones in the database (common/dynamic_zone_base.cpp, dynamic_zone_lockout.cpp and the
//! expedition request of zone/expedition_request.cpp): the `dynamic_zones` row with its instance, the
//! members, the lockouts of the expedition and of its characters.
//!
//! The database is the source of truth. The zone keeps a cache of the dynamic zones that matter to it
//! (dz.rs) and reloads one from here when a zone says it changed.

use std::collections::HashMap;

use eq_db_repos::ext::dynamic_zones::{CharacterDzLockout, DzLockoutEntry};
use eq_db_repos::tables::character_expedition_lockouts::CharacterExpeditionLockouts;
use eq_db_repos::tables::character_instance_safereturns::CharacterInstanceSafereturns;
use eq_db_repos::tables::dynamic_zone_lockouts::DynamicZoneLockouts;
use eq_db_repos::tables::dynamic_zone_members::DynamicZoneMembers;
use eq_db_repos::tables::dynamic_zones::DynamicZones;
use mysql_async::prelude::Queryable;

use crate::db::{Db, R, ok};
use crate::instances::unix_now;
use crate::log;
use crate::rules::Rules;

/// DzLockout::ReplayTimer
pub const REPLAY_TIMER: &str = "Replay Timer";

/// DynamicZoneType
pub const DZ_TYPE_EXPEDITION: u8 = 1;

/// DynamicZoneMemberStatus
pub mod status {
    pub const UNKNOWN: u8 = 0;
    pub const ONLINE: u8 = 1;
    pub const OFFLINE: u8 = 2;
    pub const IN_DZ: u8 = 3;
    pub const LINKDEAD: u8 = 4;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DzMember {
    pub id: u32,
    pub name: String,
    pub status: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DzLoc {
    pub zone_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

/// One statement of lockout rows. It holds the values themselves, so making it again adds nothing twice.
#[derive(Debug)]
enum LockoutWrite {
    Expedition(u32, Vec<DzLockout>),
    Characters(Vec<u32>, DzLockout),
}

/// DzLockout: an event (or the replay timer) of an expedition that is locked until `expire_time`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DzLockout {
    pub expedition: String,
    pub event: String,
    pub expire_time: i64,
    pub duration: u32,
    pub uuid: String,
}

impl DzLockout {
    /// `DzLockout::Create`: `seconds` scaled by `Expedition:LockoutDurationMultiplier` (`mult`), a new uuid
    /// when none is given, expiring `seconds` after `now`.
    pub fn create(
        expedition: &str,
        event: &str,
        seconds: u32,
        uuid: &str,
        mult: f32,
        now: i64,
    ) -> DzLockout {
        let seconds = (seconds as f32 * mult) as u32;
        DzLockout {
            expedition: expedition.to_string(),
            event: event.to_string(),
            expire_time: now + i64::from(seconds),
            duration: seconds,
            uuid: if uuid.is_empty() {
                new_uuid()
            } else {
                uuid.to_string()
            },
        }
    }

    pub fn is_expired(&self, now: i64) -> bool {
        self.expire_time <= now
    }
    pub fn is_replay(&self) -> bool {
        self.event == REPLAY_TIMER
    }
    pub fn is_event(&self, event: &str) -> bool {
        self.event == event
    }
    /// (days, hours, minutes) left, as DzLockout::GetTimeRemainingStrs
    pub fn time_remaining(&self, now: i64) -> (i64, i64, i64) {
        let left = (self.expire_time - now).max(0);
        (left / 86400, left % 86400 / 3600, left % 3600 / 60)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dz {
    pub id: u32,
    pub kind: u8,
    pub uuid: String,
    pub name: String,
    pub min_players: u32,
    pub max_players: u32,
    pub instance_id: u32,
    pub zone_id: u32,
    pub version: u32,
    pub start_time: i64,
    pub duration: u32,
    pub never_expires: bool,
    pub leader: DzMember,
    pub members: Vec<DzMember>,
    pub compass: DzLoc,
    pub safe_return: DzLoc,
    pub zone_in: DzLoc,
    pub has_zone_in: bool,
    pub switch_id: i32,
    pub locked: bool,
    pub replay_on_join: bool,
    pub lockouts: Vec<DzLockout>,
}

impl Dz {
    /// A dynamic zone about to be made as an expedition: `DynamicZoneBase::m_add_replay` starts true
    /// (dynamic_zone_base.h:242), the replay timer is given to members that join.
    pub fn new_expedition() -> Dz {
        Dz {
            kind: DZ_TYPE_EXPEDITION,
            replay_on_join: true,
            ..Default::default()
        }
    }

    pub fn seconds_remaining(&self, now: i64) -> u32 {
        if self.never_expires {
            return 0;
        }
        (self.start_time + i64::from(self.duration) - now).max(0) as u32
    }
    pub fn has_member(&self, id: u32) -> bool {
        self.members.iter().any(|m| m.id == id)
    }
    pub fn member_by_name(&self, name: &str) -> Option<&DzMember> {
        self.members
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }
    pub fn has_lockout(&self, event: &str, now: i64) -> bool {
        self.lockouts
            .iter()
            .any(|l| l.event == event && !l.is_expired(now))
    }
    pub fn has_replay_lockout(&self, now: i64) -> bool {
        self.has_lockout(REPLAY_TIMER, now)
    }
}

/// A fresh uuid (EQ::Util::UUID::Generate): version 4 layout
pub fn new_uuid() -> String {
    let n: u128 = rand::random();
    let h = format!("{n:032x}");
    format!(
        "{}-{}-4{}-a{}-{}",
        &h[0..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}

/// Who a request is for: the requester's raid or group as the zone holds it (`Server::dz_party`), leader
/// first. The members are not read from the `group_id` table: that is written behind the zone and may not
/// have a new one yet.
#[derive(Clone, Debug, Default)]
pub struct Party {
    pub is_raid: bool,
    pub leader: String,
    pub names: Vec<String>,
    /// A group whose leader is not in this zone: the zone's name for it may be stale, the request reads
    /// `group_leaders` (ExpeditionRequest::CanGroupRequest, Group::GetLeaderName).
    pub leader_group: Option<u32>,
}

impl Party {
    pub fn solo(name: &str) -> Self {
        Party {
            is_raid: false,
            leader: name.to_string(),
            names: vec![name.to_string()],
            leader_group: None,
        }
    }
}

/// What `ExpeditionRequest::Validate` found.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub allowed: bool,
    pub is_raid: bool,
    pub leader_id: u32,
    pub leader_name: String,
    pub members: Vec<DzMember>,
    /// the lockouts the leader carries for this expedition (the new expedition inherits them)
    pub lockouts: Vec<DzLockout>,
    /// what the leader is told: (string id, args) of a message string, or a plain line
    pub messages: Vec<RequestMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestMessage {
    Str(u32, Vec<String>),
    Text(String),
}

pub mod str_id {
    pub const DZ_YOU_BELONG: u32 = 3500;
    pub const DZ_REPLAY_YOU: u32 = 3501;
    pub const DZ_PLAYER_COUNT: u32 = 3503;
    pub const DZ_REPLAY_OTHER: u32 = 3504;
    pub const DZ_AVAILABLE: u32 = 3507;
    pub const DZ_PREVENT_ENTERING: u32 = 3510;
    pub const DZ_NOT_LEADER: u32 = 3513;
    pub const DZ_NOT_MEMBER: u32 = 3514;
    pub const DZ_REMOVED: u32 = 3516;
    pub const DZ_LEADER_OFFLINE: u32 = 3518;
    pub const DZ_MINUTES_REMAIN: u32 = 3551;
    pub const DZ_TIMER: u32 = 3519;
    pub const DZ_LEADER_NAME: u32 = 3520;
    pub const DZ_LEADER_YOU: u32 = 3521;
    pub const DZ_INVITE_ACCEPTED: u32 = 3522;
    pub const DZ_ADDED: u32 = 3523;
    pub const DZ_INVITE_DECLINED: u32 = 3525;
    pub const DZ_INVITED: u32 = 3527;
    /// "The way is blocked to you.  Perhaps you would be able to enter if there was a reason to come here."
    pub const DZ_WAY_IS_BLOCKED: u32 = 3528;
    pub const DZ_NO_TIMERS: u32 = 3529;
    pub const DZ_EVENT_TIMER: u32 = 3561;
}

fn entry(l: &DzLockout) -> DzLockoutEntry {
    DzLockoutEntry {
        uuid: l.uuid.clone(),
        event_name: l.event.clone(),
        expire_time: l.expire_time,
        duration: l.duration,
    }
}

fn char_entry(l: &DzLockout) -> CharacterDzLockout {
    CharacterDzLockout {
        char_id: 0,
        expire_time: l.expire_time,
        duration: l.duration,
        event_name: l.event.clone(),
        uuid: l.uuid.clone(),
        expedition_name: l.expedition.clone(),
    }
}

impl Db {
    // ---- loading ----

    /// Every dynamic zone whose instance has not expired, with members and lockouts
    /// (DynamicZone::CacheAllFromDatabase). Member statuses are unknown until a zone says more.
    pub async fn dz_load_all(&self) -> Vec<Dz> {
        self.dz_load_all_checked().await.unwrap_or_default()
    }

    /// `dz_load_all`, but None when a query failed: "no dynamic zones" and "could not read them" are different
    /// answers for the cache (a failed read must not empty it).
    pub async fn dz_load_all_checked(&self) -> Option<Vec<Dz>> {
        self.dz_load_rows(None).await
    }

    /// The dynamic zone even when its instance has expired: a script that holds it still changes it
    /// (the C++ changes its own object).
    pub async fn dz_load_any(&self, dz_id: u32) -> Option<Dz> {
        self.dz_load_rows(Some(dz_id)).await?.pop()
    }

    async fn dz_load_rows(&self, id: Option<u32>) -> Option<Vec<Dz>> {
        let r = async {
            let mut c = self.conn().await?;
            let repo = self.repo::<DynamicZones>();
            let instances = self.t("instance_list");
            let dzs = match id {
                Some(id) => repo.with_instance_by_id(&mut c, &instances, id).await?,
                None => {
                    repo.all_with_instance_not_expired(&mut c, &instances)
                        .await?
                }
            };
            let members = self
                .repo::<DynamicZoneMembers>()
                .all_with_names(&mut c, &self.t("character_data"))
                .await?;
            let lockouts = self.repo::<DynamicZoneLockouts>().all(&mut c).await?;
            Ok::<_, mysql_async::Error>((dzs, members, lockouts))
        }
        .await;
        let (dzs, members, lockouts) = ok(r.map(Some), "DzLoadAll")?;
        Some(
            dzs.into_iter()
                .map(|e| {
                    let mut dz = Dz {
                        id: e.id,
                        kind: e.r#type as u8,
                        uuid: e.uuid,
                        name: e.name.clone(),
                        min_players: e.min_players as u32,
                        max_players: e.max_players as u32,
                        instance_id: e.instance_id as u32,
                        zone_id: e.zone as u32,
                        version: e.version as u32,
                        start_time: i64::from(e.start_time),
                        duration: e.duration as u32,
                        never_expires: e.never_expires != 0,
                        leader: DzMember {
                            id: e.leader_id as u32,
                            ..Default::default()
                        },
                        compass: DzLoc {
                            zone_id: e.compass_zone_id as u32,
                            x: e.compass_x,
                            y: e.compass_y,
                            z: e.compass_z,
                            heading: 0.0,
                        },
                        safe_return: DzLoc {
                            zone_id: e.safe_return_zone_id as u32,
                            x: e.safe_return_x,
                            y: e.safe_return_y,
                            z: e.safe_return_z,
                            heading: e.safe_return_heading,
                        },
                        zone_in: DzLoc {
                            zone_id: 0,
                            x: e.zone_in_x,
                            y: e.zone_in_y,
                            z: e.zone_in_z,
                            heading: e.zone_in_heading,
                        },
                        has_zone_in: e.has_zone_in,
                        switch_id: e.dz_switch_id,
                        locked: e.is_locked != 0,
                        replay_on_join: e.add_replay != 0,
                        ..Default::default()
                    };
                    for m in members.iter().filter(|m| m.dynamic_zone_id == dz.id) {
                        if m.character_id == dz.leader.id {
                            dz.leader.name = m.character_name.clone();
                        }
                        dz.members.push(DzMember {
                            id: m.character_id,
                            name: m.character_name.clone(),
                            status: status::UNKNOWN,
                        });
                    }
                    for l in lockouts.iter().filter(|l| l.dynamic_zone_id == dz.id) {
                        dz.lockouts.push(DzLockout {
                            expedition: e.name.clone(),
                            event: l.event_name.clone(),
                            expire_time: l.expire_time,
                            duration: l.duration,
                            uuid: l.from_expedition_uuid.clone(),
                        });
                    }
                    dz
                })
                .collect(),
        )
    }

    pub async fn dz_load(&self, dz_id: u32) -> Option<Dz> {
        self.dz_load_all().await.into_iter().find(|d| d.id == dz_id)
    }

    /// `dz_load` for the cache: None when the read failed, Some(None) when the dynamic zone is gone or expired.
    pub async fn dz_load_checked(&self, dz_id: u32) -> Option<Option<Dz>> {
        let all = self.dz_load_all_checked().await?;
        Some(all.into_iter().find(|d| d.id == dz_id))
    }

    // ---- creating ----

    /// DynamicZoneBase::Create: the instance, then the row. The dz gets its id, uuid and instance.
    pub async fn dz_create(&self, dz: &mut Dz, rules: &Rules) -> u32 {
        if dz.instance_id == 0 {
            if dz.zone_id == 0 {
                return 0;
            }
            let Some(iid) = self.get_unused_instance_id(rules).await else {
                return 0;
            };
            dz.start_time = unix_now() as i64;
            let created = self
                .create_instance(iid, dz.zone_id, dz.version, dz.duration)
                .await;
            if !created {
                return 0;
            }
            if dz.never_expires {
                let sql = format!(
                    "UPDATE {} SET never_expires = 1 WHERE id = {iid}",
                    self.t("instance_list")
                );
                if let Ok(mut c) = self.conn().await {
                    let _ = c.query_drop(sql).await;
                }
            }
            dz.instance_id = u32::from(iid);
        }
        dz.uuid = new_uuid();
        let row = DynamicZones {
            id: 0,
            instance_id: dz.instance_id as i32,
            r#type: dz.kind,
            uuid: dz.uuid.clone(),
            name: dz.name.clone(),
            leader_id: dz.leader.id,
            min_players: dz.min_players,
            max_players: dz.max_players,
            dz_switch_id: dz.switch_id,
            compass_zone_id: dz.compass.zone_id,
            compass_x: dz.compass.x,
            compass_y: dz.compass.y,
            compass_z: dz.compass.z,
            safe_return_zone_id: dz.safe_return.zone_id,
            safe_return_x: dz.safe_return.x,
            safe_return_y: dz.safe_return.y,
            safe_return_z: dz.safe_return.z,
            safe_return_heading: dz.safe_return.heading,
            zone_in_x: dz.zone_in.x,
            zone_in_y: dz.zone_in.y,
            zone_in_z: dz.zone_in.z,
            zone_in_heading: dz.zone_in.heading,
            has_zone_in: u8::from(dz.has_zone_in),
            is_locked: i8::from(dz.locked),
            add_replay: i8::from(dz.replay_on_join),
        };
        let r = async {
            let mut c = self.conn().await?;
            self.repo::<DynamicZones>().insert_one(&mut c, row).await
        }
        .await;
        dz.id = ok(r.map(|r| Some(r.id)), "DzCreate").unwrap_or(0);
        dz.id
    }

    // ---- members ----

    /// DynamicZoneBase::AddMember (the database part): the row and the instance membership
    pub async fn dz_add_member(&self, dz: &Dz, character_id: u32) {
        if let Ok(mut c) = self.conn().await {
            ok(
                self.repo::<DynamicZoneMembers>()
                    .add_member(&mut c, dz.id, character_id)
                    .await
                    .map(Some),
                "DzAddMember",
            );
        }
        self.add_client_to_instance(dz.instance_id as u16, character_id)
            .await;
    }

    /// DynamicZoneBase::RemoveMember (the database part)
    pub async fn dz_remove_member(&self, dz: &Dz, character_id: u32) {
        if let Ok(mut c) = self.conn().await {
            ok(
                self.repo::<DynamicZoneMembers>()
                    .remove_member(&mut c, dz.id, character_id)
                    .await
                    .map(Some),
                "DzRemoveMember",
            );
        }
        self.remove_client_from_instance(dz.instance_id as u16, character_id)
            .await;
    }

    /// DynamicZoneBase::RemoveAllMembers (the database part)
    pub async fn dz_remove_all_members(&self, dz: &Dz) {
        if let Ok(mut c) = self.conn().await {
            ok(
                self.repo::<DynamicZoneMembers>()
                    .remove_all_members(&mut c, dz.id)
                    .await
                    .map(Some),
                "DzRemoveAllMembers",
            );
        }
        self.remove_clients_from_instance(dz.instance_id as u16)
            .await;
    }

    async fn dz_update(&self, sql: String, what: &str) {
        if let Ok(mut c) = self.conn().await {
            ok(c.query_drop(sql).await.map(Some), what);
        }
    }

    pub async fn dz_set_leader(&self, dz_id: u32, leader_id: u32) {
        self.dz_update(
            format!(
                "UPDATE {} SET leader_id = {leader_id} WHERE id = {dz_id}",
                self.t("dynamic_zones")
            ),
            "DzSetLeader",
        )
        .await;
    }

    pub async fn dz_set_compass(&self, dz_id: u32, l: &DzLoc) {
        self.dz_update(
            format!(
                "UPDATE {} SET compass_zone_id = {}, compass_x = {}, compass_y = {}, compass_z = {} WHERE id = {dz_id}",
                self.t("dynamic_zones"),
                l.zone_id,
                l.x,
                l.y,
                l.z
            ),
            "DzSetCompass",
        )
        .await;
    }

    /// `Client::Handle_Connect_OP_ZoneEntry`: the safe return of the zone's dynamic zone is kept for the character
    /// that enters it (world sends a character whose instance is gone there, `MoveCharacterToInstanceSafeReturn`);
    /// a zone without one clears what was kept.
    pub async fn set_instance_safe_return(
        &self,
        char_id: u32,
        (zone, instance): (u32, u32),
        safe: Option<(u32, f32, f32, f32, f32)>,
    ) {
        let repo = self.repo::<CharacterInstanceSafereturns>();
        // a job of the save queue: no connection counts as a failure too
        let mut conn = match self.conn().await {
            Ok(c) => c,
            Err(e) => return ok::<()>(Err(e), "SetInstanceSafeReturn"),
        };
        match safe {
            Some((safe_zone, x, y, z, heading)) => {
                let mut e = CharacterInstanceSafereturns {
                    character_id: char_id,
                    instance_zone_id: zone as i32,
                    instance_id: instance as i32,
                    safe_zone_id: safe_zone as i32,
                    safe_x: x,
                    safe_y: y,
                    safe_z: z,
                    safe_heading: heading,
                    ..Default::default()
                };
                ok(
                    repo.insert_one_or_update(&mut conn, &mut e).await,
                    "SetInstanceSafeReturn",
                );
            }
            None => {
                ok(
                    repo.delete_where(&mut conn, &format!("character_id = {char_id}"))
                        .await,
                    "ClearInstanceSafeReturn",
                );
            }
        }
    }

    pub async fn dz_set_safe_return(&self, dz_id: u32, l: &DzLoc) {
        self.dz_update(
            format!(
                "UPDATE {} SET safe_return_zone_id = {}, safe_return_x = {}, safe_return_y = {}, safe_return_z = {}, safe_return_heading = {} WHERE id = {dz_id}",
                self.t("dynamic_zones"),
                l.zone_id,
                l.x,
                l.y,
                l.z,
                l.heading
            ),
            "DzSetSafeReturn",
        )
        .await;
    }

    pub async fn dz_set_zone_in(&self, dz_id: u32, l: &DzLoc, has: bool) {
        self.dz_update(
            format!(
                "UPDATE {} SET zone_in_x = {}, zone_in_y = {}, zone_in_z = {}, zone_in_heading = {}, has_zone_in = {} WHERE id = {dz_id}",
                self.t("dynamic_zones"),
                l.x,
                l.y,
                l.z,
                l.heading,
                u8::from(has)
            ),
            "DzSetZoneIn",
        )
        .await;
    }

    pub async fn dz_set_switch_id(&self, dz_id: u32, switch_id: i32) {
        self.dz_update(
            format!(
                "UPDATE {} SET dz_switch_id = {switch_id} WHERE id = {dz_id}",
                self.t("dynamic_zones")
            ),
            "DzSetSwitchId",
        )
        .await;
    }

    pub async fn dz_set_locked(&self, dz_id: u32, locked: bool) {
        self.dz_update(
            format!(
                "UPDATE {} SET is_locked = {} WHERE id = {dz_id}",
                self.t("dynamic_zones"),
                u8::from(locked)
            ),
            "DzSetLocked",
        )
        .await;
    }

    pub async fn dz_set_replay_on_join(&self, dz_id: u32, on: bool) {
        self.dz_update(
            format!(
                "UPDATE {} SET add_replay = {} WHERE id = {dz_id}",
                self.t("dynamic_zones"),
                u8::from(on)
            ),
            "DzSetReplayOnJoin",
        )
        .await;
    }

    // ---- lockouts ----

    /// Every lockout of a character (character_expedition_lockouts, unexpired)
    pub async fn dz_character_lockouts(&self, char_id: u32) -> Vec<DzLockout> {
        let Ok(mut c) = self.conn().await else {
            return vec![];
        };
        let sql = format!(
            "SELECT expedition_name, event_name, UNIX_TIMESTAMP(expire_time), duration, from_expedition_uuid FROM {} WHERE character_id = {char_id} AND expire_time > NOW()",
            self.t("character_expedition_lockouts")
        );
        let rows: Vec<(String, String, i64, u32, String)> = c.query(sql).await.unwrap_or_default();
        rows.into_iter()
            .map(
                |(expedition, event, expire_time, duration, uuid)| DzLockout {
                    expedition,
                    event,
                    expire_time,
                    duration,
                    uuid,
                },
            )
            .collect()
    }

    /// The expedition's lockouts of every character in `char_ids` (replay timers first), by character
    pub async fn dz_lockouts_of(
        &self,
        char_ids: &[u32],
        expedition: &str,
    ) -> HashMap<u32, Vec<DzLockout>> {
        let Ok(mut c) = self.conn().await else {
            return HashMap::new();
        };
        let r = self
            .repo::<CharacterExpeditionLockouts>()
            .get_lockouts_by_characters(&mut c, char_ids, expedition, REPLAY_TIMER)
            .await;
        ok(r.map(Some), "DzLockoutsOf")
            .unwrap_or_default()
            .into_iter()
            .map(|(id, v)| {
                (
                    id,
                    v.into_iter()
                        .map(|l| DzLockout {
                            expedition: l.expedition_name,
                            event: l.event_name,
                            expire_time: l.expire_time,
                            duration: l.duration,
                            uuid: l.uuid,
                        })
                        .collect(),
                )
            })
            .collect()
    }

    /// Makes one lockout write; false: the database did not take it.
    async fn dz_lockout_write(&self, w: &LockoutWrite) -> bool {
        let r: R<()> = async {
            let c = &mut self.conn().await?;
            match w {
                LockoutWrite::Expedition(dz_id, lockouts) => {
                    let entries: Vec<_> = lockouts.iter().map(entry).collect();
                    let repo = self.repo::<DynamicZoneLockouts>();
                    repo.insert_lockouts(c, *dz_id, &entries).await?
                }
                LockoutWrite::Characters(ids, l) => {
                    let repo = self.repo::<CharacterExpeditionLockouts>();
                    repo.insert_lockout_for_characters(c, ids, &char_entry(l))
                        .await?
                }
            };
            Ok(())
        }
        .await;
        let done = r.is_ok();
        ok(r, "DzWriteLockout");
        done
    }

    /// A lockout write is tried again at once and not queued: run late, it could shorten a lockout added
    /// since or bring back one removed.
    async fn dz_write_lockouts(&self, w: LockoutWrite) {
        for _ in 0..3 {
            if self.dz_lockout_write(&w).await {
                return;
            }
        }
        log!(Error, "Lockout write given up: {w:?}");
    }

    /// DynamicZone::SaveLockouts: the expedition's own rows
    pub async fn dz_save_lockouts(&self, dz_id: u32, lockouts: &[DzLockout]) {
        self.dz_write_lockouts(LockoutWrite::Expedition(dz_id, lockouts.to_vec()))
            .await;
    }

    /// DynamicZone::AddCharacterLockout for many characters
    pub async fn dz_add_character_lockout(&self, char_ids: &[u32], l: &DzLockout) {
        self.dz_write_lockouts(LockoutWrite::Characters(char_ids.to_vec(), l.clone()))
            .await;
    }

    /// Add `seconds` to a lockout (DynamicZone::HandleLockoutDuration, insert_db). The new values are read
    /// first and written as they are: an addition made again after a lost reply would add twice.
    // shortcut: read then write, so another zone's change of the same row in between is overwritten; one
    // transaction would fix it
    pub async fn dz_add_character_lockout_duration(
        &self,
        char_ids: &[u32],
        l: &DzLockout,
        seconds: i32,
    ) {
        if char_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = char_ids.iter().map(u32::to_string).collect();
        let sql = format!(
            "SELECT character_id, UNIX_TIMESTAMP(expire_time), duration FROM {} WHERE character_id IN ({}) AND expedition_name = '{}' AND event_name = '{}'",
            self.t("character_expedition_lockouts"),
            ids.join(","),
            eq_db_repos::escape(&l.expedition),
            eq_db_repos::escape(&l.event)
        );
        let mut rows: Option<Vec<(u32, i64, u32)>> = None;
        for _ in 0..3 {
            let r: R<_> = async { self.conn().await?.query(&sql).await }.await;
            rows = ok(r.map(Some), "DzAddLockoutDuration");
            if rows.is_some() {
                break;
            }
        }
        let Some(rows) = rows else {
            log!(
                Error,
                "Lockout duration of {seconds}s given up for characters {char_ids:?}: {l:?}"
            );
            return;
        };
        for &id in char_ids {
            let new = match rows.iter().find(|r| r.0 == id) {
                Some(&(_, expire_time, duration)) => DzLockout {
                    expire_time: expire_time + i64::from(seconds),
                    duration: (i64::from(duration) + i64::from(seconds)).max(0) as u32,
                    ..l.clone()
                },
                None => l.clone(),
            };
            self.dz_write_lockouts(LockoutWrite::Characters(vec![id], new))
                .await;
        }
    }

    /// A lockout delete is tried again at once and not queued: run late, it could take a lockout added
    /// since.
    async fn dz_delete_lockouts(&self, sql: String, what: &str) {
        for _ in 0..3 {
            let r: R<()> = async { self.conn().await?.query_drop(&sql).await }.await;
            if r.is_ok() {
                return;
            }
            ok(r, what);
        }
    }

    pub async fn dz_remove_character_lockout(&self, char_id: u32, expedition: &str, event: &str) {
        self.dz_delete_lockouts(
            format!(
                "DELETE FROM {} WHERE character_id = {char_id} AND expedition_name = '{}' AND event_name = '{}'",
                self.t("character_expedition_lockouts"),
                eq_db_repos::escape(expedition),
                eq_db_repos::escape(event)
            ),
            "DzRemoveCharacterLockout",
        )
        .await;
    }

    /// DynamicZone::RemoveCharacterLockouts: all of the character's, one expedition's or one event's
    pub async fn dz_remove_character_lockouts(&self, char_id: u32, expedition: &str, event: &str) {
        let mut cond = format!("character_id = {char_id}");
        if !event.is_empty() {
            cond += &format!(
                " AND expedition_name = '{}' AND event_name = '{}'",
                eq_db_repos::escape(expedition),
                eq_db_repos::escape(event)
            );
        } else if !expedition.is_empty() {
            cond += &format!(
                " AND expedition_name = '{}'",
                eq_db_repos::escape(expedition)
            );
        }
        self.dz_delete_lockouts(
            format!(
                "DELETE FROM {} WHERE {cond}",
                self.t("character_expedition_lockouts")
            ),
            "DzRemoveCharacterLockouts",
        )
        .await;
    }

    pub async fn dz_remove_lockout(&self, dz_id: u32, event: &str) {
        self.dz_delete_lockouts(
            format!(
                "DELETE FROM {} WHERE dynamic_zone_id = {dz_id} AND event_name = '{}'",
                self.t("dynamic_zone_lockouts"),
                eq_db_repos::escape(event)
            ),
            "DzRemoveLockout",
        )
        .await;
    }

    // ---- the request ----

    /// ExpeditionRequest::Validate for the character `char_id` creating `dz`
    pub async fn dz_request(
        &self,
        dz: &Dz,
        char_id: u32,
        char_name: &str,
        gm_bypass: bool,
        now: i64,
        mut party: Party,
    ) -> Request {
        use RequestMessage::{Str, Text};
        // the database's leader only if still a member: one who has left is never put into the party
        if let Some(gid) = party.leader_group
            && let Some(row) = crate::groups::db_get_leader_row(self, gid).await
            && let Some(i) = party
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(&row.leadername))
        {
            party.names[..=i].rotate_right(1);
            party.leader.clone_from(&party.names[0]);
        }
        let mut req = Request {
            is_raid: party.is_raid,
            leader_name: party.leader,
            ..Default::default()
        };
        // a raid larger than the expedition: the leader and the lowest groups first, all checked
        let name_refs: Vec<&str> = party.names.iter().map(String::as_str).collect();
        // ExpeditionRequest::CanMembersJoin
        let entries = {
            let Ok(mut c) = self.conn().await else {
                return req;
            };
            ok(
                self.repo::<DynamicZones>()
                    .get_characters_with_dz(
                        &mut c,
                        &name_refs,
                        i32::from(DZ_TYPE_EXPEDITION),
                        &self.t("character_data"),
                        &self.t("dynamic_zone_members"),
                    )
                    .await
                    .map(Some),
                "DzRequest",
            )
            .unwrap_or_default()
        };
        if entries.is_empty() {
            return req;
        }
        let is_solo = entries.len() == 1;
        req.leader_id = entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(&req.leader_name))
            .map_or(char_id, |e| e.id);
        let mut conflicts = false;
        for e in &entries {
            req.members.push(DzMember {
                id: e.id,
                name: e.name.clone(),
                status: status::ONLINE,
            });
        }
        if is_solo && entries[0].dz_id != 0 {
            req.messages.push(Str(str_id::DZ_YOU_BELONG, vec![]));
            return req;
        }
        let ids: Vec<u32> = entries.iter().map(|e| e.id).collect();
        // ExpeditionRequest::CheckMembersForConflicts, ExpeditionRequest::SaveLeaderLockouts
        let lockouts = self.dz_lockouts_of(&ids, &dz.name).await;
        let mut leader_replay = false;
        if let Some(ll) = lockouts.get(&req.leader_id) {
            for l in ll.iter().filter(|l| !l.is_expired(now)) {
                req.lockouts.push(l.clone());
                leader_replay |= l.is_replay();
            }
        }
        for e in &entries {
            if e.dz_id != 0 {
                conflicts = true;
                req.messages.push(Text(format!(
                    // ExpeditionRequest::SendLeaderMemberInExpedition
                    "{char_name} attempted to create an expedition but {} already belongs to one.",
                    e.name
                )));
            }
            for l in lockouts.get(&e.id).into_iter().flatten() {
                if l.is_expired(now) {
                    continue;
                }
                let (d, h, m) = l.time_remaining(now);
                if l.is_replay() {
                    conflicts = true;
                    req.messages.push(if is_solo {
                        Str(
                            // ExpeditionRequest::SendLeaderMemberReplayLockout
                            str_id::DZ_REPLAY_YOU,
                            vec![d.to_string(), h.to_string(), m.to_string()],
                        )
                    } else {
                        Str(
                            str_id::DZ_REPLAY_OTHER,
                            vec![e.name.clone(), d.to_string(), h.to_string(), m.to_string()],
                        )
                    });
                } else if !leader_replay
                    && e.id != req.leader_id
                    && !req.lockouts.iter().any(|x| x.is_event(&l.event))
                {
                    conflicts = true;
                    req.messages.push(Str(
                        // ExpeditionRequest::SendLeaderMemberEventLockout
                        str_id::DZ_EVENT_TIMER,
                        vec![
                            e.name.clone(),
                            l.event.clone(),
                            d.to_string(),
                            h.to_string(),
                            m.to_string(),
                        ],
                    ));
                }
            }
        }
        // ExpeditionRequest::IsPlayerCountValidated (the leader hears `req.messages`: ExpeditionRequest::SendLeaderMessage)
        let count_ok = gm_bypass || req.members.len() as u32 >= dz.min_players;
        if !conflicts && !count_ok {
            req.messages.push(Str(
                str_id::DZ_PLAYER_COUNT,
                vec![
                    req.members.len().to_string(),
                    dz.min_players.to_string(),
                    dz.max_players.to_string(),
                ],
            ));
        }
        req.allowed = !conflicts && count_ok;
        // members beyond the maximum are not added (the leader is first)
        req.members.truncate(dz.max_players as usize);
        req
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockout_time_math() {
        let l = DzLockout {
            expire_time: 1000 + 86400 + 2 * 3600 + 5 * 60 + 9,
            ..Default::default()
        };
        assert_eq!(l.time_remaining(1000), (1, 2, 5));
        assert!(!l.is_expired(1000));
        assert!(l.is_expired(l.expire_time));
        assert_eq!(l.time_remaining(l.expire_time + 50), (0, 0, 0));
        let r = DzLockout {
            event: REPLAY_TIMER.into(),
            ..Default::default()
        };
        assert!(r.is_replay() && !l.is_replay());
    }

    #[test]
    fn a_new_expedition_gives_the_replay_timer_to_members_that_join() {
        let dz = Dz::new_expedition();
        assert!(dz.replay_on_join);
        assert_eq!(dz.kind, DZ_TYPE_EXPEDITION);
    }

    #[test]
    fn remaining_seconds_never_negative_and_zero_without_expiry() {
        let mut dz = Dz {
            start_time: 100,
            duration: 60,
            ..Default::default()
        };
        assert_eq!(dz.seconds_remaining(130), 30);
        assert_eq!(dz.seconds_remaining(500), 0);
        dz.never_expires = true;
        assert_eq!(dz.seconds_remaining(110), 0);
    }

    #[test]
    fn create_scales_the_seconds_and_fills_a_missing_uuid() {
        let l = DzLockout::create("Exp", "Boss", 100, "", 1.5, 1000);
        assert_eq!((l.duration, l.expire_time), (150, 1150));
        assert_eq!(l.uuid.len(), 36);
        assert_eq!(
            DzLockout::create("Exp", "Boss", 10, "u-1", 1.0, 0).uuid,
            "u-1"
        );
    }

    #[test]
    fn uuids_look_like_uuids() {
        let u = new_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(u.matches('-').count(), 4);
        assert_ne!(u, new_uuid());
    }
}
