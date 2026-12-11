//! `^defaultsettings` (zone/bot_commands/bot_default_settings.cpp): restores a bot's settings to their defaults.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::names::{
    category_id_by_short_name, category_name, spell_type_id_by_short_name, spell_type_name,
    spell_type_short_name,
};
use crate::bot::spells::settings::{Defaults, base, category};
use crate::bot::spells::types as t;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

const OPTIONS: [&str; 19] = [
    "all",
    "misc",
    "spellsettings",
    "spelltypesettings",
    "spellholds",
    "spelldelays",
    "spellminthresholds",
    "spellmaxthresholds",
    "spellresistlimits",
    "spellaggrochecks",
    "spellminmanapct",
    "spellmaxmanapct",
    "spellminhppct",
    "spellmaxhppct",
    "spellidlepriority",
    "spellengagedpriority",
    "spellpursuepriority",
    "spelltargetcounts",
    "spellannouncecasts",
];

impl Server {
    /// `Bot::ResetBotSpellSettings` (bot.cpp:12421)
    pub(super) async fn bot_reset_spell_settings(&mut self, bot: u16) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.spell_ai.spell_settings.keys().copied().collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        for spell_id in ids {
            self.bot_delete_spell_setting(bot, spell_id).await;
        }
        self.bot_load_spell_lists(bot).await;
        self.bot_set_base_setting(bot, base::ENFORCE_SPELL_SETTINGS, 0)
            .await;
    }

    /// `SetBotSetting(category, spell_type, default)` for the bot's class and stance
    fn bot_default_spell_type(&mut self, bot: u16, cat: u8, spell_type: u16, stance: u8) {
        let Some(class) = self.entity.npcs.get(&bot).map(|n| n.class_) else {
            return;
        };
        let value = Defaults {
            class,
            rules: &self.rules,
            in_combat_buff_held: false,
        }
        .setting(cat, spell_type, stance);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.set_type_setting(cat, spell_type, value);
        }
    }

    async fn bot_default_base(&mut self, bot: u16, stance: u8) {
        let Some(class) = self.entity.npcs.get(&bot).map(|n| n.class_) else {
            return;
        };
        for i in base::START..=base::END {
            let value = Defaults {
                class,
                rules: &self.rules,
                in_combat_buff_held: false,
            }
            .base_setting(i, stance);
            self.bot_set_base_setting(bot, i, value).await;
        }
    }

    /// `bot_command_default_settings` (bot_default_settings.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_default_settings(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_default_settings",
            &sep.a(0),
            "defaultsettings",
        ) {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Restores a bot's setting(s) to defaults.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Restores a bot's setting(s) to defaults.".into()];
            p.notes = vec!["- You can put a spell type ID or shortname after any option except [all], [misc] and [spellsettings] to restore that specifc spell type only".into()];
            p.example_format = vec![format!(
                "{arg0} [option] [optional: spelltype id/short name] [actionable]"
            )];
            p.examples_one = vec![
                "To restore delays for Clerics:".into(),
                format!("{arg0} delays byclass {}", 2),
            ];
            p.examples_two = vec![
                "To restore only Snare delays for BotA:".into(),
                format!(
                    "{arg0} delays {} byname BotA",
                    spell_type_short_name(t::SNARE)
                ),
                format!("{arg0} delays {} byname BotA", t::SNARE),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            p.options = vec!["all, misc, spellsettings, spelltypesettings, spellholds, spelldelays, spellminthresholds, spellmaxthresholds, spellresistlimits, spellaggrocheck, spellminmanapct, spellmaxmanapct, spellminhppct, spellmaxhppct, spellidlepriority, spellengagedpriority, spellpursuepriority, spelltargetcounts, spellannouncecasts".into()];
            p.options_one = vec![
                "[spellsettings] will restore ^spellsettings options".into(),
                "[spelltypesettings] restores all spell type settings".into(),
                "[all] restores all settings".into(),
            ];
            p.options_two = vec![
                "[misc] restores all miscellaneous options such as:".into(),
                "- ^showhelm, ^followd, ^stopmeleelevel, ^enforcespellsettings, ^bottoggleranged, ^petsettype, ^behindmob, ^distanceranged, ^illusionblock, ^sitincombat, ^sithppercent and ^sitmanapercent".into(),
            ];
            p.options_three = vec![
                "<br>".into(),
                "**The remaining options restore that specific type**".into(),
            ];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.send_spell_type_prompts(id, false, false).await;
            self.bot_class_race_hint(id).await;
            return;
        }
        let option_arg = sep.a(1).to_lowercase();
        let (mut all, mut misc, mut spell_settings, mut spell_type_settings) =
            (false, false, false, false);
        let mut setting_type = u16::MAX;
        let mut valid = false;
        for o in OPTIONS {
            if option_arg == o {
                match o {
                    "all" => all = true,
                    "misc" => misc = true,
                    "spellsettings" => spell_settings = true,
                    "spelltypesettings" => spell_type_settings = true,
                    _ => {
                        setting_type = category_id_by_short_name(&option_arg);
                        if setting_type == u16::MAX {
                            continue;
                        }
                    }
                }
                valid = true;
                break;
            }
        }
        if !valid {
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("{arg0} help"),
                true,
                &format!("{arg0} help"),
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Incorrect argument, use {link} for information regarding this command."),
            );
            return;
        }
        let mut ab_arg = 2;
        let spell_type_arg = sep.a(ab_arg);
        let mut spell_type = u16::MAX;
        if sep.is_number(ab_arg) {
            spell_type = to_int(&spell_type_arg) as u16;
            if !(t::START..=t::END).contains(&spell_type) {
                let link = crate::data_bucket::saylink_text(
                    &self.db,
                    &format!("{arg0} help"),
                    true,
                    &format!("{arg0} help"),
                )
                .await;
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!("You must choose a valid spell type. Use {link} for information regarding this command."),
                );
                return;
            }
            ab_arg += 1;
        } else if !spell_type_arg.is_empty() {
            let found = spell_type_id_by_short_name(&spell_type_arg);
            if found != u16::MAX {
                spell_type = found;
                ab_arg += 1;
            } else if !all && !misc && !spell_settings {
                self.bot_msg(id, chat::YELLOW, "If you are trying to specify a spell type, you must enter a valid spell type. Otherwise you can ignore this message.");
            }
        }
        let actionable = sep.a(ab_arg);
        let class_race = actionable == "byclass" || actionable == "byrace";
        let next = sep.a(ab_arg + 1);
        let (ty, sbl) = self.bot_populate_sbl(
            id,
            &actionable,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if ty == AbType::None {
            return;
        }
        let (mut first_found, mut success) = (None, 0u32);
        let mut output = String::new();
        for &bot in &sbl {
            first_found.get_or_insert(bot);
            let stance = self.entity.npcs[&bot]
                .bot
                .as_deref()
                .map_or(2, |b| b.stance);
            if all {
                self.bot_default_base(bot, stance).await;
                for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                    for x in t::START..=t::END {
                        self.bot_default_spell_type(bot, c, x, stance);
                    }
                }
                self.bot_reset_spell_settings(bot).await;
                // Bot::ClearBotBlockedBuffs
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.blocked_buffs.clear();
                }
                output = "settings were reset".into();
            } else if misc {
                self.bot_default_base(bot, stance).await;
                output = "miscellaneous settings were reset".into();
            } else if spell_settings {
                self.bot_reset_spell_settings(bot).await;
                output = "^spellsettings were reset".into();
            } else if spell_type_settings {
                if spell_type != u16::MAX {
                    for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                        self.bot_default_spell_type(bot, c, spell_type, stance);
                    }
                    output = format!("[{}] settings were reset", spell_type_name(spell_type));
                } else {
                    for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                        for x in t::START..=t::END {
                            self.bot_default_spell_type(bot, c, x, stance);
                        }
                    }
                    output = "spell type settings were reset".into();
                }
            } else if setting_type != u16::MAX {
                let cat = setting_type as u8;
                if spell_type != u16::MAX {
                    self.bot_default_spell_type(bot, cat, spell_type, stance);
                    output = format!(
                        "[{}] {} were reset",
                        spell_type_name(spell_type),
                        category_name(category_id_by_short_name(&option_arg) as u8)
                    );
                } else {
                    for x in t::START..=t::END {
                        self.bot_default_spell_type(bot, cat, x, stance);
                    }
                    output = format!(
                        "{} settings were reset for all spell types",
                        category_name(category_id_by_short_name(&option_arg) as u8)
                    );
                }
            }
            self.bot_save(bot).await;
            success += 1;
        }
        if let (1, Some(f)) = (success, first_found) {
            let name = self.bot_name_of(f);
            self.bot_msg(id, chat::GREEN, &format!("{name} says, 'My {output}.'"));
        } else {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("{success} of your bots' {output}."),
            );
        }
    }
}
