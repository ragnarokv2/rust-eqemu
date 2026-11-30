//! character_buffs_repository.h, character_spells_repository.h,
//! character_memmed_spells_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::character_buffs::CharacterBuffs;
use crate::tables::character_memmed_spells::CharacterMemmedSpells;
use crate::tables::character_spells::CharacterSpells;
use crate::{Cells, Entity, Repo};

impl Repo<CharacterBuffs> {
    pub fn delete_character_buffs_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `character_id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_buffs(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_buffs_sql(character_id)).await
    }

    pub fn get_character_buffs_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `character_id` = {character_id} ORDER BY `slot_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_character_buffs(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<CharacterBuffs>> {
        let rows = query_raw(db, &self.get_character_buffs_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| CharacterBuffs::from_row(&Cells(r)))
            .collect())
    }

    pub async fn save_character_buffs(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        buffs: &[CharacterBuffs],
    ) -> R<u64> {
        self.delete_character_buffs(db, character_id).await?;
        if buffs.is_empty() {
            return Ok(0);
        }
        self.replace_many(db, buffs).await
    }
}

impl Repo<CharacterSpells> {
    pub fn get_character_spells_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {character_id} ORDER BY `slot_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_character_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<CharacterSpells>> {
        let rows = query_raw(db, &self.get_character_spells_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| CharacterSpells::from_row(&Cells(r)))
            .collect())
    }

    pub fn delete_character_spell_sql(&self, character_id: u32, slot_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id} AND `slot_id` = {slot_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_spell(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        slot_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_spell_sql(character_id, slot_id)).await
    }

    pub fn delete_character_spells_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_spells_sql(character_id)).await
    }

    pub async fn save_character_spell(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        slot_id: u16,
        spell_id: u16,
    ) -> R<u64> {
        let entry = CharacterSpells {
            id: character_id,
            slot_id,
            spell_id,
        };
        self.replace_one(db, &entry).await
    }

    pub async fn save_character_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        spells: &[CharacterSpells],
    ) -> R<u64> {
        self.delete_character_spells(db, character_id).await?;
        if spells.is_empty() {
            return Ok(0);
        }
        self.insert_many(db, spells).await
    }
}

impl Repo<CharacterMemmedSpells> {
    pub fn get_character_memmed_spells_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT {} FROM {} WHERE `id` = {character_id} ORDER BY `slot_id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_character_memmed_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<CharacterMemmedSpells>> {
        let rows = query_raw(db, &self.get_character_memmed_spells_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| CharacterMemmedSpells::from_row(&Cells(r)))
            .collect())
    }

    pub fn delete_character_memmed_spell_sql(&self, character_id: u32, slot_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id} AND `slot_id` = {slot_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_memmed_spell(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        slot_id: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.delete_character_memmed_spell_sql(character_id, slot_id),
        )
        .await
    }

    pub fn delete_character_memmed_spells_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_memmed_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_memmed_spells_sql(character_id)).await
    }

    pub async fn save_character_memmed_spell(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        slot_id: u16,
        spell_id: u16,
    ) -> R<u64> {
        let entry = CharacterMemmedSpells {
            id: character_id,
            slot_id,
            spell_id,
        };
        self.replace_one(db, &entry).await
    }

    pub async fn save_character_memmed_spells(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        spells: &[CharacterMemmedSpells],
    ) -> R<u64> {
        self.delete_character_memmed_spells(db, character_id)
            .await?;
        if spells.is_empty() {
            return Ok(0);
        }
        self.replace_many(db, spells).await
    }
}
