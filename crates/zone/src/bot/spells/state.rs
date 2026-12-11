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
use super::names;
use super::settings::{Defaults, SpellSettings, base, category};
use crate::Server;
use crate::bot::stance;
use crate::db::Db;

/// The spell AI data of a `Bot`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BotSpellAi {
    /// `Bot::_commandedSpell` (`IsCommandedSpell`): set while a `^cast` command casts
    pub commanded_spell: bool,
    /// `Bot::_pullingSpell` (`IsPullingSpell`)
    pub pulling_spell: bool,
    /// `casting_spell_AIindex`: the entry of `AIBot_spells` the AI is casting (None: `AIBot_spells.size()`)
    pub casting_index: Option<usize>,
    /// `AIautocastspell_timer`: when it fires (ms), whether it runs, and `GetSetAtTrigger` (500, 1000 without spells)
    pub autocast_at: u32,
    pub autocast_enabled: bool,
    pub autocast_trigger: u32,
    /// `SetCastedSpellType` / `SetTempSpellType` (u16::MAX: none)
    pub casted_spell_type: u16,
    pub temp_spell_type: u16,
    /// `Bot::_hasLoS` (`HasLoS`): set by the AI loop from its line of sight to the target
    pub has_los: bool,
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
    /// `bot_timers`
    pub timers: super::timers::BotTimers,
    /// `m_bot_spell_settings[type].recast_timer`: the time (ms) each spell type may be cast again
    pub type_recast_ready: Vec<u32>,
    /// `m_bot_spell_settings[type].ai_delay`: the time (ms) the AI may try the type again
    pub type_ai_ready: Vec<u32>,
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

    /// `Bot::SetSpellTypeRecastTimer` (bot.h:635): the type may be cast again `ms` from `now`.
    pub fn set_spell_type_recast_timer(&mut self, spell_type: u16, ms: u32, now: u32) {
        set_ready(
            &mut self.type_recast_ready,
            spell_type,
            now.wrapping_add(ms),
        );
    }

    /// `Bot::SpellTypeRecastCheck` (bot.h:634): no time left on the type's recast timer.
    pub fn spell_type_recast_check(&self, spell_type: u16, now: u32) -> bool {
        self.type_recast_ready
            .get(usize::from(spell_type))
            .is_none_or(|&ready| ready <= now)
    }

    /// `Bot::SetSpellTypeAITimer` (bot.h:637)
    pub fn set_spell_type_ai_timer(&mut self, spell_type: u16, ms: u32, now: u32) {
        set_ready(&mut self.type_ai_ready, spell_type, now.wrapping_add(ms));
    }

    /// `Bot::SpellTypeAIDelayCheck` (bot.h:636)
    pub fn spell_type_ai_delay_check(&self, spell_type: u16, now: u32) -> bool {
        self.type_ai_ready
            .get(usize::from(spell_type))
            .is_none_or(|&ready| ready <= now)
    }

    /// `AIautocastspell_timer->Start(ms, false)`
    pub fn start_autocast(&mut self, ms: u32, now: u32) {
        self.autocast_at = now.wrapping_add(ms);
        self.autocast_enabled = true;
    }

    /// `AIautocastspell_timer->Check(false)`: enabled and due.
    pub fn autocast_due(&self, now: u32) -> bool {
        self.autocast_enabled && now.wrapping_sub(self.autocast_at) < u32::MAX / 2
    }

    /// `Bot::AI_Bot_Event_SpellCastFinished` (botspellsai.cpp:2679) for the AI's own cast (gem slot 2): the list
    /// entry's recast and the autocast timer.
    pub fn event_cast_finished(
        &mut self,
        ok: bool,
        spell_recovery: u32,
        spell_recast: u32,
        now: u32,
    ) {
        let index = self.casting_index.take();
        let Some(lists) = self.lists.as_mut() else {
            return;
        };
        if !ok {
            let fail = lists.spell_var.fail_recast;
            self.start_autocast(fail, now);
            return;
        }
        if let Some(s) = index.and_then(|i| lists.spells.get_mut(i)) {
            if s.recast_delay >= 0 {
                if s.recast_delay < 10000 {
                    s.time_cancast = now.wrapping_add(s.recast_delay as u32 * 1000);
                }
            } else {
                s.time_cancast = now.wrapping_add(spell_recast);
            }
        }
        let recovery = spell_recovery.max(self.autocast_trigger);
        self.start_autocast(recovery, now);
    }

    /// `Bot::SetBotSetting(category, type, value)` for the spell type categories.
    pub fn set_type_setting(&mut self, category: u8, spell_type: u16, value: i32) -> bool {
        self.type_settings
            .get_mut(usize::from(spell_type))
            .is_some_and(|s| s.set(category, value))
    }
}

impl crate::bot::BotState {
    /// `Bot::GetBotBaseSetting` (bot.cpp:10468): any base setting by id.
    pub fn get_base_setting(&self, setting: u16) -> i32 {
        match setting {
            base::SHOW_HELM => i32::from(self.show_helm),
            base::ENFORCE_SPELL_SETTINGS => i32::from(self.spell_ai.enforce),
            _ => self.base_settings.get(setting).unwrap_or(1),
        }
    }

    /// `Bot::SetBotBaseSetting` (bot.cpp:10422): the value is stored (an enforce change needs the Server to reload the
    /// spell lists: `Server::bot_set_base_setting`).
    pub fn set_base_setting(
        &mut self,
        setting: u16,
        value: i32,
        rules: &crate::rules::Rules,
    ) -> bool {
        match setting {
            base::SHOW_HELM => self.show_helm = value != 0,
            base::ENFORCE_SPELL_SETTINGS => self.spell_ai.enforce = value != 0,
            _ => return self.base_settings.set(setting, value, rules),
        }
        true
    }

    /// `Bot::SetBotSetting(category, setting, value)` (bot.cpp:10369) for any category.
    pub fn set_setting(
        &mut self,
        category: u8,
        setting: u16,
        value: i32,
        rules: &crate::rules::Rules,
    ) -> bool {
        if category == category::BASE_SETTING {
            self.set_base_setting(setting, value, rules)
        } else {
            self.spell_ai.set_type_setting(category, setting, value)
        }
    }

    /// `Bot::GetSetting(category, setting)` (bot.cpp:10741); 0 for an unknown category or spell type.
    pub fn get_setting(&self, category: u8, setting: u16) -> i32 {
        if category == category::BASE_SETTING {
            return self.get_base_setting(setting);
        }
        self.spell_ai
            .type_setting(setting)
            .and_then(|s| s.get(category))
            .unwrap_or(0)
    }

    /// The rows of `bot_settings` for the bot's stance applied (`BotDatabase::LoadBotSettings`).
    pub fn apply_settings_rows(&mut self, rows: &[BotSettings], rules: &crate::rules::Rules) {
        for e in rows {
            self.set_setting(e.setting_type, e.setting_id, e.value, rules);
        }
    }

    /// The rows `BotDatabase::SaveBotSettings` writes (bot_database.cpp:2319): every setting that differs from its
    /// default for the bot's class and stance.
    pub fn settings_rows(&self, class: u8, rules: &crate::rules::Rules) -> Vec<BotSettings> {
        let defaults = Defaults {
            class,
            rules,
            in_combat_buff_held: self
                .spell_ai
                .type_setting(super::types::IN_COMBAT_BUFF)
                .is_some_and(|s| s.hold),
        };
        let mut rows = Vec::new();
        for i in base::START..=base::END {
            let value = self.get_base_setting(i);
            if value != defaults.base_setting(i, self.stance) {
                rows.push(BotSettings {
                    character_id: 0,
                    bot_id: self.bot_id,
                    stance: self.stance,
                    setting_id: i,
                    setting_type: category::BASE_SETTING,
                    value,
                    category_name: names::category_short_name(category::BASE_SETTING).to_string(),
                    setting_name: names::base_setting_name(i).to_string(),
                });
            }
        }
        for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
            for x in super::types::START..=super::types::END {
                let value = self.get_setting(c, x);
                if value != defaults.setting(c, x, self.stance) {
                    rows.push(BotSettings {
                        character_id: 0,
                        bot_id: self.bot_id,
                        stance: self.stance,
                        setting_id: x,
                        setting_type: c,
                        value,
                        category_name: names::category_short_name(c).to_string(),
                        setting_name: names::spell_type_name(x).to_string(),
                    });
                }
            }
        }
        rows
    }
}

fn set_ready(v: &mut Vec<u32>, spell_type: u16, at: u32) {
    let i = usize::from(spell_type);
    if v.len() <= i {
        v.resize(i + 1, 0);
    }
    v[i] = at;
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
    /// `Bot::CanUseBotSpell` (botspellsai.cpp:2723): the first entry of the bot's list for the spell decides, by the
    /// level of the bot; an invalid spell met on the way (before that entry) says no.
    pub fn bot_can_use_bot_spell(&self, bot: u16, spell_id: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(list) = n.bot.as_deref().and_then(|b| b.spell_ai.lists.as_ref()) else {
            return false;
        };
        for s in &list.spells {
            if !self.spells.is_valid(u32::from(s.spellid)) {
                return false;
            }
            if s.spellid != spell_id {
                continue;
            }
            return s.minlevel <= n.level;
        }
        false
    }

    /// `Bot::HasBotSpellEntry` for a script (`Lua_Bot::HasBotSpellEntry`, which cannot wait for the database): the
    /// entries of the list as `AI_AddBotSpells` read it, false before the bot has loaded one.
    // shortcut: the list is read when the bot's spells load, not again at each call; a change of the table in between
    // shows at the next load
    pub fn bot_has_bot_spell_entry(&self, bot: u16, spell_id: u16) -> bool {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.lists.as_ref())
            .is_some_and(|l| l.entry_ids.contains(&spell_id))
    }

    /// `Bot::HasBotSpellEntry` (botspellsai.cpp:2706): the bot's own spell list (not its parent's) has an entry for the
    /// spell, whatever the entry's levels.
    pub async fn bot_has_spell_entry(&self, bot: u16, spell_id: u16) -> bool {
        let Some(spells_id) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.spells_id)
        else {
            return false;
        };
        let resist = |id: u16| {
            self.spells
                .get(id)
                .map(|s| i32::from(s.formula.resist_difficulty))
        };
        load_bot_spell_list(&self.db, spells_id, &resist)
            .await
            .is_some_and(|l| super::list::is_spell_in_bot_list(&l, spell_id))
    }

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
        let rows = load_settings_rows(&self.db, bot_id, stance_id).await;
        // Bot::Bot: LoadTimers (kept while the timers table has rows)
        let loaded_timers =
            super::timers::load_timers(&self.db, bot_id, crate::timer::current_time()).await;
        let defaults = Defaults {
            class,
            rules: &self.rules,
            in_combat_buff_held: false,
        };
        let type_settings = defaults.spell_settings(stance_id);
        let rules = self.rules.clone();
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            // LoadDefaultBotSettings: the base settings (Show helm and the enforce flag live on the BotState), then the
            // spell types; then the saved rows
            for i in base::START..=base::END {
                let v = Defaults {
                    class,
                    rules: &rules,
                    in_combat_buff_held: false,
                }
                .base_setting(i, stance_id);
                b.set_base_setting(i, v, &rules);
            }
            let keep = b.spell_ai.lists.take();
            let mut timers = std::mem::take(&mut b.spell_ai.timers);
            if !loaded_timers.is_empty() {
                timers = super::timers::BotTimers(loaded_timers);
            }
            let enforce = b.spell_ai.enforce;
            b.spell_ai = BotSpellAi {
                type_settings,
                enforce,
                timers,
                ..Default::default()
            };
            b.spell_ai.lists = keep;
            b.apply_settings_rows(&rows, &rules);
        }
    }

    /// `Bot::SetBotBaseSetting`'s whole effect: the value, and for `EnforceSpellSettings` the reload of the spell lists
    /// (`SetBotEnforceSpellSetting`: `LoadBotSpellSettings` and `AI_AddBotSpells`).
    pub async fn bot_set_base_setting(&mut self, bot: u16, setting: u16, value: i32) -> bool {
        let rules = self.rules.clone();
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return false;
        };
        if !b.set_base_setting(setting, value, &rules) {
            return false;
        }
        if setting == base::ENFORCE_SPELL_SETTINGS {
            self.bot_load_spell_lists(bot).await;
        }
        true
    }

    /// `BotDatabase::SaveBotSettings` for a bot (bot_database.cpp:2319): the rows of the bot and stance are deleted and
    /// the settings that differ from their defaults written; nothing for the passive stance.
    pub async fn bot_save_settings(&mut self, bot: u16) -> bool {
        let Some((bot_id, stance_id, rows)) = self.entity.npcs.get(&bot).and_then(|n| {
            n.bot
                .as_deref()
                .map(|b| (b.bot_id, b.stance, b.settings_rows(n.class_, &self.rules)))
        }) else {
            return false;
        };
        if stance_id == stance::PASSIVE {
            return true;
        }
        let Ok(mut c) = self.db.conn().await else {
            return false;
        };
        let repo = self.db.repo::<BotSettings>();
        let _ = repo
            .delete_where(
                &mut c,
                &format!("`bot_id` = {bot_id} AND `stance` = {stance_id}"),
            )
            .await;
        if rows.is_empty() {
            return true;
        }
        repo.replace_many(&mut c, &rows).await.is_ok_and(|n| n > 0)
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
        // Bot::AI_Start: the autocast timer is 500 ms and starts after a random 0..300 with spells, else 1000 ms off
        let delay = self
            .zone
            .as_mut()
            .map_or(0, |z| z.spawns.random.int(0, 300) as u32);
        let now = crate::timer::current_time();
        // AI_AddBotSpells: AddProcToWeapon, AddRangedProc (+100) and AddDefensiveProc (+100) for a valid spell
        let procs = innate_procs(&lists.procs, &|id| self.spells.is_valid(id));
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            // (`Spells:NPCInnateProcOverride` makes the attack proc the innate one: the same slot here)
            n.innate_procs = procs;
        }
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
            if lists.has_spells() {
                b.spell_ai.autocast_trigger = 500;
                b.spell_ai.start_autocast(delay, now);
            } else {
                b.spell_ai.autocast_trigger = 1000;
                b.spell_ai.autocast_enabled = false;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::types as t;

    /// botspellsai.cpp:2706 and lua_bot.cpp:146: a script asks whether the bot's own list has an entry for a spell:
    /// true for an entry of any level, false for another spell and before the list is loaded; a mob that is no bot
    /// has none.
    #[tokio::test]
    async fn a_bot_has_a_spell_entry_when_its_list_names_the_spell() {
        let (mut s, bot, _npc, _owner) = crate::bot::spells::casting::tests::world().await;
        assert!(!s.bot_has_bot_spell_entry(bot, 200), "no list is loaded");
        s.entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            .unwrap()
            .spell_ai
            .lists = Some(crate::bot::spells::list::BotSpellLists {
            entry_ids: vec![200, 331],
            ..Default::default()
        });
        assert!(s.bot_has_bot_spell_entry(bot, 200));
        assert!(s.bot_has_bot_spell_entry(bot, 331));
        assert!(!s.bot_has_bot_spell_entry(bot, 201));
        assert!(!s.bot_has_bot_spell_entry(9999, 200));
        // the Lua getter asks for it through mob_get
        assert_eq!(
            s.quest_mob_get(bot, "HasBotSpellEntry", [200.0, 0.0]),
            Some(1.0)
        );
        assert_eq!(
            s.quest_mob_get(bot, "HasBotSpellEntry", [201.0, 0.0]),
            Some(0.0)
        );
    }

    fn bot(class: u8, rules: &crate::rules::Rules) -> crate::bot::BotState {
        let defaults = Defaults {
            class,
            rules,
            in_combat_buff_held: false,
        };
        let mut b = crate::bot::BotState {
            bot_id: 7,
            owner_character_id: 1,
            owner: None,
            spells_id: 3001,
            last_zone_id: 0,
            last_total_play_time: 0.0,
            start_total_play_time: 0,
            base_race: 1,
            base_gender: 0,
            surname: String::new(),
            title: String::new(),
            suffix: String::new(),
            base: Default::default(),
            base_ac: 0,
            stance: stance::BALANCED,
            show_helm: true,
            spawn_status: false,
            expansion_bitmask: 0,
            orders: Default::default(),
            spell_ai: Default::default(),
            blocked_buffs: vec![],
            base_settings: Default::default(),
            inspect_message: String::new(),
            raid: Default::default(),
            calc: Default::default(),
            worn: Default::default(),
            process: Default::default(),
        };
        for i in base::START..=base::END {
            b.set_base_setting(i, defaults.base_setting(i, b.stance), rules);
        }
        b.spell_ai.type_settings = defaults.spell_settings(b.stance);
        b
    }

    /// bot.cpp:10422, 10468: the follow distance is stored squared and read as its root; a distance over
    /// `Bots:MaxFollowDistance` is clamped; other settings narrow to their field; unknown ids read as 1.
    #[test]
    fn base_settings_are_set_and_read_as_the_cpp() {
        let rules = crate::rules::Rules::default();
        let mut b = bot(1, &rules);
        assert_eq!(
            b.get_base_setting(base::FOLLOW_DISTANCE),
            rules.i("Bots:DefaultFollowDistance")
        );
        assert!(b.set_base_setting(base::FOLLOW_DISTANCE, 50, &rules));
        assert_eq!(b.base_settings.follow_distance_squared, 2500);
        assert_eq!(b.get_base_setting(base::FOLLOW_DISTANCE), 50);
        assert!(b.set_base_setting(base::FOLLOW_DISTANCE, 100_000, &rules));
        let max = rules.i("Bots:MaxFollowDistance");
        assert_eq!(b.get_base_setting(base::FOLLOW_DISTANCE), max);
        assert!(b.set_base_setting(base::STOP_MELEE_LEVEL, 300, &rules));
        assert_eq!(
            b.get_base_setting(base::STOP_MELEE_LEVEL),
            300 % 256,
            "a uint8"
        );
        assert!(b.set_base_setting(base::ENFORCE_SPELL_SETTINGS, 1, &rules) && b.spell_ai.enforce);
        assert!(b.set_base_setting(base::SHOW_HELM, 0, &rules) && !b.show_helm);
        assert_eq!(b.get_base_setting(99), 1);
        assert!(!b.set_base_setting(99, 5, &rules));
    }

    /// bot_database.cpp:2319: only the settings that differ from their defaults are saved, with the category and
    /// setting names.
    #[test]
    fn only_changed_settings_are_saved() {
        let rules = crate::rules::Rules::default();
        let mut b = bot(1, &rules);
        assert!(
            b.settings_rows(1, &rules).is_empty(),
            "the defaults save nothing"
        );
        assert!(b.set_setting(category::SPELL_DELAY, t::NUKE, 1234, &rules));
        assert!(b.set_base_setting(base::SIT_HP_PCT, 50, &rules));
        let rows = b.settings_rows(1, &rules);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (
                rows[0].setting_type,
                rows[0].setting_id,
                rows[0].value,
                rows[0].setting_name.as_str(),
                rows[0].category_name.as_str()
            ),
            (
                category::BASE_SETTING,
                base::SIT_HP_PCT,
                50,
                "SitHPPct",
                "BaseSetting"
            )
        );
        assert_eq!(
            (
                rows[1].setting_type,
                rows[1].setting_id,
                rows[1].value,
                rows[1].setting_name.as_str(),
                rows[1].category_name.as_str()
            ),
            (category::SPELL_DELAY, t::NUKE, 1234, "Nuke", "SpellDelays")
        );
        assert_eq!(
            (rows[1].bot_id, rows[1].stance, rows[1].character_id),
            (7, stance::BALANCED, 0)
        );
        // and the rows load back
        let mut other = bot(1, &rules);
        other.apply_settings_rows(&rows, &rules);
        assert_eq!(other.get_setting(category::SPELL_DELAY, t::NUKE), 1234);
        assert_eq!(other.get_base_setting(base::SIT_HP_PCT), 50);
    }

    /// bot.h:634-637: a spell type has its own recast and AI delay timers.
    #[test]
    fn spell_types_have_recast_and_ai_timers() {
        let mut ai = BotSpellAi::default();
        assert!(ai.spell_type_recast_check(t::NUKE, 100));
        ai.set_spell_type_recast_timer(t::NUKE, 6000, 1000);
        assert!(!ai.spell_type_recast_check(t::NUKE, 5000));
        assert!(ai.spell_type_recast_check(t::NUKE, 7000));
        assert!(
            ai.spell_type_recast_check(t::DOT, 5000),
            "another type is free"
        );
        ai.set_spell_type_ai_timer(t::DOT, 500, 1000);
        assert!(
            !ai.spell_type_ai_delay_check(t::DOT, 1200)
                && ai.spell_type_ai_delay_check(t::DOT, 1500)
        );
    }
}

/// The procs `AI_AddBotSpells` puts on the bot: the attack proc, and the ranged and defensive ones with their 100 added,
/// each only for a valid spell.
pub fn innate_procs(
    p: &super::list::BotProcs,
    is_valid: &dyn Fn(u32) -> bool,
) -> crate::procs::InnateProcs {
    let valid = |id: i32| u16::try_from(id).ok().filter(|&i| is_valid(u32::from(i)));
    crate::procs::InnateProcs {
        melee: valid(p.attack_proc).map(|i| (i, p.proc_chance)),
        ranged: valid(p.range_proc).map(|i| (i, p.rproc_chance + 100)),
        defensive: valid(p.defensive_proc).map(|i| (i, p.dproc_chance + 100)),
    }
}

#[cfg(test)]
mod proc_tests {
    use super::*;

    /// botspellsai.cpp:2432-2447: only a valid spell is a proc; ranged and defensive chances have 100 added.
    #[test]
    fn the_list_procs_become_innate_procs() {
        let p = super::super::list::BotProcs {
            attack_proc: 5,
            proc_chance: 20,
            range_proc: 6,
            rproc_chance: 10,
            defensive_proc: -1,
            dproc_chance: 30,
        };
        let r = innate_procs(&p, &|id| id != 6);
        assert_eq!(
            (r.melee, r.ranged, r.defensive),
            (Some((5, 20)), None, None)
        );
        let r = innate_procs(&p, &|_| true);
        assert_eq!(r.ranged, Some((6, 110)));
    }
}
