//! merc_stance_entries_repository.h, merc_subtypes_repository.h, mercs_repository.h,
//! bot_inspect_messages_repository.h, bot_inventories_repository.h, bot_spell_settings_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{Entity, R, query_affected, query_raw};
use crate::tables::bot_inspect_messages::BotInspectMessages;
use crate::tables::bot_inventories::BotInventories;
use crate::tables::bot_spell_settings::BotSpellSettings;
use crate::tables::merc_stance_entries::MercStanceEntries;
use crate::tables::merc_subtypes::MercSubtypes;
use crate::tables::mercs::Mercs;
use crate::{Cells, Repo, escape};

pub const SLOT_HEAD: i16 = 2;
pub const SLOT_CHEST: i16 = 17;
pub const SLOT_ARMS: i16 = 7;
pub const SLOT_WRIST1: i16 = 9;
pub const SLOT_WRIST2: i16 = 10;
pub const SLOT_HANDS: i16 = 12;
pub const SLOT_LEGS: i16 = 18;
pub const SLOT_FEET: i16 = 19;

impl Repo<MercStanceEntries> {
    pub fn get_all_ordered_sql(&self) -> String {
        format!(
            "SELECT {} FROM {} ORDER BY `class_id`, `proficiency_id`, `stance_id`",
            self.columns_raw(),
            self.table_name()
        )
    }

    pub async fn get_all_ordered(&self, db: &mut impl Queryable) -> R<Vec<MercStanceEntries>> {
        let rows = query_raw(db, &self.get_all_ordered_sql()).await?;
        Ok(rows
            .into_iter()
            .map(|r| MercStanceEntries::from_row(&Cells(&r)))
            .collect())
    }
}

impl Repo<MercSubtypes> {
    // Note: C++ had `proficiency_id` which does not exist in merc_subtypes; fixed to `tier_id`.
    pub fn get_subtype_sql(&self, class_id: u8, tier_id: u8) -> String {
        format!(
            "SELECT {} FROM {} WHERE `class_id` = {} AND `tier_id` = {} LIMIT 1",
            self.columns_raw(),
            self.table_name(),
            class_id,
            tier_id
        )
    }

    pub async fn get_subtype(&self, db: &mut impl Queryable, class_id: u8, tier_id: u8) -> R<u32> {
        let rows = query_raw(db, &self.get_subtype_sql(class_id, tier_id)).await?;
        if rows.is_empty() {
            return Ok(0);
        }
        let e = MercSubtypes::from_row(&Cells(&rows[0]));
        Ok(e.merc_subtype_id)
    }
}

impl Repo<Mercs> {
    pub fn get_mercenary_by_slot_sql(&self, owner_character_id: u32, slot: u8) -> String {
        format!(
            "SELECT {} FROM {} WHERE `OwnerCharacterID` = {} AND `Slot` = {} LIMIT 1",
            self.columns_raw(),
            self.table_name(),
            owner_character_id,
            slot
        )
    }

    pub async fn get_mercenary_by_slot(
        &self,
        db: &mut impl Queryable,
        owner_character_id: u32,
        slot: u8,
    ) -> R<Option<Mercs>> {
        let rows = query_raw(
            db,
            &self.get_mercenary_by_slot_sql(owner_character_id, slot),
        )
        .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(Mercs::from_row(&Cells(&rows[0]))))
    }
}

impl Repo<BotInspectMessages> {
    // Note: C++ had VALUES (SELECT ...) which is invalid syntax in MySQL; fixed to INSERT ... SELECT ...,
    // and escaped inspect_message.
    pub fn save_all_inspect_messages_sql(
        &self,
        bot_data_table: &str,
        owner_id: u32,
        inspect_message: &str,
    ) -> String {
        format!(
            "INSERT INTO `{}` (`bot_id`, `inspect_message`) SELECT `bot_id`, '{}' FROM `{}` WHERE `owner_id` = {}",
            self.table_name(),
            escape(inspect_message),
            bot_data_table,
            owner_id
        )
    }

    pub async fn save_all_inspect_messages(
        &self,
        db: &mut impl Queryable,
        bot_data_table: &str,
        owner_id: u32,
        inspect_message: &str,
    ) -> R<u64> {
        query_affected(
            db,
            &self.save_all_inspect_messages_sql(bot_data_table, owner_id, inspect_message),
        )
        .await
    }

    pub fn delete_all_inspect_messages_sql(&self, bot_data_table: &str, owner_id: u32) -> String {
        format!(
            "DELETE FROM `{}` WHERE `bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {})",
            self.table_name(),
            bot_data_table,
            owner_id
        )
    }

    pub async fn delete_all_inspect_messages(
        &self,
        db: &mut impl Queryable,
        bot_data_table: &str,
        owner_id: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.delete_all_inspect_messages_sql(bot_data_table, owner_id),
        )
        .await
    }
}

impl Repo<BotInventories> {
    pub fn update_item_colors_sql(&self, bot_id: u32, color: u32, where_clause: &str) -> String {
        let clause = if where_clause.starts_with('=')
            || where_clause.starts_with('<')
            || where_clause.starts_with('>')
            || where_clause.starts_with("IN")
            || where_clause.starts_with("BETWEEN")
        {
            format!(" {where_clause}")
        } else {
            where_clause.to_string()
        };
        format!(
            "UPDATE `{}` SET `inst_color` = {} WHERE `bot_id` = {} AND `slot_id`{}",
            self.table_name(),
            color,
            bot_id,
            clause
        )
    }

    pub async fn update_item_colors(
        &self,
        db: &mut impl Queryable,
        bot_id: u32,
        color: u32,
        where_clause: &str,
    ) -> R<u64> {
        query_affected(
            db,
            &self.update_item_colors_sql(bot_id, color, where_clause),
        )
        .await
    }

    // Note: C++ had only 7 format specifiers in IN (...) with 8 slot arguments, misaligning owner_id into slotFeet!
    // Fixed to include all 8 armor slots.
    pub fn save_all_armor_colors_sql(
        &self,
        bot_data_table: &str,
        owner_id: u32,
        color: u32,
    ) -> String {
        format!(
            "UPDATE `{}` SET `inst_color` = {} WHERE `slot_id` IN ({}, {}, {}, {}, {}, {}, {}, {}) AND `bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {})",
            self.table_name(),
            color,
            SLOT_HEAD,
            SLOT_CHEST,
            SLOT_ARMS,
            SLOT_WRIST1,
            SLOT_WRIST2,
            SLOT_HANDS,
            SLOT_LEGS,
            SLOT_FEET,
            bot_data_table,
            owner_id
        )
    }

    pub async fn save_all_armor_colors(
        &self,
        db: &mut impl Queryable,
        bot_data_table: &str,
        owner_id: u32,
        color: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.save_all_armor_colors_sql(bot_data_table, owner_id, color),
        )
        .await
    }

    pub fn save_all_armor_colors_by_slot_sql(
        &self,
        bot_data_table: &str,
        owner_id: u32,
        slot_id: i16,
        color: u32,
    ) -> String {
        format!(
            "UPDATE `{}` SET `inst_color` = {} WHERE `slot_id` = {} AND `bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {})",
            self.table_name(),
            color,
            slot_id,
            bot_data_table,
            owner_id
        )
    }

    pub async fn save_all_armor_colors_by_slot(
        &self,
        db: &mut impl Queryable,
        bot_data_table: &str,
        owner_id: u32,
        slot_id: i16,
        color: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.save_all_armor_colors_by_slot_sql(bot_data_table, owner_id, slot_id, color),
        )
        .await
    }
}

impl Repo<BotSpellSettings> {
    pub fn update_spell_setting_sql(&self, e: &BotSpellSettings) -> String {
        format!(
            "UPDATE `{}` SET priority = {}, min_hp = {}, max_hp = {}, is_enabled = {} WHERE `bot_id` = {} AND `spell_id` = {}",
            self.table_name(),
            e.priority,
            e.min_hp,
            e.max_hp,
            e.is_enabled,
            e.bot_id,
            e.spell_id
        )
    }

    pub async fn update_spell_setting(
        &self,
        db: &mut impl Queryable,
        e: &BotSpellSettings,
    ) -> R<u64> {
        query_affected(db, &self.update_spell_setting_sql(e)).await
    }
}
