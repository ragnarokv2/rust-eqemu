//! `^spells`, `^spellsettings*`, `^spellinfo` and `^enforcespellsettings` (zone/bot_commands/bot_spell.cpp) with
//! the `Bot::*BotSpellSetting*` and `Bot::ListBotSpell*` functions they use (bot.cpp:8292-8545).

use eq_db_repos::tables::bot_spell_settings::BotSpellSettings;

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::list::BotSpellSetting;
use crate::bot::spells::settings::base;
use crate::gmcmd::Sep;
use crate::strings::{to_bool, to_int, to_unsigned_int};

/// `atobool` (common/strings_legacy.cpp:165)
fn atobool(s: &str) -> bool {
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "enable" | "enabled" | "y" => true,
        "false" | "no" | "off" | "disable" | "disabled" | "n" => false,
        _ => to_int(s) != 0,
    }
}

/// `Bot::GetHPString` (bot.cpp:8522)
fn hp_string(min_hp: i8, max_hp: i8) -> String {
    match (min_hp != 0, max_hp != 0) {
        (true, true) => format!("{min_hp}% to {max_hp}%"),
        (true, false) => format!("{min_hp}% to 100%"),
        (false, true) => format!("1% to {max_hp}%"),
        _ => "Any".to_string(),
    }
}

impl Server {
    /// `ActionableBots::AsTarget_ByBot` with its message
    fn bot_target_or_message(&mut self, id: u16) -> Option<u16> {
        let bot = self.bot_as_target(id);
        if bot.is_none() {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must target a bot that you own to use this command.",
            );
        }
        bot
    }

    /// `Bot::GetBotSpellSetting(spell_id)` (bot.cpp:8353): the bot's setting of a spell, if it has one
    fn bot_setting_of(&self, bot: u16, spell_id: u16) -> Option<BotSpellSetting> {
        self.entity
            .npcs
            .get(&bot)?
            .bot
            .as_deref()?
            .spell_ai
            .spell_settings
            .get(&spell_id)
            .copied()
    }

    /// `IsValidSpell`
    fn bot_valid_spell(&self, spell_id: u16) -> bool {
        spell_id != 0 && self.spells.get(spell_id).is_some()
    }

    fn bot_bot_id(&self, bot: u16) -> u32 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.bot_id)
    }

    /// `Bot::AddBotSpellSetting` (bot.cpp:8300)
    pub(super) async fn bot_add_spell_setting(
        &mut self,
        bot: u16,
        spell_id: u16,
        bs: BotSpellSetting,
    ) -> bool {
        if !self.bot_valid_spell(spell_id) || self.bot_setting_of(bot, spell_id).is_some() {
            return false;
        }
        let row = BotSpellSettings {
            bot_id: self.bot_bot_id(bot) as i32,
            spell_id: spell_id as i16,
            priority: bs.priority,
            min_hp: bs.min_hp,
            max_hp: bs.max_hp,
            is_enabled: u8::from(bs.is_enabled),
            ..Default::default()
        };
        let Ok(mut c) = self.db.conn().await else {
            return false;
        };
        let ok = self
            .db
            .repo::<BotSpellSettings>()
            .insert_one(&mut c, row)
            .await
            .is_ok_and(|r| r.id != 0);
        drop(c);
        if ok {
            self.bot_load_spell_settings_only(bot).await;
        }
        ok
    }

    /// `Bot::DeleteBotSpellSetting` (bot.cpp:8330)
    pub(super) async fn bot_delete_spell_setting(&mut self, bot: u16, spell_id: u16) -> bool {
        if !self.bot_valid_spell(spell_id) || self.bot_setting_of(bot, spell_id).is_none() {
            return false;
        }
        let bot_id = self.bot_bot_id(bot);
        if let Ok(mut c) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<BotSpellSettings>()
                    .delete_where(
                        &mut c,
                        &format!("bot_id = {bot_id} AND spell_id = {spell_id}"),
                    )
                    .await,
                "bot spell setting delete",
            );
        }
        self.bot_load_spell_settings_only(bot).await;
        true
    }

    /// `Bot::UpdateBotSpellSetting` (bot.cpp:8494), `BotSpellSettingsRepository::UpdateSpellSetting`
    async fn bot_update_spell_setting(
        &mut self,
        bot: u16,
        spell_id: u16,
        bs: BotSpellSetting,
    ) -> bool {
        if !self.bot_valid_spell(spell_id) || self.bot_setting_of(bot, spell_id).is_none() {
            return false;
        }
        let bot_id = self.bot_bot_id(bot);
        let table = self.db.t("bot_spell_settings");
        let sql = format!(
            "UPDATE `{table}` SET `priority` = {}, `min_hp` = {}, `max_hp` = {}, `is_enabled` = {} WHERE `bot_id` = {bot_id} AND `spell_id` = {spell_id}",
            bs.priority,
            bs.min_hp,
            bs.max_hp,
            u8::from(bs.is_enabled)
        );
        if self.db.raw_ok(&sql).await.is_none() {
            return false;
        }
        self.bot_load_spell_settings_only(bot).await;
        true
    }

    /// `Bot::CopyBotSpellSettings(to)` (bot.cpp:12381): the settings of `from` for the spells `to` can cast at its level
    pub(super) async fn bot_copy_spell_settings(&mut self, from: u16, to: u16) {
        self.bot_reset_spell_settings(to).await;
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&to)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.spell_settings.clear();
        }
        let from_settings: Vec<(u16, BotSpellSetting)> = self
            .entity
            .npcs
            .get(&from)
            .and_then(|n| n.bot.as_deref())
            .map(|b| {
                b.spell_ai
                    .spell_settings
                    .iter()
                    .map(|(&k, &v)| (k, v))
                    .collect()
            })
            .unwrap_or_default();
        let (spells_id, level) = self.entity.npcs.get(&to).map_or((0, 0), |n| {
            (n.bot.as_deref().map_or(0, |b| b.spells_id), n.level)
        });
        let enforce = self.entity.npcs[&from]
            .bot
            .as_deref()
            .is_some_and(|b| b.spell_ai.enforce);
        if !from_settings.is_empty() {
            let resist = |id: u16| {
                self.spells
                    .get(id)
                    .map(|s| i32::from(s.formula.resist_difficulty))
            };
            let list =
                crate::bot::spells::list::load_bot_spell_list(&self.db, spells_id, &resist).await;
            if let Some(list) = list {
                let mut sorted = from_settings;
                sorted.sort_by_key(|x| x.0);
                for (spell_id, bs) in sorted {
                    let fits = list.entries.iter().any(|e| {
                        e.spellid == spell_id
                            && e.spellid != 0
                            && (e.minlevel..=e.maxlevel).contains(&level)
                    });
                    if fits {
                        self.bot_add_spell_setting(to, spell_id, bs).await;
                    }
                }
            }
        }
        self.bot_load_spell_settings_only(to).await;
        self.bot_load_spell_lists(to).await;
        self.bot_set_base_setting(to, base::ENFORCE_SPELL_SETTINGS, i32::from(enforce))
            .await;
    }

    /// `Bot::LoadBotSpellSettings` (bot.cpp:8474)
    pub(crate) async fn bot_load_spell_settings_only(&mut self, bot: u16) {
        let bot_id = self.bot_bot_id(bot);
        let list = crate::bot::spells::list::load_bot_spell_settings(&self.db, bot_id).await;
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.spell_settings = list;
        }
    }

    async fn silent(&self, phrase: &str, text: &str) -> String {
        crate::data_bucket::saylink_text(&self.db, phrase, true, text).await
    }

    /// `bot_command_spell_list` (bot_spell.cpp:20), `Bot::ListBotSpells` (bot.cpp:8367)
    pub(super) async fn bot_command_spell_list(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_spell_list", &sep.a(0), "spells") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Usage: {} [Min Level] (Level is optional)", sep.a(0)),
            );
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        let min_level = if sep.is_number(1) {
            to_unsigned_int(&sep.a(1)) as u8
        } else {
            0
        };
        let name = self.bot_name_of(bot);
        let list = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| {
                let l = b.spell_ai.lists.clone().unwrap_or_default();
                let none = l.spells.is_empty() && l.enforced.is_empty();
                (
                    if b.spell_ai.enforce {
                        l.enforced
                    } else {
                        l.spells
                    },
                    none,
                )
            });
        let Some((list, none)) = list else { return };
        if none {
            self.bot_msg(id, chat::WHITE, &format!("{name} has no AI Spells."));
            return;
        }
        let (mut count, mut number) = (0, 1);
        for s in list {
            let listed = self.bot_setting_of(bot, s.spellid).is_some();
            if !listed && s.minlevel >= min_level {
                let spell_name = self.bot_spell_name(s.spellid);
                let info = self
                    .silent(&format!("^spellinfo {}", s.spellid), &spell_name)
                    .await;
                let add = self
                    .silent(
                        &format!(
                            "^spellsettingsadd {} {} {} {}",
                            s.spellid, s.priority, s.min_hp, s.max_hp
                        ),
                        "Add",
                    )
                    .await;
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!(
                        "Spell {number} | Spell: {info} (ID: {}) | Add Spell: {add}",
                        s.spellid
                    ),
                );
                count += 1;
                number += 1;
            }
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{name} has {count} AI Spell{}.",
                if count != 1 { "s" } else { "" }
            ),
        );
    }

    /// The `[Spell ID] [Priority] [Min HP] [Max HP]` of add and update: (spell id, priority, min HP, max HP)
    fn bot_four_spell_args(sep: &Sep) -> Option<(u16, i16, i8, i8)> {
        if sep.argnum < 4 || !(1..=4).all(|i| sep.is_number(i)) {
            return None;
        }
        Some((
            to_unsigned_int(&sep.a(1)) as u16,
            to_int(&sep.a(2)) as i16,
            to_int(&sep.a(3)).clamp(-1, 99) as i8,
            to_int(&sep.a(4)).clamp(-1, 100) as i8,
        ))
    }

    /// `bot_command_spell_settings_add` (bot_spell.cpp:44) and `_update` (:432)
    pub(super) async fn bot_command_spell_settings_add_update(
        &mut self,
        id: u16,
        sep: &Sep,
        update: bool,
    ) {
        let (func, alias) = if update {
            ("bot_command_spell_settings_update", "spellsettingsupdate")
        } else {
            ("bot_command_spell_settings_add", "spellsettingsadd")
        };
        if self.bot_alias_fail(id, func, &sep.a(0), alias) {
            return;
        }
        let usage = format!(
            "Usage: {} [Spell ID] [Priority] [Min HP] [Max HP]",
            sep.a(0)
        );
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        let Some((spell_id, priority, min_hp, max_hp)) = Self::bot_four_spell_args(sep) else {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        };
        if !self.bot_valid_spell(spell_id) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Spell ID {spell_id} is invalid or could not be found."),
            );
            return;
        }
        let name = self.bot_name_of(bot);
        let spell_name = self.bot_spell_name(spell_id);
        if !update && self.bot_setting_of(bot, spell_id).is_some() {
            let link = self
                .silent("^spellsettingsupdate", "^spellsettingsupdate")
                .await;
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{name} already has a spell setting for {spell_name} ({spell_id}), trying using {link} instead."
                ),
            );
            return;
        }
        let bs = BotSpellSetting {
            priority,
            min_hp: i16::from(min_hp),
            max_hp: i16::from(max_hp),
            // a new BotSpellSetting is enabled (bot_structs.h)
            is_enabled: true,
        };
        let ok = if update {
            self.bot_update_spell_setting(bot, spell_id, bs).await
        } else {
            self.bot_add_spell_setting(bot, spell_id, bs).await
        };
        let verb = if update { "update" } else { "add" };
        if !ok {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to {verb} spell setting for {name}."),
            );
            return;
        }
        self.bot_load_spell_lists(bot).await;
        let (done, state) = if update {
            ("updated", "Updated")
        } else {
            ("added", "Added")
        };
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Successfully {done} spell setting for {name}."),
        );
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "Spell Setting {state} | Spell: {spell_name} ({spell_id}){}",
                if update { "" } else { " " }
            ),
        );
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "Spell Setting {state} | Priority: {priority} Health: {}",
                hp_string(min_hp, max_hp)
            ),
        );
    }

    /// `bot_command_spell_settings_delete` (bot_spell.cpp:151)
    pub(super) async fn bot_command_spell_settings_delete(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_spell_settings_delete",
            &sep.a(0),
            "spellsettingsdelete",
        ) {
            return;
        }
        let usage = format!("Usage: {} [Spell ID]", sep.a(0));
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        if sep.argnum < 1 || !sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        }
        let spell_id = to_unsigned_int(&sep.a(1)) as u16;
        if !self.bot_valid_spell(spell_id) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Spell ID {spell_id} is invalid or could not be found."),
            );
            return;
        }
        let name = self.bot_name_of(bot);
        if !self.bot_delete_spell_setting(bot, spell_id).await {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to delete spell setting for {name}."),
            );
            return;
        }
        self.bot_load_spell_lists(bot).await;
        let spell_name = self.bot_spell_name(spell_id);
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Successfully deleted spell setting for {name}."),
        );
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Spell Setting Deleted | Spell: {spell_name} ({spell_id})"),
        );
    }

    /// `bot_command_spell_settings_list` (bot_spell.cpp:222), `Bot::ListBotSpellSettings` (bot.cpp:8422)
    pub(super) async fn bot_command_spell_settings_list(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_spell_settings_list",
            &sep.a(0),
            "spellsettings",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("Usage: {}", sep.a(0)));
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        let name = self.bot_name_of(bot);
        // a std::map: by spell id
        let mut list: Vec<(u16, BotSpellSetting)> = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| {
                b.spell_ai
                    .spell_settings
                    .iter()
                    .map(|(&k, &v)| (k, v))
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by_key(|x| x.0);
        if list.is_empty() {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{name} does not have any spell settings."),
            );
            return;
        }
        for (number, (spell_id, bs)) in (1..).zip(list.iter()) {
            let spell_name = self.bot_spell_name(*spell_id);
            let info = self
                .silent(&format!("^spellinfo {spell_id}"), &spell_name)
                .await;
            let toggle = self
                .silent(
                    &format!(
                        "^spellsettingstoggle {spell_id} {}",
                        if bs.is_enabled { "False" } else { "True" }
                    ),
                    if bs.is_enabled { "Enabled" } else { "Disabled" },
                )
                .await;
            let remove = self
                .silent(&format!("^spellsettingsdelete {spell_id}"), "Remove")
                .await;
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Setting {number} | Spell: {info} | State: {toggle} | {remove}"),
            );
        }
        let count = list.len();
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{name} has {count} spell setting{}.",
                if count != 1 { "s" } else { "" }
            ),
        );
    }

    /// `bot_command_spell_settings_toggle` (bot_spell.cpp:284)
    pub(super) async fn bot_command_spell_settings_toggle(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_spell_settings_toggle",
            &sep.a(0),
            "spellsettingstoggle",
        ) {
            return;
        }
        let usage = format!("Usage: {} [Spell ID] [Toggle]", sep.a(0));
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        if sep.argnum < 2 || !sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, &usage);
            return;
        }
        let spell_id = to_unsigned_int(&sep.a(1)) as u16;
        if !self.bot_valid_spell(spell_id) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Spell ID {spell_id} is invalid or could not be found."),
            );
            return;
        }
        let arg2 = sep.a(2);
        // atobool
        let toggle = if sep.is_number(2) {
            to_int(&arg2) != 0
        } else {
            atobool(&arg2)
        };
        let Some(obs) = self.bot_setting_of(bot, spell_id) else {
            return;
        };
        let name = self.bot_name_of(bot);
        let bs = BotSpellSetting {
            is_enabled: toggle,
            ..obs
        };
        let en = if toggle { "en" } else { "dis" };
        if !self.bot_update_spell_setting(bot, spell_id, bs).await {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Failed to {en}able spell for {name}."),
            );
            return;
        }
        self.bot_load_spell_lists(bot).await;
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Successfully {en}abled spell for {name}."),
        );
        let spell_name = self.bot_spell_name(spell_id);
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "Spell {}abled | Spell: {spell_name} ({spell_id})",
                if toggle { "En" } else { "Dis" }
            ),
        );
    }

    /// `bot_spell_info_dialogue_window` (bot_spell.cpp:497)
    pub(super) async fn bot_spell_info_window(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_spell_info_dialogue_window", &sep.a(0), "spellinfo") {
            return;
        }
        if sep.argnum < 1 || !sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, &format!("Usage: {} [Spell ID]", sep.a(0)));
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        let spell_id = to_unsigned_int(&sep.a(1)) as u16;
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            // spells[] has every id below SPDAT_RECORDS: a missing one is an all zero record
            self.bot_msg(id, chat::WHITE, "No Spell Information Available for this.");
            return;
        };
        let class = self.entity.npcs[&bot].class_;
        let level = self.entity.npcs[&bot].level;
        let class_level = spell
            .formula
            .classes
            .get(usize::from(class).wrapping_sub(1))
            .copied()
            .unwrap_or(0);
        if class_level > level {
            self.bot_msg(id, chat::WHITE, "This is not a usable spell by your bot.");
            return;
        }
        let table = self.db.t("db_str");
        let rows = self
            .db
            .raw(&format!(
                "SELECT value FROM `{table}` WHERE id = {} and type = 6 LIMIT 1",
                spell.extra.ints.desc_num
            ))
            .await;
        let Some(desc) = rows.first().and_then(|r| r.first()).and_then(|v| v.clone()) else {
            self.bot_msg(id, chat::WHITE, "No Spell Information Available for this.");
            return;
        };
        let desc = eq_db_repos::latin1_decode(&desc);
        let cell = |t: &str| format!("<td>{t}</td>");
        let m = format!(
            "<tr>{}{}</tr><tr>{}{}</tr>",
            cell("Spell Effect: "),
            cell(&desc),
            cell("Spell Level: "),
            cell(&class_level.to_string())
        );
        self.send_popup(
            id,
            &format!("Spell: {}", spell.name),
            &format!("<table>{m}</table>"),
        );
    }

    /// `bot_command_enforce_spell_list` (bot_spell.cpp:549), `Bot::SetBotEnforceSpellSetting` (bot.cpp:8292) through
    /// `bot_set_base_setting` (the lists are reloaded)
    pub(super) async fn bot_command_enforce_spell_list(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_enforce_spell_list",
            &sep.a(0),
            "enforcespellsettings",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Usage: {} [True|False] (Blank to toggle]", sep.a(0)),
            );
            return;
        }
        let Some(bot) = self.bot_target_or_message(id) else {
            return;
        };
        let current = self.entity.npcs[&bot]
            .bot
            .as_deref()
            .is_some_and(|b| b.spell_ai.enforce);
        let state = if sep.argnum > 0 {
            to_bool(&sep.a(1))
        } else {
            !current
        };
        self.bot_set_base_setting(bot, base::ENFORCE_SPELL_SETTINGS, i32::from(state))
            .await;
        let now = self.entity.npcs[&bot]
            .bot
            .as_deref()
            .is_some_and(|b| b.spell_ai.enforce);
        let name = self.bot_name_of(bot);
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{name}'s Spell Settings List entries are now {}.",
                if now { "enforced" } else { "optional" }
            ),
        );
    }
}
