//! `^botsurname`, `^bottitle`, `^botsuffix`, `^botreport`, `^bottogglehelm` (zone/bot_commands/bot_name.cpp,
//! bot_bot.cpp).

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::stance;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;
use crate::names::class_name;
use eq_rof2::ops::{OP_GMLastName, OP_SetTitleReply};

/// `AppearanceType::ShowHelm`
const SHOW_HELM: u16 = 43;

#[derive(Clone, Copy, PartialEq)]
enum Name {
    Surname,
    Title,
    Suffix,
}

impl Server {
    /// `Bot::BotPassiveCheck` (bot.cpp): a passive bot takes no commands; true (with the message) when it is one.
    pub(crate) fn bot_passive_check(&mut self, bot: u16) -> bool {
        let passive = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.stance == stance::PASSIVE);
        if passive
            && let Some(owner) = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .and_then(|b| b.owner)
        {
            let name = self.bot_name_of(bot);
            self.bot_msg(
                owner,
                chat::YELLOW,
                &format!(
                    "{name} says, 'I am currently set to stance {} [#{}]. I cannot do commands and my settings cannot be modified.'",
                    super::manage::stance_name(stance::PASSIVE),
                    stance::PASSIVE
                ),
            );
        }
        passive
    }

    /// The three commands of bot_name.cpp: one text
    async fn bot_set_name(&mut self, id: u16, sep: &Sep, what: Name) {
        let (word, msg) = match what {
            Name::Surname => (
                "Surname",
                "You must specify a [surname] to use this command (use _ to define spaces or -remove to clear.)",
            ),
            Name::Title => (
                "Title",
                "You must specify a [title] to use this command. (use _ to define spaces or -remove to clear.)",
            ),
            Name::Suffix => (
                "Suffix",
                "You must specify a [suffix] to use this command. (use _ to define spaces or -remove to clear.)",
            ),
        };
        let arg = sep.a(1);
        if arg.is_empty() || sep.is_number(1) {
            self.bot_msg(id, chat::WHITE, msg);
            return;
        }
        let Some(bot) = self.bot_as_target(id) else {
            self.bot_msg(
                id,
                chat::WHITE,
                "You must <target> a bot that you own to use this command",
            );
            return;
        };
        if arg.len() > 31 {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{word} must be 31 characters or less."),
            );
            return;
        }
        let text = if arg == "-remove" {
            String::new()
        } else {
            arg.replace('_', " ")
        };
        let is_suffix = what == Name::Suffix;
        let name = self.entity.npcs[&bot].name.clone();
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            if what == Name::Surname {
                n.lastname = text.as_bytes().to_vec();
            }
            if let Some(b) = n.bot.as_deref_mut() {
                match what {
                    Name::Surname => b.surname = text.clone(),
                    Name::Title => b.title = text.clone(),
                    Name::Suffix => b.suffix = text.clone(),
                }
            }
        }
        // `if (spawned)`: the bot is in the zone, so the clients are told
        if what == Name::Surname {
            // GMLastName_Struct {name[64], gmname[64], lastname[64], unknown[4] u16}
            let mut p = vec![0u8; 200];
            let n = name.len().min(63);
            p[0..n].copy_from_slice(&name[..n]);
            p[64..64 + n].copy_from_slice(&name[..n]);
            let b = text.as_bytes();
            let n = b.len().min(63);
            p[128..128 + n].copy_from_slice(&b[..n]);
            for i in 0..4 {
                p[192 + i * 2] = 1;
            }
            self.entity
                .queue_clients(Some(bot), true, OP_GMLastName, &p);
        } else {
            // SetTitleReply_Struct {is_suffix, title[32], entity_id}
            let mut p = vec![0u8; 40];
            p[0..4].copy_from_slice(&u32::from(is_suffix).to_le_bytes());
            let b = text.as_bytes();
            let n = b.len().min(31);
            p[4..4 + n].copy_from_slice(&b[..n]);
            p[36..40].copy_from_slice(&u32::from(bot).to_le_bytes());
            self.entity
                .queue_clients(Some(bot), false, OP_SetTitleReply, &p);
        }
        // BotDatabase::SaveBot
        if self.bot_save(bot).await {
            self.bot_msg(id, chat::WHITE, &format!("Bot {word} Saved."));
        }
    }

    /// `bot_command_surname` (bot_name.cpp:20)
    pub(crate) async fn bot_command_surname(&mut self, id: u16, sep: &Sep) {
        self.bot_set_name(id, sep, Name::Surname).await;
    }

    /// `bot_command_title` (bot_name.cpp:46)
    pub(crate) async fn bot_command_title(&mut self, id: u16, sep: &Sep) {
        self.bot_set_name(id, sep, Name::Title).await;
    }

    /// `bot_command_suffix` (bot_name.cpp:72)
    pub(crate) async fn bot_command_suffix(&mut self, id: u16, sep: &Sep) {
        self.bot_set_name(id, sep, Name::Suffix).await;
    }

    /// `bot_command_report` (bot_bot.cpp:872)
    pub(crate) fn bot_command_report(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_report", &sep.a(0), "botreport") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))", sep.a(0)));
            return;
        }
        let a = sep.a(1);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(2);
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
        for &b in &sbl {
            let n = &self.entity.npcs[&b];
            let ratio = |cur: i64, max: i64| {
                if max == 0 {
                    0.0
                } else {
                    cur as f32 / max as f32 * 100.0
                }
            };
            let mut text = format!(
                "{} {} reports: {:3.1}% health",
                class_name(n.class_),
                self.bot_name_of(b),
                ratio(n.current_hp, n.max_hp)
            );
            // IsNonSpellFighterClass: Warrior, Monk, Bard, Rogue, Berserker
            if !matches!(n.class_, 1 | 7 | 8 | 9 | 16) {
                text.push_str(&format!(": {:3.1}% mana", ratio(n.mana, n.max_mana)));
            }
            self.bot_msg(id, chat::WHITE, &text);
        }
    }

    /// `bot_command_toggle_ranged` (bot_bot.cpp:1511)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_toggle_ranged(&mut self, id: u16, sep: &Sep) {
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
        let mut current = false;
        let mut value = 0;
        if sep.is_number(1) {
            value = to_int(&arg1);
            ab_arg += 1;
            if !(0..=1).contains(&value) {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must enter either 0 for disabled or 1 for enabled.",
                );
                return;
            }
        } else if arg1 == "current" {
            ab_arg += 1;
            current = true;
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
        let a = sep.a(ab_arg);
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
        let ranged_of = |s: &Self, b: u16| {
            s.entity
                .npcs
                .get(&b)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.base_settings.ranged)
        };
        let (mut first, mut ok) = (None, 0);
        for &b in &sbl {
            if self.bot_passive_check(b) {
                continue;
            }
            let name = self.bot_name_of(b);
            if current {
                let text = format!(
                    "{name} says, 'I {} currently ranged.'",
                    if ranged_of(self, b) {
                        "am"
                    } else {
                        "am no longer"
                    }
                );
                self.bot_msg(id, chat::GREEN, &text);
                continue;
            }
            if self.bot_ranged_value(b) < self.rules.i("Combat:MinRangedAttackDist") as f32 {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!("{name} does not have proper weapons or ammo to be at range."),
                );
                continue;
            }
            first.get_or_insert(b);
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.base_settings.ranged = value != 0;
            }
            self.bot_change_ranged_weapons(b, value != 0);
            ok += 1;
        }
        if current {
            return;
        }
        let text = match first {
            Some(f) if ok == 1 => format!(
                "{} says, 'I {} ranged.'",
                self.bot_name_of(f),
                if ranged_of(self, f) {
                    "am now"
                } else {
                    "am no longer"
                }
            ),
            _ => format!(
                "{ok} of your bots {} ranged.",
                if value != 0 {
                    "are now"
                } else {
                    "are no longer"
                }
            ),
        };
        self.bot_msg(id, chat::GREEN, &text);
    }

    /// `bot_command_toggle_helm` (bot_bot.cpp:1674)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_toggle_helm(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_toggle_helm", &sep.a(0), "bottogglehelm") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Toggles whether or not bots will show their helm.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Toggles whether or not bots will show their helm.".into()];
            p.example_format = vec![format!("{arg0} [value] [actionable]")];
            p.examples_one = vec![
                "To set BotA to show their helm:".into(),
                format!("{arg0} 1 byname BotA"),
            ];
            p.examples_two = vec![
                "To set all bots to show their helm:".into(),
                format!("{arg0} 1 spawned"),
            ];
            p.examples_three = vec![
                "To check the toggle helm status of all bots:".into(),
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
        let mut current = false;
        let mut value = 0;
        if sep.is_number(1) {
            value = to_int(&arg1);
            ab_arg += 1;
            if !(0..=1).contains(&value) {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must enter either 0 for disabled or 1 for enabled.",
                );
                return;
            }
        } else if arg1 == "current" {
            ab_arg += 1;
            current = true;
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
        let a = sep.a(ab_arg);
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
        let (mut first, mut ok) = (None, 0);
        for &b in &sbl {
            if self.bot_passive_check(b) {
                continue;
            }
            first.get_or_insert(b);
            let name = self.bot_name_of(b);
            if current {
                let shows = self.entity.npcs[&b]
                    .bot
                    .as_deref()
                    .is_some_and(|s| s.show_helm);
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{name} says, 'I {} show my helm.'",
                        if shows { "will" } else { "will not" }
                    ),
                );
            } else {
                if let Some(s) = self
                    .entity
                    .npcs
                    .get_mut(&b)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    s.show_helm = value != 0;
                }
                // OP_SpawnAppearance ShowHelm to every client in range
                self.send_appearance(b, SHOW_HELM, value as u32, false);
                ok += 1;
            }
        }
        if current {
            return;
        }
        if ok == 1
            && let Some(f) = first
        {
            let name = self.bot_name_of(f);
            let shows = self.entity.npcs[&f]
                .bot
                .as_deref()
                .is_some_and(|s| s.show_helm);
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{name} says, 'I {} show my helm.'",
                    if shows { "will now" } else { "will no longer" }
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{ok} of your bots {} show their helm.",
                    if value != 0 {
                        "will now"
                    } else {
                        "will no longer"
                    }
                ),
            );
        }
    }
}

impl Server {
    /// `bot_command_follow_distance` (bot_bot.cpp:455): the distance is kept squared, as `Mob::follow_distance`.
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_follow_distance(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_follow_distance",
            &sep.a(0),
            "botfollowdistance",
        ) {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Sets or resets the follow distance of the selected bots.",
            );
            return;
        }
        let arg0 = sep.a(0);
        let max = self.rules.i("Bots:MaxFollowDistance");
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Sets or resets the follow distance of the selected bots.".into()];
            p.notes = vec![
                format!("[Default]: {}", self.rules.i("Bots:DefaultFollowDistance")),
                format!("- You must use a value between 1 and {max}."),
            ];
            p.example_format = vec![format!("{arg0} [reset]/[set [value]] [actionable]")];
            p.examples_one = vec![
                "To set all bots to follow at a distance of 25:".into(),
                format!("{arg0} set 25 spawned"),
            ];
            p.examples_two = vec![
                "To check the curret following distance of all bots:".into(),
                format!("{arg0} current spawned"),
            ];
            p.examples_three = vec![
                "To reset the following distance of all Wizards:".into(),
                format!("{arg0} reset byclass 12"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            return;
        }
        let mut bfd = self.rules.i("Bots:DefaultFollowDistance") as u32;
        let mut current = false;
        let mut ab_arg = 2;
        let arg1 = sep.a(1);
        if arg1 == "set" {
            let bad = format!("You must enter a value between 1 and {max}.");
            if !sep.is_number(2) {
                self.bot_msg(id, chat::YELLOW, &bad);
                return;
            }
            bfd = to_int(&sep.a(2)) as u32;
            if (bfd as i32) < 1 || bfd as i32 > max {
                self.bot_msg(id, chat::YELLOW, &bad);
                return;
            }
            ab_arg += 1;
        } else if arg1 == "current" {
            current = true;
        } else if arg1 != "reset" {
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
        let a = sep.a(ab_arg);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE2,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        let mut count = 0;
        for &b in &sbl {
            let follow = self
                .entity
                .npcs
                .get(&b)
                .map(|n| n.follow_id)
                .and_then(|f| self.mob_name_of(f));
            if current {
                let n = &self.entity.npcs[&b];
                let name = self.bot_name_of(b);
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{name} says, 'I am currently following {} at a distance of {}.'",
                        follow.as_deref().unwrap_or("no one"),
                        f64::from(n.follow_distance).sqrt()
                    ),
                );
            } else {
                if let Some(n) = self.entity.npcs.get_mut(&b) {
                    n.follow_distance = bfd.wrapping_mul(bfd) as i32;
                    if let Some(s) = n.bot.as_deref_mut() {
                        s.base_settings.follow_distance_squared = bfd.wrapping_mul(bfd);
                    }
                }
                count += 1;
            }
        }
        if current {
            return;
        }
        if count == 1 {
            let first = sbl[0];
            let follow = self
                .entity
                .npcs
                .get(&first)
                .map(|n| n.follow_id)
                .and_then(|f| self.mob_name_of(f));
            let name = self.bot_name_of(first);
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{name} says, 'Following {} at a distance of {bfd}.'",
                    follow.as_deref().unwrap_or("you")
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("{count} of your bots are now following at a distance of {bfd}."),
            );
        }
    }

    /// The name of a client or NPC mob (the follow target)
    fn mob_name_of(&self, id: u16) -> Option<String> {
        self.entity
            .clients
            .get(&id)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .map(|n| eq_db_repos::latin1_decode(&n.name))
            })
    }
}

impl Server {
    /// `bot_command_stop_melee_level` (bot_bot.cpp:1304), on `BotState::base_settings`.
    pub(crate) async fn bot_command_stop_melee_level(&mut self, id: u16, sep: &Sep) {
        use crate::bot::spells::settings::{Defaults, base};
        if self.bot_alias_fail(
            id,
            "bot_command_stop_melee_level",
            &sep.a(0),
            "botstopmeleelevel",
        ) {
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {arg0} [current | reset | sync | value: 0-255] ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | mmr | byclass | byrace | spawned] ([actionable_name]))"));
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Use [reset] to set stop melee level to server rule",
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Use [sync] to set stop melee level to current bot level",
            );
            return;
        }
        let arg1 = sep.a(1);
        // `uint8 sml`: the rule, narrowed
        let mut sml = self.rules.i("Bots:CasterStopMeleeLevel") as u8;
        let (mut sync, mut reset, mut current) = (false, false, false);
        let ab_arg;
        if sep.is_number(1) {
            ab_arg = 2;
            // Strings::ToInt into the uint8: `sml <= 0 || sml > 255` only refuses 0 (and 256, which wraps to 0)
            sml = to_int(&arg1) as u8;
            if sml == 0 {
                self.bot_msg(id, chat::WHITE, "You must provide a value between 0-255.");
                return;
            }
        } else if arg1.eq_ignore_ascii_case("sync") {
            ab_arg = 2;
            sync = true;
        } else if arg1 == "current" {
            ab_arg = 2;
            current = true;
        } else if arg1.eq_ignore_ascii_case("reset") {
            ab_arg = 2;
            reset = true;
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
        let a = sep.a(ab_arg);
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
        let (mut first, mut ok) = (None, 0);
        for &b in &sbl {
            if self.bot_passive_check(b) {
                continue;
            }
            first.get_or_insert(b);
            if sync {
                sml = self.entity.npcs[&b].level;
            }
            if reset {
                let (class, stance) = {
                    let n = &self.entity.npcs[&b];
                    (n.class_, n.bot.as_deref().map_or(0, |s| s.stance))
                };
                let d = Defaults {
                    class,
                    rules: &self.rules,
                    in_combat_buff_held: false,
                };
                sml = d.base_setting(base::STOP_MELEE_LEVEL, stance) as u8;
            }
            let name = self.bot_name_of(b);
            if current {
                let cur = self.entity.npcs[&b]
                    .bot
                    .as_deref()
                    .map_or(0, |s| s.base_settings.stop_melee_level);
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("{name} says, 'My current stop melee level is {cur}.'"),
                );
                continue;
            }
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.base_settings.stop_melee_level = sml;
            }
            ok += 1;
        }
        if current {
            return;
        }
        let word = if reset { "reset" } else { "set" };
        if ok == 1
            && let Some(f) = first
        {
            let name = self.bot_name_of(f);
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{name} says, 'My stop melee level was {word} to {sml}.'"),
            );
        } else {
            let tail = if reset {
                ".".to_string()
            } else {
                format!(" level to {sml}.")
            };
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("{ok} of your bots {word} their stop melee{tail}'"),
            );
        }
    }
}

impl Server {
    /// `bot_command_update` (bot_bot.cpp:1888): the spawned bots that are not fighting and not at the owner's level
    /// take the owner's level (`Bot::CalcBotStats`, level.rs), and clients are told (`AppearanceType::WhoLevel`).
    pub(crate) fn bot_command_update(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_update", &sep.a(0), "botupdate") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {}", sep.a(0)));
            return;
        }
        let sbl = self.spawned_bots_of(id);
        if sbl.is_empty() {
            self.bot_msg(id, chat::WHITE, "You currently have no spawned bots");
            return;
        }
        let level = self.entity.clients[&id].level;
        let mut count = 0;
        for &b in &sbl {
            let n = &self.entity.npcs[&b];
            if n.is_engaged() || n.level == level {
                continue;
            }
            // CalcBotStats(c->GetBotOption(booStatsUpdate)): the level of the owner, CalcBonuses and the text
            let cid = self.entity.clients[&id].character_id;
            let text = self
                .bot_commands
                .owner_opts
                .get(&(cid, 1))
                .copied()
                .unwrap_or(false);
            self.bot_calc_bot_stats(b, text);
            // SendAppearancePacket(WhoLevel, GetLevel(), true, true)
            let now = self.entity.npcs[&b].level;
            self.send_appearance(b, 1, u32::from(now), false);
            count += 1;
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Updated {count} of your {} spawned bots", sbl.len()),
        );
    }
}
