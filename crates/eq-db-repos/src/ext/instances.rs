//! instance_list_repository.h, instance_list_player_repository.h,
//! character_instance_safereturns_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, exec, query_affected, query_raw};
use crate::tables::character_instance_safereturns::CharacterInstanceSafereturns;
use crate::tables::instance_list::InstanceList;
use crate::tables::instance_list_player::InstanceListPlayer;
use crate::{Entity, Repo};

impl Repo<InstanceList> {
    pub fn update_duration_sql(&self, instance_id: u16, new_duration: u32) -> String {
        format!(
            "UPDATE `{}` SET `duration` = {new_duration}, `expire_at` = (`duration` + `start_time`) WHERE `{}` = {instance_id}",
            self.table_name(),
            self.primary_key()
        )
    }

    pub async fn update_duration(
        &self,
        db: &mut impl Queryable,
        instance_id: u16,
        new_duration: u32,
    ) -> R<u64> {
        query_affected(db, &self.update_duration_sql(instance_id, new_duration)).await
    }

    pub fn remaining_time_sql(&self, instance_id: u16) -> String {
        format!(
            "SELECT (`expire_at` - {sql_unix}) AS `remaining` FROM `{}` WHERE `id` = {instance_id}",
            self.table_name(),
            sql_unix = eq_clock::sql_unix_time()
        )
    }

    pub async fn get_remaining_time_by_instance_id(
        &self,
        db: &mut impl Queryable,
        instance_id: u16,
    ) -> R<u32> {
        let rows = query_raw(db, &self.remaining_time_sql(instance_id)).await?;
        Ok(rows
            .first()
            .map_or(0, |r| super::to_uint(&super::cell(r, 0))))
    }
}

impl Repo<InstanceListPlayer> {
    pub async fn insert_or_update_many(
        &self,
        db: &mut impl Queryable,
        entries: &[InstanceListPlayer],
    ) -> R<u64> {
        if entries.is_empty() {
            return Ok(0);
        }

        // Only integer pairs are interpolated. One statement preserves atomicity across the list.
        let values: Vec<_> = entries
            .iter()
            .map(|e| format!("({},{})", e.id, e.charid))
            .collect();
        query_affected(
            db,
            &format!(
                "INSERT INTO {} ({}) VALUES {} ON DUPLICATE KEY UPDATE id = VALUES(id)",
                self.table_name(),
                self.columns_raw(),
                values.join(",")
            ),
        )
        .await
    }

    /// The extension's positional REPLACE and success flag.
    pub async fn replace_instance_player(
        &self,
        db: &mut impl Queryable,
        entry: &InstanceListPlayer,
    ) -> R<bool> {
        let sql = format!(
            "REPLACE INTO {} VALUES ({},{})",
            self.table_name(),
            entry.id,
            entry.charid
        );
        query_affected(db, &sql).await?;
        Ok(true)
    }
}

impl Repo<CharacterInstanceSafereturns> {
    pub async fn insert_one_or_update(
        &self,
        db: &mut impl Queryable,
        entry: &mut CharacterInstanceSafereturns,
    ) -> R<CharacterInstanceSafereturns> {
        // Render coordinates to six decimals as std::to_string does in the C++.
        let mut stmt = self.insert_one_stmt(entry);
        for (value, coordinate) in stmt.params[5..].iter_mut().zip([
            entry.safe_x,
            entry.safe_y,
            entry.safe_z,
            entry.safe_heading,
        ]) {
            *value = format!("{coordinate:.6}").into();
        }
        stmt.sql += " ON DUPLICATE KEY UPDATE instance_zone_id = VALUES(instance_zone_id), \
                     instance_id = VALUES(instance_id), safe_zone_id = VALUES(safe_zone_id), \
                     safe_x = VALUES(safe_x), safe_y = VALUES(safe_y), safe_z = VALUES(safe_z), \
                     safe_heading = VALUES(safe_heading)";
        let (_, id) = exec(db, stmt).await?;
        entry.set_key(id);
        Ok(entry.clone())
    }
}
