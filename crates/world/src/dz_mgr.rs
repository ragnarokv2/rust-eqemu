//! `DynamicZoneManager::TryCreate` and the member calls of `DynamicZoneBase` for the dynamic zones world makes
//! itself (the dynamic zone of a shared task, a `DynamicZoneType::Mission`).
//!
//! The dynamic zone is written to the database (the instance, `dynamic_zones`, `dynamic_zone_members`,
//! `instance_list_player`) and announced to every zone with the fixed header the zones use (dz id, sender zone 0,
//! sender instance 0): they reload that dynamic zone from the database. The database is the source of truth, so
//! world keeps no cache of these dynamic zones (see `dz.rs`).
//!
//! World's `DynamicZone::Process` work (the expiry pass, the expire warnings, the member statuses and the leader
//! choice) runs against the database in `dz_process.rs` for these dynamic zones as for the zones' own.

use eq_db_repos::tables::dynamic_zone_members::DynamicZoneMembers;
use eq_db_repos::tables::dynamic_zones::DynamicZones;
use mysql_async::Row;

use crate::ops;
use crate::world::World;

/// `DynamicZoneType::Mission` (a shared task's dynamic zone)
pub const DZ_TYPE_MISSION: u8 = 4;
const MAX_INSTANCE_ID: u32 = 32000;

/// `DynamicZoneLocation`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DzLoc {
    pub zone_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

/// What `DynamicZoneManager::TryCreate` is asked for (a `DynamicZone` request).
#[derive(Clone, Debug, Default)]
pub struct DzRequest {
    pub kind: u8,
    pub zone_id: u32,
    pub version: u32,
    pub name: String,
    pub min_players: u32,
    pub max_players: u32,
    pub duration: u32,
    pub switch_id: i32,
    pub never_expires: bool,
    pub compass: DzLoc,
    pub safe_return: DzLoc,
    pub zone_in: DzLoc,
    pub has_zone_in: bool,
    pub leader_id: u32,
}

pub(crate) fn new_uuid() -> String {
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

/// A cereal binary reader: little endian numbers, a string is a u64 length and the bytes.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = u64::from_le_bytes(self.take(8)?.try_into().ok()?) as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn loc(&mut self) -> Option<DzLoc> {
        Some(DzLoc {
            zone_id: self.u32()?,
            x: self.f32()?,
            y: self.f32()?,
            z: self.f32()?,
            heading: self.f32()?,
        })
    }
}

/// `DynamicZoneBase::Unserialize` (the cereal archive of `DynamicZoneBase::serialize`), up to the duration: what a
/// zone's `CreateTaskDynamicZone` request carries. The members, start and expire times are world's to fill.
pub fn parse_dz_request(blob: &[u8]) -> Option<DzRequest> {
    let mut a = In(blob);
    let _id = a.u32()?;
    let zone_id = a.u32()?;
    let _instance = a.u32()?;
    let version = a.u32()?;
    let min_players = a.u32()?;
    let max_players = a.u32()?;
    let switch_id = a.u32()? as i32;
    let never_expires = a.u8()? != 0;
    let has_zone_in = a.u8()? != 0;
    let _has_member_statuses = a.u8()?;
    let _locked = a.u8()?;
    let _add_replay = a.u8()?;
    let name = a.string()?;
    let _uuid = a.string()?;
    // the leader: id, name, status (an int enum)
    let leader_id = a.u32()?;
    let _leader_name = a.string()?;
    let _status = a.u32()?;
    let kind = a.u32()? as u8;
    let compass = a.loc()?;
    let safe_return = a.loc()?;
    let zone_in = a.loc()?;
    let duration = i64::from_le_bytes(a.take(8)?.try_into().ok()?).max(0) as u32;
    Some(DzRequest {
        kind,
        zone_id,
        version,
        name,
        min_players,
        max_players,
        duration,
        switch_id,
        never_expires,
        compass,
        safe_return,
        zone_in,
        has_zone_in,
        leader_id,
    })
}

fn first_i64(rows: &[Row]) -> Option<i64> {
    rows.first()
        .and_then(|r| r.get::<Option<i64>, _>(0))
        .flatten()
}

impl World {
    /// A dynamic zone changed: every zone reloads it from the database.
    pub(crate) fn dz_announce(&self, op: u16, dz_id: u32) {
        let mut b = dz_id.to_le_bytes().to_vec();
        b.resize(200, 0);
        self.zones_send_all(op, &b);
    }

    /// `Database::TryGetUnusedInstanceID`
    async fn dz_try_unused_instance_id(&self) -> Option<u16> {
        let reserved = self.rules.i("Instances:ReservedInstances").max(0) as u32;
        if reserved >= MAX_INSTANCE_ID {
            return None;
        }
        let t = self.db.t("instance_list");
        let next = if self.rules.b("Instances:RecycleInstanceIds") {
            let first = self
                .db
                .rows(&format!("SELECT id FROM {t} WHERE id = {}", reserved + 1))
                .await;
            if first.is_empty() {
                return Some((reserved + 1) as u16);
            }
            first_i64(
                &self
                    .db
                    .rows(&format!(
                        "SELECT MIN(i.id + 1) AS next_available FROM {t} i LEFT JOIN {t} i2 ON i.id + 1 = i2.id WHERE i.id >= {reserved} AND i2.id IS NULL"
                    ))
                    .await,
            )?
        } else {
            first_i64(
                &self
                    .db
                    .rows(&format!(
                        "SELECT IFNULL(MAX(id), {reserved}) + 1 FROM {t} WHERE id > {reserved}"
                    ))
                    .await,
            )
            .unwrap_or(i64::from(reserved) + 1)
        };
        (next as u32 <= MAX_INSTANCE_ID).then_some(next as u16)
    }

    /// `Database::GetUnusedInstanceID`: ten tries, each one reserved with a "Prefetching" row.
    async fn dz_unused_instance_id(&self) -> Option<u16> {
        for _ in 0..10 {
            let Some(id) = self.dz_try_unused_instance_id().await else {
                continue;
            };
            let (n, _) = self
                .db
                .insert(&format!(
                    "INSERT INTO {} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) VALUES ({id}, 0, 0, 0, 0, 0, 0, 0, 'Prefetching')",
                    self.db.t("instance_list")
                ))
                .await;
            if n > 0 {
                return Some(id);
            }
        }
        None
    }

    /// `DynamicZoneManager::TryCreate`: the instance, the row, the members (cut to the maximum players), then
    /// the zones are told. Returns the new dynamic zone's id (0 = failed).
    pub async fn dz_create(&mut self, dz: &DzRequest, members: &[u32]) -> u32 {
        if dz.zone_id == 0 {
            eq_log::info!("[dz] CreateInstance failed, invalid zone id [0]");
            return 0;
        }
        let Some(instance) = self.dz_unused_instance_id().await else {
            eq_log::info!("[dz] Failed to find unused instance id");
            return 0;
        };
        let start = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let n = self
            .db
            .exec(&format!(
                "REPLACE INTO {} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) VALUES ({instance}, {}, {}, 0, {start}, {}, {}, {}, '')",
                self.db.t("instance_list"),
                dz.zone_id,
                dz.version,
                dz.duration,
                start + u64::from(dz.duration),
                u8::from(dz.never_expires)
            ))
            .await;
        if n == 0 {
            eq_log::info!(
                "[dz] Failed to create instance [{instance}] for zone [{}]",
                dz.zone_id
            );
            return 0;
        }
        let row = DynamicZones {
            id: 0,
            instance_id: i32::from(instance),
            r#type: dz.kind,
            uuid: new_uuid(),
            name: dz.name.clone(),
            leader_id: dz.leader_id,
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
            is_locked: 0,
            add_replay: 0,
        };
        let Some(mut c) = self.db.conn().await else {
            return 0;
        };
        let id = match self.db.repo::<DynamicZones>().insert_one(&mut c, row).await {
            Ok(r) => r.id,
            Err(e) => {
                eq_log::error!("[dz] dynamic_zones row not saved: {e}");
                return 0;
            }
        };
        drop(c);
        // SaveMembers: no more than the maximum players
        for m in members.iter().take(dz.max_players as usize) {
            self.dz_save_member(id, u32::from(instance), *m).await;
        }
        eq_log::info!("[dz] Created new dz [{id}] for zone [{}]", dz.zone_id);
        self.dz_announce(ops::DzAddRemoveMember, id);
        id
    }

    async fn dz_save_member(&self, dz_id: u32, instance: u32, character_id: u32) {
        if let Some(mut c) = self.db.conn().await
            && let Err(e) = self
                .db
                .repo::<DynamicZoneMembers>()
                .add_member(&mut c, dz_id, character_id)
                .await
        {
            eq_log::error!("[dz] member {character_id} of dz {dz_id} not saved: {e}");
        }
        self.db
            .exec(&format!(
                "REPLACE INTO {} (id, charid) VALUES ({instance}, {character_id})",
                self.db.t("instance_list_player")
            ))
            .await;
    }

    /// (instance id, member ids) of a dynamic zone row
    pub(crate) async fn dz_row(&self, dz_id: u32) -> Option<(u32, Vec<u32>)> {
        let r = self
            .db
            .rows(&format!(
                "SELECT instance_id FROM {} WHERE id = {dz_id}",
                self.db.t("dynamic_zones")
            ))
            .await;
        let instance = first_i64(&r)? as u32;
        let m = self
            .db
            .rows(&format!(
                "SELECT character_id FROM {} WHERE dynamic_zone_id = {dz_id}",
                self.db.t("dynamic_zone_members")
            ))
            .await;
        let members = m
            .iter()
            .filter_map(|r| r.get::<Option<i64>, _>(0).flatten())
            .map(|v| v as u32)
            .collect();
        Some((instance, members))
    }

    /// `DynamicZoneBase::AddMember`: false when the character is a member already.
    pub async fn dz_add_member(&mut self, dz_id: u32, character_id: u32) -> bool {
        let Some((instance, members)) = self.dz_row(dz_id).await else {
            return false;
        };
        if members.contains(&character_id) {
            return false;
        }
        self.dz_save_member(dz_id, instance, character_id).await;
        self.dz_announce(ops::DzAddRemoveMember, dz_id);
        true
    }

    /// `DynamicZoneBase::RemoveMember`: false when the character is not a member.
    pub async fn dz_remove_member(&mut self, dz_id: u32, character_id: u32) -> bool {
        let Some((instance, members)) = self.dz_row(dz_id).await else {
            return false;
        };
        if !members.contains(&character_id) {
            return false;
        }
        if let Some(mut c) = self.db.conn().await
            && let Err(e) = self
                .db
                .repo::<DynamicZoneMembers>()
                .remove_member(&mut c, dz_id, character_id)
                .await
        {
            eq_log::error!("[db] expedition member removal failed: {e}");
        }
        self.db
            .exec(&format!(
                "DELETE FROM {} WHERE id = {instance} AND charid = {character_id}",
                self.db.t("instance_list_player")
            ))
            .await;
        self.dz_announce(ops::DzAddRemoveMember, dz_id);
        true
    }

    /// `DynamicZoneBase::RemoveAllMembers`
    pub async fn dz_remove_all_members(&mut self, dz_id: u32) {
        let Some((instance, _)) = self.dz_row(dz_id).await else {
            return;
        };
        if let Some(mut c) = self.db.conn().await
            && let Err(e) = self
                .db
                .repo::<DynamicZoneMembers>()
                .remove_all_members(&mut c, dz_id)
                .await
        {
            eq_log::error!("[db] expedition members removal failed: {e}");
        }
        self.db
            .exec(&format!(
                "DELETE FROM {} WHERE id = {instance}",
                self.db.t("instance_list_player")
            ))
            .await;
        self.dz_announce(ops::DzRemoveAllMembers, dz_id);
    }

    /// `DynamicZone::SetNewLeader`: false when the character is not a member.
    pub async fn dz_set_new_leader(&mut self, dz_id: u32, character_id: u32) -> bool {
        let Some((_, members)) = self.dz_row(dz_id).await else {
            return false;
        };
        if !members.contains(&character_id) {
            return false;
        }
        self.db
            .exec(&format!(
                "UPDATE {} SET leader_id = {character_id} WHERE id = {dz_id}",
                self.db.t("dynamic_zones")
            ))
            .await;
        self.dz_announce(ops::DzLeaderChanged, dz_id);
        true
    }
}
