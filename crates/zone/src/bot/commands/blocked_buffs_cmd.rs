//! `^blockedbuffs` and `^blockedpetbuffs` (zone/bot_commands/bot_blocked_buffs.cpp) over bot/blocked_buffs.rs.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

impl Server {
    /// `bot_command_blocked_buffs` (`pet` false, bot_blocked_buffs.cpp:20) and `bot_command_blocked_pet_buffs`
    /// (`pet` true, :218)
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_blocked_buffs(&mut self, id: u16, sep: &Sep, pet: bool) {
        if !self.rules.b("Bots:AllowBotBlockedBuffs") {
            self.bot_msg(id, chat::YELLOW, "This command is disabled.");
            return;
        }
        let (func, alias, note) = if pet {
            (
                "bot_command_blocked_pet_buffs",
                "blockedpetbuffs",
                "note: Allows you to set, view and wipe beneficial blocked pet buffs for the selected bots.",
            )
        } else {
            (
                "bot_command_blocked_buffs",
                "blockedbuffs",
                "note: Allows you to set, view and wipe beneficial blocked buffs for the selected bots.",
            )
        };
        if self.bot_alias_fail(id, func, &sep.a(0), alias) {
            self.bot_msg(id, chat::WHITE, note);
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec![if pet {
                "Allows you to set, view and wipe beneficial blocked pet buffs for the selected bots."
            } else {
                "Allows you to set, view and wipe beneficial blocked buffs for the selected bots."
            }
            .into()];
            p.notes = vec!["- You can 'set' spells to be blocked, 'remove' spells from the blocked list, 'list' the current blocked spells or 'wipe' the entire list.".into()];
            if pet {
                p.notes.push("- This controls whether or not any pet the selected bot(s) own will prevent certain beneficial buffs from landing on them.".into());
            }
            p.example_format = vec![format!(
                "{arg0} [add [ID] | remove [ID] | list | wipe] [actionable, default: target]"
            )];
            p.examples_one = vec![
                if pet {
                    "To add Courage (Spell ID #202) to the targeted bot's blocked list:"
                } else {
                    "To add Courage(Spell ID #202) to the targeted bot's blocked list:"
                }
                .into(),
                format!("{arg0} add 202"),
            ];
            p.examples_two = vec![
                "To view the targeted bot's blocked buff list:".into(),
                format!("{arg0} list"),
            ];
            p.examples_three = vec![
                "To wipe all Warriors bots' blocked buff list:".into(),
                format!("{arg0} wipe byclass {}", 1),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            let (what, cmd) = if pet {
                ("pet buffs", "^blockedpetbuffs")
            } else {
                ("bot buffs", "^blockedbuffs")
            };
            let link =
                crate::data_bucket::saylink_text(&self.db, &format!("{cmd} help"), true, cmd).await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("You can also control {what} ({link})."),
            );
            self.bot_class_race_hint(id).await;
            return;
        }
        let (arg1, arg2) = (sep.a(1), sep.a(2));
        let mut ab_arg = 2;
        let (mut add, mut remove, mut list, mut wipe) = (false, false, false, false);
        let mut spell_id = 0u16;
        let valid_id = |s: &Self| {
            sep.is_number(2) && u32::try_from(to_int(&arg2)).is_ok_and(|v| s.spells.is_valid(v))
        };
        match arg1.as_str() {
            "add" => {
                let beneficial = valid_id(self)
                    && self
                        .spells
                        .get(to_int(&arg2) as u16)
                        .is_some_and(|s| s.is_beneficial());
                if !beneficial {
                    self.bot_msg(id, chat::YELLOW, "You must enter a valid spell ID.");
                    return;
                }
                add = true;
                spell_id = to_int(&arg2) as u16;
                ab_arg += 1;
            }
            "remove" => {
                if !valid_id(self) {
                    self.bot_msg(id, chat::YELLOW, "You must enter a valid spell ID.");
                    return;
                }
                remove = true;
                spell_id = to_int(&arg2) as u16;
                ab_arg += 1;
            }
            "list" => list = true,
            "wipe" => wipe = true,
            _ => {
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
                return;
            }
        }
        let mut actionable = sep.a(ab_arg);
        let class_race = actionable == "byclass" || actionable == "byrace";
        if actionable.is_empty() {
            actionable = "target".into();
        }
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
        let (mut success, mut first_found) = (0u32, None);
        for &bot in &sbl {
            if !self.bot_is_in_group_or_raid(bot, Some(id), false) {
                continue;
            }
            first_found.get_or_insert(bot);
            let name = self.bot_name_of(bot);
            if add {
                self.bot_set_blocked_buff(bot, spell_id, true, pet);
            } else if remove {
                self.bot_set_blocked_buff(bot, spell_id, false, pet);
            } else if list {
                let entries: Vec<(u32, bool)> = self
                    .entity
                    .npcs
                    .get(&bot)
                    .and_then(|n| n.bot.as_deref())
                    .map(|b| {
                        b.blocked_buffs
                            .iter()
                            .map(|e| (e.spell_id, if pet { e.blocked_pet } else { e.blocked }))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut found = false;
                for (sid, blocked) in entries {
                    if blocked && self.spells.is_valid(sid) {
                        found = true;
                        let spell_name = self.bot_spell_name(sid as u16);
                        let cmd = if pet {
                            "^blockedpetbuffs"
                        } else {
                            "^blockedbuffs"
                        };
                        let link = crate::data_bucket::saylink_text(
                            &self.db,
                            &format!("{cmd} remove {sid}"),
                            true,
                            "Remove",
                        )
                        .await;
                        let for_pet = if pet { " for my pet" } else { "" };
                        self.bot_msg(
                            id,
                            chat::YELLOW,
                            &format!("{name} says, '{spell_name} [#{sid}] is currently blocked{for_pet}. [{link}]'"),
                        );
                    }
                }
                if !found {
                    let what = if pet { "pet buffs" } else { "buffs" };
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!("{name} says, 'I am not currently blocking any {what}.'"),
                    );
                }
            } else if wipe {
                // Bot::ClearBotBlockedBuffs
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.blocked_buffs.clear();
                }
                // upstream: the first quote is missing
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!("{name} says, I have wiped my blocked buffs list.'"),
                );
            }
            success += 1;
        }
        if success == 0 {
            self.bot_msg(id, chat::YELLOW, "No bots were selected.");
        } else if add || remove {
            let who = match (success, first_found) {
                (1, Some(f)) => self.bot_name_of(f),
                _ => success.to_string(),
            };
            let (is, now) = (
                if success == 1 && first_found.is_some() {
                    "is"
                } else {
                    "of your bots"
                },
                if add { "now" } else { "no longer" },
            );
            let spell_name = self.bot_spell_name(spell_id);
            let tail = if pet { " on their pet." } else { "" };
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("{who} {is} {now} blocking {spell_name} [#{spell_id}]{tail}"),
            );
        }
    }
}
