//! What a bot holds of its spell AI (`AIBot_spells`, `AIBot_spells_by_type`, `m_bot_spell_settings`, the `^spells`
//! spell settings, `AISpellVar`) and its loading: `Bot::LoadBotSpellSettings`, `Bot::AI_AddBotSpells`, the
//! `LoadDefaultBotSettings` / `LoadBotSettings` of the spell type settings.

use std::collections::HashMap;

use eq_db_repos::tables::bot_settings::BotSettings;

use super::list::{
    BotSpellLists, BotSpellSetting, BotSpellWIndex, BuildInput, SpellsByType,
    assign_spells_to_types, build_lists, load_bot_spell_list, load_bot_spell_settings,
    spells_by_type,
};
use super::settings::{Defaults, SpellSettings, category};
use crate::Server;
use crate::bot::stance;
use crate::db::Db;

/// The spell AI data of a `Bot`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BotSpellAi {
    /// `AIBot_spells`, `AIBot_spells_enforced`, `AISpellVar` and the procs (`AI_AddBotSpells`)
    pub lists: Option<BotSpellLists>,
    /// `AIBot_spells_by_type`
    pub by_type: SpellsByType,
    /// `bot_spell_settings`: the bot's own spell settings by spell id (`LoadBotSpellSettings`)
    pub spell_settings: HashMap<u16, BotSpellSetting>,
    /// `_enforceSpellSettings`
    pub enforce: bool,
    /// `m_bot_spell_settings`: one entry per spell type, index = type (`LoadDefaultBotSettings`)
    pub type_settings: Vec<SpellSettings>,
}

impl BotSpellAi {
    /// `AI_HasSpells()`: the bot has a spell list with at least one spell.
    pub fn has_spells(&self) -> bool {
        self.lists.as_ref().is_some_and(|l| l.has_spells())
    }

    /// `Bot::BotGetSpellsByType`
    pub fn spells_of_type(&self, spell_type: u16) -> &[BotSpellWIndex] {
        spells_by_type(&self.by_type, spell_type)
    }

    /// `m_bot_spell_settings[spell_type]` (None outside `Nuke..PetResistBuffs`)
    pub fn type_setting(&self, spell_type: u16) -> Option<&SpellSettings> {
        self.type_settings.get(usize::from(spell_type))
    }

    /// `Bot::SetBotSetting(category, type, value)` for the spell type categories.
    pub fn set_type_setting(&mut self, category: u8, spell_type: u16, value: i32) -> bool {
        self.type_settings
            .get_mut(usize::from(spell_type))
            .is_some_and(|s| s.set(category, value))
    }

    /// The rows of `bot_settings` for the bot's stance applied (`BotDatabase::LoadBotSettings`): the spell type
    /// categories only here (the base settings belong to the bot's other fields).
    pub fn apply_settings_rows(&mut self, rows: &[BotSettings]) {
        for e in rows {
            if e.setting_type != category::BASE_SETTING {
                self.set_type_setting(e.setting_type, e.setting_id, e.value);
            }
        }
    }
}

/// `BotDatabase::LoadBotSettings`'s read (bot_database.cpp:2255): the rows of the bot for its stance; none for the
/// passive stance ("No saving or loading required").
pub async fn load_settings_rows(db: &Db, bot_id: u32, stance_id: u8) -> Vec<BotSettings> {
    if stance_id == stance::PASSIVE {
        return Vec::new();
    }
    let Ok(mut c) = db.conn().await else {
        return Vec::new();
    };
    db.repo::<BotSettings>()
        .get_where(
            &mut c,
            &format!("`bot_id` = {bot_id} AND `stance` = {stance_id}"),
        )
        .await
        .unwrap_or_default()
}

impl Server {
    /// `Bot::LoadDefaultBotSettings` (the spell types) and `BotDatabase::LoadBotSettings`: the defaults for the bot's
    /// class and stance, then the saved rows.
    pub async fn bot_load_spell_settings(&mut self, bot: u16) {
        let Some((bot_id, class, stance_id)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref().map(|b| (b.bot_id, n.class_, b.stance)))
        else {
            return;
        };
        let mut ai = BotSpellAi::default();
        let defaults = Defaults {
            class,
            rules: &self.rules,
            in_combat_buff_held: false,
        };
        ai.type_settings = defaults.spell_settings(stance_id);
        let rows = load_settings_rows(&self.db, bot_id, stance_id).await;
        ai.apply_settings_rows(&rows);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            let keep = b.spell_ai.lists.take();
            b.spell_ai = ai;
            b.spell_ai.lists = keep;
        }
    }

    /// `Bot::AI_AddBotSpells(spells_id)` after `LoadBotSpellSettings` (bot.cpp:3667): false when the bot has no list
    /// (`GetBotSpells` found none), as the C++ returns.
    pub async fn bot_load_spell_lists(&mut self, bot: u16) -> bool {
        let Some((bot_id, spells_id, level, maxlevel)) = self.entity.npcs.get(&bot).and_then(|n| {
            n.bot
                .as_deref()
                .map(|b| (b.bot_id, b.spells_id, n.level, n.npc_type.maxlevel))
        }) else {
            return false;
        };
        let enforce = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.enforce);
        let settings = load_bot_spell_settings(&self.db, bot_id).await;
        let resist = |id: u16| {
            self.spells
                .get(id)
                .map(|s| i32::from(s.formula.resist_difficulty))
        };
        let list = load_bot_spell_list(&self.db, spells_id, &resist).await;
        let Some(list) = list else {
            self.bot_clear_spell_lists(bot, settings);
            return false;
        };
        let parent = load_bot_spell_list(&self.db, list.parent_list, &resist).await;
        // CheckDataBucket of every bucketed entry, answered before the (synchronous) list building
        let mut buckets = HashMap::new();
        for e in list
            .entries
            .iter()
            .chain(parent.iter().flat_map(|p| p.entries.iter()))
        {
            if !e.bucket_name.is_empty() && !e.bucket_value.is_empty() {
                let key = (
                    e.bucket_name.clone(),
                    e.bucket_value.clone(),
                    e.bucket_comparison,
                );
                if let std::collections::hash_map::Entry::Vacant(v) = buckets.entry(key.clone()) {
                    let ok = self.bot_check_data_bucket(bot, &key.0, &key.1, key.2).await;
                    v.insert(ok);
                }
            }
        }
        let bucket = |n: &str, v: &str, c: u8| {
            buckets
                .get(&(n.to_string(), v.to_string(), c))
                .copied()
                .unwrap_or(false)
        };
        let valid = |id: u16| self.spells.is_valid(u32::from(id));
        let input = BuildInput {
            level,
            mob_maxlevel: maxlevel,
            enforce,
            settings: &settings,
            check_bucket: &bucket,
            is_valid_spell: &valid,
            rules: &self.rules,
        };
        let lists = build_lists(&input, &list, parent.as_ref());
        let by_type = assign_spells_to_types(&lists.spells);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.spell_settings = settings;
            b.spell_ai.by_type = if lists.has_spells() {
                by_type
            } else {
                SpellsByType::new()
            };
            b.spell_ai.lists = Some(lists);
        }
        true
    }

    /// `Bot::CheckDataBucket` (bot.cpp:8249): the bucket `name` of the bot, else of its owner, compared with `value`
    /// by `comparison` (`Zone::CompareDataBucket`); false for a bucket neither has when the bot has an owner.
    pub async fn bot_check_data_bucket(
        &self,
        bot: u16,
        name: &str,
        value: &str,
        comparison: u8,
    ) -> bool {
        if name.is_empty() || value.is_empty() {
            return false;
        }
        let Some((bot_id, owner)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref().map(|b| (b.bot_id, b.owner)))
        else {
            return false;
        };
        let mut found = crate::data_bucket::bot_bucket_get(&self.db, bot_id, name).await;
        let owner_character = owner
            .and_then(|o| self.entity.clients.get(&o))
            .map(|c| c.character_id);
        if found.is_empty()
            && let Some(character_id) = owner_character
        {
            found = crate::data_bucket::run(
                &self.db,
                eq_quest_lua::DataCall::BucketGet {
                    scope: eq_quest_lua::BucketScope {
                        character_id,
                        ..Default::default()
                    },
                    key: name.to_string(),
                },
            )
            .await
            .unwrap_or_default();
            if found.is_empty() {
                return false;
            }
        }
        crate::spell_gates::compare_data_bucket(comparison, value, &found)
    }

    /// The state `AI_AddBotSpells` leaves when there is no list: empty lists (`AIBot_spells.clear()`).
    fn bot_clear_spell_lists(&mut self, bot: u16, settings: HashMap<u16, BotSpellSetting>) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.spell_settings = settings;
            b.spell_ai.lists = None;
            b.spell_ai.by_type = SpellsByType::new();
        }
    }
}
