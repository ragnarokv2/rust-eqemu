//! character_data_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_raw};
use crate::tables::character_data::CharacterData;
use crate::{Repo, escape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstancePlayerCount {
    pub instance_id: i32,
    pub zone_id: u32,
    pub player_count: u32,
}

impl Repo<CharacterData> {
    pub async fn get_all_characters_for_account(
        &self,
        db: &mut impl Queryable,
        account_id: u32,
    ) -> R<Vec<CharacterData>> {
        self.get_where(
            db,
            &format!("`account_id` = {account_id} AND `deleted_at` IS NULL ORDER BY `name`"),
        )
        .await
    }

    pub async fn get_seconds_since_last_login(
        &self,
        db: &mut impl Queryable,
        name: &str,
    ) -> R<u32> {
        let sql = format!(
            "SELECT (UNIX_TIMESTAMP(NOW()) - last_login) FROM {} WHERE name = '{}'",
            self.table_name(),
            escape(name)
        );
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .first()
            .map_or(0, |r| super::to_uint(&super::cell(r, 0))))
    }

    pub async fn find_by_name(
        &self,
        db: &mut impl Queryable,
        character_name: &str,
    ) -> R<CharacterData> {
        let mut l = self
            .get_where(
                db,
                &format!("`name` = '{}' LIMIT 1", escape(character_name)),
            )
            .await?;
        Ok(if l.is_empty() {
            self.new_entity()
        } else {
            l.remove(0)
        })
    }

    /// The two queries as the C++ SQL() macro stringifies them (whitespace collapsed).
    pub fn instance_zone_player_counts_sql(&self, zone_id: i32) -> [String; 2] {
        let shard_instance_duration: u64 = 3155760000;
        [
            format!(
                "SELECT zone_id, 0 AS instance_id, COUNT(id) AS player_count FROM {} WHERE zone_instance = 0 \
                 AND zone_id = {zone_id} AND last_login >= UNIX_TIMESTAMP(NOW()) - 600 GROUP BY zone_id ORDER BY \
                 zone_id, player_count DESC",
                self.table_name()
            ),
            format!(
                "SELECT i.id AS instance_id, i.zone AS zone_id, COUNT(c.id) AS player_count FROM instance_list i LEFT \
                 JOIN {} c ON i.zone = c.zone_id AND i.id = c.zone_instance AND c.last_login >= UNIX_TIMESTAMP(NOW()) \
                 - 600 AND (i.start_time + i.duration >= UNIX_TIMESTAMP(NOW()) OR i.never_expires = 0) AND i.duration \
                 = {shard_instance_duration} WHERE i.zone IS NOT NULL AND i.zone = {zone_id} GROUP BY i.id, i.zone, \
                 i.version ORDER BY i.id ASC;",
                self.table_name()
            ),
        ]
    }

    /// GetInstanceZonePlayerCounts: the non-instanced count (a zero row when nobody is there),
    /// then one row per instance of the zone.
    pub async fn get_instance_zone_player_counts(
        &self,
        db: &mut impl Queryable,
        zone_id: i32,
    ) -> R<Vec<InstancePlayerCount>> {
        let [q1, q2] = self.instance_zone_player_counts_sql(zone_id);
        let n = |r: &mysql_async::Row, i| crate::Cells(r).i64(i, 0);
        let mut out: Vec<InstancePlayerCount> = query_raw(db, &q1)
            .await?
            .iter()
            .map(|r| InstancePlayerCount {
                zone_id: n(r, 0) as u32,
                instance_id: 0,
                player_count: n(r, 2) as u32,
            })
            .collect();
        if out.is_empty() {
            out.push(InstancePlayerCount {
                zone_id: zone_id as u32,
                instance_id: 0,
                player_count: 0,
            });
        }
        for r in query_raw(db, &q2).await? {
            out.push(InstancePlayerCount {
                instance_id: n(&r, 0) as i32,
                zone_id: n(&r, 1) as u32,
                player_count: n(&r, 2) as u32,
            });
        }
        Ok(out)
    }

    pub async fn get_character_ids_by_account_id(
        &self,
        db: &mut impl Queryable,
        account_id: u32,
    ) -> R<Vec<u32>> {
        let sql = format!(
            "SELECT id FROM {} WHERE account_id = {account_id} AND deleted_at IS NULL",
            self.table_name()
        );
        Ok(query_raw(db, &sql)
            .await?
            .iter()
            .filter_map(|r| crate::Cells(r).raw(0).map(crate::cparse::strtoul))
            .collect())
    }
}
