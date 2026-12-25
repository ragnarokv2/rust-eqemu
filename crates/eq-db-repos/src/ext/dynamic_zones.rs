//! dynamic_zones_repository.h, dynamic_zone_members_repository.h,
//! dynamic_zone_lockouts_repository.h, character_expedition_lockouts_repository.h

use std::collections::HashMap;

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::character_expedition_lockouts::CharacterExpeditionLockouts;
use crate::tables::dynamic_zone_lockouts::DynamicZoneLockouts;
use crate::tables::dynamic_zone_members::DynamicZoneMembers;
use crate::tables::dynamic_zones::DynamicZones;
use crate::{Cells, Repo, escape};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DynamicZoneInstance {
    pub id: u32,
    pub uuid: String,
    pub name: String,
    pub leader_id: i32,
    pub min_players: i32,
    pub max_players: i32,
    pub instance_id: i32,
    pub r#type: i32,
    pub dz_switch_id: i32,
    pub compass_zone_id: i32,
    pub compass_x: f32,
    pub compass_y: f32,
    pub compass_z: f32,
    pub safe_return_zone_id: i32,
    pub safe_return_x: f32,
    pub safe_return_y: f32,
    pub safe_return_z: f32,
    pub safe_return_heading: f32,
    pub zone_in_x: f32,
    pub zone_in_y: f32,
    pub zone_in_z: f32,
    pub zone_in_heading: f32,
    pub has_zone_in: bool,
    pub is_locked: i8,
    pub add_replay: i8,
    pub zone: i32,
    pub version: i32,
    pub is_global: i32,
    pub start_time: u32,
    pub duration: i32,
    pub never_expires: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicZoneInstancePlayerCount {
    pub id: u32,
    pub r#type: i32,
    pub instance: i32,
    pub zone: i32,
    pub version: i32,
    pub start_time: u32,
    pub duration: i32,
    pub member_count: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterDz {
    pub id: u32,
    pub name: String,
    pub dz_id: u32,
}

impl Repo<DynamicZones> {
    pub fn select_dynamic_zone_join_instance_sql(&self, instance_list_table: &str) -> String {
        format!(
            "SELECT dynamic_zones.id, dynamic_zones.uuid, dynamic_zones.name, dynamic_zones.leader_id, dynamic_zones.min_players, dynamic_zones.max_players, dynamic_zones.instance_id, dynamic_zones.type, dynamic_zones.dz_switch_id, dynamic_zones.compass_zone_id, dynamic_zones.compass_x, dynamic_zones.compass_y, dynamic_zones.compass_z, dynamic_zones.safe_return_zone_id, dynamic_zones.safe_return_x, dynamic_zones.safe_return_y, dynamic_zones.safe_return_z, dynamic_zones.safe_return_heading, dynamic_zones.zone_in_x, dynamic_zones.zone_in_y, dynamic_zones.zone_in_z, dynamic_zones.zone_in_heading, dynamic_zones.has_zone_in, dynamic_zones.is_locked, dynamic_zones.add_replay, instance_list.zone, instance_list.version, instance_list.is_global, instance_list.start_time, instance_list.duration, instance_list.never_expires FROM `{}` AS dynamic_zones INNER JOIN `{instance_list_table}` AS instance_list ON dynamic_zones.instance_id = instance_list.id",
            self.table_name()
        )
    }

    pub fn all_with_instance_not_expired_sql(&self, instance_list_table: &str) -> String {
        format!(
            "{} WHERE (instance_list.start_time + instance_list.duration) > {sql_unix} AND instance_list.never_expires = 0",
            self.select_dynamic_zone_join_instance_sql(instance_list_table),
            sql_unix = eq_clock::sql_unix_time()
        )
    }

    pub async fn all_with_instance_not_expired(
        &self,
        db: &mut impl Queryable,
        instance_list_table: &str,
    ) -> R<Vec<DynamicZoneInstance>> {
        self.instances(
            db,
            &self.all_with_instance_not_expired_sql(instance_list_table),
        )
        .await
    }

    /// One dynamic zone, whether or not its instance has expired.
    pub async fn with_instance_by_id(
        &self,
        db: &mut impl Queryable,
        instance_list_table: &str,
        dz_id: u32,
    ) -> R<Vec<DynamicZoneInstance>> {
        let sql = format!(
            "{} WHERE dynamic_zones.id = {dz_id}",
            self.select_dynamic_zone_join_instance_sql(instance_list_table)
        );
        self.instances(db, &sql).await
    }

    async fn instances(&self, db: &mut impl Queryable, sql: &str) -> R<Vec<DynamicZoneInstance>> {
        let rows = query_raw(db, sql).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                DynamicZoneInstance {
                    id: c.u32(0, 0),
                    uuid: c.string(1, ""),
                    name: c.string(2, ""),
                    leader_id: c.i32(3, 0),
                    min_players: c.i32(4, 0),
                    max_players: c.i32(5, 0),
                    instance_id: c.i32(6, 0),
                    r#type: c.i32(7, 0),
                    dz_switch_id: c.i32(8, 0),
                    compass_zone_id: c.i32(9, 0),
                    compass_x: c.f32(10, 0.0),
                    compass_y: c.f32(11, 0.0),
                    compass_z: c.f32(12, 0.0),
                    safe_return_zone_id: c.i32(13, 0),
                    safe_return_x: c.f32(14, 0.0),
                    safe_return_y: c.f32(15, 0.0),
                    safe_return_z: c.f32(16, 0.0),
                    safe_return_heading: c.f32(17, 0.0),
                    zone_in_x: c.f32(18, 0.0),
                    zone_in_y: c.f32(19, 0.0),
                    zone_in_z: c.f32(20, 0.0),
                    zone_in_heading: c.f32(21, 0.0),
                    has_zone_in: c.i32(22, 0) != 0,
                    is_locked: c.i8(23, 0),
                    add_replay: c.i8(24, 0),
                    zone: c.i32(25, 0),
                    version: c.i32(26, 0),
                    is_global: c.i32(27, 0),
                    start_time: c.u32(28, 0),
                    duration: c.i32(29, 0),
                    never_expires: c.i32(30, 0),
                }
            })
            .collect())
    }

    pub fn update_compass_sql(
        &self,
        dz_id: u32,
        zone_id: i32,
        x: f32,
        y: f32,
        z: f32,
    ) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        Some(format!(
            "UPDATE `{}` SET compass_zone_id = {zone_id}, compass_x = {x:.6}, compass_y = {y:.6}, compass_z = {z:.6} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    pub async fn update_compass(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        zone_id: i32,
        x: f32,
        y: f32,
        z: f32,
    ) -> R<u64> {
        let Some(sql) = self.update_compass_sql(dz_id, zone_id, x, y, z) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn update_safe_return_sql(
        &self,
        dz_id: u32,
        zone_id: i32,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        Some(format!(
            "UPDATE `{}` SET safe_return_zone_id = {zone_id}, safe_return_x = {x:.6}, safe_return_y = {y:.6}, safe_return_z = {z:.6}, safe_return_heading = {heading:.6} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_safe_return(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        zone_id: i32,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> R<u64> {
        let Some(sql) = self.update_safe_return_sql(dz_id, zone_id, x, y, z, heading) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_zone_in_sql(
        &self,
        dz_id: u32,
        _zone_id: u32,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
        has_zone_in: bool,
    ) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        let hz = u8::from(has_zone_in);
        Some(format!(
            "UPDATE `{}` SET zone_in_x = {x:.6}, zone_in_y = {y:.6}, zone_in_z = {z:.6}, zone_in_heading = {heading:.6}, has_zone_in = {hz} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_zone_in(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        zone_id: u32,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
        has_zone_in: bool,
    ) -> R<u64> {
        let Some(sql) = self.update_zone_in_sql(dz_id, zone_id, x, y, z, heading, has_zone_in)
        else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn update_leader_id_sql(&self, dz_id: u32, leader_id: u32) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        Some(format!(
            "UPDATE `{}` SET leader_id = {leader_id} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    pub async fn update_leader_id(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        leader_id: u32,
    ) -> R<u64> {
        let Some(sql) = self.update_leader_id_sql(dz_id, leader_id) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn update_locked_sql(&self, dz_id: u32, lock: bool) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        let l = u8::from(lock);
        Some(format!(
            "UPDATE `{}` SET is_locked = {l} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    pub async fn update_locked(&self, db: &mut impl Queryable, dz_id: u32, lock: bool) -> R<u64> {
        let Some(sql) = self.update_locked_sql(dz_id, lock) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn update_replay_on_join_sql(&self, dz_id: u32, enabled: bool) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        let e = u8::from(enabled);
        Some(format!(
            "UPDATE `{}` SET add_replay = {e} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    pub async fn update_replay_on_join(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        enabled: bool,
    ) -> R<u64> {
        let Some(sql) = self.update_replay_on_join_sql(dz_id, enabled) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn update_switch_id_sql(&self, dz_id: u32, dz_switch_id: i32) -> Option<String> {
        if dz_id == 0 {
            return None;
        }
        Some(format!(
            "UPDATE `{}` SET dz_switch_id = {dz_switch_id} WHERE `{}` = {dz_id}",
            self.table_name(),
            self.primary_key()
        ))
    }

    pub async fn update_switch_id(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        dz_switch_id: i32,
    ) -> R<u64> {
        let Some(sql) = self.update_switch_id_sql(dz_id, dz_switch_id) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub fn select_dynamic_zone_instance_player_count_sql(
        &self,
        instance_list_table: &str,
        dynamic_zone_members_table: &str,
    ) -> String {
        format!(
            "SELECT dynamic_zones.id, dynamic_zones.type, instance_list.id, instance_list.zone, instance_list.version, instance_list.start_time, instance_list.duration, COUNT(dynamic_zone_members.character_id) AS member_count FROM `{}` AS dynamic_zones INNER JOIN `{instance_list_table}` AS instance_list ON dynamic_zones.instance_id = instance_list.id LEFT JOIN `{dynamic_zone_members_table}` AS dynamic_zone_members ON dynamic_zones.id = dynamic_zone_members.dynamic_zone_id GROUP BY instance_list.id ORDER BY dynamic_zones.id",
            self.table_name()
        )
    }

    pub async fn all_dz_instance_player_counts(
        &self,
        db: &mut impl Queryable,
        instance_list_table: &str,
        dynamic_zone_members_table: &str,
    ) -> R<Vec<DynamicZoneInstancePlayerCount>> {
        let rows = query_raw(
            db,
            &self.select_dynamic_zone_instance_player_count_sql(
                instance_list_table,
                dynamic_zone_members_table,
            ),
        )
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                DynamicZoneInstancePlayerCount {
                    id: c.u32(0, 0),
                    r#type: c.i32(1, 0),
                    instance: c.i32(2, 0),
                    zone: c.i32(3, 0),
                    version: c.i32(4, 0),
                    start_time: c.u32(5, 0),
                    duration: c.i32(6, 0),
                    member_count: c.i32(7, 0),
                }
            })
            .collect())
    }

    pub fn get_stale_ids_sql(
        &self,
        instance_list_table: &str,
        dynamic_zone_members_table: &str,
    ) -> String {
        format!(
            "SELECT dynamic_zones.id FROM `{}` AS dynamic_zones LEFT JOIN `{instance_list_table}` AS instance_list ON dynamic_zones.instance_id = instance_list.id LEFT JOIN (SELECT dynamic_zone_id, COUNT(*) AS member_count FROM `{dynamic_zone_members_table}` GROUP BY dynamic_zone_id) AS dynamic_zone_members ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id WHERE instance_list.id IS NULL OR dynamic_zone_members.member_count IS NULL OR dynamic_zone_members.member_count = 0 OR ((instance_list.start_time + instance_list.duration) <= {sql_unix} AND instance_list.never_expires = 0)",
            self.table_name(),
            sql_unix = eq_clock::sql_unix_time()
        )
    }

    pub async fn get_stale_ids(
        &self,
        db: &mut impl Queryable,
        instance_list_table: &str,
        dynamic_zone_members_table: &str,
    ) -> R<Vec<u32>> {
        let rows = query_raw(
            db,
            &self.get_stale_ids_sql(instance_list_table, dynamic_zone_members_table),
        )
        .await?;
        Ok(rows.iter().map(|r| Cells(r).u32(0, 0)).collect())
    }

    pub fn get_characters_with_dz_sql(
        &self,
        names: &[&str],
        dz_type: i32,
        character_data_table: &str,
        dynamic_zone_members_table: &str,
    ) -> Option<String> {
        if names.is_empty() {
            return None;
        }
        let escaped: Vec<String> = names.iter().map(|n| format!("'{}'", escape(n))).collect();
        let in_clause = escaped.join(",");
        Some(format!(
            "SELECT character_data.id, character_data.name, MAX(dynamic_zones.id) FROM `{character_data_table}` AS character_data LEFT JOIN `{dynamic_zone_members_table}` AS dynamic_zone_members ON character_data.id = dynamic_zone_members.character_id LEFT JOIN `{}` AS dynamic_zones ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id AND dynamic_zones.`type` = {dz_type} WHERE character_data.name IN ({in_clause}) GROUP BY character_data.id ORDER BY FIELD(character_data.name, {in_clause})",
            self.table_name()
        ))
    }

    pub async fn get_characters_with_dz(
        &self,
        db: &mut impl Queryable,
        names: &[&str],
        dz_type: i32,
        character_data_table: &str,
        dynamic_zone_members_table: &str,
    ) -> R<Vec<CharacterDz>> {
        let Some(sql) = self.get_characters_with_dz_sql(
            names,
            dz_type,
            character_data_table,
            dynamic_zone_members_table,
        ) else {
            return Ok(Vec::new());
        };
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                CharacterDz {
                    id: c.u32(0, 0),
                    name: c.string(1, ""),
                    dz_id: c.u32(2, 0),
                }
            })
            .collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberWithName {
    pub id: u32,
    pub dynamic_zone_id: u32,
    pub character_id: u32,
    pub character_name: String,
}

impl Repo<DynamicZoneMembers> {
    pub fn select_members_with_names_sql(&self, character_data_table: &str) -> String {
        format!(
            "SELECT dynamic_zone_members.id, dynamic_zone_members.dynamic_zone_id, dynamic_zone_members.character_id, character_data.name FROM `{}` AS dynamic_zone_members INNER JOIN `{character_data_table}` AS character_data ON dynamic_zone_members.character_id = character_data.id",
            self.table_name()
        )
    }

    pub async fn all_with_names(
        &self,
        db: &mut impl Queryable,
        character_data_table: &str,
    ) -> R<Vec<MemberWithName>> {
        let rows = query_raw(
            db,
            &self.select_members_with_names_sql(character_data_table),
        )
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                MemberWithName {
                    id: c.u32(0, 0),
                    dynamic_zone_id: c.u32(1, 0),
                    character_id: c.u32(2, 0),
                    character_name: c.string(3, ""),
                }
            })
            .collect())
    }

    pub fn delete_by_instance_sql(&self, instance_id: i32, dynamic_zones_table: &str) -> String {
        format!(
            "DELETE dynamic_zone_members FROM `{}` AS dynamic_zone_members INNER JOIN `{dynamic_zones_table}` AS dynamic_zones ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id WHERE dynamic_zones.instance_id = {instance_id}",
            self.table_name()
        )
    }

    pub async fn delete_by_instance(
        &self,
        db: &mut impl Queryable,
        instance_id: i32,
        dynamic_zones_table: &str,
    ) -> R<u64> {
        query_affected(
            db,
            &self.delete_by_instance_sql(instance_id, dynamic_zones_table),
        )
        .await
    }

    pub fn delete_by_many_instances_sql(
        &self,
        instance_ids: &[i32],
        dynamic_zones_table: &str,
    ) -> Option<String> {
        if instance_ids.is_empty() {
            return None;
        }
        let joined: Vec<String> = instance_ids.iter().map(|id| id.to_string()).collect();
        Some(format!(
            "DELETE dynamic_zone_members FROM `{}` AS dynamic_zone_members INNER JOIN `{dynamic_zones_table}` AS dynamic_zones ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id WHERE dynamic_zones.instance_id IN ({})",
            self.table_name(),
            joined.join(",")
        ))
    }

    pub async fn delete_by_many_instances(
        &self,
        db: &mut impl Queryable,
        instance_ids: &[i32],
        dynamic_zones_table: &str,
    ) -> R<u64> {
        let Some(sql) = self.delete_by_many_instances_sql(instance_ids, dynamic_zones_table) else {
            return Ok(0);
        };
        query_affected(db, &sql).await
    }

    pub async fn get_count_where(&self, db: &mut impl Queryable, where_filter: &str) -> R<u32> {
        let sql = format!(
            "SELECT COUNT(*) FROM `{}` WHERE {where_filter}",
            self.table_name()
        );
        let rows = query_raw(db, &sql).await?;
        Ok(rows.first().map_or(0, |r| Cells(r).u32(0, 0)))
    }

    pub async fn add_member(
        &self,
        db: &mut impl Queryable,
        dynamic_zone_id: u32,
        character_id: u32,
    ) -> R<u64> {
        let sql = format!(
            "INSERT INTO `{}` (dynamic_zone_id, character_id) VALUES ({dynamic_zone_id}, {character_id}) ON DUPLICATE KEY UPDATE id = id",
            self.table_name()
        );
        query_affected(db, &sql).await
    }

    pub async fn remove_member(
        &self,
        db: &mut impl Queryable,
        dynamic_zone_id: u32,
        character_id: u32,
    ) -> R<u64> {
        self.delete_where(
            db,
            &format!("dynamic_zone_id = {dynamic_zone_id} AND character_id = {character_id}"),
        )
        .await
    }

    pub async fn remove_all_members(
        &self,
        db: &mut impl Queryable,
        dynamic_zone_id: u32,
    ) -> R<u64> {
        self.delete_where(db, &format!("dynamic_zone_id = {dynamic_zone_id}"))
            .await
    }

    pub async fn insert_or_update_many(
        &self,
        db: &mut impl Queryable,
        entries: &[DynamicZoneMembers],
    ) -> R<u64> {
        if entries.is_empty() {
            return Ok(0);
        }
        let values: Vec<String> = entries
            .iter()
            .map(|e| format!("({},{},{})", e.id, e.dynamic_zone_id, e.character_id))
            .collect();
        let sql = format!(
            "INSERT INTO `{}` ({}) VALUES {} ON DUPLICATE KEY UPDATE id = id",
            self.table_name(),
            self.columns_raw(),
            values.join(",")
        );
        query_affected(db, &sql).await
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DzLockoutEntry {
    pub uuid: String,
    pub event_name: String,
    pub expire_time: i64,
    pub duration: u32,
}

impl Repo<DynamicZoneLockouts> {
    pub async fn insert_lockouts(
        &self,
        db: &mut impl Queryable,
        dz_id: u32,
        lockouts: &[DzLockoutEntry],
    ) -> R<u64> {
        if lockouts.is_empty() {
            return Ok(0);
        }
        let values: Vec<String> = lockouts
            .iter()
            .map(|l| {
                format!(
                    "({}, '{}', '{}', FROM_UNIXTIME({}), {})",
                    dz_id,
                    escape(&l.uuid),
                    escape(&l.event_name),
                    l.expire_time,
                    l.duration
                )
            })
            .collect();
        let sql = format!(
            "INSERT INTO `{}` (dynamic_zone_id, from_expedition_uuid, event_name, expire_time, duration) VALUES {} ON DUPLICATE KEY UPDATE from_expedition_uuid = VALUES(from_expedition_uuid), expire_time = VALUES(expire_time), duration = VALUES(duration)",
            self.table_name(),
            values.join(",")
        );
        query_affected(db, &sql).await
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterDzLockout {
    pub char_id: u32,
    pub expire_time: i64,
    pub duration: u32,
    pub event_name: String,
    pub uuid: String,
    pub expedition_name: String,
}

impl Repo<CharacterExpeditionLockouts> {
    pub async fn get_lockouts_by_characters(
        &self,
        db: &mut impl Queryable,
        char_ids: &[u32],
        expedition: &str,
        replay_timer: &str,
    ) -> R<HashMap<u32, Vec<CharacterDzLockout>>> {
        if char_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let joined_ids: Vec<String> = char_ids.iter().map(|id| id.to_string()).collect();
        let in_clause = joined_ids.join(",");
        let sql = format!(
            "SELECT character_id, UNIX_TIMESTAMP(expire_time), duration, event_name, from_expedition_uuid FROM `{}` WHERE character_id IN ({in_clause}) AND expire_time > {sql_now} AND expedition_name = '{}' ORDER BY FIELD(character_id, {in_clause}), FIELD(event_name, '{}') DESC",
            self.table_name(),
            escape(expedition),
            escape(replay_timer),
            sql_now = eq_clock::sql_now()
        );

        let rows = query_raw(db, &sql).await?;
        let mut map: HashMap<u32, Vec<CharacterDzLockout>> = HashMap::new();
        for r in &rows {
            let c = Cells(r);
            let cid = c.u32(0, 0);
            map.entry(cid).or_default().push(CharacterDzLockout {
                char_id: cid,
                expire_time: c.i64(1, 0),
                duration: c.u32(2, 0),
                event_name: c.string(3, ""),
                uuid: c.string(4, ""),
                expedition_name: expedition.to_string(),
            });
        }

        Ok(map)
    }

    pub async fn get_lockouts_by_character(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
    ) -> R<Vec<CharacterExpeditionLockouts>> {
        self.get_where(
            db,
            &format!(
                "character_id = {char_id} AND expire_time > {sql_now}",
                sql_now = eq_clock::sql_now()
            ),
        )
        .await
    }

    pub async fn get_lockouts_by_names(
        &self,
        db: &mut impl Queryable,
        names: &[&str],
        expedition: &str,
        event: &str,
        character_data_table: &str,
    ) -> R<Vec<CharacterExpeditionLockouts>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let escaped: Vec<String> = names.iter().map(|n| format!("'{}'", escape(n))).collect();
        let sql_filter = format!(
            "character_id IN (SELECT id FROM `{character_data_table}` WHERE name IN ({})) AND expire_time > {sql_now} AND expedition_name = '{}' AND event_name = '{}' LIMIT 1",
            escaped.join(","),
            escape(expedition),
            escape(event),
            sql_now = eq_clock::sql_now()
        );
        self.get_where(db, &sql_filter).await
    }

    pub async fn insert_lockouts(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        lockouts: &[CharacterDzLockout],
    ) -> R<u64> {
        if lockouts.is_empty() {
            return Ok(0);
        }
        let values: Vec<String> = lockouts
            .iter()
            .map(|l| {
                format!(
                    "({}, FROM_UNIXTIME({}), {}, '{}', '{}', '{}')",
                    char_id,
                    l.expire_time,
                    l.duration,
                    escape(&l.uuid),
                    escape(&l.expedition_name),
                    escape(&l.event_name)
                )
            })
            .collect();
        let sql = format!(
            "INSERT INTO `{}` (character_id, expire_time, duration, from_expedition_uuid, expedition_name, event_name) VALUES {} ON DUPLICATE KEY UPDATE from_expedition_uuid = VALUES(from_expedition_uuid), expire_time = VALUES(expire_time), duration = VALUES(duration)",
            self.table_name(),
            values.join(",")
        );
        query_affected(db, &sql).await
    }

    pub async fn insert_lockout_for_characters(
        &self,
        db: &mut impl Queryable,
        char_ids: &[u32],
        lockout: &CharacterDzLockout,
    ) -> R<u64> {
        if char_ids.is_empty() {
            return Ok(0);
        }
        let values: Vec<String> = char_ids
            .iter()
            .map(|cid| {
                format!(
                    "({}, FROM_UNIXTIME({}), {}, '{}', '{}', '{}')",
                    cid,
                    lockout.expire_time,
                    lockout.duration,
                    escape(&lockout.uuid),
                    escape(&lockout.expedition_name),
                    escape(&lockout.event_name)
                )
            })
            .collect();
        let sql = format!(
            "INSERT INTO `{}` (character_id, expire_time, duration, from_expedition_uuid, expedition_name, event_name) VALUES {} ON DUPLICATE KEY UPDATE from_expedition_uuid = VALUES(from_expedition_uuid), expire_time = VALUES(expire_time), duration = VALUES(duration)",
            self.table_name(),
            values.join(",")
        );
        query_affected(db, &sql).await
    }

    pub async fn add_lockout_duration(
        &self,
        db: &mut impl Queryable,
        char_ids: &[u32],
        lockout: &CharacterDzLockout,
        seconds: i32,
    ) -> R<u64> {
        if char_ids.is_empty() {
            return Ok(0);
        }
        let values: Vec<String> = char_ids
            .iter()
            .map(|cid| {
                format!(
                    "({}, FROM_UNIXTIME({}), {}, '{}', '{}', '{}')",
                    cid,
                    lockout.expire_time,
                    lockout.duration,
                    escape(&lockout.uuid),
                    escape(&lockout.expedition_name),
                    escape(&lockout.event_name)
                )
            })
            .collect();
        let sql = format!(
            "INSERT INTO `{}` (character_id, expire_time, duration, from_expedition_uuid, expedition_name, event_name) VALUES {} ON DUPLICATE KEY UPDATE from_expedition_uuid = VALUES(from_expedition_uuid), expire_time = DATE_ADD(expire_time, INTERVAL {seconds} SECOND), duration = LEAST(4294967295, GREATEST(0, CAST(duration AS SIGNED) + {seconds}))",
            self.table_name(),
            values.join(",")
        );
        query_affected(db, &sql).await
    }
}
