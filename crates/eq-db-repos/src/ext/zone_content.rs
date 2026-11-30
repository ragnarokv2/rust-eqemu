//! base_data_repository.h, character_peqzone_flags_repository.h,
//! db_str_repository.h, lootdrop_entries_repository.h,
//! merchantlist_temp_repository.h, skill_caps_repository.h

use mysql_async::prelude::Queryable;

use crate::Repo;
use crate::repo::{R, query_affected, query_raw};
use crate::tables::base_data::BaseData;
use crate::tables::character_peqzone_flags::CharacterPeqzoneFlags;
use crate::tables::db_str::DbStr;
use crate::tables::lootdrop_entries::LootdropEntries;
use crate::tables::merchantlist_temp::MerchantlistTemp;
use crate::tables::skill_caps::SkillCaps;

impl Repo<BaseData> {
    pub fn base_data_file_sql(&self) -> String {
        format!(
            "SELECT CONCAT_WS('^', {}) FROM {} ORDER BY `level`, `class` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_base_data_file_lines(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        Ok(query_raw(db, &self.base_data_file_sql())
            .await?
            .iter()
            .map(|row| super::cell(row, 0))
            .collect())
    }
}

impl Repo<DbStr> {
    pub fn db_str_file_sql(&self) -> String {
        format!(
            "SELECT CONCAT(CONCAT_WS('^', {}), '^0') FROM {} ORDER BY `id`, `type` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_db_str_file_lines(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        Ok(query_raw(db, &self.db_str_file_sql())
            .await?
            .iter()
            .map(|row| super::cell(row, 0))
            .collect())
    }
}

impl Repo<CharacterPeqzoneFlags> {
    pub fn delete_flag_sql(&self, character_id: u32, zone_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id} AND `zone_id` = {zone_id}",
            self.table_name()
        )
    }

    pub async fn delete_flag(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        zone_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_flag_sql(character_id, zone_id)).await
    }
}

impl Repo<LootdropEntries> {
    /// NewNpcEntity value-initializes the fields it leaves out, including the expansion bounds.
    pub fn new_npc_entity(&self) -> LootdropEntries {
        LootdropEntries {
            lootdrop_id: 0,
            item_id: 0,
            item_charges: 1,
            equip_item: 1,
            chance: 0.0,
            disabled_chance: 0.0,
            trivial_min_level: 0,
            trivial_max_level: 0,
            multiplier: 0,
            npc_min_level: 0,
            npc_max_level: 0,
            min_expansion: 0,
            max_expansion: 0,
            content_flags: String::new(),
            content_flags_disabled: String::new(),
        }
    }
}

impl Repo<MerchantlistTemp> {
    pub fn clear_temporary_merchant_lists_sql(&self) -> String {
        format!("TRUNCATE {}", self.table_name())
    }

    pub async fn clear_temporary_merchant_lists(&self, db: &mut impl Queryable) -> R<()> {
        query_affected(db, &self.clear_temporary_merchant_lists_sql()).await?;
        Ok(())
    }
}

impl Repo<SkillCaps> {
    pub fn skill_cap_file_sql(&self) -> String {
        format!(
            "SELECT CONCAT_WS('^', `class_id`, `skill_id`, `level`, `cap`, `class_`) FROM {} ORDER BY `class_id`, `skill_id`, `level` ASC",
            self.table_name()
        )
    }

    pub async fn get_skill_cap_file_lines(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        Ok(query_raw(db, &self.skill_cap_file_sql())
            .await?
            .iter()
            .map(|row| super::cell(row, 0))
            .collect())
    }
}
