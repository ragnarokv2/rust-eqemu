//! `^cast` (zone/bot_commands/bot_cast.cpp): commands bots to force cast a spell type or one spell.
//!
//! Upstream UB not copied: `c->CastToBot()->GetNeedsCured(tar)` casts the client to a bot; the cure check asks the
//! target (`bot_needs_cured`).

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::names::{
    spell_type_id_by_short_name, spell_type_name, spell_type_short_name,
};
use crate::bot::spells::types as t;
use crate::gmcmd::{Sep, is_number, to_int};
use crate::gmcmd_rest::CommandHelp;

/// `CommandedSubTypes`
mod sub {
    pub const SINGLE: u16 = 1;
    pub const GROUP: u16 = 2;
    pub const AE: u16 = 3;
    pub const SEE_INVIS: u16 = 4;
    pub const INVIS: u16 = 5;
    pub const INVIS_UNDEAD: u16 = 6;
    pub const INVIS_ANIMALS: u16 = 7;
    pub const SHRINK: u16 = 8;
    pub const GROW: u16 = 9;
    pub const SELO: u16 = 10;
}

/// `botSubType_names` through `Bot::GetSubTypeNameByID`: `IsValidBotSpellType(sub_type)` guards it, and the sub
/// type ids (1..=10) are spell type ids too, so a valid one names the sub type.
fn sub_type_name(s: u16) -> &'static str {
    if !t::is_valid_bot_spell_type(s) {
        return "UNKNOWN SUBTYPE";
    }
    match s {
        sub::SINGLE => "SingleTarget",
        sub::GROUP => "GroupTarget",
        sub::AE => "AETarget",
        sub::SEE_INVIS => "SeeInvis",
        sub::INVIS => "Invis",
        sub::INVIS_UNDEAD => "InvisUndead",
        sub::INVIS_ANIMALS => "InvisAnimals",
        sub::SHRINK => "Shrink",
        sub::GROW => "Grow",
        sub::SELO => "Selo",
        _ => "",
    }
}

impl Server {
    /// `Saylink::Silent(command, text)`
    pub(crate) async fn silent_link(&self, cmd: &str, text: &str) -> String {
        crate::data_bucket::saylink_text(&self.db, cmd, true, text).await
    }

    /// `Client::SendSpellTypePrompts(commanded_types, client_only_types)` (client_bot.cpp:307)
    pub(crate) async fn send_spell_type_prompts(
        &mut self,
        id: u16,
        commanded: bool,
        client_only: bool,
    ) {
        if client_only {
            let (a, b) = (
                self.silent_link("^spelltypeids client", "ID").await,
                self.silent_link("^spelltypenames client", "Shortname")
                    .await,
            );
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("You can view client spell types by {a} or {b}."),
            );
        } else {
            let l = [
                self.silent_link("^spelltypeids 0-19", "ID 0-19").await,
                self.silent_link("^spelltypeids 20-39", "20-39").await,
                self.silent_link("^spelltypeids 40+", "40+").await,
                self.silent_link("^spelltypenames 0-19", "Shortname 0-19")
                    .await,
                self.silent_link("^spelltypenames 20-39", "20-39").await,
                self.silent_link("^spelltypenames 40+", "40+").await,
            ];
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "You can view spell types by {}, {}, {} or by {}, {}, {}.",
                    l[0], l[1], l[2], l[3], l[4], l[5]
                ),
            );
        }
        if commanded {
            let (a, b) = (
                self.silent_link("^spelltypeids commanded", "ID").await,
                self.silent_link("^spelltypenames commanded", "Shortname")
                    .await,
            );
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("You can view commanded spell types by {a} or {b}."),
            );
        }
    }

    /// `bot_command_cast` (bot_cast.cpp:20)
    #[allow(clippy::field_reassign_with_default)]
    pub(crate) async fn bot_command_cast(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_cast", &sep.a(0), "cast") {
            self.bot_msg(id, chat::WHITE, "note: Commands bots to force cast a specific spell type, ignoring all settings (holds, delays, thresholds, etc).");
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let mut p = CommandHelp::default();
            p.description = vec!["Commands bots to force cast a specific spell type, ignoring all settings (holds, delays, thresholds, etc).".into()];
            p.notes = vec![
                "- This will interrupt any spell currently being cast by bots told to use the command".into(),
                "- Bots will still check to see if they have the spell in their spell list, whether the target is immune, spell is allowed and all other sanity checks for spells".into(),
                format!("- You can use {arg0} aa # to cast any clickable AA or specifically {arg0} harmtouch / {arg0} layonhands"),
            ];
            p.example_format = vec![
                format!("{arg0} [Type Shortname] [actionable, default: spawned]"),
                format!("{arg0} [Type ID] [actionable, default: spawned]"),
            ];
            p.examples_one = vec![
                "To tell everyone to Nuke the target:".into(),
                format!("{arg0} {}", spell_type_short_name(t::NUKE)),
                format!("{arg0} {}", t::NUKE),
            ];
            p.examples_two = vec![
                "To tell Skbot to Harm Touch the target:".into(),
                format!("{arg0} aa 6000 byname Skbot"),
                format!("{arg0} harmtouch byname Skbot"),
            ];
            p.examples_three = vec![
                "To tell all bots to try to cast spell #93 (Burst of Flame)".into(),
                format!("{arg0} spellid 93"),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()];
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.send_spell_type_prompts(id, true, false).await;
            let link = crate::data_bucket::saylink_text(
                &self.db,
                "^cast invisibility help",
                true,
                "^cast invisibility help",
            )
            .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "Use help after any command type for more subtypes to use, for example: {link}."
                ),
            );
            self.bot_class_race_hint(id).await;
            return;
        }
        let (arg1, arg2) = (sep.a(1), sep.a(2));
        if arg1 == "aa" && arg2 == "help" {
            self.bot_msg(
                id,
                chat::YELLOW,
                "Enter the ID of an AA to attempt to cast.",
            );
        }
        if arg2 == "help" {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You can also use [single], [group], [ae]. Ex: ^cast movementspeed group.",
            );
        }
        if arg1 == "invisibility" && arg2 == "help" {
            let l = [
                self.silent_link("^cast invisibility see", "see").await,
                self.silent_link("^cast invisibility invis", "invis").await,
                self.silent_link("^cast invisibility undead", "undead")
                    .await,
                self.silent_link("^cast invisibility animals", "animals")
                    .await,
            ];
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "Available options for {arg0} are: {}, {}, {}, {}.",
                    l[0], l[1], l[2], l[3]
                ),
            );
            return;
        }
        if arg1 == "size" && arg2 == "help" {
            let (a, b) = (
                self.silent_link("^cast size grow", "grow").await,
                self.silent_link("^cast size shrink", "shrink").await,
            );
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Available options for {arg0} are: {a}, {b}."),
            );
            return;
        }
        if arg1 == "movementspeed" && arg2 == "help" {
            // the C++ passes "selo" as a stray format argument: the link has no text of its own
            let a = self
                .silent_link("^cast movementspeed selo", "^cast movementspeed selo")
                .await;
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Available options for {arg0} are: {a}, {a}."),
            );
            return;
        }
        if arg2 == "help" {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("There are no additional options for {arg0}."),
            );
            return;
        }
        let mut ab_arg = 2;
        let (mut spell_type, mut sub_type, mut sub_target_type) = (u16::MAX, u16::MAX, u16::MAX);
        let (mut aa_type, mut by_spell_id, mut chosen) = (false, false, u16::MAX);
        let mut aa_id = 0i32;
        if matches!(arg1.as_str(), "aa" | "harmtouch" | "layonhands") {
            if !self.rules.b("Bots:AllowCastAAs") {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "This commanded type is currently disabled.",
                );
                return;
            }
            // aaHarmTouch, aaLayonHands (the rank ids)
            let by_rank = |s: &Self, rank: i32| {
                s.zone
                    .as_ref()
                    .and_then(|z| z.aa.ability_by_rank(rank))
                    .map_or(0, |a| a.id)
            };
            if arg1 == "harmtouch" {
                aa_id = by_rank(self, 7800);
            } else if arg1 == "layonhands" {
                aa_id = by_rank(self, 7850);
            } else if !sep.is_number(2)
                || !self
                    .zone
                    .as_ref()
                    .is_some_and(|z| z.aa.ability(to_int(&arg2) as i32).is_some())
            {
                self.bot_msg(id, chat::YELLOW, "You must enter an AA ID.");
                return;
            } else {
                ab_arg += 1;
                aa_id = to_int(&arg2) as i32;
            }
            aa_type = true;
        }
        if arg1 == "spellid" {
            if !self.rules.b("Bots:AllowForcedCastsBySpellID") {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "This commanded type is currently disabled.",
                );
                return;
            }
            if sep.is_number(2) && self.valid_spell(to_int(&arg2) as i32) {
                ab_arg += 1;
                chosen = to_int(&arg2) as u16;
                by_spell_id = true;
            } else {
                self.bot_msg(id, chat::YELLOW, "You must enter a valid spell ID.");
                return;
            }
        }
        if !aa_type && !by_spell_id {
            if is_number(&arg1) {
                spell_type = to_int(&arg1) as u16;
                if !t::is_valid_bot_spell_type(spell_type) {
                    let link = self
                        .silent_link(&format!("{arg0} help"), &format!("{arg0} help"))
                        .await;
                    self.bot_msg(id, chat::YELLOW, &format!("You must choose a valid spell type. Use {link} for information regarding this command."));
                    return;
                }
            } else if spell_type_id_by_short_name(&arg1) != u16::MAX {
                spell_type = spell_type_id_by_short_name(&arg1);
            } else {
                let link = self
                    .silent_link(&format!("{arg0} help"), &format!("{arg0} help"))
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
            let disabled = match spell_type {
                t::CHARM => !self.rules.b("Bots:AllowCommandedCharm"),
                t::AE_MEZ | t::MEZ => !self.rules.b("Bots:AllowCommandedMez"),
                t::RESURRECT => !self.rules.b("Bots:AllowCommandedResurrect"),
                t::AE_LULL | t::LULL => !self.rules.b("Bots:AllowCommandedLull"),
                t::SUMMON_CORPSE => !self.rules.b("Bots:AllowCommandedSummonCorpse"),
                _ => false,
            };
            if disabled {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "This commanded type is currently disabled.",
                );
                return;
            }
            let word = sep.a(ab_arg);
            let st = match word.as_str() {
                "shrink" => Some(sub::SHRINK),
                "grow" => Some(sub::GROW),
                "see" => Some(sub::SEE_INVIS),
                "invis" => Some(sub::INVIS),
                "undead" => Some(sub::INVIS_UNDEAD),
                "animals" => Some(sub::INVIS_ANIMALS),
                "selo" => Some(sub::SELO),
                _ => None,
            };
            if let Some(s) = st {
                sub_type = s;
                ab_arg += 1;
            }
            let tt = match sep.a(ab_arg).as_str() {
                "single" => Some(sub::SINGLE),
                "group" => Some(sub::GROUP),
                "ae" => Some(sub::AE),
                _ => None,
            };
            if let Some(s) = tt {
                sub_target_type = s;
                ab_arg += 1;
            }
        }
        let mut tar = self.cmd_target(id);
        let plain = !aa_type && !by_spell_id;
        if tar.is_none() && plain && spell_type != t::ESCAPE && spell_type != t::PET {
            self.bot_msg(id, chat::YELLOW, "You need a target for that.");
            return;
        }
        if plain && let Some(tg) = tar {
            let tname = self.bot_clean_name(tg);
            let tar_owner = self.pet_owner_of(tg);
            if t::is_pet(spell_type) && tar_owner.is_none() {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    &format!(
                        "[{tname}] is an invalid target. {} requires a pet to be targeted.",
                        spell_type_name(spell_type)
                    ),
                );
                return;
            }
            let is_client = self.entity.clients.contains_key(&tg);
            let is_bot = self.entity.npcs.get(&tg).is_some_and(|n| n.bot.is_some());
            let is_corpse = self.entity.corpses.contains_key(&tg);
            match spell_type {
                t::RESURRECT => {
                    if !self
                        .entity
                        .corpses
                        .get(&tg)
                        .is_some_and(|c| c.player.is_some())
                    {
                        self.bot_msg(
                            id,
                            chat::YELLOW,
                            &format!("[{tname}] is not a player's corpse."),
                        );
                        return;
                    }
                }
                t::IDENTIFY | t::SEND_HOME | t::BIND_AFFINITY | t::SUMMON_CORPSE => {
                    if !is_client || !self.mob_in_group_or_raid(id, tg, false) {
                        self.bot_msg(id, chat::YELLOW, &format!("[{tname}] is an invalid target. Only players in your group or raid are eligible targets."));
                        return;
                    }
                }
                _ => {
                    if (t::is_detrimental(spell_type) && !self.is_attack_allowed(id, tg))
                        || (spell_type == t::CHARM
                            && (is_client || is_corpse || tar_owner.is_some()))
                    {
                        self.bot_msg(id, chat::YELLOW, &format!("You cannot attack [{tname}]."));
                        return;
                    }
                    if t::is_beneficial(spell_type) {
                        let owner_is_cb = tar_owner.is_some_and(|o| {
                            self.entity.clients.contains_key(&o)
                                || self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some())
                        });
                        let is_npc = self.entity.npcs.get(&tg).is_some_and(|n| n.bot.is_none());
                        if (is_npc && tar_owner.is_none())
                            || (owner_is_cb
                                && !self.mob_in_group_or_raid(id, tar_owner.unwrap_or(0), false))
                            || ((is_client || is_bot) && !self.mob_in_group_or_raid(id, tg, false))
                        {
                            self.bot_msg(id, chat::YELLOW, &format!("[{tname}] is an invalid target. Only players or their pet in your group or raid are eligible targets."));
                            return;
                        }
                    }
                }
            }
        }
        if matches!(spell_type, t::CURE | t::GROUP_CURES | t::PET_CURES)
            && let Some(tg) = tar
            && !self.bot_needs_cured(tg)
        {
            let tname = self.bot_clean_name(tg);
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("[{tname}] doesn't have anything that needs to be cured."),
            );
            return;
        }
        let mut a = sep.a(ab_arg);
        if a.is_empty() {
            a = "spawned".into();
        }
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        let (ty, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TYPE1,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if ty == AbType::None {
            return;
        }
        let (mut success, mut first) = (0u16, None);
        for &b in &sbl {
            if !self.bot_valid_state(b, id) {
                continue;
            }
            let mut new_tar = tar;
            if plain {
                if !t::requires_target(spell_type) {
                    new_tar = Some(b);
                }
                let Some(nt) = new_tar else { continue };
                if t::is_beneficial(spell_type)
                    && !self.rules.b("Bots:CrossRaidBuffingAndHealing")
                    && !self.bot_is_in_group_or_raid(b, Some(nt), true)
                {
                    continue;
                }
                if t::is_detrimental(spell_type) && !self.is_attack_allowed(b, nt) {
                    let n = self.bot_clean_name(nt);
                    self.bot_raid_group_say(b, &format!("I cannot attack [{n}]."));
                    continue;
                }
            }
            if aa_type {
                let first_rank = self
                    .zone
                    .as_ref()
                    .and_then(|z| z.aa.ability(aa_id))
                    .map_or(0, |a| a.first_rank_id);
                if self.bot_get_aa(b, first_rank) == 0 {
                    continue;
                }
                let Some((spell_id, rank)) = self.bot_spell_by_aa(b, aa_id) else {
                    continue;
                };
                if !self.valid_spell(i32::from(spell_id)) {
                    continue;
                }
                let requires_los = !self.spells.get(spell_id).is_some_and(|sp| {
                    self.with_spell_ctx(|c| {
                        crate::bot::spells::spdat::is_any_heal(sp, c)
                            && !crate::bot::spells::spdat::is_pbae(sp, c)
                    })
                });
                let nt = new_tar.unwrap_or(b);
                let los = !requires_los || self.do_los_checks(b, nt);
                if let Some(s) = self
                    .entity
                    .npcs
                    .get_mut(&b)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    s.spell_ai.has_los = los;
                }
                if !self.bot_attempt_aa_cast_spell(b, tar, spell_id, &rank) {
                    continue;
                }
                first.get_or_insert(b);
                success += 1;
                continue;
            }
            if by_spell_id {
                // Bot::CanUseBotSpell
                let can = self.bot_can_use_bot_spell(b, chosen);
                if !can {
                    continue;
                }
                let self_only = self
                    .spells
                    .get(chosen)
                    .is_some_and(|e| e.formula.target_type == 6);
                if tar.is_none() || (self_only && tar != Some(b)) {
                    tar = Some(b);
                }
                if self.bot_attempt_forced_cast_spell(b, tar, chosen, false) {
                    first.get_or_insert(b);
                    success += 1;
                }
                continue;
            }
            let nt = new_tar.unwrap_or(b);
            // SetHasLoS(BotSpellTypeRequiresLoS ? DoLosChecks(new_tar) : true)
            let los = !t::requires_los(spell_type) || self.do_los_checks(b, nt);
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.spell_ai.commanded_spell = true;
                s.spell_ai.has_los = los;
            }
            if self.bot_ai_cast_spell(b, nt, 100, spell_type, sub_target_type, sub_type) {
                first.get_or_insert(b);
                success += 1;
            }
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.spell_ai.commanded_spell = false;
            }
        }
        let type_name = if aa_type {
            let first_rank = self
                .zone
                .as_ref()
                .and_then(|z| z.aa.ability(aa_id))
                .map_or(0, |a| a.first_rank_id);
            self.aa_name(first_rank)
        } else if by_spell_id {
            "Forced".to_string()
        } else if sub_type == u16::MAX {
            spell_type_name(spell_type).to_string()
        } else {
            sub_type_name(sub_type).to_string()
        };
        let tname = tar.map(|x| self.bot_clean_name(x));
        let shown = if by_spell_id {
            self.bot_spell_name(chosen)
        } else {
            type_name
        };
        if success == 0 {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!(
                    "No bots are capable of casting [{shown}] on {}. This could be due to this to any number of things: range, mana, immune, target type, etc.",
                    tname.as_deref().unwrap_or("your target")
                ),
            );
            if plain {
                self.bot_send_usage_required_bots(id, spell_type);
            }
        } else {
            let who = match first {
                Some(f) if success == 1 => self.bot_name_of(f),
                _ => success.to_string(),
            };
            let verb = if success == 1 && first.is_some() {
                "casted"
            } else {
                "of your bots casted"
            };
            let on = tname.map_or(".".to_string(), |n| format!(" on {n}."));
            self.bot_msg(id, chat::YELLOW, &format!("{who} {verb} [{shown}]{on}"));
        }
    }
}

impl Server {
    /// `helper_send_usage_required_bots(bot_owner, spell_type)` (bot_command.cpp:723): which classes can cast the type,
    /// from the commanded spell type minimum levels. Upstream dereferences a type missing from the map; here it
    /// answers as for a type nobody casts.
    pub(crate) fn bot_send_usage_required_bots(&mut self, id: u16, spell_type: u16) {
        let map = self.bot_commanded_spell_type_min_levels().clone();
        if map.is_empty() {
            self.bot_msg(
                id,
                chat::YELLOW,
                "No bots are capable of casting this spell type.",
            );
            return;
        }
        let mut description = String::new();
        let mut found = false;
        // Class::Warrior ..= Class::Berserker
        for class in 1..=16u8 {
            let Some(info) = map.get(&spell_type).and_then(|m| m.get(&class)) else {
                continue;
            };
            if info.min_level < u8::MAX {
                found = true;
                if description.is_empty() {
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        "Required bots to cast: Class [Class ID]: [Level]",
                    );
                } else {
                    description.push_str(", ");
                }
                description.push_str(&info.description);
            }
        }
        if !found || description.is_empty() {
            self.bot_msg(
                id,
                chat::YELLOW,
                "No bots are capable of casting this spell type",
            );
            return;
        }
        self.bot_msg(id, chat::GREEN, &description);
    }
}
