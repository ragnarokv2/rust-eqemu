//! `^summon`, `^taunt`, `^release`, `^suspend` (zone/bot_commands/bot_bot.cpp, bot_taunt.cpp, bot_release.cpp,
//! bot_suspend.cpp).

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

/// `EQ::skills::SkillTaunt`
pub(super) const SKILL_TAUNT: usize = 73;

impl Server {
    /// `ab_arg` (the actionable word) and its name or class/race argument
    fn ab_pair(sep: &Sep, ab_arg: usize) -> (Option<String>, u16) {
        let a = sep.a(ab_arg);
        let next = sep.a(ab_arg + 1);
        if a == "byclass" || a == "byrace" {
            (None, to_int(&next) as u16)
        } else {
            (Some(next), 0)
        }
    }

    /// `bot_command_summon` (bot_bot.cpp:1439)
    pub(crate) fn bot_command_summon(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_summon", &sep.a(0), "botsummon") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        let (name, cr) = Self::ab_pair(sep, 1);
        let (t, sbl) = self.bot_populate_sbl(id, &sep.a(1), abm::TYPE1, name.as_deref(), cr);
        if t == AbType::None {
            return;
        }
        let pos = self.entity.clients[&id].position;
        let now_s = crate::timer::current_time() as f64 / 1000.0;
        for &b in &sbl {
            if let Some(n) = self.entity.npcs.get_mut(&b) {
                n.combat.hate.clear();
                n.combat.target = None;
                // Mob::Teleport(position): the heading too
                crate::movement::teleport_to_follow_goal(n, pos[0], pos[1], pos[2], pos[3], now_s);
            }
            self.do_anim(b, 0);
            // HasPet: a pet that is controllable forgets its fight, then it is teleported to the client too
            if let Some(pet) = self.pet_of(b) {
                let wipe = self.bot_has_controllable_pet(b, 3);
                if let Some(n) = self.entity.npcs.get_mut(&pet) {
                    if wipe {
                        n.combat.hate.clear();
                        n.combat.target = None;
                    }
                    crate::movement::teleport_to_follow_goal(
                        n, pos[0], pos[1], pos[2], pos[3], now_s,
                    );
                }
            }
        }
        let text = if sbl.len() == 1 {
            format!("Summoned {} to you.", self.bot_name_of(sbl[0]))
        } else {
            format!("Summoned {} bots to you.", sbl.len())
        };
        self.bot_msg(id, chat::WHITE, &text);
    }

    /// `bot_command_taunt` (bot_taunt.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_taunt(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_taunt", &sep.a(0), "taunt") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: TAllows you to turn on/off the taunting state of your bots and/or their pets.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec![
                "Allows you to turn on/off the taunting state of your bots and/or their pets."
                    .into(),
            ];
            p.notes = vec!["- If a taunting class is set to Aggressive (5) stance, they will automatically taunt and don't need to have it enabled manually.".into()];
            p.example_format = vec![format!(
                "{arg0} [on / off / pet] [optional: pet]  [actionable, default: target]"
            )];
            p.examples_one = vec![
                "To turn off taunt on all bots:".into(),
                format!("{arg0} off spawned"),
            ];
            p.examples_two = vec![
                "To turn on taunt on all bots' pets:".into(),
                format!("{arg0} on pet spawned"),
            ];
            p.examples_three = vec![
                "To turn on taunt for all ShadowKnights:".into(),
                format!("{arg0} on byclass 5"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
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
            return;
        }
        let (arg1, arg2) = (sep.a(1), sep.a(2));
        let (mut state, mut pet, mut valid, mut ab_arg) = (false, false, false, 1);
        if arg1 == "on" {
            state = true;
            valid = true;
            ab_arg += 1;
        } else if arg1 == "off" {
            valid = true;
            ab_arg += 1;
        }
        if arg2 == "pet" {
            pet = true;
            valid = true;
            ab_arg += 1;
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
        let mut a = sep.a(ab_arg);
        if a.is_empty() {
            a = "target".into();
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
        let mut count = 0;
        if !pet {
            for &b in &sbl {
                // Bot::GetSkill(SkillTaunt): the skill cap of the class at the bot's level
                let Some((class, level)) = self.entity.npcs.get(&b).map(|n| (n.class_, n.level))
                else {
                    continue;
                };
                if self.combat_data.cap(class, level, SKILL_TAUNT) == 0 {
                    continue;
                }
                if let Some(n) = self.entity.npcs.get_mut(&b) {
                    n.taunting = state;
                }
                self.bot_raid_group_say(
                    b,
                    &format!("I am {} taunting.", if state { "now" } else { "no longer" }),
                );
                count += 1;
            }
        }
        let mut pet_count = 0;
        if pet {
            for &b in &sbl {
                let Some(pet_id) = self.pet_of(b) else {
                    continue;
                };
                let Some((class, level)) =
                    self.entity.npcs.get(&pet_id).map(|n| (n.class_, n.level))
                else {
                    continue;
                };
                // the pet's GetSkill(SkillTaunt)
                if self.combat_data.cap(class, level, SKILL_TAUNT) == 0 {
                    continue;
                }
                if let Some(n) = self.entity.npcs.get_mut(&pet_id) {
                    n.taunting = state;
                }
                self.bot_raid_group_say(
                    b,
                    &format!(
                        "My Pet is {} taunting.",
                        if state { "now" } else { "no longer" }
                    ),
                );
                pet_count += 1;
            }
        }
        if count > 0 || pet_count > 0 {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{} of your {} are {} taunting.",
                    if count > 0 { count } else { pet_count },
                    if count > 0 { "bots" } else { "bots' pets" },
                    if state { "now" } else { "no longer" }
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "None of your {} are capable of taunting.",
                    if pet { "bots' pets" } else { "bots" }
                ),
            );
        }
    }

    /// `bot_command_release` (bot_release.cpp:20) and `bot_command_suspend` (bot_suspend.cpp:20)
    pub(crate) fn bot_release_or_suspend(&mut self, id: u16, sep: &Sep, suspend: bool) {
        let (handler, cmd, verb) = if suspend {
            ("bot_command_suspend", "suspend", "suspended")
        } else {
            ("bot_command_release", "release", "released")
        };
        if self.bot_alias_fail(id, handler, &sep.a(0), cmd) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        // ABM_NoFilter; the name is arg 2 whatever the type
        let (t, sbl) = self.bot_populate_sbl(id, &sep.a(1), u32::MAX, Some(&sep.a(2)), 0);
        if t == AbType::None {
            return;
        }
        for &b in &sbl {
            if !suspend && let Some(n) = self.entity.npcs.get_mut(&b) {
                n.combat.hate.clear();
            }
            // bot_release.cpp: a pet that is controllable forgets its fight (the suspend has no pet branch)
            if !suspend
                && let Some(pet) = self.pet_of(b)
                && self.bot_has_controllable_pet(b, 3)
                && let Some(n) = self.entity.npcs.get_mut(&pet)
            {
                n.combat.hate.clear();
                n.combat.target = None;
            }
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.orders.pause_ai = suspend;
            }
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{} of your bots {} {verb}.",
                sbl.len(),
                if sbl.len() != 1 { "are" } else { "is" }
            ),
        );
    }

    /// `bot_command_pull` (bot_pull.cpp:20)
    pub(crate) fn bot_command_pull(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pull", &sep.a(0), "pull") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: <enemy_target> {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        let mut a = sep.a(1);
        if a.is_empty() {
            a = "spawned".into();
        }
        let (name, cr) = Self::ab_pair(sep, 1);
        let (t, sbl) = self.bot_populate_sbl(id, &a, abm::TYPE1, name.as_deref(), cr);
        if t == AbType::None {
            return;
        }
        // IsOfClientBotMerc: a client or a bot
        let target = self.cmd_target(id).filter(|&t| {
            !(self.entity.clients.contains_key(&t)
                || self.entity.npcs.get(&t).is_some_and(|n| n.bot.is_some()))
                && self.is_attack_allowed(id, t)
        });
        let Some(target) = target else {
            self.bot_msg(id, chat::WHITE, "Your current target is not attackable!");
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
        if self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| !n.combat.hate.is_empty())
        {
            self.bot_msg(id, chat::WHITE, "Your current target is already engaged!");
            return;
        }
        let (mut backup, mut alternate) = (None, None);
        for &b in &sbl {
            if !self.bot_valid_state(b, id) {
                continue;
            }
            let class = self.entity.npcs[&b].class_;
            // Rogue, Monk, Bard, Ranger pull at once
            if matches!(class, 9 | 7 | 8 | 4) {
                self.set_pull_flag(b);
                return;
            }
            // Warrior, ShadowKnight, Paladin, Berserker, Beastlord
            if backup.is_none() && matches!(class, 1 | 5 | 3 | 16 | 15) {
                backup = Some(b);
            }
            if backup.is_none() && alternate.is_none() {
                alternate = Some(b);
            }
        }
        let puller = backup.or(alternate);
        if let Some(p) = puller {
            self.set_pull_flag(p);
        } else {
            // helper_no_available_bots
            self.bot_msg(
                id,
                chat::YELLOW,
                "No bots are capable of performing this action",
            );
        }
    }

    fn set_pull_flag(&mut self, bot: u16) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.orders.pull = true;
        }
    }
}
