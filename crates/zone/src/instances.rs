//! Instances (common/database_instances.cpp, the zone side): the `instance_list` / `instance_list_player`
//! rows a character is invited to, their expiry, and the id allocation. The zone boots an instance on
//! world's order (zone_boot.rs); world purges the expired ones (world/db.rs).
//!
//! Every function is a `Database::` method of the C++ with the same name in snake case.

use eq_db_repos::tables::instance_list::InstanceList;
use eq_db_repos::tables::instance_list_player::InstanceListPlayer;
use mysql_async::prelude::Queryable;

use crate::db::{Db, ok};
use crate::rules::Rules;

/// The ids above this are never handed out
pub const MAX_INSTANCE_ID: u32 = 32000;

/// `start_time + duration <= now` (u64 so the sum cannot overflow), unless it never expires.
pub fn is_expired(start_time: u32, duration: u32, never_expires: bool, now: u64) -> bool {
    !never_expires && u64::from(start_time) + u64::from(duration) <= now
}

/// Seconds left (clamped at 0; the C++ wraps).
pub fn time_remaining(start_time: u32, duration: u32, now: u64) -> u32 {
    (u64::from(start_time) + u64::from(duration)).saturating_sub(now) as u32
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Db {
    async fn instance_row(&self, instance_id: u16) -> Option<InstanceList> {
        if instance_id == 0 {
            return None;
        }
        let r = async {
            let mut c = self.conn().await?;
            self.repo::<InstanceList>()
                .find_one(&mut c, i32::from(instance_id))
                .await
        }
        .await;
        Some(ok(r, "FindInstance")).filter(|i| i.id != 0)
    }

    async fn run(&self, sql: &str, what: &str) -> bool {
        let r = async {
            let mut c = self.conn().await?;
            c.query_drop(sql).await
        }
        .await;
        match r {
            Ok(()) => true,
            Err(e) => {
                crate::log!(Error, "MySQL query failed ({what}): {e}");
                false
            }
        }
    }

    pub async fn add_client_to_instance(&self, instance_id: u16, character_id: u32) -> bool {
        self.run(
            &format!(
                "REPLACE INTO {} (id, charid) VALUES ({instance_id}, {character_id})",
                self.t("instance_list_player")
            ),
            "AddClientToInstance",
        )
        .await
    }

    pub async fn check_instance_by_char_id(&self, instance_id: u16, character_id: u32) -> bool {
        if instance_id == 0 {
            return false;
        }
        let r = async {
            let mut c = self.conn().await?;
            self.repo::<InstanceListPlayer>()
                .get_where(
                    &mut c,
                    &format!("id = {instance_id} AND charid = {character_id}"),
                )
                .await
        }
        .await;
        !ok(r, "CheckInstanceByCharID").is_empty()
    }

    pub async fn check_instance_exists(&self, instance_id: u16) -> bool {
        self.instance_row(instance_id).await.is_some()
    }

    /// Database::CheckInstanceExpired: a missing instance is expired.
    pub async fn check_instance_expired(&self, instance_id: u16) -> bool {
        let Some(i) = self.instance_row(instance_id).await else {
            return true;
        };
        is_expired(i.start_time, i.duration, i.never_expires != 0, unix_now())
    }

    /// Database::CreateInstance
    pub async fn create_instance(
        &self,
        instance_id: u16,
        zone_id: u32,
        version: u32,
        duration: u32,
    ) -> bool {
        let start = unix_now() as u32;
        self.run(
            &format!(
                "DELETE FROM {} WHERE instance_id = {instance_id}",
                self.t("respawn_times")
            ),
            "ClearInstanceTimers",
        )
        .await;
        let ok_ = self
            .run(
                &format!(
                    "REPLACE INTO {} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) \
                     VALUES ({instance_id}, {zone_id}, {version}, 0, {start}, {duration}, {}, 0, '')",
                    self.t("instance_list"),
                    u64::from(start) + u64::from(duration)
                ),
                "CreateInstance",
            )
            .await;
        ok_ && instance_id > 0
    }

    /// Database::TryGetUnusedInstanceID
    async fn try_get_unused_instance_id(&self, rules: &Rules) -> Option<u16> {
        let reserved = rules.i("Instances:ReservedInstances").max(0) as u32;
        if reserved >= MAX_INSTANCE_ID {
            return None;
        }
        let t = self.t("instance_list");
        let mut c = self.conn().await.ok()?;
        let one = |rows: Vec<Option<i64>>| rows.into_iter().next().flatten();
        if rules.b("Instances:RecycleInstanceIds") {
            let first: Vec<Option<i64>> = c
                .query(format!("SELECT id FROM {t} WHERE id = {}", reserved + 1))
                .await
                .ok()?;
            if first.is_empty() {
                return Some((reserved + 1) as u16);
            }
            let next = one(c
                .query(format!(
                    "SELECT MIN(i.id + 1) AS next_available FROM {t} i LEFT JOIN {t} i2 ON i.id + 1 = i2.id \
                     WHERE i.id >= {reserved} AND i2.id IS NULL"
                ))
                .await
                .ok()?)?;
            return (next as u32 <= MAX_INSTANCE_ID).then_some(next as u16);
        }
        let next = one(c
            .query(format!(
                "SELECT IFNULL(MAX(id), {reserved}) + 1 FROM {t} WHERE id > {reserved}"
            ))
            .await
            .ok()?)
        .unwrap_or(i64::from(reserved) + 1);
        (next as u32 <= MAX_INSTANCE_ID).then_some(next as u16)
    }

    /// Database::GetUnusedInstanceID: ten tries, each one reserved with a "Prefetching" row.
    pub async fn get_unused_instance_id(&self, rules: &Rules) -> Option<u16> {
        for _ in 0..10 {
            let Some(id) = self.try_get_unused_instance_id(rules).await else {
                continue;
            };
            let sql = format!(
                "INSERT INTO {} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) \
                 VALUES ({id}, 0, 0, 0, 0, 0, 0, 0, 'Prefetching')",
                self.t("instance_list")
            );
            if self.run(&sql, "GetUnusedInstanceID").await {
                return Some(id);
            }
        }
        None
    }

    pub async fn is_global_instance(&self, instance_id: u16) -> bool {
        self.instance_row(instance_id)
            .await
            .is_some_and(|i| i.is_global != 0)
    }

    pub async fn remove_client_from_instance(&self, instance_id: u16, char_id: u32) -> bool {
        self.run(
            &format!(
                "DELETE FROM {} WHERE id = {instance_id} AND charid = {char_id}",
                self.t("instance_list_player")
            ),
            "RemoveClientFromInstance",
        )
        .await
    }

    pub async fn remove_clients_from_instance(&self, instance_id: u16) -> bool {
        self.run(
            &format!(
                "DELETE FROM {} WHERE id = {instance_id}",
                self.t("instance_list_player")
            ),
            "RemoveClientsFromInstance",
        )
        .await
    }

    /// Database::VerifyInstanceAlive: the character belongs to it (or it is global) and it has not
    /// expired (an expired one is deleted on the spot).
    pub async fn verify_instance_alive(
        &self,
        instance_id: u16,
        character_id: u32,
        rules: &Rules,
    ) -> bool {
        if !self.is_global_instance(instance_id).await
            && !self
                .check_instance_by_char_id(instance_id, character_id)
                .await
        {
            return false;
        }
        if self.check_instance_expired(instance_id).await {
            self.delete_instance(instance_id, rules).await;
            return false;
        }
        true
    }

    pub async fn verify_zone_instance(&self, zone_id: u32, instance_id: u16) -> bool {
        self.instance_row(instance_id)
            .await
            .is_some_and(|i| i.zone == zone_id)
    }

    /// Database::GetInstanceID: the character's instance of that zone and version (0 = none).
    pub async fn get_instance_id(&self, zone_id: u32, character_id: u32, version: i16) -> u16 {
        if zone_id == 0 {
            return 0;
        }
        let sql = format!(
            "SELECT l.id FROM {} l, {} p WHERE l.zone = {zone_id} AND l.version = {version} \
             AND l.id = p.id AND p.charid = {character_id} LIMIT 1",
            self.t("instance_list"),
            self.t("instance_list_player")
        );
        let Ok(mut c) = self.conn().await else {
            return 0;
        };
        let r: Vec<u32> = c.query(sql).await.unwrap_or_default();
        r.first().copied().unwrap_or(0) as u16
    }

    pub async fn get_instance_ids(&self, zone_id: u32, character_id: u32) -> Vec<u16> {
        if zone_id == 0 {
            return vec![];
        }
        let sql = format!(
            "SELECT l.id FROM {} l, {} p WHERE l.zone = {zone_id} AND l.id = p.id AND p.charid = {character_id}",
            self.t("instance_list"),
            self.t("instance_list_player")
        );
        let Ok(mut c) = self.conn().await else {
            return vec![];
        };
        let r: Vec<u32> = c.query(sql).await.unwrap_or_default();
        r.into_iter().map(|i| i as u16).collect()
    }

    pub async fn get_instance_version(&self, instance_id: u16) -> u8 {
        self.instance_row(instance_id)
            .await
            .map_or(0, |i| i.version)
    }

    pub async fn get_instance_zone_id(&self, instance_id: u16) -> u32 {
        self.instance_row(instance_id).await.map_or(0, |i| i.zone)
    }

    /// Database::GetTimeRemainingInstance: (seconds, is_perma)
    pub async fn get_time_remaining_instance(&self, instance_id: u16) -> (u32, bool) {
        let Some(i) = self.instance_row(instance_id).await else {
            return (0, false);
        };
        if i.never_expires != 0 {
            return (0, true);
        }
        (time_remaining(i.start_time, i.duration, unix_now()), false)
    }

    /// Database::AssignGroupToInstance
    pub async fn assign_group_to_instance(&self, group_id: u32, instance_id: u16) {
        let (zone_id, version) = (
            self.get_instance_zone_id(instance_id).await,
            self.get_instance_version(instance_id).await,
        );
        let Ok(mut c) = self.conn().await else { return };
        let ids: Vec<u32> = c
            .query(format!(
                "SELECT character_id FROM {} WHERE group_id = {group_id}",
                self.t("group_id")
            ))
            .await
            .unwrap_or_default();
        drop(c);
        for cid in ids.into_iter().filter(|&c| c != 0) {
            if self.get_instance_id(zone_id, cid, i16::from(version)).await == 0 {
                self.add_client_to_instance(instance_id, cid).await;
            }
        }
    }

    /// Database::AssignRaidToInstance
    pub async fn assign_raid_to_instance(&self, raid_id: u32, instance_id: u16) {
        let (zone_id, version) = (
            self.get_instance_zone_id(instance_id).await,
            self.get_instance_version(instance_id).await,
        );
        let Ok(mut c) = self.conn().await else { return };
        let ids: Vec<u32> = c
            .query(format!(
                "SELECT charid FROM {} WHERE raidid = {raid_id}",
                self.t("raid_members")
            ))
            .await
            .unwrap_or_default();
        drop(c);
        for cid in ids {
            if self.get_instance_id(zone_id, cid, i16::from(version)).await == 0 {
                self.add_client_to_instance(instance_id, cid).await;
            }
        }
    }

    /// Database::DeleteInstance (the instance_list row itself stays for the purge, like the C++)
    pub async fn delete_instance(&self, instance_id: u16, rules: &Rules) {
        let t = |n: &str| self.t(n);
        let mut sql = vec![
            format!(
                "DELETE FROM {} WHERE id = {instance_id}",
                t("instance_list_player")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id = {instance_id}",
                t("respawn_times")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id = {instance_id}",
                t("spawn_condition_values")
            ),
            format!(
                "DELETE {m} FROM {m} INNER JOIN {z} ON {m}.dynamic_zone_id = {z}.id WHERE {z}.instance_id = {instance_id}",
                m = t("dynamic_zone_members"),
                z = t("dynamic_zones")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id = {instance_id}",
                t("dynamic_zones")
            ),
            format!(
                "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id = {instance_id}",
                t("character_corpses")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id = {instance_id}",
                t("data_buckets")
            ),
        ];
        if rules.b("Zone:StateSavingOnShutdown") {
            sql.push(format!(
                "DELETE FROM {} WHERE `instance_id` = {instance_id}",
                t("zone_state_spawns")
            ));
        }
        for s in sql {
            self.run(&s, "DeleteInstance").await;
        }
    }

    /// Database::SetInstanceDuration
    pub async fn set_instance_duration(&self, instance_id: u16, new_duration: u32) {
        if self.instance_row(instance_id).await.is_none() {
            return;
        }
        let start = unix_now();
        self.run(
            &format!(
                "UPDATE {} SET start_time = {start}, duration = {new_duration}, expire_at = {} WHERE id = {instance_id}",
                self.t("instance_list"),
                start + u64::from(new_duration)
            ),
            "SetInstanceDuration",
        )
        .await;
    }

    /// Database::GetCharactersInInstance
    pub async fn get_characters_in_instance(&self, instance_id: u16) -> Vec<u32> {
        let Ok(mut c) = self.conn().await else {
            return vec![];
        };
        c.query(format!(
            "SELECT charid FROM {} WHERE id = {instance_id}",
            self.t("instance_list_player")
        ))
        .await
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_and_remaining_time_do_not_overflow_or_wrap() {
        assert!(is_expired(100, 50, false, 150));
        assert!(!is_expired(100, 50, false, 149));
        assert!(!is_expired(100, 50, true, 10_000), "never expires");
        // start + duration is added as u64
        assert!(!is_expired(
            u32::MAX,
            u32::MAX,
            false,
            u64::from(u32::MAX) + 5
        ));
        assert_eq!(time_remaining(100, 50, 120), 30);
        assert_eq!(time_remaining(100, 50, 400), 0);
    }
}
