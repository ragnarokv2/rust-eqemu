//! `^pet`, `^petgetlost`, `^petremove`, `^petsettype` (zone/bot_commands/bot_pet.cpp).
//!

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
    pub(crate) async fn bot_command_pet_get_lost(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_pet_get_lost", &sep.a(0), "petgetlost") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {} ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))", sep.a(0)));
            return;
        }
        let (t, sbl) = self.bot_populate_sbl(id, &sep.a(1), u32::MAX, Some(&sep.a(2)), 0);
        if t == AbType::None {
            return;
        }
        let mut released = 0;
        for &bot in &sbl {
            let charmed = self.pet_of(bot).is_none_or(|p| {
                self.entity
                    .npcs
                    .get(&p)
                    .and_then(|n| n.pet.as_ref())
                    .is_some_and(|s| s.pet_type == crate::pets::pet_type::CHARMED)
            });
            if charmed {
                continue;
            }
            self.bot_pet_get_lost(id, bot);
            let bot_id = self.entity.npcs[&bot]
                .bot
                .as_deref()
                .map_or(0, |b| b.bot_id);
            crate::bot::pet_db::delete_pet(&self.db, bot_id).await;
            released += 1;
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{released} of your bots released their summoned pet{}",
                if released == 1 { "" } else { "s" }
            ),
        );
    }

    /// `GetPet()->SayString(PET_GETLOST_STRING); GetPet()->Depop(false); SetPetID(0);`
    fn bot_pet_get_lost(&mut self, to: u16, bot: u16) {
        let Some(pet) = self.pet_of(bot) else { return };
        self.pet_say_to(
            pet,
            to,
            chat::PET_RESPONSE,
            crate::pets::sid::PET_GETLOST_STRING,
            &[],
        );
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.p_depop = true;
        }
        self.bot_orphan_pet(bot);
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
            self.bot_pet_get_lost(id, b);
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
        let (mut success, mut first_found, mut current_type) = (0u32, None, "");
        let epic_item = self.rules.i("Bots:RequiredMagicianEpicPetItemID");
        for &b in &sbl {
            if self.entity.npcs[&b].class_ != MAGICIAN || !self.mob_in_group_or_raid(b, id, false) {
                continue;
            }
            if pet_type == 6 && epic_item > 0 {
                let has_item = self.entity.npcs[&b].bot.as_deref().is_some_and(|s| {
                    s.worn
                        .iter()
                        .any(|w| i64::from(w.item.ID) == i64::from(epic_item))
                });
                if !has_item {
                    let link = match self.get_item(epic_item as u32) {
                        Some(i) => crate::inventory::item_link(Some(&i)),
                        None => "an item".into(),
                    };
                    let name = self.bot_name_of(b);
                    self.bot_msg(
                        id,
                        chat::WHITE,
                        &format!("{name} says, 'I require {link} to cast an epic pet which I do not currently possess.'"),
                    );
                    continue;
                }
            }
            if current {
                let chooser = self.entity.npcs[&b]
                    .bot
                    .as_deref()
                    .map_or(0, |s| s.base_settings.pet_chooser_id);
                current_type = chooser_name(chooser);
                let name = self.bot_name_of(b);
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!("{name} says, 'I'm currently summoning {current_type} pets.'"),
                );
                continue;
            }
            // the lowest Magician level of each summon spell the bot knows, by the spell's teleport_zone name
            let mut min = [255u8; 5];
            for pick in self.bot_spells_by_spell_type(b, crate::bot::spells::types::PET) {
                let sid = pick.spell_id;
                let Some(sp) = self.spells.get(sid) else {
                    continue;
                };
                // SpellEffect::SummonPet
                if !sp.formula.effect_id.contains(&33) {
                    continue;
                }
                let lvl = sp.formula.classes[(MAGICIAN - 1) as usize];
                let z = sp.teleport_zone.as_bytes();
                let idx = [
                    &b"SumWater"[..],
                    b"SumFire",
                    b"SumAir",
                    b"SumEarth",
                    b"MonsterSum",
                ]
                .iter()
                .position(|p| z.starts_with(p));
                if let Some(i) = idx
                    && lvl < min[i]
                {
                    min[i] = lvl;
                }
            }
            let level_req = match pet_type {
                0 => *min.iter().min().unwrap_or(&255),
                1..=5 => min[pet_type as usize - 1],
                6 => self.rules.i("Bots:AllowMagicianEpicPetLevel") as u8,
                _ => 255,
            };
            if self.entity.npcs[&b].level < level_req {
                continue;
            }
            current_type = chooser_name(pet_type);
            let pet = self.pet_of(b);
            if let Some(s) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                s.base_settings.pet_chooser_id = pet_type;
            }
            if let Some(pet_id) = pet {
                // `SetPetID(0)` only clears the bot's own link in the C++; the pet keeps its owner, which is what lets
                // Reclaim Energy land on it (SE_ReclaimPet wants the caster to be the pet's owner). Here the one link
                // is the pet's owner, so it stays and the pet goes with the reclaim.
                let reclaim = self.rules.i("Bots:ReclaimEnergySpellID") as u16;
                self.bot_cast_spell(b, reclaim, pet_id, 1, -1, -1);
            }
            first_found.get_or_insert(b);
            success += 1;
        }
        if current {
            return;
        }
        if success == 0 {
            self.bot_msg(id, chat::YELLOW, "No bots were selected.");
            return;
        }
        if let (1, Some(f)) = (success, first_found) {
            let name = self.bot_name_of(f);
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("{name} says, 'I will now summon {current_type} pets.'"),
            );
        } else {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("{success} of your bots will now summon {arg1} pets."),
            );
        }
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
        let mut tar = self.cmd_target(id).unwrap_or(id);
        let (single, group, ae) = match sep.a(2).as_str() {
            "single" => (true, false, false),
            "group" => (false, true, false),
            "ae" => (false, false, true),
            _ => (false, true, false),
        };
        let list = destination == "list" || destination.is_empty();
        let mut is_success = false;
        let mut list_zones: std::collections::BTreeMap<String, (u8, u8)> = Default::default();
        for &bot in &sbl {
            if !self.bot_valid_state(bot, id) {
                continue;
            }
            let spells = self.bot_prioritized_spells_by_type(
                bot,
                crate::bot::spells::types::TELEPORT,
                Some(tar),
                false,
                u16::MAX,
                u16::MAX,
            );
            for sp in spells {
                let Some(spell) = self.spells.get(sp.spell_id).cloned() else {
                    continue;
                };
                let target_type = spell.formula.target_type;
                let is_group = self.bot_spell_is("is_group_spell", sp.spell_id);
                let is_ae =
                    self.with_spell_ctx(|c| crate::bot::spells::spdat::is_any_ae(&spell, c));
                // ST_Target is 5
                if (single && target_type != 5) || (group && !is_group) || (ae && !is_ae) {
                    continue;
                }
                let zone = spell.teleport_zone.clone();
                let class = self.entity.npcs[&bot].class_;
                if list {
                    if list_zones
                        .get(&zone)
                        .is_some_and(|&(t, c)| t == target_type as u8 && c == class)
                    {
                        continue;
                    }
                    let name = self.bot_name_of(bot);
                    let kind = if target_type == 5 {
                        "single"
                    } else if is_group {
                        "group"
                    } else {
                        "ae"
                    };
                    let long = self
                        .store
                        .zone_long_name(self.store.zone_id(&zone))
                        .unwrap_or("")
                        .to_string();
                    let link = crate::data_bucket::saylink_text(
                        &self.db,
                        &format!("{arg0} {zone} {kind} byname {name}"),
                        true,
                        &long,
                    )
                    .await;
                    self.bot_raid_group_say(bot, &format!("I can port you to {link}."));
                    list_zones.insert(zone, (target_type as u8, class));
                    continue;
                }
                if destination != zone {
                    continue;
                }
                if let Some(s) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    s.spell_ai.commanded_spell = true;
                }
                if self.bot_requires_los_to_cast(crate::bot::spells::types::TELEPORT, &spell)
                    && !self.entity.npcs[&bot]
                        .bot
                        .as_deref()
                        .is_some_and(|s| s.spell_ai.has_los)
                {
                    continue;
                }
                // IsInvulnerabilitySpell: target self
                if self.bot_spell_is("is_invulnerability_spell", sp.spell_id) {
                    tar = bot;
                }
                let casting = self.entity.npcs[&bot].mob.casting.is_casting();
                if casting {
                    let (bn, tn) = (self.bot_name_of(bot), self.bot_clean_name(tar));
                    let current = self.entity.npcs[&bot]
                        .mob
                        .casting
                        .active
                        .as_ref()
                        .map(|c| c.spell.name.clone())
                        .unwrap_or_else(|| "my spell".into());
                    let _ = bn;
                    self.bot_raid_group_say(
                        bot,
                        &format!(
                            "Interrupting {current}. I have been commanded to try to cast a [{}] spell, {} on {tn}.",
                            crate::bot::spells::names::spell_type_name(crate::bot::spells::types::TELEPORT),
                            spell.name
                        ),
                    );
                    self.bot_interrupt_spell(bot);
                }
                // CastingSlot::Gem2
                if self.bot_cast_spell(bot, sp.spell_id, tar, 1, -1, -1) {
                    let ty = if crate::bot::spells::types::uses_target_settings(
                        crate::bot::spells::types::TELEPORT,
                    ) {
                        u16::MAX
                    } else {
                        crate::bot::spells::types::TELEPORT
                    };
                    let _ = ty; // SetCastedSpellType: the AI's timers read it (B6)
                    let who = if tar == bot {
                        "myself".to_string()
                    } else {
                        self.bot_clean_name(tar)
                    };
                    self.bot_raid_group_say(
                        bot,
                        &format!(
                            "Casting {} [{}] on {who}.",
                            spell.name,
                            crate::bot::spells::names::spell_type_name(
                                crate::bot::spells::types::TELEPORT
                            )
                        ),
                    );
                    is_success = true;
                }
                if let Some(s) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    s.spell_ai.commanded_spell = false;
                }
                if is_success {
                    return;
                }
            }
        }
        if (list && list_zones.is_empty()) || (!list && !is_success) {
            let name = self.bot_clean_name(tar);
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("No bots are capable of that on {name}. Be sure they are in the same group, raid or raid group if necessary."),
            );
        }
    }
}
