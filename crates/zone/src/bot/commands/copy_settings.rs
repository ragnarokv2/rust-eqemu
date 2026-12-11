//! `^copysettings` (zone/bot_commands/bot_copy_settings.cpp).
//! Upstream bug not copied: the `spellsettings` option calls `from->ResetBotSpellSettings()`, which wipes the
//! source bot's spell settings and copies nothing; it copies them with `CopyBotSpellSettings` here.

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::names::{
    category_id_by_short_name, category_name, spell_type_id_by_short_name, spell_type_name,
    spell_type_short_name,
};
use crate::bot::spells::settings::{base, category};
use crate::bot::spells::types as t;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

const OPTIONS: [&str; 21] = [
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
    "blockedbuffs",
    "blockedpetbuffs",
];

impl Server {
    fn bot_get_setting(&self, bot: u16, cat: u8, x: u16) -> i32 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.get_setting(cat, x))
    }

    fn bot_copy_type(&mut self, from: u16, to: u16, cat: u8, x: u16) {
        let v = self.bot_get_setting(from, cat, x);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&to)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.set_type_setting(cat, x, v);
        }
    }

    async fn bot_copy_base(&mut self, from: u16, to: u16) {
        for i in base::START..=base::END {
            let v = self.bot_get_setting(from, category::BASE_SETTING, i);
            self.bot_set_base_setting(to, i, v).await;
        }
    }

    /// `bot_command_copy_settings` (bot_copy_settings.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_copy_settings(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_copy_settings", &sep.a(0), "copysettings") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Copies settings from one bot to another.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Copies settings from one bot to another.".into()];
            p.notes = vec!["- You can put a spell type ID or shortname after any option except [all], [misc] and [spellsettings] to restore that specifc spell type only".into()];
            p.example_format = vec![format!(
                "{arg0} [from] [to] [option] [optional: spelltype id/short name]"
            )];
            p.examples_one = vec![
                "To copy all settings from BotA to BotB:".into(),
                format!("{arg0} BotA BotB all"),
            ];
            p.examples_two = vec![
                "To copy only Nuke spelltypesettings from BotA to BotB:".into(),
                format!(
                    "{arg0} BotA BotB spelltypesettings {}",
                    spell_type_short_name(t::NUKE)
                ),
                format!(
                    "{arg0} BotA BotB spelltypesettings {}",
                    spell_type_short_name(t::NUKE)
                ),
            ];
            p.examples_three = vec![
                "To copy only spellsettings from BotA to BotB:".into(),
                format!("{arg0} BotA BotB spellsettings"),
                format!("{arg0} BotA BotB spellsettings"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            p.options = vec!["all, misc, spellsettings, spelltypesettings, spellholds, spelldelays, spellminthresholds, spellmaxthresholds, spellresistlimits, spellaggrochecks, spellminmanapct, spellmaxmanapct, spellminhppct, spellmaxhppct, spellidlepriority, spellengagedpriority, spellpursuepriority, spelltargetcounts, spellannouncecasts, blockedbuffs, blockedpetbuffs".into()];
            p.options_one = vec![
                "[spellsettings] will copy ^spellsettings options".into(),
                "[spelltypesettings] copies all spell type settings".into(),
                "[all] copies all settings".into(),
            ];
            p.options_two = vec![
                "[misc] copies all miscellaneous options such as:".into(),
                "- ^showhelm, ^followd, ^stopmeleelevel, ^enforcespellsettings, ^bottoggleranged, ^petsettype, ^behindmob, ^distanceranged, ^illusionblock, ^sitincombat, ^sithppercent, ^sitmanapercent, ^blockedbuffs, ^blockedpetbuffs".into(),
            ];
            p.options_three = vec!["The remaining options copy that specific type".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.send_spell_type_prompts(id, false, false).await;
            self.bot_class_race_hint(id).await;
            return;
        }
        let option_arg = sep.a(3).to_lowercase();
        let (mut all, mut misc, mut spell_settings, mut spell_type_settings) =
            (false, false, false, false);
        let (mut blocked, mut blocked_pet) = (false, false);
        let mut setting_type = u16::MAX;
        let mut valid = false;
        for o in OPTIONS {
            if option_arg == o {
                match o {
                    "all" => all = true,
                    "misc" => misc = true,
                    "spellsettings" => spell_settings = true,
                    "spelltypesettings" => spell_type_settings = true,
                    "blockedbuffs" => blocked = true,
                    "blockedpetbuffs" => blocked_pet = true,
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
        let (from_name, to_name) = (sep.a(1), sep.a(2));
        // EntityList::GetBotByBotName: any spawned bot, case blind
        let from = self
            .entity
            .npcs
            .iter()
            .find(|(_, n)| n.bot.is_some() && self.bot_name_of_eq(n, &from_name))
            .map(|(&i, _)| i);
        let Some(from) = from else {
            self.bot_msg(id, chat::YELLOW, &format!("Could not find {from_name}."));
            return;
        };
        let from_owner = self.entity.npcs[&from].bot.as_deref().and_then(|b| b.owner);
        if from_owner.is_none() {
            let n = self.bot_name_of(from);
            self.bot_msg(id, chat::YELLOW, &format!("Could not find {n}'s owner."));
        }
        if self.rules.b("Bots:CopySettingsOwnBotsOnly") && from_owner != Some(id) {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You name a bot you own to use this command.",
            );
            return;
        }
        // upstream dereferences the missing owner; a bot without one is not anonymous here
        let owner_anon = from_owner
            .and_then(|o| self.entity.clients.get(&o))
            .is_some_and(|c| c.pp.anon != 0);
        if !self.rules.b("Bots:AllowCopySettingsAnon") && from_owner != Some(id) && owner_anon {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You name a bot you own to use this command.",
            );
            return;
        }
        // ActionableBots::AsNamed_ByBot: the client's spawned bots, case sensitive
        let to = self
            .spawned_bots_of(id)
            .into_iter()
            .find(|&b| self.bot_name_of(b) == to_name);
        let Some(to) = to else {
            self.bot_msg(id, chat::YELLOW, &format!("Could not find {from_name}."));
            return;
        };
        if self.entity.npcs[&to].bot.as_deref().and_then(|b| b.owner) != Some(id) {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You must name a spawned bot that you own to use this command.",
            );
            return;
        }
        if to == from {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You cannot copy to the same bot that you're copying from.",
            );
            return;
        }
        let mut ab_arg = 4;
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
            } else if !all && !misc && !spell_settings && !blocked && !blocked_pet {
                self.bot_msg(id, chat::YELLOW, "If you are trying to specify a spell type, you must enter a valid spell type. Otherwise you can ignore this message.");
            }
        }
        let _ = ab_arg;
        let mut output = String::new();
        if all {
            self.bot_copy_base(from, to).await;
            for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                for x in t::START..=t::END {
                    self.bot_copy_type(from, to, c, x);
                }
            }
            self.bot_copy_spell_settings(from, to).await;
            self.bot_copy_blocked_buffs(from, to, false);
            self.bot_copy_blocked_buffs(from, to, true);
            output = "settings were".into();
        } else if misc {
            self.bot_copy_base(from, to).await;
            output = "miscellaneous settings were".into();
        } else if spell_settings {
            // upstream bot_copy_settings.cpp:322 calls from->ResetBotSpellSettings() (data loss); not copied
            self.bot_copy_spell_settings(from, to).await;
            output = "^spellsettings were".into();
        } else if spell_type_settings {
            if spell_type != u16::MAX {
                for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                    self.bot_copy_type(from, to, c, spell_type);
                }
                output = format!("[{}] settings were", spell_type_name(spell_type));
            } else {
                for c in category::SPELL_HOLD..=category::SPELL_TYPE_ANNOUNCE_CAST {
                    for x in t::START..=t::END {
                        self.bot_copy_type(from, to, c, x);
                    }
                }
                output = "spell type settings were".into();
            }
        } else if blocked {
            self.bot_copy_blocked_buffs(from, to, false);
        } else if blocked_pet {
            self.bot_copy_blocked_buffs(from, to, true);
        } else if setting_type != u16::MAX {
            let cat = setting_type as u8;
            let name = category_name(category_id_by_short_name(&option_arg) as u8);
            if spell_type != u16::MAX {
                self.bot_copy_type(from, to, cat, spell_type);
                output = format!("[{}] {name} were", spell_type_name(spell_type));
            } else {
                for x in t::START..=t::END {
                    self.bot_copy_type(from, to, cat, x);
                }
                output = format!("{name} settings for all spell types");
            }
        }
        self.bot_save(to).await;
        let (a, b) = (self.bot_name_of(from), self.bot_name_of(to));
        self.bot_msg(id, chat::GREEN, &format!("{a}'s {output} copied to {b}."));
    }

    /// `Strings::EqualFold(bot->GetName(), name)`
    fn bot_name_of_eq(&self, n: &crate::npc::Npc, name: &str) -> bool {
        eq_db_repos::latin1_decode(&n.name).eq_ignore_ascii_case(name)
    }
}
