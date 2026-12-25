//! character_corpses_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::character_corpses::CharacterCorpses;
use crate::{Repo, escape};

impl Repo<CharacterCorpses> {
    pub fn bury_corpse_sql(&self, corpse_id: u32) -> String {
        format!(
            "UPDATE `{}` SET `is_buried` = 1 WHERE `{}` = {}",
            self.table_name(),
            self.primary_key(),
            corpse_id
        )
    }

    pub async fn bury_corpse(&self, db: &mut impl Queryable, corpse_id: u32) -> R<u64> {
        query_affected(db, &self.bury_corpse_sql(corpse_id)).await
    }

    pub fn bury_decayed_corpses_sql(&self, decay_time_seconds: u32) -> String {
        format!(
            "UPDATE `{}` SET `is_buried` = 1 WHERE `is_buried` = 0 AND ({sql_unix} - UNIX_TIMESTAMP(time_of_death)) > {} AND time_of_death != 0",
            self.table_name(),
            decay_time_seconds,
            sql_unix = eq_clock::sql_unix_time()
        )
    }

    pub async fn bury_decayed_corpses(
        &self,
        db: &mut impl Queryable,
        decay_time_seconds: u32,
    ) -> R<u64> {
        query_affected(db, &self.bury_decayed_corpses_sql(decay_time_seconds)).await
    }

    pub fn bury_instance_sql(&self, instance_id: u16) -> String {
        format!(
            "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id = {}",
            self.table_name(),
            instance_id
        )
    }

    pub async fn bury_instance(&self, db: &mut impl Queryable, instance_id: u16) -> R<u64> {
        query_affected(db, &self.bury_instance_sql(instance_id)).await
    }

    pub fn bury_instances_sql(&self, instance_ids: &[u16]) -> String {
        let ids = instance_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id IN ({})",
            self.table_name(),
            ids
        )
    }

    pub async fn bury_instances(&self, db: &mut impl Queryable, instance_ids: &[u16]) -> R<u64> {
        if instance_ids.is_empty() {
            return Ok(0);
        }
        query_affected(db, &self.bury_instances_sql(instance_ids)).await
    }

    pub fn get_decay_timer_sql(&self, corpse_id: u32) -> String {
        format!(
            "SELECT ({sql_unix} - UNIX_TIMESTAMP(time_of_death)) FROM `{}` WHERE `{}` = {} AND `time_of_death` != 0",
            self.table_name(),
            self.primary_key(),
            corpse_id,
            sql_unix = eq_clock::sql_unix_time()
        )
    }

    pub async fn get_decay_timer(&self, db: &mut impl Queryable, corpse_id: u32) -> R<u32> {
        let rows = query_raw(db, &self.get_decay_timer_sql(corpse_id)).await?;
        if rows.is_empty() {
            return Ok(0);
        }
        Ok(super::to_uint(&super::cell(&rows[0], 0)))
    }

    pub fn resurrect_corpse_sql(&self, corpse_id: u32) -> String {
        format!(
            "UPDATE `{}` SET `is_rezzed` = 1 WHERE `{}` = {}",
            self.table_name(),
            self.primary_key(),
            corpse_id
        )
    }

    pub async fn resurrect_corpse(&self, db: &mut impl Queryable, corpse_id: u32) -> R<u64> {
        query_affected(db, &self.resurrect_corpse_sql(corpse_id)).await
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_adventure_corpses_to_graveyard_sql(
        &self,
        graveyard_zone_id: u32,
        instance_id: u16,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> String {
        format!(
            "UPDATE `{}` SET `zone_id` = {}, `instance_id` = 0, `x` = {:.2}, `y` = {:.2}, `z` = {:.2}, `heading` = {:.2}, `was_at_graveyard` = 1 WHERE `instance_id` = {}",
            self.table_name(),
            graveyard_zone_id,
            x,
            y,
            z,
            heading,
            instance_id
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn send_adventure_corpses_to_graveyard(
        &self,
        db: &mut impl Queryable,
        graveyard_zone_id: u32,
        instance_id: u16,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.send_adventure_corpses_to_graveyard_sql(
                graveyard_zone_id,
                instance_id,
                x,
                y,
                z,
                heading,
            ),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_to_graveyard_sql(
        &self,
        corpse_id: u32,
        zone_id: u32,
        instance_id: u16,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> String {
        format!(
            "UPDATE `{}` SET `zone_id` = {}, `instance_id` = {}, `x` = {:.2}, `y` = {:.2}, `z` = {:.2}, `heading` = {:.2}, `was_at_graveyard` = 1 WHERE `{}` = {}",
            self.table_name(),
            zone_id,
            instance_id,
            x,
            y,
            z,
            heading,
            self.primary_key(),
            corpse_id
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn send_to_graveyard(
        &self,
        db: &mut impl Queryable,
        corpse_id: u32,
        zone_id: u32,
        instance_id: u16,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    ) -> R<u32> {
        query_affected(
            db,
            &self.send_to_graveyard_sql(corpse_id, zone_id, instance_id, x, y, z, heading),
        )
        .await?;
        Ok(corpse_id)
    }

    pub fn send_to_non_instance_sql(&self, corpse_id: u32) -> String {
        format!(
            "UPDATE `{}` SET `instance_id` = 0 WHERE `{}` = {}",
            self.table_name(),
            self.primary_key(),
            corpse_id
        )
    }

    pub async fn send_to_non_instance(&self, db: &mut impl Queryable, corpse_id: u32) -> R<u64> {
        query_affected(db, &self.send_to_non_instance_sql(corpse_id)).await
    }

    pub fn set_guild_consent_id_sql(&self, character_id: u32, guild_consent_id: u32) -> String {
        format!(
            "UPDATE `{}` SET `guild_consent_id` = {} WHERE `charid` = {}",
            self.table_name(),
            guild_consent_id,
            character_id
        )
    }

    pub async fn set_guild_consent_id(
        &self,
        db: &mut impl Queryable,
        character_id: u32,
        guild_consent_id: u32,
    ) -> R<u64> {
        query_affected(
            db,
            &self.set_guild_consent_id_sql(character_id, guild_consent_id),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn unbury_corpse(
        &self,
        db: &mut impl Queryable,
        corpse_id: u32,
        zone_id: i16,
        instance_id: u16,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
        time_of_death: Option<i64>,
    ) -> R<u64> {
        let mut corpse = self.find_one(db, corpse_id).await?;
        if corpse.id == 0 {
            return Ok(0);
        }
        corpse.is_buried = 0;
        corpse.zone_id = zone_id;
        corpse.instance_id = instance_id;
        corpse.x = x;
        corpse.y = y;
        corpse.z = z;
        corpse.heading = heading;
        corpse.time_of_death = time_of_death.unwrap_or_else(|| {
            eq_clock::system_now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
        corpse.was_at_graveyard = 0;
        self.update_one(db, &corpse).await
    }

    pub fn update_entity_variables_sql(&self, corpse_id: u32, json_string: &str) -> String {
        format!(
            "UPDATE `{}` SET `entity_variables` = '{}' WHERE `{}` = {}",
            self.table_name(),
            escape(json_string),
            self.primary_key(),
            corpse_id
        )
    }

    pub async fn update_entity_variables(
        &self,
        db: &mut impl Queryable,
        corpse_id: u32,
        json_string: &str,
    ) -> R<u64> {
        query_affected(
            db,
            &self.update_entity_variables_sql(corpse_id, json_string),
        )
        .await
    }
}
