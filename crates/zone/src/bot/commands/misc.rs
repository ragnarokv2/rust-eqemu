//! `^findaliases`, `^botsettings`, `^precombat`, `^setassistee` (zone/bot_commands/bot_find_aliases.cpp,
//! bot_bot_settings.cpp, bot_precombat.cpp, bot_set_assistee.cpp).

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::Sep;
use crate::gmcmd_rest::CommandHelp;
use crate::item_data::ItemDataExt;

impl Server {
    /// `bot_command_find_aliases` (bot_find_aliases.cpp:20)
    pub(super) fn bot_command_find_aliases(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_find_aliases", &sep.a(0), "findaliases") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: {} [alias | command]", sep.a(0)),
            );
            return;
        }
        let arg1 = sep.a(1);
        let Some((name, shown, access)) = self.bot_commands.aliases_of(&arg1) else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("No bot commands or aliases match '{arg1}'"),
            );
            return;
        };
        let Some(name) = name else {
            self.bot_msg(id, chat::WHITE, "An unknown condition has occurred...");
            return;
        };
        let admin = self.cl(id).map_or(0, |c| c.admin);
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Available bot command aliases for '{name}':"),
        );
        let mut count = 0;
        if admin >= access {
            for alias in shown {
                self.bot_msg(id, chat::WHITE, &format!("^{alias}"));
                count += 1;
            }
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{count} bot command alias{} listed.",
                if count != 1 { "es" } else { "" }
            ),
        );
    }

    /// `bot_command_bot_settings` (bot_bot_settings.cpp:20)
    pub(super) async fn bot_command_bot_settings(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_bot_settings", &sep.a(0), "botsettings") {
            return;
        }
        self.bot_send_subcommands(
            id,
            "botsettings",
            &[
                "behindmob",
                "blockedbuffs",
                "blockedpetbuffs",
                "distanceranged",
                "copysettings",
                "defaultsettings",
                "enforcespelllist",
                "follow",
                "followdistance",
                "illusionblock",
                "maxmeleerange",
                "owneroption",
                "petsettype",
                "sithppercent",
                "sitincombat",
                "sitmanapercent",
                "spellaggrochecks",
                "spellannouncecasts",
                "spelldelays",
                "spellengagedpriority",
                "spellholds",
                "spellidlepriority",
                "spellmaxhppct",
                "spellmaxmanapct",
                "spellmaxthresholds",
                "spellminhppct",
                "spellminmanapct",
                "spellminthresholds",
                "spellpursuepriority",
                "spellresistlimits",
                "spelltargetcount",
                "spelllist",
                "stance",
                "togglehelm",
                "bottoggleranged",
            ],
        )
        .await;
    }

    /// `bot_command_precombat` (bot_precombat.cpp:20)
    pub(super) fn bot_command_precombat(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_precombat", &sep.a(0), "precombat") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: {} ([set | clear])", sep.a(0)),
            );
            return;
        }
        let Some(target) = self
            .cmd_target(id)
            .filter(|&t| self.is_attack_allowed(id, t))
        else {
            self.bot_msg(
                id,
                chat::WHITE,
                "This command requires an attackable target.",
            );
            return;
        };
        if self.rules.b("Bots:BotsRequireLoS") && !self.do_los_checks(id, target) {
            self.bot_msg(
                id,
                chat::RED,
                "You must have Line of Sight to use this command.",
            );
            return;
        }
        let arg1 = sep.a(1);
        let Some(c) = self.cl(id) else { return };
        c.bot_precombat = match arg1.as_str() {
            "set" => true,
            "clear" => false,
            _ => !c.bot_precombat,
        };
        let text = format!(
            "Precombat flag is now {}.",
            if c.bot_precombat { "set" } else { "clear" }
        );
        self.bot_msg(id, chat::WHITE, &text);
    }

    /// `bot_command_set_assistee` (bot_set_assistee.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) fn bot_command_set_assistee(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_set_assistee", &sep.a(0), "setassistee") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Sets your bots to assist your target in addition to yourself.",
            );
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description =
                vec!["Sets your bots to assist your target in addition to yourself.".into()];
            p.notes = vec![
                "- Your target must be another player in your group or raid.".into(),
                "- This needs to be set on every zone/camp you do.".into(),
                "- If a Raid or Group assist is set and you do not want your bots to auto assist that person, set yourself as the assistee.".into(),
            ];
            let text = self.command_help_window(&p);
            self.send_popup(id, &sep.a(0), &format!("<table>{text}</table>"));
            return;
        }
        let assistee = self.cmd_target(id).and_then(|t| {
            let c = self.entity.clients.get(&t)?;
            self.bot_is_in_group_or_raid(id, Some(t), false).then(|| {
                (
                    c.character_id,
                    String::from_utf8_lossy(&crate::chat::clean_mob_name(&c.name)).into_owned(),
                )
            })
        });
        if let Some((cid, name)) = assistee {
            if let Some(c) = self.cl(id) {
                c.assistee = cid;
            }
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("Your bots will now assist {name}."),
            );
            return;
        }
        self.bot_msg(
            id,
            chat::YELLOW,
            "You can only set your bots to assist clients that are in your group or raid.",
        );
    }

    /// `bot_command_toggle_ranged` (bot_bot.cpp:1511)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_toggle_ranged(&mut self, id: u16, sep: &Sep) {
        use super::actionable::{AbType, abm};
        use crate::bot::spells::settings::base;
        use crate::gmcmd::to_int;
        if self.bot_alias_fail(
            id,
            "bot_command_toggle_ranged",
            &sep.a(0),
            "bottoggleranged",
        ) {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Toggles a ranged bot between melee and ranged weapon use.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description =
                vec!["Toggles a ranged bot between melee and ranged weapon use.".into()];
            p.example_format = vec![format!("{arg0} [value] [actionable]")];
            p.examples_one = vec![
                "To set BotA to use their ranged:".into(),
                format!("{arg0} 1 byname BotA"),
            ];
            // upstream assigns examples_two twice: the second replaces the first
            p.examples_two = vec![
                "To check the ranged status of all bots:".into(),
                format!("{arg0} current spawned"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.bot_class_race_hint(id).await;
            return;
        }
        let arg1 = sep.a(1);
        let mut ab_arg = 1;
        let (mut current_check, mut type_value) = (false, 0u32);
        if sep.is_number(1) {
            type_value = to_int(&arg1) as u32;
            ab_arg += 1;
            if type_value > 1 {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must enter either 0 for disabled or 1 for enabled.",
                );
                return;
            }
        } else if arg1 == "current" {
            ab_arg += 1;
            current_check = true;
        } else {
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
        let ranged_now = |s: &Self, bot: u16| {
            s.entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.get_base_setting(base::RANGED_SETTING) != 0)
        };
        let (mut success, mut first_found) = (0u32, None);
        for &bot in &sbl {
            if self.bot_passive_check(bot) {
                continue;
            }
            let name = self.bot_name_of(bot);
            if current_check {
                let am = if ranged_now(self, bot) {
                    "am"
                } else {
                    "am no longer"
                };
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!("{name} says, 'I {am} currently ranged.'"),
                );
            } else {
                if self.bot_ranged_value(bot) < self.rules.i("Combat:MinRangedAttackDist") as f32 {
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!("{name} does not have proper weapons or ammo to be at range."),
                    );
                    continue;
                }
                first_found.get_or_insert(bot);
                self.bot_set_base_setting(bot, base::RANGED_SETTING, type_value as i32)
                    .await;
                let r = ranged_now(self, bot);
                self.bot_change_ranged_weapons(bot, r);
                success += 1;
            }
        }
        if current_check {
            return;
        }
        let text = if let (1, Some(f)) = (success, first_found) {
            let name = self.bot_name_of(f);
            let am = if ranged_now(self, f) {
                "am now"
            } else {
                "am no longer"
            };
            format!("{name} says, 'I {am} ranged.'")
        } else {
            format!(
                "{success} of your bots {} ranged.",
                if type_value != 0 {
                    "are now"
                } else {
                    "are no longer"
                }
            )
        };
        self.bot_msg(id, chat::GREEN, &text);
    }
}

impl Server {
    /// `bot_command_inventory_window` (bot_inventory.cpp:338)
    pub(super) fn bot_command_inventory_window(&mut self, id: u16, sep: &Sep) {
        use super::actionable::{AbType, abm};
        if self.bot_alias_fail(
            id,
            "bot_command_inventory_window",
            &sep.a(0),
            "inventorywindow",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("Usage: {} [actionable: target]", sep.a(0)),
            );
            return;
        }
        let (ty, sbl) = self.bot_populate_sbl(id, &sep.a(1), abm::TARGET, Some(&sep.a(2)), 0);
        if ty == AbType::None {
            return;
        }
        // upstream takes sbl.front() of a list that PopulateSBL left non-empty
        let Some(&bot) = sbl.first() else {
            self.bot_msg(id, chat::WHITE, "ActionableBots returned 'nullptr'");
            return;
        };
        let title = format!("{}'s Inventory", self.bot_name_of(bot));
        let mut text = String::from("<table>");
        for slot in 0..=22i16 {
            let item = self.bot_item(bot, slot).map(|w| w.item.name());
            text += &format!(
                "<tr><td>{}</td><td>{}{}</c></td></tr>",
                crate::inventory::possessions_slot_name(slot),
                if item.is_some() {
                    "<c \"#00FF00\">"
                } else {
                    "<c \"#FFFF00\">"
                },
                item.as_deref().unwrap_or("Empty")
            );
        }
        text += "</table>";
        self.send_popup(id, &title, &text);
    }
}
