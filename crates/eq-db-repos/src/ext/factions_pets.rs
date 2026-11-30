//! faction_list_repository.h, faction_values_repository.h,
//! pets_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::faction_list::FactionList;
use crate::tables::faction_values::FactionValues;
use crate::tables::pets::Pets;
use crate::{Cells, Entity, Repo, escape};

impl Repo<FactionList> {
    pub fn get_all_factions_sql(&self) -> String {
        format!(
            "SELECT {} FROM {} ORDER BY `id` ASC",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_all_factions(&self, db: &mut impl Queryable) -> R<Vec<FactionList>> {
        let rows = query_raw(db, &self.get_all_factions_sql()).await?;
        Ok(rows
            .iter()
            .map(|r| FactionList::from_row(&Cells(r)))
            .collect())
    }

    pub fn get_max_faction_id_sql(&self) -> String {
        format!("SELECT MAX(`id`) FROM {}", self.table_name())
    }

    pub async fn get_max_faction_id(&self, db: &mut impl Queryable) -> R<Option<i32>> {
        let rows = query_raw(db, &self.get_max_faction_id_sql()).await?;
        if let Some(row) = rows.first() {
            let cells = Cells(row);
            if let Some(val) = cells.raw(0) {
                return Ok(Some(crate::cparse::atoi(val)));
            }
        }
        Ok(None)
    }
}

impl Repo<FactionValues> {
    pub fn get_character_factions_sql(&self, character_id: u32) -> String {
        format!(
            "SELECT `faction_id`, `current_value` FROM {} WHERE `char_id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn get_character_factions(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<Vec<(i32, i16)>> {
        let rows = query_raw(db, &self.get_character_factions_sql(character_id)).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                (c.i32(0, 0), c.i16(1, 0))
            })
            .collect())
    }

    pub fn set_character_faction_sql(
        &self,
        character_id: u32,
        faction_id: u32,
        value: i16,
        temp: u8,
    ) -> String {
        format!(
            "INSERT INTO {} (`char_id`, `faction_id`, `current_value`, `temp`) \
             VALUES ({character_id}, {faction_id}, {value}, {temp}) \
             ON DUPLICATE KEY UPDATE `current_value` = {value}, `temp` = {temp}",
            self.table_name()
        )
    }

    pub async fn set_character_faction(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        faction_id: u32,
        value: i16,
        temp: u8,
    ) -> R<u64> {
        query_affected(
            db,
            &self.set_character_faction_sql(character_id, faction_id, value, temp),
        )
        .await
    }

    pub fn remove_temp_factions_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `temp` = 1 AND `char_id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn remove_temp_factions(&self, db: &mut impl Queryable, character_id: u32) -> R<u64> {
        query_affected(db, &self.remove_temp_factions_sql(character_id)).await
    }

    pub fn delete_character_factions_sql(&self, character_id: u32) -> String {
        format!(
            "DELETE FROM {} WHERE `char_id` = {character_id}",
            self.table_name()
        )
    }

    pub async fn delete_character_factions(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
    ) -> R<u64> {
        query_affected(db, &self.delete_character_factions_sql(character_id)).await
    }
}

impl Repo<Pets> {
    pub fn get_powered_pet_entry_sql(&self, pet_type: &str, pet_power: i16) -> String {
        let power = pet_power.max(0);
        format!(
            "SELECT {} FROM {} WHERE `type` = '{}' AND `petpower` <= {power} ORDER BY `petpower` DESC LIMIT 1",
            self.columns_raw(),
            self.table_name(),
            escape(pet_type)
        )
    }

    pub async fn get_powered_pet_entry(
        &self,
        db: &mut impl Queryable,
        pet_type: &str,
        pet_power: i16,
    ) -> R<Option<Pets>> {
        let rows = query_raw(db, &self.get_powered_pet_entry_sql(pet_type, pet_power)).await?;
        Ok(rows.first().map(|r| Pets::from_row(&Cells(r))))
    }
}
