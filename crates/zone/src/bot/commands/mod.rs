//! The bot command parser and the commands of `zone/bot_command.cpp` and `zone/bot_commands/`.
//!
//! `^name args` is chat: `Client::ChannelMessageReceived` hands it to `bot_command_dispatch` when
//! `Bots:Enabled` is on (and answers "Bots are disabled on this server." when it is not). The names of the
//! commands are the `bot_command_add` names (`botcreate`); the short forms players type (`^create`) are the
//! aliases of the `bot_command_settings` table (`bot_command_init`).
//!
//! Layout: `table.rs` the command table, `actionable.rs` `MyBots` / `ActionableBots`, `manage.rs` the commands
//! of bot_bot.cpp (create, spawn, camp, list, delete, stance), `orders.rs` follow, guard, hold, attack,
//! `inventory.rs` the inventory commands. A command that is registered but not ported yet answers
//! [`UNPORTED`] (the table is complete so `^help` counts as upstream does).

use std::collections::BTreeMap;

use crate::Server;
use crate::gmcmd::Sep;

pub mod actionable;
pub mod actions;
pub mod appearance;
pub mod base_toggles;
pub mod blocked_buffs_cmd;
pub mod cast;
pub mod copy_settings;
pub mod db;
pub mod defaults;
pub mod discipline;
pub mod dye;
pub mod heal_rotation;
pub mod inspect;
pub mod inventory;
pub mod itemuse;
pub mod lists;
pub mod manage;
pub mod misc;
pub mod orders;
pub mod owner;
pub mod pets;
pub mod settings;
pub mod skills;
pub mod spell_family;
pub mod spell_settings;
pub mod spelltypes;
pub mod table;
pub mod timer;
pub mod track;

#[cfg(test)]
mod tests;

/// `Chat::` colours the bot commands use
pub mod chat {
    pub const WHITE: u32 = 0;
    pub const GREEN: u32 = 2;
    pub const RED: u32 = 13;
    pub const YELLOW: u32 = 15;
    /// `Chat::Tell`
    pub const TELL: u32 = 257;
    /// `Chat::PetResponse`
    pub const PET_RESPONSE: u32 = 337;
}

/// The answer of a command that is in the table but whose port is still to come (not a C++ message).
pub const UNPORTED: &str = "This bot command is not ported yet.";

/// `BOT_COMMAND_CHAR`
pub const BOT_COMMAND_CHAR: u8 = b'^';

/// `BotCommandRecord`
#[derive(Clone, Debug)]
struct Rec {
    desc: &'static str,
    access: i16,
    func: &'static str,
}

/// `bot_command_list` and `bot_command_aliases` (zone/bot_command.cpp:56-57).
#[derive(Default)]
pub struct BotCommands {
    /// `bot_command_init` has run (it runs at the first `^`, the C++ runs it at boot)
    pub loaded: bool,
    /// false: no `bot_command_settings` table, `bot_command_dispatch` is `bot_command_not_avail`
    pub available: bool,
    /// `Mob::bot_attack_flags` by target entity id: the characters that ordered an attack on it and when
    /// the first order was given (`bot_attack_flag_timer`, 10 s). TODO(B5): the AI reads and clears them.
    pub attack_flags: std::collections::HashMap<u16, (Vec<u32>, u32)>,
    /// `Client::bot_owner_options` set since the zone booted: (character id, option) to value
    pub owner_opts: std::collections::HashMap<(u32, u16), bool>,
    recs: Vec<Rec>,
    /// name or alias to the record
    list: BTreeMap<String, usize>,
    /// alias to the name of its command
    aliases: BTreeMap<String, String>,
}

impl BotCommands {
    /// The table of `bot_command_add` calls (bot_command.cpp:73-242), every command under its own name with
    /// its default access, no aliases; what `bot_command_init` starts from.
    pub fn built_in() -> BotCommands {
        let mut cmds = BotCommands {
            available: true,
            ..Default::default()
        };
        for (n, d, a, f) in table::BOT_COMMANDS {
            if cmds.list.contains_key(*n) {
                continue;
            }
            cmds.list.insert((*n).to_string(), cmds.recs.len());
            cmds.aliases.insert((*n).to_string(), (*n).to_string());
            cmds.recs.push(Rec {
                desc: d,
                access: *a,
                func: f,
            });
        }
        cmds
    }

    /// `bot_command_aliases.find(arg)` and the aliases of its command: (the command's name when known, the
    /// aliases of that command in map order, its access).
    pub fn aliases_of(&self, arg: &str) -> Option<(Option<String>, Vec<String>, i16)> {
        let target = self.aliases.get(arg)?;
        let Some(&i) = self.list.get(target).filter(|_| !target.is_empty()) else {
            return Some((None, Vec::new(), 0));
        };
        let shown = self
            .aliases
            .iter()
            .filter(|(_, v)| v.eq_ignore_ascii_case(target))
            .map(|(k, _)| k.clone())
            .collect();
        Some((Some(target.clone()), shown, self.recs[i].access))
    }

    /// The access level of a command by name (tests).
    pub fn access_of(&self, name: &str) -> Option<i16> {
        self.list.get(name).map(|&i| self.recs[i].access)
    }
}

impl Server {
    /// `helper_command_disabled(bot_owner, rule_value, command)` (bot_command.cpp:650): the line for a command a rule
    /// turned off; true when it is off.
    pub(crate) fn bot_command_disabled(
        &mut self,
        id: u16,
        rule_value: bool,
        command: &str,
    ) -> bool {
        if !rule_value {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("Bot command {command} is not enabled on this server."),
            );
            return true;
        }
        false
    }

    /// `bot_command_init` (bot_command.cpp:65-304): the table, then the access levels and aliases of
    /// `bot_command_settings`; commands without a row are inserted, rows without a command deleted.
    /// False: the table could not be read and the running commands stay.
    pub async fn bot_command_init(&mut self) -> bool {
        let mut cmds = BotCommands::built_in();
        cmds.loaded = true;
        let table = self.db.t("bot_command_settings");
        // main.cpp:401: `database.DoesTableExist("bot_command_settings")`
        let Some(rows) = self
            .db
            .raw_ok(&format!(
                "SELECT `bot_command`, `access`, `aliases` FROM `{table}`"
            ))
            .await
        else {
            if self.bot_commands.loaded && self.bot_commands.available {
                return false;
            }
            cmds.available = false;
            self.set_bot_commands(cmds);
            return true;
        };
        let text =
            |c: &Option<Vec<u8>>| eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default());
        let mut settings: BTreeMap<String, (u8, Vec<String>)> = BTreeMap::new();
        for r in &rows {
            if r.len() < 3 {
                continue;
            }
            let e = settings.entry(text(&r[0])).or_default();
            e.0 = crate::gmcmd::to_int(&text(&r[1])) as u8;
            e.1 = text(&r[2])
                .split('|')
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .collect();
        }
        let orphaned: Vec<&String> = settings
            .keys()
            .filter(|k| !cmds.list.contains_key(*k))
            .collect();
        if !orphaned.is_empty() {
            let list: Vec<String> = orphaned
                .iter()
                .map(|k| format!("'{}'", k.replace('\'', "''")))
                .collect();
            // UpdateOrphanedBotCommandSettings (bot_database.cpp:150): a failed delete is not logged
            let deleted = self
                .db
                .raw_ok(&format!(
                    "DELETE FROM `{table}` WHERE `bot_command` IN ({})",
                    list.join(",")
                ))
                .await
                .is_some();
            if deleted {
                crate::log!(
                    Info,
                    "[{}] Orphaned Bot Command{} Deleted",
                    orphaned.len(),
                    if orphaned.len() == 1 { "" } else { "s" }
                );
            }
        }
        if self.rules.b("Bots:RunSpellTypeChecksOnBoot") {
            crate::log!(
                BotSpellTypeChecks,
                "Running SpellType checks. There may be some spells that are mislabeled as incorrect. Use this as a loose guideline."
            );
            self.bot_check_spells().await;
        }
        self.bot_map_commanded_spell_type_min_levels().await;
        // the C++ walks a copy of the list, in name order: an alias added below is not walked
        let names: Vec<(String, usize)> = cmds.list.iter().map(|(k, v)| (k.clone(), *v)).collect();
        let mut injected: Vec<String> = vec![];
        for (name, idx) in names {
            let Some((access, aliases)) = settings.get(&name) else {
                injected.push(format!("('{}',{})", name, cmds.recs[idx].access));
                continue;
            };
            cmds.recs[idx].access = i16::from(*access);
            for a in aliases {
                if cmds.list.contains_key(a) {
                    continue;
                }
                cmds.list.insert(a.clone(), idx);
                cmds.aliases.insert(a.clone(), name.clone());
            }
        }
        if !injected.is_empty() {
            // UpdateInjectedBotCommandSettings (bot_database.cpp:123), with join_pair's quoted pairs
            let added = self
                .db
                .raw_ok(&format!(
                    "REPLACE INTO `{table}`(`bot_command`, `access`) VALUES {}",
                    injected.join(",")
                ))
                .await
                .is_some();
            if added {
                crate::log!(
                    Info,
                    "[{}] New Bot Command{} Added",
                    injected.len(),
                    if injected.len() == 1 { "" } else { "s" }
                );
            }
        }
        self.set_bot_commands(cmds);
        true
    }

    /// The new table; the attack flags and owner options the C++ keeps outside it stay.
    fn set_bot_commands(&mut self, mut cmds: BotCommands) {
        cmds.attack_flags = std::mem::take(&mut self.bot_commands.attack_flags);
        cmds.owner_opts = std::mem::take(&mut self.bot_commands.owner_opts);
        self.bot_commands = cmds;
    }

    /// `bot_command_real_dispatch` (bot_command.cpp:349): 0 = ran, -1 = refused, -2 = not a bot command.
    pub async fn bot_command_dispatch(&mut self, id: u16, message: &[u8]) -> i32 {
        if !self.bot_commands.loaded {
            self.bot_command_init().await;
        }
        if !self.bot_commands.available {
            if let Some(c) = self.cl(id) {
                c.message(chat::YELLOW, "Bot commands not available.");
            }
            return -1;
        }
        let sep = Sep::new(message);
        let name: String = sep.a(0).chars().skip(1).collect();
        let Some(&idx) = self.bot_commands.list.get(&name) else {
            return -2;
        };
        let (access, func) = {
            let r = &self.bot_commands.recs[idx];
            (r.access, r.func)
        };
        let Some(admin) = self.cl(id).map(|c| c.admin) else {
            return -1;
        };
        if admin < access {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::YELLOW,
                    "Your access level is not high enough to use this bot command.",
                );
            }
            return -1;
        }
        Box::pin(self.run_bot_command(id, func, &sep)).await;
        0
    }

    /// The handler `func` names (the C++ function pointer).
    async fn run_bot_command(&mut self, id: u16, func: &str, sep: &Sep) {
        match func {
            "bot_command_help" => self.bot_command_help(id, sep),
            "bot_command_bot" => self.bot_command_bot(id, sep).await,
            "bot_command_camp" => self.bot_command_camp(id, sep).await,
            "bot_command_clone" => self.bot_command_clone(id, sep).await,
            "bot_command_create" => self.bot_command_create(id, sep).await,
            "bot_command_delete" => self.bot_command_delete(id, sep).await,
            "bot_command_list_bots" => self.bot_command_list_bots(id, sep).await,
            "bot_command_spawn" => self.bot_command_spawn(id, sep).await,
            "bot_command_stance" => self.bot_command_stance(id, sep).await,
            "bot_command_follow" => self.bot_command_follow(id, sep),
            "bot_command_guard" => self.bot_command_guard(id, sep),
            "bot_command_hold" => self.bot_command_hold(id, sep),
            "bot_command_attack" => self.bot_command_attack(id, sep),
            "bot_command_summon" => self.bot_command_summon(id, sep),
            "bot_command_pull" => self.bot_command_pull(id, sep),
            "bot_command_pet" => self.bot_command_pet(id, sep).await,
            "bot_command_pet_get_lost" => self.bot_command_pet_get_lost(id, sep).await,
            "bot_command_pet_remove" => self.bot_command_pet_remove(id, sep),
            "bot_command_pet_set_type" => self.bot_command_pet_set_type(id, sep).await,
            "bot_command_heal_rotation" => self.bot_command_heal_rotation(id, sep).await,
            "bot_command_heal_rotation_adaptive_targeting" => {
                self.bot_command_heal_rotation_adaptive_targeting(id, sep)
            }
            "bot_command_heal_rotation_add_member" => {
                self.bot_command_heal_rotation_add_member(id, sep)
            }
            "bot_command_heal_rotation_add_target" => {
                self.bot_command_heal_rotation_add_target(id, sep)
            }
            "bot_command_heal_rotation_adjust_critical" => {
                self.bot_command_heal_rotation_adjust_critical(id, sep)
            }
            "bot_command_heal_rotation_adjust_safe" => {
                self.bot_command_heal_rotation_adjust_safe(id, sep)
            }
            "bot_command_heal_rotation_casting_override" => {
                self.bot_command_heal_rotation_casting_override(id, sep)
            }
            "bot_command_heal_rotation_change_interval" => {
                self.bot_command_heal_rotation_change_interval(id, sep)
            }
            "bot_command_heal_rotation_clear_hot" => {
                self.bot_command_heal_rotation_clear_hot(id, sep)
            }
            "bot_command_heal_rotation_clear_targets" => {
                self.bot_command_heal_rotation_clear_targets(id, sep)
            }
            "bot_command_heal_rotation_create" => {
                self.bot_command_heal_rotation_create(id, sep).await
            }
            "bot_command_heal_rotation_delete" => {
                self.bot_command_heal_rotation_delete(id, sep).await
            }
            "bot_command_heal_rotation_fast_heals" => {
                self.bot_command_heal_rotation_fast_heals(id, sep)
            }
            "bot_command_heal_rotation_list" => self.bot_command_heal_rotation_list(id, sep),
            "bot_command_heal_rotation_remove_member" => {
                self.bot_command_heal_rotation_remove_member(id, sep)
            }
            "bot_command_heal_rotation_remove_target" => {
                self.bot_command_heal_rotation_remove_target(id, sep)
            }
            "bot_command_heal_rotation_reset_limits" => {
                self.bot_command_heal_rotation_reset_limits(id, sep)
            }
            "bot_command_heal_rotation_save" => self.bot_command_heal_rotation_save(id, sep).await,
            "bot_command_heal_rotation_set_hot" => self.bot_command_heal_rotation_set_hot(id, sep),
            "bot_command_heal_rotation_start" => self.bot_command_heal_rotation_start(id, sep),
            "bot_command_heal_rotation_stop" => self.bot_command_heal_rotation_stop(id, sep),
            "bot_command_depart" => self.bot_command_depart(id, sep).await,
            "bot_command_actionable" => self.bot_command_actionable(id, sep),
            "bot_command_class_race_list" => self.bot_command_class_race_list(id, sep),
            "bot_command_view_combos" => self.bot_command_view_combos(id, sep).await,
            "bot_command_click_item" => self.bot_command_click_item(id, sep),
            "bot_command_item_use" => self.bot_command_item_use(id, sep).await,
            "bot_command_surname" => self.bot_command_surname(id, sep).await,
            "bot_command_title" => self.bot_command_title(id, sep).await,
            "bot_command_suffix" => self.bot_command_suffix(id, sep).await,
            "bot_command_report" => self.bot_command_report(id, sep),
            "bot_command_toggle_ranged" => self.bot_command_toggle_ranged(id, sep).await,
            "bot_command_toggle_helm" => self.bot_command_toggle_helm(id, sep).await,
            "bot_command_follow_distance" => self.bot_command_follow_distance(id, sep).await,
            "bot_command_owner_option" => self.bot_command_owner_option(id, sep).await,
            "bot_command_inspect_message" => self.bot_command_inspect_message(id, sep).await,
            "bot_command_appearance" => self.bot_command_appearance(id, sep).await,
            "bot_command_beard_color" => {
                self.bot_command_look(id, sep, appearance::Look::BeardColor)
                    .await
            }
            "bot_command_beard_style" => {
                self.bot_command_look(id, sep, appearance::Look::BeardStyle)
                    .await
            }
            "bot_command_details" => {
                self.bot_command_look(id, sep, appearance::Look::Details)
                    .await
            }
            "bot_command_eyes" => self.bot_command_look(id, sep, appearance::Look::Eyes).await,
            "bot_command_face" => self.bot_command_look(id, sep, appearance::Look::Face).await,
            "bot_command_hair_color" => {
                self.bot_command_look(id, sep, appearance::Look::HairColor)
                    .await
            }
            "bot_command_hairstyle" => {
                self.bot_command_look(id, sep, appearance::Look::HairStyle)
                    .await
            }
            "bot_command_heritage" => {
                self.bot_command_look(id, sep, appearance::Look::Heritage)
                    .await
            }
            "bot_command_tattoo" => {
                self.bot_command_look(id, sep, appearance::Look::Tattoo)
                    .await
            }
            "bot_command_woad" => self.bot_command_look(id, sep, appearance::Look::Woad).await,
            "bot_command_stop_melee_level" => self.bot_command_stop_melee_level(id, sep).await,
            "bot_command_spelltype_ids" => self.bot_spell_type_window(id, sep, false),
            "bot_command_spelltype_names" => self.bot_spell_type_window(id, sep, true),
            "bot_command_spell_holds" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::Holds)
                    .await
            }
            "bot_command_spell_delays" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::Delays)
                    .await
            }
            "bot_command_spell_min_thresholds" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MinThresholds)
                    .await
            }
            "bot_command_spell_max_thresholds" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MaxThresholds)
                    .await
            }
            "bot_command_spell_resist_limits" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::ResistLimits)
                    .await
            }
            "bot_command_spell_aggro_checks" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::AggroChecks)
                    .await
            }
            "bot_command_spell_min_mana_pct" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MinManaPct)
                    .await
            }
            "bot_command_spell_max_mana_pct" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MaxManaPct)
                    .await
            }
            "bot_command_spell_min_hp_pct" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MinHpPct)
                    .await
            }
            "bot_command_spell_max_hp_pct" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::MaxHpPct)
                    .await
            }
            "bot_command_spell_idle_priority" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::IdlePriority)
                    .await
            }
            "bot_command_spell_engaged_priority" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::EngagedPriority)
                    .await
            }
            "bot_command_spell_pursue_priority" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::PursuePriority)
                    .await
            }
            "bot_command_spell_target_count" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::TargetCount)
                    .await
            }
            "bot_command_spell_announce_cast" => {
                self.bot_command_spell_family(id, sep, spell_family::Kind::AnnounceCast)
                    .await
            }
            "bot_command_spell_list" => self.bot_command_spell_list(id, sep).await,
            "bot_command_spell_settings_add" => {
                self.bot_command_spell_settings_add_update(id, sep, false)
                    .await
            }
            "bot_command_spell_settings_update" => {
                self.bot_command_spell_settings_add_update(id, sep, true)
                    .await
            }
            "bot_command_spell_settings_delete" => {
                self.bot_command_spell_settings_delete(id, sep).await
            }
            "bot_command_spell_settings_list" => {
                self.bot_command_spell_settings_list(id, sep).await
            }
            "bot_command_spell_settings_toggle" => {
                self.bot_command_spell_settings_toggle(id, sep).await
            }
            "bot_spell_info_dialogue_window" => self.bot_spell_info_window(id, sep).await,
            "bot_command_enforce_spell_list" => self.bot_command_enforce_spell_list(id, sep).await,
            "bot_command_behind_mob" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::BehindMob)
                    .await
            }
            "bot_command_max_melee_range" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::MaxMeleeRange)
                    .await
            }
            "bot_command_illusion_block" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::IllusionBlock)
                    .await
            }
            "bot_command_distance_ranged" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::DistanceRanged)
                    .await
            }
            "bot_command_sit_hp_percent" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::SitHpPercent)
                    .await
            }
            "bot_command_sit_in_combat" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::SitInCombat)
                    .await
            }
            "bot_command_sit_mana_percent" => {
                self.bot_command_base_toggle(id, sep, base_toggles::Kind::SitManaPercent)
                    .await
            }
            "bot_command_find_aliases" => self.bot_command_find_aliases(id, sep),
            "bot_command_bot_settings" => self.bot_command_bot_settings(id, sep).await,
            "bot_command_precombat" => self.bot_command_precombat(id, sep),
            "bot_command_set_assistee" => self.bot_command_set_assistee(id, sep),
            "bot_command_copy_settings" => self.bot_command_copy_settings(id, sep).await,
            "bot_command_default_settings" => self.bot_command_default_settings(id, sep).await,
            "bot_command_timer" => self.bot_command_timer(id, sep),
            "bot_command_blocked_buffs" => self.bot_command_blocked_buffs(id, sep, false).await,
            "bot_command_blocked_pet_buffs" => self.bot_command_blocked_buffs(id, sep, true).await,
            "bot_command_track" => self.bot_command_track(id, sep),
            "bot_command_discipline" => self.bot_command_discipline(id, sep).await,
            "bot_command_pick_lock" => self.bot_command_pick_lock(id, sep),
            "bot_command_pickpocket" => self.bot_command_pickpocket(id, sep).await,
            "bot_command_apply_poison" => self.bot_command_apply_poison(id, sep).await,
            "bot_command_dye_armor" => self.bot_command_dye_armor(id, sep).await,
            "bot_command_inventory_window" => self.bot_command_inventory_window(id, sep),
            "bot_command_update" => self.bot_command_update(id, sep),
            "bot_command_cast" => self.bot_command_cast(id, sep).await,
            "bot_command_taunt" => self.bot_command_taunt(id, sep).await,
            "bot_command_release" => self.bot_release_or_suspend(id, sep, false),
            "bot_command_suspend" => self.bot_release_or_suspend(id, sep, true),
            "bot_command_inventory" => self.bot_command_inventory(id, sep).await,
            "bot_command_inventory_give" => self.bot_command_inventory_give(id, sep).await,
            "bot_command_inventory_list" => self.bot_command_inventory_list(id, sep).await,
            "bot_command_inventory_remove" => self.bot_command_inventory_remove(id, sep).await,
            _ => {
                if let Some(c) = self.cl(id) {
                    c.message(chat::YELLOW, UNPORTED);
                }
            }
        }
    }

    /// The `^` branch of `Client::ChannelMessageReceived` (client.cpp:1232 and 1565): the dispatch when
    /// `Bots:Enabled`, then a script's EVENT_BOT_COMMAND or EVENT_SAY, else "Bot command '..' not recognized."; without the
    /// rule "Bots are disabled on this server.".
    pub(crate) async fn bot_chat_command(&mut self, id: u16, message: &[u8]) {
        if !self.rules.b("Bots:Enabled") {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Bots are disabled on this server.");
            }
            return;
        }
        if self.bot_command_dispatch(id, message).await != -2 {
            return;
        }
        let text = eq_db_repos::latin1_decode(message);
        let handled = if self.quest_player_has_sub(crate::quest::Event::BotCommand) {
            self.quest_event_player(crate::quest::Event::BotCommand, id, &text)
        } else if self.quest_player_has_sub(crate::quest::Event::Say) {
            self.quest_event_player(crate::quest::Event::Say, id, &text)
        } else {
            0
        };
        if handled == 0
            && !self.rules.b("Chat:SuppressCommandErrors")
            && let Some(c) = self.cl(id)
        {
            c.message(chat::RED, &format!("Bot command '{text}' not recognized."));
        }
    }

    /// `command_bot` (command.cpp:768): `#bot help` is `^help`. `#bot` alone is `^bot`; otherwise the characters of
    /// "#bot" are skipped (`find_first_not_of("#bot")`) and the next one is made the `^`. An unknown command goes to
    /// EVENT_BOT_COMMAND only (no EVENT_SAY here), and its answer of 0 is the error line.
    pub(crate) async fn command_bot(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("Bots:Enabled") {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Bots are disabled on this server.");
            }
            return;
        }
        let mut msg = sep.msg.clone();
        if msg != b"#bot" {
            let Some(i) = msg.iter().position(|b| !b"#bot".contains(b)) else {
                return;
            };
            msg.drain(..i);
        }
        msg[0] = b'^';
        if self.bot_command_dispatch(id, &msg).await != -2 {
            return;
        }
        let text = eq_db_repos::latin1_decode(&msg);
        let suppress = self.rules.b("Chat:SuppressCommandErrors");
        let unanswered = if self.quest_player_has_sub(crate::quest::Event::BotCommand) {
            self.quest_event_player(crate::quest::Event::BotCommand, id, &text) == 0
        } else {
            true
        };
        if unanswered
            && !suppress
            && let Some(c) = self.cl(id)
        {
            c.message(chat::RED, &format!("Bot command '{text}' not recognized."));
        }
    }

    /// `helper_command_alias_fail` (bot_command.cpp:711): true (and the message) when `alias`
    /// (`^create`) is not an alias of `command`.
    pub(crate) fn bot_alias_fail(
        &mut self,
        id: u16,
        handler: &str,
        alias: &str,
        command: &str,
    ) -> bool {
        let key: String = alias.chars().skip(1).collect();
        let ok = self
            .bot_commands
            .aliases
            .get(&key)
            .is_some_and(|c| c == command);
        if !ok && let Some(c) = self.cl(id) {
            c.message(
                chat::YELLOW,
                &format!("Undefined linker usage in {handler} ({key})"),
            );
        }
        !ok
    }

    /// `Client::Message(Chat::..)`
    pub(crate) fn bot_msg(&mut self, id: u16, color: u32, text: &str) {
        if let Some(c) = self.cl(id) {
            c.message(color, text);
        }
    }

    /// `helper_send_available_subcommands` (bot_command.cpp:766)
    pub(crate) async fn bot_send_subcommands(&mut self, id: u16, simile: &str, list: &[&str]) {
        self.bot_msg(
            id,
            chat::WHITE,
            &format!("Available {simile} management subcommands:"),
        );
        let admin = self.cl(id).map_or(0, |c| c.admin);
        let mut shown = 0;
        for sub in list {
            let Some(&i) = self.bot_commands.list.get(*sub) else {
                continue;
            };
            let (access, desc) = (
                self.bot_commands.recs[i].access,
                self.bot_commands.recs[i].desc,
            );
            if admin < access {
                continue;
            }
            let link = crate::data_bucket::saylink_text(
                &self.db,
                &format!("^{sub} help"),
                true,
                &format!("^{sub}"),
            )
            .await;
            self.bot_msg(id, chat::WHITE, &format!("{link} - {desc}"));
            shown += 1;
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{shown} bot subcommand{} listed.",
                if shown != 1 { "s" } else { "" }
            ),
        );
    }

    /// `bot_command_help` (bot_help.cpp:20)
    fn bot_command_help(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_help", &sep.a(0), "help") {
            return;
        }
        self.bot_msg(id, chat::WHITE, "Available EQEMu bot commands:");
        let admin = self.cl(id).map_or(0, |c| c.admin);
        let filter = sep.a(1);
        let mut lines = vec![];
        for (name, &i) in &self.bot_commands.list {
            // `command_iter.first.find(arg) == npos`
            if !filter.is_empty() && !name.contains(&filter) {
                continue;
            }
            let r = &self.bot_commands.recs[i];
            if admin < r.access {
                continue;
            }
            lines.push(format!("^{name} - {}", r.desc));
        }
        let mut shown = lines.len();
        for l in lines {
            self.bot_msg(id, chat::WHITE, &l);
        }
        if self.quest_player_has_sub(crate::quest::Event::BotCommand) {
            let text = eq_db_repos::latin1_decode(&sep.msg);
            let i = self.quest_event_player(crate::quest::Event::BotCommand, id, &text);
            if i >= 1 {
                shown += i as usize;
            }
        }
        self.bot_msg(
            id,
            chat::WHITE,
            &format!(
                "{shown} bot command{} listed.",
                if shown != 1 { "s" } else { "" }
            ),
        );
        self.bot_msg(
            id,
            chat::WHITE,
            "type ^command [help | usage] for more information",
        );
    }

    /// `bot_command_bot` (bot_bot.cpp:20)
    async fn bot_command_bot(&mut self, id: u16, sep: &Sep) {
        const SUB: &[&str] = &[
            "botappearance",
            "botcamp",
            "botclone",
            "botcreate",
            "botdelete",
            "botfollowdistance",
            "botinspectmessage",
            "botlist",
            "botoutofcombat",
            "botreport",
            "botspawn",
            "botstance",
            "botstopmeleelevel",
            "botsummon",
            "bottoggleranged",
            "bottogglehelm",
            "botupdate",
        ];
        if self.bot_alias_fail(id, "bot_command_bot", &sep.a(0), "bot") {
            return;
        }
        self.bot_send_subcommands(id, "bot", SUB).await;
    }
}

/// `helper_is_help_or_usage` (bot_command.cpp:733)
pub fn is_help_or_usage(arg: &str) -> bool {
    arg.eq_ignore_ascii_case("help") || arg.eq_ignore_ascii_case("usage")
}
