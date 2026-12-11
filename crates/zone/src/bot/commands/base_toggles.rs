//! The base setting commands of one value (zone/bot_commands/bot_{behind_mob,max_melee_range,illusion_block,
//! distance_ranged,sit_hp_percent,sit_in_combat,sit_mana_percent}.cpp): the same shape with their own texts.
//! The help text is generated from the C++.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::settings::base;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    BehindMob,
    MaxMeleeRange,
    IllusionBlock,
    DistanceRanged,
    SitHpPercent,
    SitInCombat,
    SitManaPercent,
}

struct Spec {
    func: &'static str,
    alias: &'static str,
    note: &'static str,
    setting: u16,
    /// a toggle says "will"/"will not" `phrase`; the others use `cur`, `single`, `multi` (with {name} {v} {n} {tv})
    phrase: &'static str,
    cur: &'static str,
    single: &'static str,
    multi: &'static str,
}

fn spec(kind: Kind) -> Spec {
    let toggle = |func, alias, note, setting, phrase| Spec {
        func,
        alias,
        note,
        setting,
        phrase,
        cur: "",
        single: "",
        multi: "",
    };
    match kind {
        Kind::BehindMob => toggle(
            "bot_command_behind_mob",
            "behindmob",
            "Toggles whether or not bots will stay behind the mob during combat.",
            base::BEHIND_MOB,
            "stay behind mobs",
        ),
        Kind::MaxMeleeRange => toggle(
            "bot_command_max_melee_range",
            "maxmeleerange",
            "Toggles whether or not bots will stay at max melee range during combat.",
            base::MAX_MELEE_RANGE,
            "stay at max melee range",
        ),
        Kind::IllusionBlock => toggle(
            "bot_command_illusion_block",
            "illusionblock",
            "Toggles whether or not bots will block the illusion effects of spells cast by players or bots.",
            base::ILLUSION_BLOCK,
            "block illusions",
        ),
        Kind::SitInCombat => toggle(
            "bot_command_sit_in_combat",
            "sitincombat",
            "Toggles whether or not bots will sit in combat to heal or med.",
            base::MED_IN_COMBAT,
            "sit in combat",
        ),
        Kind::DistanceRanged => Spec {
            func: "bot_command_distance_ranged",
            alias: "distanceranged",
            note: "Sets the distance bots will attempt to stay away from their target to cast or use ranged items.",
            setting: base::DISTANCE_RANGED,
            phrase: "",
            cur: "{name} says, 'My current Distance Ranged is {v}.'",
            single: "{name} says, 'My Distance Ranged was set to {v}.'",
            multi: "{n} of your bots set their Distance Ranged to {tv}.",
        },
        Kind::SitHpPercent => Spec {
            func: "bot_command_sit_hp_percent",
            alias: "sithppercent",
            note: "HP % threshold when bots will sit in combat if allowed.",
            setting: base::SIT_HP_PCT,
            phrase: "",
            cur: "{name} says, 'I sit in combat whem at or below [{v}%] HP.'",
            single: "{name} says, 'I will now sit in combat whem at or below [{v}%] HP.'",
            // upstream: the message ends in a stray quote
            multi: "{n} of your bots will now sit in combat whem at or below [{tv}%] HP.'",
        },
        Kind::SitManaPercent => Spec {
            func: "bot_command_sit_mana_percent",
            alias: "sitmanapercent",
            note: "Mana % threshold when bots will sit in combat if allowed.",
            setting: base::SIT_MANA_PCT,
            phrase: "",
            cur: "{name} says, 'I sit in combat whem at or below [{v}%] mana.'",
            single: "{name} says, 'I will now sit in combat whem at or below [{v}%] mana.'",
            multi: "{n} of your bots will now sit in combat whem at or below [{tv}%] mana.'",
        },
    }
}

impl Server {
    #[allow(clippy::field_reassign_with_default)]
    fn base_toggle_help(&self, kind: Kind, arg0: &str) -> CommandHelp {
        let mut p = CommandHelp::default();
        match kind {
            Kind::BehindMob => {
                p.description = vec![
                    "Toggles whether or not bots will stay behind the mob during combat."
                        .to_string(),
                ];
                p.notes = vec![
                    "- Bots that are taunting will remain in front of their target".to_string(),
                ];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set Monks to stay behind the mob:".to_string(),
                    format!("{} 1 byclass {}", arg0, 7),
                ];
                p.examples_two = vec![
                    "To force all bots to stay behind mobs:".to_string(),
                    format!("{} 1 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the behind mob status of all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::MaxMeleeRange => {
                p.description = vec![
                    "Toggles whether or not bots will stay at max melee range during combat."
                        .to_string(),
                ];
                p.notes = vec![format!(
                    "- Bots {} use special abilities when set to max melee range (taunt, kick, bash, etc).",
                    if self.rules.b("Bots:DisableSpecialAbilitiesAtMaxMelee") {
                        "will not"
                    } else {
                        "will"
                    }
                )];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set BotA to stay at max melee range:".to_string(),
                    format!("{} 1 byname BotA", arg0),
                ];
                p.examples_two = vec![
                    "To set all bots to stay at max melee range:".to_string(),
                    format!("{} 1 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the max melee range status for all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::IllusionBlock => {
                p.description = vec!["Toggles whether or not bots will block the illusion effects of spells cast by players or bots.".to_string()];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set BotA to block illusions:".to_string(),
                    format!("{} 1 byname BotA", arg0),
                ];
                p.examples_two = vec![
                    "To set all bots to block illusions:".to_string(),
                    format!("{} 1 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the illusion block status for all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::DistanceRanged => {
                p.description = vec!["Sets the distance bots will attempt to stay away from their target to cast or use ranged items.".to_string()];
                p.notes = vec!["- Bots will stay between half the value of the setting and the current value. IE, if set to 60, bots will stay between 30 and 60.".to_string(), "- Casters will never go closer than their maximum melee range.".to_string(), "- Archery & Throwing bots will never get closer than the minimum value for ranged to work, or beyond the range of their items.".to_string()];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set Wizards to a range of 100:".to_string(),
                    format!("{} 100 byclass {}", arg0, 12),
                ];
                p.examples_two = vec![
                    "To set Rangers to a range of 175:".to_string(),
                    format!("{} 175 byclass {}", arg0, 4),
                ];
                p.examples_three = vec![
                    "To view the current setting of all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::SitHpPercent => {
                p.description =
                    vec!["HP % threshold when bots will sit in combat if allowed.".to_string()];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set Clerics to sit at 45% HP:".to_string(),
                    format!("{} 45 byclass {}", arg0, 2),
                ];
                p.examples_two = vec![
                    "To set all bots to sit at 50% HP:".to_string(),
                    format!("{} 50 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the HP threshold for all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::SitInCombat => {
                p.description = vec![
                    "Toggles whether or not bots will sit in combat to heal or med.".to_string(),
                ];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set Clerics to sit in combat:".to_string(),
                    format!("{} 1 byclass {}", arg0, 2),
                ];
                p.examples_two = vec![
                    "To set all bots to sit/med in combat:".to_string(),
                    format!("{} 1 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the sit in combat state for all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
            Kind::SitManaPercent => {
                p.description =
                    vec!["Mana % threshold when bots will sit in combat if allowed.".to_string()];
                p.example_format = vec![format!("{} [value] [actionable]", arg0)];
                p.examples_one = vec![
                    "To set Clerics to sit at 45% Mana:".to_string(),
                    format!("{} 45 byclass {}", arg0, 2),
                ];
                p.examples_two = vec![
                    "To set all bots to sit at 50% Mana:".to_string(),
                    format!("{} 50 spawned", arg0),
                ];
                p.examples_three = vec![
                    "To check the Mana threshold for all bots:".to_string(),
                    format!("{} current spawned", arg0),
                ];
                p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
            }
        }
        p
    }

    /// One of the seven commands
    pub(super) async fn bot_command_base_toggle(&mut self, id: u16, sep: &Sep, kind: Kind) {
        let s = spec(kind);
        if self.bot_alias_fail(id, s.func, &sep.a(0), s.alias) {
            self.bot_msg(id, chat::WHITE, &format!("note: {}", s.note));
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let text = self.command_help_window(&self.base_toggle_help(kind, &arg0));
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.bot_class_race_hint(id).await;
            return;
        }
        let arg1 = sep.a(1);
        let toggle = !s.phrase.is_empty();
        let mut ab_arg = 1;
        let (mut current_check, mut value) = (false, 0u32);
        if sep.is_number(1) {
            value = to_int(&arg1) as u32;
            ab_arg += 1;
            let (hi, msg) = match kind {
                Kind::DistanceRanged => (
                    self.rules.i("Bots:MaxDistanceRanged") as u32,
                    "You must enter a value within the range of 0 - 300.",
                ),
                Kind::SitHpPercent | Kind::SitManaPercent => (
                    100,
                    "You must enter a value between 0-100 (0% to 100% of health).",
                ),
                _ => (1, "You must enter either 0 for disabled or 1 for enabled."),
            };
            if value > hi {
                self.bot_msg(id, chat::YELLOW, msg);
                return;
            }
        } else if arg1 == "current" {
            ab_arg += 1;
            current_check = true;
        } else {
            if kind == Kind::DistanceRanged {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!("Incorrect argument, use {arg0} help for a list of options."),
                );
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
                    &format!(
                        "Incorrect argument, use {link} for information regarding this command."
                    ),
                );
            }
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
        let read = |s: &Self, bot: u16| {
            s.entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .map_or(0, |b| b.get_base_setting(spec(kind).setting))
        };
        let (mut first_found, mut success) = (None, 0u32);
        for &bot in &sbl {
            if self.bot_passive_check(bot) {
                continue;
            }
            first_found.get_or_insert(bot);
            let name = self.bot_name_of(bot);
            if current_check {
                let v = read(self, bot);
                let text = if toggle {
                    format!(
                        "{name} says, 'I {} {}.'",
                        if v != 0 { "will" } else { "will not" },
                        s.phrase
                    )
                } else {
                    s.cur
                        .replace("{name}", &name)
                        .replace("{v}", &v.to_string())
                };
                self.bot_msg(id, chat::GREEN, &text);
            } else {
                self.bot_set_base_setting(bot, s.setting, value as i32)
                    .await;
                success += 1;
            }
        }
        if current_check {
            return;
        }
        let text = if let (1, Some(f)) = (success, first_found) {
            let name = self.bot_name_of(f);
            let v = read(self, f);
            if toggle {
                format!(
                    "{name} says, 'I {} {}.'",
                    if v != 0 { "will now" } else { "will no longer" },
                    s.phrase
                )
            } else {
                s.single
                    .replace("{name}", &name)
                    .replace("{v}", &v.to_string())
            }
        } else if toggle {
            format!(
                "{success} of your bots {} {}.",
                if value != 0 {
                    "will now"
                } else {
                    "will no longer"
                },
                s.phrase
            )
        } else {
            s.multi
                .replace("{n}", &success.to_string())
                .replace("{tv}", &value.to_string())
        };
        self.bot_msg(id, chat::GREEN, &text);
    }
}
