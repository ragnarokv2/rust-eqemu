//! aa_ability_repository.h, aa_ranks_repository.h,
//! character_alternate_abilities_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::aa_ability::AaAbility;
use crate::tables::aa_ranks::AaRanks;
use crate::tables::character_alternate_abilities::CharacterAlternateAbilities;
use crate::{Cells, Entity, Repo};

impl Repo<AaAbility> {
    pub fn get_enabled_abilities_sql(&self) -> String {
        format!(
            "SELECT {} FROM {} WHERE `enabled` = 1 ORDER BY `id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_enabled_abilities(&self, db: &mut impl Queryable) -> R<Vec<AaAbility>> {
        let rows = query_raw(db, &self.get_enabled_abilities_sql()).await?;
        Ok(rows
            .iter()
            .map(|r| AaAbility::from_row(&Cells(r)))
            .collect())
    }

    pub fn get_ability_by_id_sql(&self, id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {id} LIMIT 1",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_ability_by_id(
        &self,
        db: &mut impl Queryable,
        id: u32,
    ) -> R<Option<AaAbility>> {
        let rows = query_raw(db, &self.get_ability_by_id_sql(id)).await?;
        Ok(rows.first().map(|r| AaAbility::from_row(&Cells(r))))
    }
}

impl Repo<AaRanks> {
    pub fn get_ranks_by_ability_id_sql(&self, ability_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {ability_id} ORDER BY `id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_ranks_by_ability_id(
        &self,
        db: &mut impl Queryable,
        ability_id: u32,
    ) -> R<Vec<AaRanks>> {
        let rows = query_raw(db, &self.get_ranks_by_ability_id_sql(ability_id)).await?;
        Ok(rows.iter().map(|r| AaRanks::from_row(&Cells(r))).collect())
    }

    pub fn all_ranks_sql(&self) -> String {
        format!(
            "SELECT {} FROM {} ORDER BY `id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn all_ranks(&self, db: &mut impl Queryable) -> R<Vec<AaRanks>> {
        let rows = query_raw(db, &self.all_ranks_sql()).await?;
        Ok(rows.iter().map(|r| AaRanks::from_row(&Cells(r))).collect())
    }
}

impl Repo<CharacterAlternateAbilities> {
    pub fn get_character_aa_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {character_id} ORDER BY `aa_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_character_aa(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<CharacterAlternateAbilities>> {
        let rows = query_raw(db, &self.get_character_aa_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| CharacterAlternateAbilities::from_row(&Cells(r)))
            .collect())
    }

    pub fn delete_character_aa_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_aa(&self, db: &mut impl Queryable, character_id: u32) -> R<u64> {
        query_affected(db, &self.delete_character_aa_sql(character_id)).await
    }

    pub fn delete_character_aa_ability_sql(&self, character_id: u32, aa_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id} AND `aa_id` = {aa_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_aa_ability(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        aa_id: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.delete_character_aa_ability_sql(character_id, aa_id),
        )
        .await
    }

    pub async fn save_character_aa(
        &self,
        db: &mut impl Queryable,
        entries: &[CharacterAlternateAbilities],
    ) -> R<u64> {
        if entries.is_empty() {
            return Ok(0);
        }
        self.replace_many(db, entries).await
    }
}
