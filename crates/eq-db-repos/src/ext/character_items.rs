//! character_evolving_items_repository.h, character_parcels_repository.h,
//! char_recipe_list_repository.h, inventory_snapshots_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::char_recipe_list::CharRecipeList;
use crate::tables::character_evolving_items::CharacterEvolvingItems;
use crate::tables::character_parcels::CharacterParcels;
use crate::tables::inventory_snapshots::InventorySnapshots;
use crate::{Cells, Repo, escape};

pub const PARCEL_BEGIN_SLOT: u32 = 1;
pub const INVALID_INDEX: i32 = -1;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParcelCountAndCharacterName {
    pub character_name: String,
    pub char_id: u32,
    pub parcel_count: u32,
}

impl Repo<CharacterEvolvingItems> {
    pub async fn set_current_amount_and_progression(
        &self,
        db: &mut impl Queryable,
        id: u64,
        amount: i64,
        progression: f64,
    ) -> R<Option<CharacterEvolvingItems>> {
        let mut e = self.find_one(db, id).await?;
        if e.id == 0 {
            return Ok(None);
        }
        e.current_amount = amount;
        e.progression = progression;
        e.deleted_at = 0;
        self.update_one(db, &e).await?;
        Ok(Some(e))
    }

    pub async fn set_equipped(
        &self,
        db: &mut impl Queryable,
        id: u64,
        equipped: bool,
    ) -> R<Option<CharacterEvolvingItems>> {
        let mut e = self.find_one(db, id).await?;
        if e.id == 0 {
            return Ok(None);
        }
        e.equipped = u8::from(equipped);
        e.deleted_at = 0;
        self.update_one(db, &e).await?;
        Ok(Some(e))
    }

    pub async fn soft_delete(
        &self,
        db: &mut impl Queryable,
        id: u64,
        now: Option<i64>,
    ) -> R<Option<CharacterEvolvingItems>> {
        let mut e = self.find_one(db, id).await?;
        if e.id == 0 {
            return Ok(None);
        }
        e.deleted_at = now.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
        self.update_one(db, &e).await?;
        Ok(Some(e))
    }

    pub async fn update_char_id(
        &self,
        db: &mut impl Queryable,
        id: u64,
        to_char_id: u32,
    ) -> R<bool> {
        let mut e = self.find_one(db, id).await?;
        if e.id == 0 {
            return Ok(false);
        }
        e.character_id = to_char_id;
        e.deleted_at = 0;
        let rows = self.update_one(db, &e).await?;
        Ok(rows > 0)
    }
}

impl Repo<CharacterParcels> {
    pub fn get_parcel_count_and_character_name_sql(
        &self,
        character_data_table: &str,
        character_name: &str,
    ) -> String {
        format!(
            "SELECT c.name, COUNT(p.id), c.id FROM {} c LEFT JOIN `{}` p ON p.char_id = c.id WHERE c.name = '{}' LIMIT 1",
            character_data_table,
            self.table_name(),
            escape(character_name)
        )
    }

    pub async fn get_parcel_count_and_character_name(
        &self,
        db: &mut impl Queryable,
        character_data_table: &str,
        character_name: &str,
    ) -> R<Option<ParcelCountAndCharacterName>> {
        let rows = query_raw(
            db,
            &self.get_parcel_count_and_character_name_sql(character_data_table, character_name),
        )
        .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let cells = Cells(&rows[0]);
        let name = cells.string(0, "");
        if name.is_empty() {
            return Ok(None);
        }
        Ok(Some(ParcelCountAndCharacterName {
            character_name: name,
            parcel_count: cells.u32(1, 0),
            char_id: cells.u32(2, 0),
        }))
    }

    pub async fn get_next_free_parcel_slot(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        max_slots: u32,
    ) -> R<i32> {
        let parcels = self
            .get_where(
                db,
                &format!("char_id = '{}' ORDER BY slot_id ASC", character_id),
            )
            .await?;
        if parcels.is_empty() {
            return Ok(PARCEL_BEGIN_SLOT as i32);
        }
        for i in PARCEL_BEGIN_SLOT..=max_slots {
            if !parcels.iter().any(|p| p.slot_id == i) {
                return Ok(i as i32);
            }
        }
        Ok(INVALID_INDEX)
    }
}

impl Repo<CharRecipeList> {
    pub fn get_char_recipe_list_entry(
        recipe_list: &[CharRecipeList],
        recipe_id: i32,
    ) -> Option<&CharRecipeList> {
        recipe_list.iter().find(|e| e.recipe_id == recipe_id)
    }

    pub fn insert_update_many_sql(&self, entries: &[CharRecipeList]) -> String {
        let values = entries
            .iter()
            .map(|e| format!("({},{},{})", e.char_id, e.recipe_id, e.madecount))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "INSERT INTO {} (char_id, recipe_id, madecount) VALUES {} ON DUPLICATE KEY UPDATE {}={}",
            self.table_name(),
            values,
            self.primary_key(),
            self.primary_key()
        )
    }

    pub async fn insert_update_many(
        &self,
        db: &mut impl Queryable,
        entries: &[CharRecipeList],
    ) -> R<u64> {
        if entries.is_empty() {
            return Ok(0);
        }
        query_affected(db, &self.insert_update_many_sql(entries)).await
    }
}

impl Repo<InventorySnapshots> {
    pub fn count_inventory_snapshots_sql(&self) -> String {
        format!(
            "SELECT COUNT(*) FROM (SELECT * FROM `{}` a GROUP BY `charid`, `time_index`) b",
            self.table_name()
        )
    }

    pub async fn count_inventory_snapshots(&self, db: &mut impl Queryable) -> R<i64> {
        let rows = query_raw(db, &self.count_inventory_snapshots_sql()).await?;
        if rows.is_empty() {
            return Ok(0);
        }
        Ok(super::cell(&rows[0], 0).parse().unwrap_or(0))
    }
}
