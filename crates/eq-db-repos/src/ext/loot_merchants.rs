//! merchantlist_repository.h, loottable_entries_repository.h,
//! lootdrop_entries_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::lootdrop_entries::LootdropEntries;
use crate::tables::loottable_entries::LoottableEntries;
use crate::tables::merchantlist::Merchantlist;
use crate::{Cells, Entity, Repo, escape};

impl Repo<Merchantlist> {
    pub fn get_merchant_entries_sql(&self, merchant_id: i32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `merchantid` = {merchant_id} ORDER BY `slot` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_merchant_entries(
        &self,
        db: &mut impl Queryable,
        merchant_id: i32,
    ) -> R<Vec<Merchantlist>> {
        let rows = query_raw(db, &self.get_merchant_entries_sql(merchant_id)).await?;
        Ok(rows
            .iter()
            .map(|r| Merchantlist::from_row(&Cells(r)))
            .collect())
    }

    pub fn delete_merchant_entries_sql(&self, merchant_id: i32) -> String {
        format!(
            "DELETE FROM {} WHERE `merchantid` = {merchant_id}",
            self.table_name()
        )
    }

    pub async fn delete_merchant_entries(
        &self,
        db: &mut impl Queryable,
        merchant_id: i32,
    ) -> R<u64> {
        query_affected(db, &self.delete_merchant_entries_sql(merchant_id)).await
    }

    pub fn get_merchant_entries_for_zone_sql(
        &self,
        zone_name: &str,
        version: i32,
        spawn2_table: &str,
        spawnentry_table: &str,
        npc_types_table: &str,
    ) -> String {
        format!(
            "SELECT {} FROM {} WHERE `merchantid` IN (SELECT `merchant_id` FROM {npc_types_table} \
             WHERE `id` IN (SELECT `npcID` FROM {spawnentry_table} WHERE `spawngroupID` IN \
             (SELECT `spawngroupID` FROM {spawn2_table} WHERE `zone` = '{}' AND (`version` = {version} OR `version` = -1)))) \
             ORDER BY `slot` ASC",
            self.columns_raw(),
            self.table_name(),
            escape(zone_name)
        )
    }

    pub async fn get_merchant_entries_for_zone(
        &self,
        db: &mut impl Queryable,
        zone_name: &str,
        version: i32,
        spawn2_table: &str,
        spawnentry_table: &str,
        npc_types_table: &str,
    ) -> R<Vec<Merchantlist>> {
        let sql = self.get_merchant_entries_for_zone_sql(
            zone_name,
            version,
            spawn2_table,
            spawnentry_table,
            npc_types_table,
        );
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .iter()
            .map(|r| Merchantlist::from_row(&Cells(r)))
            .collect())
    }
}

impl Repo<LoottableEntries> {
    pub fn get_loottable_entries_sql(&self, loottable_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `loottable_id` = {loottable_id} ORDER BY `lootdrop_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_loottable_entries(
        &self,
        db: &mut impl Queryable,
        loottable_id: u32,
    ) -> R<Vec<LoottableEntries>> {
        let rows = query_raw(db, &self.get_loottable_entries_sql(loottable_id)).await?;
        Ok(rows
            .iter()
            .map(|r| LoottableEntries::from_row(&Cells(r)))
            .collect())
    }

    pub fn loottable_entries_by_ids_sql(&self, ids: &[u32]) -> Option<String> {
        if ids.is_empty() {
            return None;
        }
        let joined = ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "SELECT {} FROM {} WHERE `loottable_id` IN ({joined}) ORDER BY `loottable_id`, `lootdrop_id` ASC",
            self.columns_raw(),
            self.table_name()
        ))
    }

    pub async fn get_loottable_entries_by_ids(
        &self,
        db: &mut impl Queryable,
        ids: &[u32],
    ) -> R<Vec<LoottableEntries>> {
        let Some(sql) = self.loottable_entries_by_ids_sql(ids) else {
            return Ok(Vec::new());
        };
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .iter()
            .map(|r| LoottableEntries::from_row(&Cells(r)))
            .collect())
    }
}

impl Repo<LootdropEntries> {
    pub fn get_lootdrop_entries_sql(&self, lootdrop_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `lootdrop_id` = {lootdrop_id} ORDER BY `item_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_lootdrop_entries(
        &self,
        db: &mut impl Queryable,
        lootdrop_id: u32,
    ) -> R<Vec<LootdropEntries>> {
        let rows = query_raw(db, &self.get_lootdrop_entries_sql(lootdrop_id)).await?;
        Ok(rows
            .iter()
            .map(|r| LootdropEntries::from_row(&Cells(r)))
            .collect())
    }

    pub fn lootdrop_entries_by_ids_sql(&self, ids: &[u32]) -> Option<String> {
        if ids.is_empty() {
            return None;
        }
        let joined = ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        Some(format!(
            "SELECT {} FROM {} WHERE `lootdrop_id` IN ({joined}) ORDER BY `lootdrop_id`, `item_id` ASC",
            self.columns_raw(),
            self.table_name()
        ))
    }

    pub async fn get_lootdrop_entries_by_ids(
        &self,
        db: &mut impl Queryable,
        ids: &[u32],
    ) -> R<Vec<LootdropEntries>> {
        let Some(sql) = self.lootdrop_entries_by_ids_sql(ids) else {
            return Ok(Vec::new());
        };
        let rows = query_raw(db, &sql).await?;
        Ok(rows
            .iter()
            .map(|r| LootdropEntries::from_row(&Cells(r)))
            .collect())
    }
}
