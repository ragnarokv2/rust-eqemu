//! respawn_times_repository.h, spawn2_repository.h, grid_repository.h,
//! grid_entries_repository.h, zone_state_spawns_repository.h, zone_repository.h,
//! npc_types_repository.h, character_exp_modifiers_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::character_exp_modifiers::CharacterExpModifiers;
use crate::tables::grid::Grid;
use crate::tables::grid_entries::GridEntries;
use crate::tables::npc_types::NpcTypes;
use crate::tables::respawn_times::RespawnTimes;
use crate::tables::spawn2::Spawn2;
use crate::tables::zone::Zone;
use crate::tables::zone_state_spawns::ZoneStateSpawns;
use crate::{Cells, Repo};

impl Repo<RespawnTimes> {
    pub fn clear_expired_respawn_timers_sql(&self) -> String {
        format!(
            "DELETE FROM `{}` WHERE `expire_at` < UNIX_TIMESTAMP({sql_now})",
            self.table_name(),
            sql_now = eq_clock::sql_now()
        )
    }

    pub async fn clear_expired_respawn_timers(&self, db: &mut impl Queryable) -> R<u64> {
        query_affected(db, &self.clear_expired_respawn_timers_sql()).await
    }

    pub async fn get_time_remaining(
        &self,
        db: &mut impl Queryable,
        spawn2_id: u32,
        instance_id: u16,
        time_seconds: i64,
    ) -> R<u32> {
        let entries = self
            .get_where(
                db,
                &format!("`id` = {spawn2_id} AND `instance_id` = {instance_id}"),
            )
            .await?;
        let Some(r) = entries.first() else {
            return Ok(0);
        };
        let total = r.start + i64::from(r.duration);
        if total <= time_seconds {
            Ok(0)
        } else {
            Ok((total - time_seconds) as u32)
        }
    }

    pub fn clear_instance_timers_sql(&self, id: i32) -> String {
        format!(
            "DELETE FROM `{}` WHERE `instance_id` = {id}",
            self.table_name()
        )
    }

    pub async fn clear_instance_timers(&self, db: &mut impl Queryable, id: i32) -> R<u64> {
        query_affected(db, &self.clear_instance_timers_sql(id)).await
    }
}

impl Repo<Spawn2> {
    pub fn get_pathgrid_by_spawn2_id_sql(&self, spawn2_id: u32) -> String {
        format!(
            "SELECT `pathgrid` FROM {} WHERE `id` = {spawn2_id}",
            self.table_name()
        )
    }

    pub async fn get_pathgrid_by_spawn2_id(
        &self,
        db: &mut impl Queryable,
        spawn2_id: u32,
    ) -> R<u32> {
        let rows = query_raw(db, &self.get_pathgrid_by_spawn2_id_sql(spawn2_id)).await?;
        Ok(rows.first().map_or(0, |r| Cells(r).u32(0, 0)))
    }

    pub fn set_pathgrid_by_spawn2_id_sql(&self, spawn2_id: u32, grid_id: u32) -> String {
        format!(
            "UPDATE {} SET `pathgrid` = {grid_id} WHERE `id` = {spawn2_id}",
            self.table_name()
        )
    }

    pub async fn set_pathgrid_by_spawn2_id(
        &self,
        db: &mut impl Queryable,
        spawn2_id: u32,
        grid_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.set_pathgrid_by_spawn2_id_sql(spawn2_id, grid_id)).await
    }
}

impl Repo<Grid> {
    pub fn get_zone_grids_sql(&self, zone_id: i32) -> String {
        format!("{} WHERE zoneid = {zone_id}", self.base_select())
    }

    pub async fn get_zone_grids(&self, db: &mut impl Queryable, zone_id: i32) -> R<Vec<Grid>> {
        self.get_where(db, &format!("zoneid = {zone_id}")).await
    }

    pub fn get_highest_grid_sql(&self, zone_id: u32) -> String {
        format!(
            "SELECT COALESCE(MAX(`id`), 0) FROM {} WHERE `zoneid` = {zone_id}",
            self.table_name()
        )
    }

    pub async fn get_highest_grid(&self, db: &mut impl Queryable, zone_id: u32) -> R<i32> {
        let rows = query_raw(db, &self.get_highest_grid_sql(zone_id)).await?;
        Ok(rows.first().map_or(0, |r| Cells(r).i32(0, 0)))
    }
}

impl Repo<GridEntries> {
    pub fn get_zone_grid_entries_sql(&self, zone_id: i32) -> String {
        format!(
            "{} WHERE zoneid = {zone_id} ORDER BY gridid, number",
            self.base_select()
        )
    }

    pub async fn get_zone_grid_entries(
        &self,
        db: &mut impl Queryable,
        zone_id: i32,
    ) -> R<Vec<GridEntries>> {
        let rows = query_raw(db, &self.get_zone_grid_entries_sql(zone_id)).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                GridEntries {
                    gridid: c.i32(0, 0),
                    zoneid: c.i32(1, 0),
                    number: c.i32(2, 0),
                    x: c.f32(3, 0.0),
                    y: c.f32(4, 0.0),
                    z: c.f32(5, 0.0),
                    heading: c.f32(6, 0.0),
                    pause: c.i32(7, 0),
                    centerpoint: c.i8(8, 0),
                }
            })
            .collect())
    }

    pub fn get_highest_waypoint_sql(&self, zone_id: u32, grid_id: u32) -> String {
        format!(
            "SELECT COALESCE(MAX(`number`), 0) FROM {} WHERE `zoneid` = {zone_id} AND `gridid` = {grid_id}",
            self.table_name()
        )
    }

    pub async fn get_highest_waypoint(
        &self,
        db: &mut impl Queryable,
        zone_id: u32,
        grid_id: u32,
    ) -> R<i32> {
        let rows = query_raw(db, &self.get_highest_waypoint_sql(zone_id, grid_id)).await?;
        Ok(rows.first().map_or(0, |r| Cells(r).i32(0, 0)))
    }

    pub fn get_next_waypoint_sql(&self, zone_id: u32, grid_id: u32) -> String {
        format!(
            "SELECT COALESCE(MAX(`number`), 0) FROM {} WHERE `zoneid` = {zone_id} AND `gridid` = {grid_id}",
            self.table_name()
        )
    }

    pub async fn get_next_waypoint(
        &self,
        db: &mut impl Queryable,
        zone_id: u32,
        grid_id: u32,
    ) -> R<i32> {
        let rows = query_raw(db, &self.get_next_waypoint_sql(zone_id, grid_id)).await?;
        Ok(rows.first().map_or(1, |r| Cells(r).i32(0, 0) + 1))
    }
}

impl Repo<ZoneStateSpawns> {
    pub fn purge_invalid_zone_states_sql(&self) -> String {
        format!(
            "SELECT zone_id, instance_id FROM `{}` GROUP BY zone_id, instance_id HAVING COUNT(*) = SUM(CASE WHEN hp = 0 AND mana = 0 AND endurance = 0 AND (loot_data IS NULL OR loot_data = '') AND (entity_variables IS NULL OR entity_variables = '') AND (buffs IS NULL OR buffs = '') THEN 1 ELSE 0 END)",
            self.table_name()
        )
    }

    pub async fn purge_invalid_zone_states(&self, db: &mut impl Queryable) -> R<u64> {
        let rows = query_raw(db, &self.purge_invalid_zone_states_sql()).await?;
        let mut total_deleted = 0;
        for r in &rows {
            let c = Cells(r);
            let zone_id = c.u32(0, 0);
            let instance_id = c.u32(1, 0);
            total_deleted += self
                .delete_where(
                    db,
                    &format!("`zone_id` = {zone_id} AND `instance_id` = {instance_id}"),
                )
                .await?;
        }
        Ok(total_deleted)
    }

    pub fn purge_old_zone_states_sql(&self, days: u32) -> String {
        format!(
            "DELETE FROM `{}` WHERE created_at < {sql_now} - INTERVAL {days} DAY",
            self.table_name(),
            sql_now = eq_clock::sql_now()
        )
    }

    pub async fn purge_old_zone_states(&self, db: &mut impl Queryable, days: u32) -> R<u64> {
        query_affected(db, &self.purge_old_zone_states_sql(days)).await
    }
}

impl Repo<Zone> {
    pub fn set_time_zone_sql(&self, zone_id: u32, instance_version: u32, timezone: u32) -> String {
        format!(
            "UPDATE {} SET `timezone` = {timezone} WHERE `zoneidnumber` = {zone_id} AND `version` = {instance_version}",
            self.table_name()
        )
    }

    pub async fn set_time_zone(
        &self,
        db: &mut impl Queryable,
        zone_id: u32,
        instance_version: u32,
        timezone: u32,
    ) -> R<bool> {
        let n = query_affected(
            db,
            &self.set_time_zone_sql(zone_id, instance_version, timezone),
        )
        .await?;
        Ok(n > 0)
    }
}

impl Repo<NpcTypes> {
    pub fn get_open_id_in_zone_range_sql(&self, min_id: u32, max_id: u32) -> String {
        format!(
            "SELECT MAX(`{}`) FROM {} WHERE `{}` BETWEEN {min_id} AND {max_id}",
            self.primary_key(),
            self.table_name(),
            self.primary_key()
        )
    }

    pub async fn get_open_id_in_zone_range(&self, db: &mut impl Queryable, zone_id: u32) -> R<u32> {
        let min_id = zone_id.saturating_mul(1000);
        let max_id = min_id.saturating_add(999);
        let rows = query_raw(db, &self.get_open_id_in_zone_range_sql(min_id, max_id)).await?;
        let Some(r) = rows.first() else {
            return Ok(0);
        };
        let c = Cells(r);
        if c.raw(0).is_none() {
            return Ok(min_id);
        }
        let next_id = c.u32(0, 0).saturating_add(1);
        if next_id <= max_id {
            Ok(next_id)
        } else {
            Ok(0)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExpModifier {
    pub aa_modifier: f32,
    pub exp_modifier: f32,
}

impl Default for ExpModifier {
    fn default() -> Self {
        Self {
            aa_modifier: 1.0,
            exp_modifier: 1.0,
        }
    }
}

impl Repo<CharacterExpModifiers> {
    pub fn get_exp_modifier_sql(
        &self,
        character_id: u32,
        zone_id: u32,
        instance_version: i16,
    ) -> String {
        format!(
            "SELECT `aa_modifier`, `exp_modifier` FROM `{}` WHERE `character_id` = {character_id} AND (`zone_id` = {zone_id} OR `zone_id` = 0) AND (`instance_version` = {instance_version} OR `instance_version` = -1) ORDER BY `zone_id` DESC, `instance_version` DESC LIMIT 1",
            self.table_name()
        )
    }

    pub async fn get_exp_modifier(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        zone_id: u32,
        instance_version: i16,
    ) -> R<ExpModifier> {
        let rows = query_raw(
            db,
            &self.get_exp_modifier_sql(character_id, zone_id, instance_version),
        )
        .await?;
        Ok(rows.first().map_or_default(|r| {
            let c = Cells(r);
            ExpModifier {
                aa_modifier: c.f32(0, 1.0),
                exp_modifier: c.f32(1, 1.0),
            }
        }))
    }

    pub async fn set_exp_modifier(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        zone_id: u32,
        instance_version: i16,
        m: ExpModifier,
    ) -> R<u64> {
        let entry = CharacterExpModifiers {
            character_id: character_id as i32,
            zone_id: zone_id as i32,
            instance_version: instance_version.into(),
            aa_modifier: m.aa_modifier,
            exp_modifier: m.exp_modifier,
        };
        self.replace_one(db, &entry).await
    }
}
