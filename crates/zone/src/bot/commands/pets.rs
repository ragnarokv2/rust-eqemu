//! `^pet`, `^petgetlost`, `^petremove`, `^petsettype` (zone/bot_commands/bot_pet.cpp).
//!
//! TODO(B7): bot pets do not exist yet, so `^petgetlost` finds no pet. TODO(B6): `^petsettype` choosing a type
//! needs the bot's pet spell list (`GetBotSpellsBySpellType(Pet)`) and `CastSpell(reclaim energy)`; a bot has to be
//! in the owner's group first (B7), which none is, so the setting branch is not reached yet.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

/// `Class::Magician`
const MAGICIAN: u8 = 13;

/// `SumWater`.. (zone/spells.h): the pet chooser ids
fn chooser_name(id: u8) -> &'static str {
    match id {
        0 => "auto",
        1 => "water",
        2 => "fire",
        3 => "air",
        4 => "earth",
        5 => "monster",
        6 => "epic",
        _ => "null",
    }
}

impl Server {
    /// `bot_command_pet` (bot_pet.cpp:20)
    pub(crate) async fn bot_command_pet(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pet", &sep.a(0), "pet") {
            return;
        }
        self.bot_send_subcommands(id, "bot pet", &["petgetlost", "petremove", "petsettype"])
            .await;
    }

    /// `bot_command_pet_get_lost` (bot_pet.cpp:34)
    pub(crate) fn bot_command_pet_get_lost(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pet_get_lost", &sep.a(0), "petgetlost") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))", sep.a(0)));
            return;
        }
        let (t, _sbl) = self.bot_populate_sbl(id, &sep.a(1), u32::MAX, Some(&sep.a(2)), 0);
        if t == AbType::None {
            return;
        }
        // TODO(B7): a bot's summoned pet is told to get lost, depopped and its saved rows deleted
        let released = 0;
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{released} of your bots released their summoned pet{}",
                if released == 1 { "" } else { "s" }
            ),
        );
    }

    /// `bot_command_pet_remove` (bot_pet.cpp:63)
    pub(crate) fn bot_command_pet_remove(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pet_remove", &sep.a(0), "petremove") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} ([actionable: target | byname] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        let (t, mut sbl) = self.bot_populate_sbl(
            id,
            &sep.a(1),
            abm::TARGET | abm::BY_NAME,
            Some(&sep.a(2)),
            0,
        );
        if t == AbType::None {
            return;
        }
        // Filter_ByClasses: Druid, Necromancer, Enchanter
        sbl.retain(|b| matches!(self.entity.npcs[b].class_, 6 | 11 | 14));
        if sbl.is_empty() {
            self.bot_msg(
                id,
                chat::WHITE,
                "You have no spawned bots capable of charming",
            );
            return;
        }
        let (mut charmed, mut summoned) = (0, 0);
        let one = sbl.len() == 1;
        for &b in &sbl {
            let charmer = self.entity.npcs[&b]
                .bot
                .as_deref()
                .is_some_and(|s| s.orders.charmer);
            if charmer {
                self.set_bot_charmer(b, false);
                if one {
                    self.bot_raid_group_say(b, "Using a summoned pet");
                }
                summoned += 1;
                continue;
            }
            // TODO(B7): the bot's summoned pet gets lost
            self.set_bot_charmer(b, true);
            if one {
                self.bot_raid_group_say(b, "Available for Charming");
            }
            charmed += 1;
        }
        if !one {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{charmed} of your bots set for charming, {summoned} of your bots set for summoned pet use"
                ),
            );
        }
    }

    fn set_bot_charmer(&mut self, bot: u16, on: bool) {
        if let Some(s) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            s.orders.charmer = on;
        }
    }

    /// `bot_command_pet_set_type` (bot_pet.cpp:104)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_pet_set_type(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pet_set_type", &sep.a(0), "petsettype") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Allows you to change the type of pet Magician bots will cast.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description =
                vec!["Allows you to change the type of pet Magician bots will cast.".into()];
            p.notes = vec![format!(
                "- Epic pets are currently {} on this server.",
                if self.rules.b("Bots:AllowMagicianEpicPet") {
                    "allowed"
                } else {
                    "not allowed"
                }
            )];
            p.example_format = vec![format!(
                "{arg0} [current | water | fire | air | earth | monster | epic] [actionable, default: target]"
            )];
            p.examples_one = vec![
                "To set all spawned bots to use Water pets:".into(),
                format!("{arg0} fire spawned"),
            ];
            p.examples_two = vec![
                "To set Magelulz to use Fire pets:".into(),
                format!("{arg0} fire byname Magelulz"),
            ];
            p.examples_three = vec![
                "To check the current pet type for all bots:".into(),
                format!("{arg0} current spawned"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.bot_class_race_hint(id).await;
            return;
        }
        let arg1 = sep.a(1);
        let mut current = false;
        let mut pet_type = 255u8;
        match arg1.as_str() {
            "auto" => pet_type = 0,
            "water" => pet_type = 1,
            "fire" => pet_type = 2,
            "air" => pet_type = 3,
            "earth" => pet_type = 4,
            "monster" => pet_type = 5,
            "epic" => {
                if !self.rules.b("Bots:AllowMagicianEpicPet") {
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        "Epic pets are currently disabled for bots.",
                    );
                    return;
                }
                pet_type = 6;
            }
            "current" => current = true,
            _ => {}
        }
        if !current && pet_type == 255 {
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("{arg0} help"),
                true,
                &format!("{arg0} help"),
            )
            .await;
            self.bot_msg(id, chat::YELLOW, &format!("You must specify a pet [type: auto | water | fire | air | earth | monster | epic]. Use {link} for information regarding this command."));
            return;
        }
        let mut a = sep.a(2);
        if a.is_empty() {
            a = "target".into();
        }
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(3);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let success = 0u32; // TODO(B6): counts the bots that took the type
        for &b in &sbl {
            if self.entity.npcs[&b].class_ != MAGICIAN || !self.mob_in_group_or_raid(b, id, false) {
                continue;
            }
            if current {
                let chooser = self.entity.npcs[&b]
                    .bot
                    .as_deref()
                    .map_or(0, |s| s.base_settings.pet_chooser_id);
                let name = self.bot_name_of(b);
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{name} says, 'I'm currently summoning {} pets.'",
                        chooser_name(chooser)
                    ),
                );
                continue;
            }
            // TODO(B6): the epic pet item check, the minimum level from the bot's pet spells, the reclaim
            // energy cast on the old pet; without the spell list no bot qualifies
            let _ = pet_type;
        }
        if current {
            return;
        }
        if success == 0 {
            self.bot_msg(id, chat::YELLOW, "No bots were selected.");
        }
        // TODO(B6): "I will now summon .. pets." / "N of your bots will now summon .. pets."
    }

    /// `Bots:SendClassRaceOnHelp`: "Use ^classracelist for information about race/class IDs."
    pub(crate) async fn bot_class_race_hint(&mut self, id: u16) {
        if self.rules.b("Bots:SendClassRaceOnHelp") {
            let link = crate::data_bucket::saylink_text(
                &self.db,
                "^classracelist",
                true,
                "^classracelist",
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Use {link} for information about race/class IDs."),
            );
        }
    }
}

impl Server {
    /// `bot_command_depart` (bot_depart.cpp:20).
    ///
    /// TODO(B6): the loop over `GetPrioritizedBotSpellsBySpellType(Teleport, tar)` (listing "I can port you to ..",
    /// casting the spell for the destination) needs the bots' spell lists, which are not on `BotState` yet; until
    /// then no bot has a port spell and the answer is the closing message.
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_depart(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_depart", &sep.a(0), "depart") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Tells bots to list their port locations or port to a specific location.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec![
                "Tells bots to list their port locations or port to a specific location.".into(),
            ];
            p.notes = vec![
                "- This will interrupt any spell currently being cast by bots told to use the command.".into(),
                "- Bots will still check to see if they have the spell in their spell list, whether the target is immune, spell is allowed and all other sanity checks for spells".into(),
            ];
            p.example_format = vec![format!(
                "{arg0} [list | zone shortname] [optional: single | group | ae] [actionable, default: spawned]"
            )];
            p.examples_one = vec![
                "To tell everyone to list their portable locations:".into(),
                format!("{arg0} list spawned"),
            ];
            p.examples_two = vec![
                "To tell all bots to port to Nexus:".into(),
                format!("{arg0} nexus spawned"),
            ];
            p.examples_three = vec![
                "To tell Druidbot to single target port to Butcher:".into(),
                format!("{arg0} butcher single byname Druidbot"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.bot_class_race_hint(id).await;
            return;
        }
        let destination = sep.a(1);
        let mut ab_arg = 2;
        if matches!(sep.a(2).as_str(), "single" | "group" | "ae") {
            ab_arg += 1;
        }
        if destination.is_empty() {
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
                &format!("Use {link} for information regarding this command."),
            );
        }
        let mut a = sep.a(ab_arg);
        if a.is_empty() {
            a = "spawned".into();
        }
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let _ = sbl; // TODO(B6): the teleport spells of each bot that passes ValidStateCheck
        let tar = self.cmd_target(id).unwrap_or(id);
        let name = self
            .entity
            .clients
            .get(&tar)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&tar)
                    .map(|n| eq_db_repos::latin1_decode(&n.name))
            })
            .unwrap_or_else(|| "you".into());
        self.bot_msg(
            id,
            chat::YELLOW,
            &format!(
                "No bots are capable of that on {name}. Be sure they are in the same group, raid or raid group if necessary."
            ),
        );
    }
}
