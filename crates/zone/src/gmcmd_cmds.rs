//! The GM commands themselves (zone/gm_commands/*.cpp) on the dispatcher of gmcmd.rs: #zone, #goto,
//! #summon, #kill, #damage, #depop, #depopzone, #repop, #summonitem, #giveitem, #npctypespawn,
//! #spawn, #reload (rules, quests), and under #set: level, gm, invulnerable, hide_me, hp, hp_full,
//! mana_full, endurance_full, skill, exp, aa_exp (aa only), time, weather; under #find: item,
//! npctype, zone; under #show: stats, npc_stats, who.
//!
//! #instance and #dz are in gmcmd_dz.rs, more commands in gmcmd_more.rs.
//!
//! Not ported (the command answers that it is not ported yet): every other command, set/show/find
//! sub command that no other gmcmd file handles. #goto and #summon of a player in another zone go through the world
//! server (`client_goto_player`, `summon_offline_player`); #show zone_status and #worldshutdown are in
//! gmcmd_rest33.rs and gmcmd_rest16.rs (the shutdown order goes to world). Messages that carry a saylink are plain text here.

use std::sync::Arc;

use eq_rof2::ops::OP_ClientUpdate;

use crate::Server;
use crate::client::ZoneMode;
use crate::combat::mob_health;
use crate::gmcmd::{Sep, commify, is_number, to_bool, to_float, to_int};
use crate::item_data::ItemDataExt;
use crate::npc::Npc;
use crate::worldserver::chat::WHITE;

/// SPELL_UNKNOWN
const SPELL_UNKNOWN: u16 = 0xFFFF;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tgt {
    Client(u16),
    Npc(u16),
}

impl Tgt {
    pub(crate) fn id(self) -> u16 {
        match self {
            Tgt::Client(i) | Tgt::Npc(i) => i,
        }
    }
}

/// `EQ::constants::GetWeatherTypeName`: "" past the three types
pub(crate) fn weather_type_name(weather: u8) -> &'static str {
    ["None", "Raining", "Snowing"]
        .get(usize::from(weather))
        .copied()
        .unwrap_or("")
}

/// The sub commands of `#set`, `#show` or `#find`: name, usage, function, aliases.
fn sub_table(
    parent: &str,
) -> &'static [(
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
)] {
    use crate::gmcmd_table::{FIND_COMMANDS, SET_COMMANDS, SHOW_COMMANDS};
    match parent {
        "set" => SET_COMMANDS,
        "show" => SHOW_COMMANDS,
        _ => FIND_COMMANDS,
    }
}

/// `command` (without the #) is an alias that cmd_parent rewrites to the sub command itself.
pub(crate) fn sub_alias(parent: &str, command: &str) -> bool {
    let command = format!("#{}", command.to_lowercase());
    let mut table = sub_table(parent).iter();
    // (`#find bot` is there with bots only: without them its alias rewrites nothing)
    table.any(|t| t.0 != "bot" && t.3.contains(&command.as_str()))
}

impl Server {
    /// Client::GetTarget as a client or an NPC
    pub(crate) fn gm_target(&self, id: u16) -> Option<Tgt> {
        let t = self.entity.clients.get(&id)?.combat.target?;
        if self.entity.clients.contains_key(&t) {
            Some(Tgt::Client(t))
        } else if self.entity.npcs.contains_key(&t) {
            Some(Tgt::Npc(t))
        } else {
            None
        }
    }

    /// `target && target->IsNPC()`: the targeted NPC, which a bot is not (`Bot::IsNPC()` is false, bot.h:326). The one
    /// check of every NPC-only GM command.
    pub(crate) fn gm_npc_target(&self, id: u16) -> Option<Tgt> {
        self.gm_target(id).filter(|t| match t {
            Tgt::Npc(n) => self.entity.npcs.get(n).is_some_and(|n| n.bot.is_none()),
            Tgt::Client(_) => true,
        })
    }

    pub(crate) fn gm_name(&self, t: Tgt) -> String {
        let n = match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map(|c| c.name.clone()),
            Tgt::Npc(i) => self
                .entity
                .npcs
                .get(&i)
                .map(|n| crate::chat::clean_mob_name(&n.name)),
        };
        eq_db_repos::latin1_decode(&n.unwrap_or_default())
    }

    /// Mob::GetTargetDescription (lower case "yourself" / "you" for the caller)
    pub(crate) fn target_desc(&self, from: u16, t: Tgt, you: bool) -> String {
        if t == Tgt::Client(from) {
            return if you { "You" } else { "yourself" }.into();
        }
        format!("{} ({})", self.gm_name(t), t.id())
    }

    /// For the `#` commands that read what queued saves hold: false (the GM is told) when they cannot
    /// be written now.
    pub(crate) async fn gm_saves_written(&mut self, id: u16) -> bool {
        let written = self.writer.flush_all().await.is_ok();
        if !written {
            self.gm_msg(id, "The database is unavailable.");
        }
        written
    }

    pub(crate) fn gm_msg(&mut self, id: u16, m: &str) {
        if let Some(c) = self.cl(id) {
            c.message(WHITE, m);
        }
    }

    /// A GM command's write: false, and the GM is told, when it failed (the command does not go on to
    /// say it worked).
    pub(crate) async fn gm_write(&mut self, id: u16, sql: &str) -> bool {
        if self.db.wrote(sql).await {
            return true;
        }
        self.gm_write_failed(id);
        false
    }

    pub(crate) fn gm_write_failed(&mut self, id: u16) {
        self.gm_msg(
            id,
            "That failed: the database could not be written. See the server log.",
        );
    }

    pub(crate) fn gm_position(&self, t: Tgt) -> [f32; 4] {
        match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or([0.0; 4], |c| c.position),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or([0.0; 4], |n| n.position),
        }
    }

    pub(crate) fn gm_max_hp(&self, t: Tgt) -> i64 {
        match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or(0, |c| c.max_hp),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0, |n| n.max_hp),
        }
    }

    /// Mob::SetHP and SendHPUpdate
    pub(crate) fn gm_set_hp(&mut self, t: Tgt, hp: i64) {
        match t {
            Tgt::Client(i) => {
                let Some(c) = self.entity.clients.get_mut(&i) else {
                    return;
                };
                c.set_hp(hp);
                let health = c.send_hp_update(true);
                self.send_health_to_targeters(i, health);
            }
            Tgt::Npc(i) => {
                let Some(n) = self.entity.npcs.get_mut(&i) else {
                    return;
                };
                n.current_hp = hp.min(n.max_hp);
                let packet = mob_health(i, n.current_hp, n.max_hp);
                for c in self
                    .entity
                    .clients
                    .values_mut()
                    .filter(|c| c.combat.target == Some(i))
                {
                    c.queue_connected(crate::vitals::mob_health_op(), packet.clone());
                }
            }
        }
    }

    /// Mob::GMMove for an NPC: the new place and its position update
    pub(crate) fn gm_move_npc(&mut self, nid: u16, to: [f32; 4]) {
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        n.position = to;
        // Mob::GMMove saves the guard spot: the NPC stays where it was put and does not walk home
        n.save_guard_spot(to);
        let p = crate::zone_npcs::npc_position_update(n);
        self.entity
            .queue_clients(None, false, OP_ClientUpdate, crate::pod::bytes(&p));
    }

    /// The command named by the C++ function, with the arguments of the line.
    pub(crate) async fn run_command(&mut self, id: u16, func: &str, sep: &Sep) {
        match func {
            "command_help" => self.command_help(id, sep).await,
            "command_zone" => self.cmd_zone(id, sep),
            "command_goto" => Box::pin(self.cmd_goto(id, sep)).await,
            "command_summon" => Box::pin(self.cmd_summon(id, sep)).await,
            "command_kill" => Box::pin(self.cmd_kill(id, sep)).await,
            "command_damage" => Box::pin(self.cmd_damage(id, sep)).await,
            "command_depop" => Box::pin(self.cmd_depop(id, sep)).await,
            "command_depopzone" => {
                let timers = sep.argnum > 0 && sep.is_number(1) && to_int(&sep.a(1)) != 0;
                self.gm_msg(
                    id,
                    &format!(
                        "Zone depopped{}.",
                        if timers {
                            " and spawn timers started"
                        } else {
                            ""
                        }
                    ),
                );
                Box::pin(self.zone_depop(timers)).await;
            }
            "command_repop" => {
                let forced = sep.argnum > 0 && sep.a(1).eq_ignore_ascii_case("force");
                self.gm_msg(
                    id,
                    &format!(
                        "Zone depopped, {}repopping now.",
                        if forced { "forcefully " } else { "" }
                    ),
                );
                Box::pin(self.zone_repop(forced)).await;
            }
            "command_summonitem" => Box::pin(self.cmd_item(id, sep, false)).await,
            "command_giveitem" => Box::pin(self.cmd_item(id, sep, true)).await,
            "command_gearup" => Box::pin(self.cmd_gearup(id, sep)).await,
            "command_npctypespawn" => Box::pin(self.cmd_npctypespawn(id, sep)).await,
            "command_spawn" => Box::pin(self.cmd_spawn(id, sep)).await,
            "command_reload" => Box::pin(self.cmd_reload(id, sep)).await,
            "command_scribespells" => Box::pin(self.cmd_scribespells(id, sep)).await,
            "command_memspell" => Box::pin(self.cmd_memspell(id, sep)).await,
            "command_unmemspell" => Box::pin(self.cmd_unmemspell(id, sep)).await,
            "command_castspell" => Box::pin(self.cmd_castspell(id, sep)).await,
            "command_unscribespells" => Box::pin(self.cmd_unscribespells(id)).await,
            "command_instance" => Box::pin(self.cmd_instance(id, sep)).await,
            "command_dz" => Box::pin(self.cmd_dz(id, sep)).await,
            "command_set" => Box::pin(self.cmd_parent(id, sep, "set")).await,
            "command_show" => Box::pin(self.cmd_parent(id, sep, "show")).await,
            "command_find" => Box::pin(self.cmd_parent(id, sep, "find")).await,
            _ => {
                if Box::pin(self.run_command_more(id, func, sep)).await {
                    return;
                }
                // the commands of gmcmd_gap_a.rs and gmcmd_gap_b.rs, tried one after the other like the rest
                if Box::pin(self.run_command_gaps(id, func, sep)).await {
                    return;
                }
                let name = sep.a(0);
                self.gm_msg(id, &format!("The command {name} is not ported yet."));
            }
        }
    }

    /// The gap handlers behind one small future: awaiting them straight from `run_command` put their large
    /// futures on its debug stack frame (the `castspell_runs_on_a_512_kb_stack` test).
    async fn run_command_gaps(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        Box::pin(self.run_command_gap_a(id, func, sep)).await
            || Box::pin(self.run_command_gap_b(id, func, sep)).await
    }

    async fn run_sub_gaps(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        Box::pin(self.run_sub_gap(id, func, sep)).await
    }

    /// command_set / command_show / command_find: the alias rewrite, then the sub command
    async fn cmd_parent(&mut self, id: u16, sep: &Sep, parent: &str) {
        let table = sub_table(parent);
        // command_find adds `#find bot` only `if (RuleB(Bots, Enabled))`
        let bots = self.rules.b("Bots:Enabled");
        let table: Vec<_> = table
            .iter()
            .filter(|t| bots || parent != "find" || t.0 != "bot")
            .collect();
        if sep.argnum == 0 && parent == "find" {
            for t in &table {
                self.gm_msg(id, &format!("Usage: #{parent} {}", t.1));
            }
            return;
        }
        let arg0 = sep.a(0).to_lowercase();
        // every alias before any name: the C++ takes them entry by entry, so `#showstats aas` ran `#show aas` with no
        // look at its level
        for &&(cmd, _usage, _func, aliases) in &table {
            if aliases.iter().any(|a| !a.is_empty() && *a == arg0) {
                let args: Vec<String> = (1..=sep.argnum).map(|i| sep.a(i)).collect();
                let rewrite = format!("#{parent} {cmd} {}", args.join(" "));
                Box::pin(self.send_gm_command(id, &rewrite, false)).await;
                self.gm_msg(
                    id,
                    &format!(
                        "{} is now located under #{parent}, using {rewrite}.",
                        sep.a(0)
                    ),
                );
                return;
            }
        }
        for &&(cmd, _usage, func, _aliases) in &table {
            if cmd == sep.a(1).to_lowercase() {
                Box::pin(self.run_sub(id, func, sep)).await;
                return;
            }
        }
        self.gm_msg(
            id,
            &format!("Command not found. Usage: #{parent} [command]"),
        );
        for t in &table {
            self.gm_msg(id, &format!("Usage: #{parent} {}", t.1));
        }
    }

    async fn run_sub(&mut self, id: u16, func: &str, sep: &Sep) {
        match func {
            "SetLevel" => Box::pin(self.set_level_cmd(id, sep)).await,
            "SetGM" => self.set_gm_cmd(id, sep),
            "SetInvulnerable" => Box::pin(self.set_invul_cmd(id, sep)).await,
            "SetHideMe" => Box::pin(self.set_hide_me_cmd(id, sep)).await,
            "SetHP" => self.set_hp_cmd(id, sep),
            "SetHPFull" => self.set_hp_full_cmd(id),
            "SetManaFull" | "SetEnduranceFull" => self.set_full_cmd(id, func == "SetManaFull"),
            "SetSkill" => Box::pin(self.set_skill_cmd(id, sep)).await,
            "SetEXP" => Box::pin(self.set_exp_cmd(id, sep)).await,
            "SetAAEXP" => Box::pin(self.set_aa_exp_cmd(id, sep)).await,
            "SetTime" => self.set_time_cmd(id, sep),
            "SetWeather" => self.set_weather_cmd(id, sep),
            "FindItem" => Box::pin(self.find_item(id, sep)).await,
            "FindNPCType" => Box::pin(self.find_npctype(id, sep)).await,
            "FindZone" => self.find_zone(id, sep),
            "ShowStats" => self.show_stats(id, false),
            "ShowNPCStats" => self.show_stats(id, true),
            "ShowWho" => Box::pin(self.show_who(id, sep)).await,
            "ShowZoneStatus" => self.show_zone_status(id),
            _ => {
                if Box::pin(self.run_sub_more(id, func, sep)).await {
                    return;
                }
                if Box::pin(self.run_sub_gaps(id, func, sep)).await {
                    return;
                }
                let name = sep.a(1);
                self.gm_msg(id, &format!("The sub command {name} is not ported yet."));
            }
        }
    }

    // ---- movement -----------------------------------------------------------------------

    /// Client::MovePC / ProcessMovePC / ZonePC for the modes the commands use (ZoneSolicited,
    /// ZoneToSafeCoords, GMSummon, GMHiddenSummon). Dragged corpses, buyers, sharding
    /// and the instance routing are not ported.
    pub(crate) fn zone_pc(
        &mut self,
        id: u16,
        zone_id: u32,
        instance_id: u32,
        to: [f32; 4],
        ignore_restrictions: u8,
        mode: ZoneMode,
    ) {
        // ProcessMovePC: a trader that is moved stops trading
        self.trader_end_trader_now(id);
        self.cheat_set_exempt(id, crate::cheat_manager::Exempt::Port, true);
        let (cur_zone, cur_inst, version, safe) = match self.zone.as_ref() {
            Some(z) => (z.zone_id, z.instance_id, z.instance_version, z.safe_points),
            None => return,
        };
        let zone_id = if zone_id == 0 { cur_zone } else { zone_id };
        if self.move_within_zone(id, zone_id, instance_id, to, mode) {
            return;
        }
        if mode == ZoneMode::GMSummon {
            self.gm_msg_yellow(id, "You have been summoned by a GM!");
        }
        let Some(row) = self
            .store
            .zone_with_fallback(&self.rules, zone_id, i32::from(version))
        else {
            self.gm_msg(id, "Invalid zone number specified");
            return;
        };
        let same = zone_id == cur_zone && instance_id == cur_inst;
        let heading_hint = row.safe_heading;
        let _ = heading_hint;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut to = to;
        match mode {
            ZoneMode::ZoneToSafeCoords => to = safe,
            ZoneMode::GMSummon | ZoneMode::GMHiddenSummon => {
                c.position = to;
                c.zone_summon_location = to;
                c.zonesummon_id = zone_id as u16;
                c.zonesummon_ignorerestrictions = 1;
            }
            ZoneMode::Rewind => {
                c.message(
                    crate::worldserver::chat::YELLOW,
                    "Rewinding to previous location.",
                );
                c.zone_summon_location = to;
                c.zonesummon_id = zone_id as u16;
                c.zonesummon_ignorerestrictions = ignore_restrictions;
            }
            ZoneMode::ZoneSolicited => {
                c.zone_summon_location = to;
                c.zonesummon_id = zone_id as u16;
                c.zonesummon_ignorerestrictions = ignore_restrictions;
            }
            _ => return,
        }
        c.zone_mode = mode;
        // RequestClientZoneChange_Struct {zone_id u16, instance_id u16, y, x, z, heading, type u32}
        let mut b = (zone_id as u16).to_le_bytes().to_vec();
        b.extend((instance_id as u16).to_le_bytes());
        for v in [to[1], to[0], to[2], to[3]] {
            b.extend(v.to_le_bytes());
        }
        b.extend(1u32.to_le_bytes());
        c.queue(eq_rof2::ops::OP_RequestClientZoneChange, b);
        if same {
            // the client does not send OP_ZoneChange for its own zone: forget the summon
            c.zone_mode = ZoneMode::ZoneUnsolicited;
            c.zone_summon_location = [0.0; 4];
            c.zonesummon_id = 0;
            c.zonesummon_ignorerestrictions = 0;
        }
    }

    pub(crate) fn gm_msg_yellow(&mut self, id: u16, m: &str) {
        if let Some(c) = self.cl(id) {
            c.message(crate::worldserver::chat::YELLOW, m);
        }
    }

    fn cmd_zone(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #zone [Zone ID|Zone Short Name] [X] [Y] [Z]");
            return;
        }
        let input = sep.a(1);
        let numeric = !input.is_empty()
            && input
                .trim_start_matches('-')
                .bytes()
                .all(|b| b.is_ascii_digit());
        let zone_id;
        if numeric {
            zone_id = to_int(&input) as u32;
            if zone_id != 0 && self.store.zone_name(zone_id).is_none() {
                self.gm_msg(id, &format!("Could not find zone by id [{zone_id}]"));
                return;
            }
        } else {
            zone_id = self.store.zone_id(&input);
            if zone_id == 0 {
                self.gm_msg(id, &format!("Could not find zone by short_name [{input}]"));
                return;
            }
        }
        if numeric && zone_id == 0 {
            self.gm_msg(id, "Sending you to the safe coordinates of this zone.");
            let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
            self.zone_pc(id, 0, instance, [0.0; 4], 0, ZoneMode::ZoneToSafeCoords);
            return;
        }
        let version = self.zone.as_ref().map_or(0, |z| z.instance_version);
        let heading = self
            .store
            .zone_with_fallback(&self.rules, zone_id, 0)
            .map_or(0.0, |z| z.safe_heading);
        let _ = version;
        let n = |i: usize| {
            if sep.is_number(i) {
                to_float(&sep.a(i))
            } else {
                0.0
            }
        };
        let mode = if sep.is_number(2) {
            ZoneMode::ZoneSolicited
        } else {
            ZoneMode::ZoneToSafeCoords
        };
        self.zone_pc(id, zone_id, 0, [n(2), n(3), n(4), heading], 0, mode);
    }

    async fn cmd_goto(&mut self, id: u16, sep: &Sep) {
        let args = sep.argnum;
        let player = args > 0 && !sep.is_number(1);
        let position = sep.is_number(1) && sep.is_number(2) && sep.is_number(3);
        let target = if args == 0 { self.gm_target(id) } else { None };
        if !player && !position && target.is_none() {
            for l in [
                "Usage: #goto [x y z] [h]",
                "Usage: #goto [player_name]",
                "Usage: #goto (Target required)",
            ] {
                self.gm_msg(id, l);
            }
            return;
        }
        let (zone, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        if player {
            let name = sep.a(1);
            let found = self
                .entity
                .by_name(&eq_db_repos::latin1_encode(&name))
                .or_else(|| self.client_by_name_ci(&name));
            if let Some(t) = found {
                let p = self.gm_position(Tgt::Client(t));
                self.zone_pc(id, zone, inst, p, 0, ZoneMode::ZoneSolicited);
                self.gm_msg(id, &format!("Going to player {name} in the same zone."));
            } else if self.client_goto_player(id, &name).await {
                self.gm_msg(id, &format!("Going to player {name} in a different zone."));
            } else {
                self.gm_msg(id, &format!("Player {name} could not be found."));
            }
        } else if position {
            let heading = if is_number(&sep.a(4)) {
                to_float(&sep.a(4))
            } else {
                self.entity.clients.get(&id).map_or(0.0, |c| c.position[3])
            };
            let p = [
                to_float(&sep.a(1)),
                to_float(&sep.a(2)),
                to_float(&sep.a(3)),
                heading,
            ];
            self.zone_pc(id, zone, inst, p, 0, ZoneMode::ZoneSolicited);
        } else if let Some(t) = target {
            let p = self.gm_position(t);
            self.zone_pc(id, zone, inst, p, 0, ZoneMode::ZoneSolicited);
            let d = self.target_desc(id, t, false);
            self.gm_msg(id, &format!("Going to {d} in the same zone."));
        }
    }

    pub(crate) fn client_by_name_ci(&self, name: &str) -> Option<u16> {
        self.entity
            .clients
            .iter()
            .find(|(_, c)| eq_db_repos::latin1_decode(&c.name).eq_ignore_ascii_case(name))
            .map(|(&i, _)| i)
    }

    async fn cmd_summon(&mut self, id: u16, sep: &Sep) {
        let args = sep.argnum;
        if args == 0 && self.gm_target(id).is_none() {
            self.gm_msg(
                id,
                "Usage: #summon - Summon your target, if you have one, to your position",
            );
            self.gm_msg(
                id,
                "Usage: #summon [Character Name] - Summon a character by name to your position",
            );
            return;
        }
        let mut t = Some(Tgt::Client(id));
        if args == 1 {
            let name = sep.a(1);
            if !self.gm_saves_written(id).await {
                return;
            }
            let rows = self
                .db
                .raw(&format!(
                    "SELECT `id` FROM `{}` WHERE `name` = '{}' LIMIT 1",
                    self.db.t("character_data"),
                    name.replace('\\', "\\\\").replace('\'', "''")
                ))
                .await;
            if rows.is_empty() {
                self.gm_msg(id, &format!("Character '{name}' does not exist."));
                return;
            }
            match self.client_by_name_ci(&name) {
                Some(s) => t = Some(Tgt::Client(s)),
                None => {
                    self.summon_offline_player(id, &name);
                    return;
                }
            }
        } else if let Some(x) = self.gm_target(id) {
            t = Some(x);
        }
        let Some(t) = t else {
            self.gm_msg(id, "You must have a target to summon.");
            return;
        };
        if t == Tgt::Client(id) {
            self.gm_msg(id, "You cannot summon yourself.");
            return;
        }
        let me = self.gm_position(Tgt::Client(id));
        let (zone, inst, long) = self.zone.as_ref().map_or((0, 0, String::new()), |z| {
            (z.zone_id, z.instance_id, z.long_name.clone())
        });
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Summoning {d} to {:.2}, {:.2}, {:.2} in {long} ({zone}).",
                me[0], me[1], me[2]
            ),
        );
        match t {
            Tgt::Client(s) => {
                let hidden = self.entity.clients.get(&id).is_some_and(|c| c.gm_hide_me);
                let mode = if hidden {
                    ZoneMode::GMHiddenSummon
                } else {
                    ZoneMode::GMSummon
                };
                self.zone_pc(s, zone, inst, me, 2, mode);
            }
            Tgt::Npc(n) => self.gm_move_npc(n, me),
        }
    }

    // ---- combat -------------------------------------------------------------------------

    async fn cmd_kill(&mut self, id: u16, sep: &Sep) {
        if !sep.is_number(1) && self.gm_target(id).is_none() {
            self.gm_msg(id, "#kill - Kills your target");
            self.gm_msg(id, "#kill [entity_id] - Kills the entity ID you provided");
            return;
        }
        let (t, by_id) = if sep.is_number(1) {
            let e = to_int(&sep.a(1)) as u16;
            let t = if self.entity.clients.contains_key(&e) {
                Some(Tgt::Client(e))
            } else if self.entity.npcs.contains_key(&e) {
                Some(Tgt::Npc(e))
            } else {
                None
            };
            (t, e)
        } else {
            (self.gm_target(id), 0)
        };
        let Some(t) = t else {
            self.gm_msg(
                id,
                "You must have a target or supply an entity ID to use this command.",
            );
            return;
        };
        let my_status = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if let Tgt::Client(i) = t
            && self
                .entity
                .clients
                .get(&i)
                .is_some_and(|c| c.admin > my_status)
        {
            return;
        }
        if t != Tgt::Client(id) {
            let d = self.target_desc(id, t, false);
            self.gm_msg(
                id,
                &format!(
                    "Killing {d}{}.",
                    if by_id != 0 { " by entity id" } else { "" }
                ),
            );
        }
        // Mob::Kill: Death(this, 0, SPELL_UNKNOWN, HandtoHand) with no killer; a client's
        // invulnerable flag does not stop it
        if let Tgt::Client(i) = t
            && let Some(c) = self.entity.clients.get_mut(&i)
        {
            c.gminvul = false;
        }
        // Death(this, ...): the NPC is its own killer, `SkillHandtoHand`, no damage
        if let Tgt::Npc(i) = t {
            let hit = eq_formulas::combat::DamageHitInfo {
                skill: 28,
                ..Default::default()
            };
            Box::pin(self.npc_death(i, i, &hit, None, None)).await;
            return;
        }
        let hp = match t {
            Tgt::Client(i) => self.entity.clients.get(&i).map_or(0, |c| c.combat_hp()),
            Tgt::Npc(i) => self.entity.npcs.get(&i).map_or(0, |n| n.current_hp),
        };
        self.apply_spell_damage(0, t.id(), hp.max(0) + 20, SPELL_UNKNOWN, true)
            .await;
    }

    async fn cmd_damage(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #damage [Amount]");
            return;
        }
        let Some(t) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use #damage.");
            return;
        };
        let amount = to_int(&sep.a(1));
        // Mob::Damage adds the attacker to the NPC's hate list with the damage (the corpse and the
        // loot go to whoever has the most damage on it)
        self.spell_hate(id, t.id(), 0, amount);
        // `target->Damage(c, damage, SPELL_UNKNOWN, SkillHandtoHand, false)`: a plain hit of that skill (the packet's
        // type is the skill, no "non-melee damage" line), not a spell's damage
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: amount,
            // EQ::skills::SkillHandtoHand (28); the packet's type is its entry of the damage type table (4)
            skill: 28,
            ..Default::default()
        };
        self.apply_melee_damage(id, t.id(), &hit).await;
    }

    async fn cmd_depop(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(n)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let timer = sep.is_number(1) && to_int(&sep.a(1)) != 0;
        let d = self.target_desc(id, Tgt::Npc(n), false);
        self.gm_msg(
            id,
            &format!(
                "Depopping {d}{}.",
                if timer {
                    " and starting their spawn timer"
                } else {
                    ""
                }
            ),
        );
        self.npc_depop(n, timer).await;
    }

    // ---- items --------------------------------------------------------------------------

    /// #summonitem and #giveitem (they differ in who gets the item)
    async fn cmd_item(&mut self, id: u16, sep: &Sep, give: bool) {
        let to = if give {
            match self.gm_target(id) {
                Some(Tgt::Client(t)) => t,
                _ => {
                    self.gm_msg(id, "You must target a player to use this command.");
                    return;
                }
            }
        } else {
            id
        };
        let usage = "Usage: #summonitem [item id | link] [charges] [augment_one_id] [augment_two_id] [augment_three_id] [augment_four_id] [augment_five_id] [augment_six_id] (Charges and augments are optional.)";
        let usage = if give {
            usage.replace("summonitem", "giveitem")
        } else {
            usage.into()
        };
        let mut augs = [0u32; 6];
        let item_id;
        let msg = &sep.msg;
        let open = msg.iter().position(|&b| b == 0x12);
        let close = msg.iter().rposition(|&b| b == 0x12);
        // SAY_LINK_BODY_SIZE (RoF2): action(1) item(5) augments(6 * 5) ...
        const BODY: usize = 56;
        if let (Some(o), Some(cl)) = (open, close)
            && o != cl
            && msg.len() - o > BODY
        {
            let body = &msg[o + 1..o + 1 + BODY];
            let hex = |from: usize| link_hex(&body[from..from + 5]);
            item_id = hex(1);
            for (i, a) in augs.iter_mut().enumerate() {
                *a = hex(6 + i * 5);
            }
        } else if !sep.is_number(1) {
            self.gm_msg(id, &usage);
            return;
        } else {
            item_id = to_int(&sep.a(1)) as u32;
        }
        if item_id == 0 {
            self.gm_msg(id, "Enter a valid item ID.");
            return;
        }
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.gm_msg(id, &format!("Item ID {item_id} does not exist."));
            return;
        };
        let status = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if i16::from(item.MinStatus) > status {
            self.gm_msg(
                id,
                &format!(
                    "Insufficient status to summon this item, current status is {status}, required status is {}.",
                    item.MinStatus
                ),
            );
            return;
        }
        let mut charges = -1i16;
        if sep.argnum >= 2 && sep.is_number(2) {
            charges = to_int(&sep.a(2)) as i16;
        }
        for (i, aug) in augs.iter_mut().enumerate() {
            if sep.argnum >= 3 + i && sep.is_number(3 + i) && !(i == 5 && sep.argnum != 8) {
                *aug = to_int(&sep.a(3 + i)) as u32;
            }
        }
        self.summon_item(
            to,
            item_id,
            charges,
            augs,
            false,
            crate::inventory_profile::invslot::slotCursor as u16,
            (0, 0, 0),
        )
        .await;
        let name = item.name();
        if give {
            let d = self.target_desc(id, Tgt::Client(to), false);
            self.gm_msg(id, &format!("You have given {name} to {d}."));
        } else {
            self.gm_msg(id, &format!("You have summoned {name}."));
        }
    }

    // ---- NPCs ---------------------------------------------------------------------------

    async fn cmd_npctypespawn(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #npctypespawn [NPC ID] [Faction ID]");
            return;
        }
        let npc_id = to_int(&sep.a(1)) as u32;
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(z) = self.zone.as_mut() else { return };
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let t = self
            .db
            .load_npc_types_data(&mut table, npc_id, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(t) = t else {
            self.gm_msg(id, &format!("NPC ID {npc_id} was not found."));
            return;
        };
        let pos = self.gm_position(Tgt::Client(id));
        let (t, level_roll) = self.npc_roll_level(Arc::clone(&t));
        let mut npc = Npc::new(t, 0, pos, level_roll);
        // the faction argument (SetNPCFactionID) is not ported
        let faction = 0;
        npc.save_guard_spot(npc.position);
        self.npc_add_loot_table(&mut npc).await;
        self.npc_add_spells(&mut npc).await;
        let nid = self.add_npc(npc);
        let name = self
            .entity
            .npcs
            .get(&nid)
            .map(|n| eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&n.name)))
            .unwrap_or_default();
        self.gm_msg(
            id,
            &format!(
                "Spawned {name} ({npc_id}){}.",
                if faction != 0 {
                    format!(" on the Faction ({faction})")
                } else {
                    String::new()
                }
            ),
        );
    }

    /// #spawn: NPC::SpawnNPC. A missing gender is the race's default (Mob::GetDefaultGender), "-" or
    /// any other text is 0; the NPC keeps the HP argument (1 when it is missing).
    async fn cmd_spawn(&mut self, id: u16, sep: &Sep) {
        let usage = [
            "Usage: #spawn [Name]",
            "Optional Usage: #spawn [Name] [Race] [Level] [Texture] [Health] [Gender] [Class] [Primary Model] [Secondary Model] [Merchant ID] [Body Type]",
            "Name Format: NPCFirstname_NPCLastname - All numbers in a name are stripped and \"_\" characters become a space.",
            "Note: Using \"-\" for gender will autoselect the gender for the race. Using \"-\" for HP will use the calculated maximum HP.",
        ];
        if sep.argnum == 0 {
            for l in usage {
                self.gm_msg(id, l);
            }
            return;
        }
        if self.client_by_name_ci(&sep.a(1)).is_some() {
            self.gm_msg(
                id,
                "You cannot spawn a mob with the same name as a character!",
            );
            return;
        }
        let a = Sep::new(sep.plus(1).as_bytes());
        let num = |i: usize, default: i64| {
            if a.is_number(i) {
                to_int(&a.a(i))
            } else {
                default
            }
        };
        let hp = to_int(&a.a(4));
        let hp = if a.is_number(4) && hp > 0 && hp <= 2_100_000_000 {
            hp
        } else {
            1
        };
        let t = crate::npc_types::NpcType {
            name: a.a(0).chars().take(60).collect(),
            current_hp: hp,
            max_hp: hp,
            race: num(1, 1) as u16,
            gender: if a.a(5).is_empty() {
                crate::default_gender::default_gender(num(1, 1) as u16, 0xFF)
            } else {
                num(5, 0) as u8
            },
            class_: num(6, 1) as u8,
            deity: 1,
            level: num(2, 1) as u8,
            texture: num(3, 0) as u8,
            runspeed: 1.25,
            d_melee_texture1: num(7, 0) as u32,
            d_melee_texture2: num(8, 0) as u32,
            merchanttype: num(9, 0) as u32,
            bodytype: num(10, 0) as u8,
            ..Default::default()
        };
        let pos = self.gm_position(Tgt::Client(id));
        let mut npc = Npc::new(Arc::new(t), 0, pos, None);
        npc.save_guard_spot(npc.position);
        let nid = self.add_npc(npc);
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let mut lines = vec![
            format!("Name | {}", eq_db_repos::latin1_decode(&n.name)),
            format!("Level | {}", n.level),
            format!("Health | {}", n.max_hp),
            // `GetRaceIDName(race) (race)`, `GetClassIDName(class) (class)`, `GetGenderName(gender) (gender)`
            format!("Race | {} ({})", crate::names::race_name(n.race), n.race),
            format!(
                "Class | {} ({})",
                crate::names::class_name(n.class_),
                n.class_
            ),
            format!(
                "Gender | {} ({})",
                crate::gmcmd_set2::gender_name(n.gender),
                n.gender
            ),
            format!("Texture | {}", n.texture),
        ];
        // NPC::SpawnNPC: the optional lines, then the closing one
        let (w1, w2, merchant, body) = (
            n.d_melee_texture1,
            n.d_melee_texture2,
            n.npc_type.merchanttype,
            n.bodytype,
        );
        if w1 != 0 || w2 != 0 {
            lines.push(format!(
                "Weapon Item Number | Primary: {w1} Secondary: {w2}"
            ));
        }
        if merchant != 0 {
            lines.push(format!("Merchant ID | {merchant}"));
        }
        if body != 0 {
            let name = crate::gm_names::BODY_TYPE_NAMES
                .iter()
                .find(|(i, _)| *i == u32::from(body))
                .map_or("UNKNOWN BODY TYPE", |(_, n)| n);
            lines.push(format!("Body Type | {name} ({body})"));
        }
        lines.push("New NPC spawned!".into());
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    /// `SetEXP(ExpSource::GM, GetEXP(), amount)`: the AA experience of `#set exp aa` and `#set aa_exp aa`
    async fn gm_set_aa_exp(&mut self, t: u16, amount: u32) {
        let Some(exp) = self.entity.clients.get(&t).map(|c| c.pp.exp) else {
            return;
        };
        let (source, exp) = (crate::death::EXP_SOURCE_GM, u64::from(exp));
        crate::client_packet::heap(|| {
            self.client_set_exp_and_aa(t, source, exp, u64::from(amount), false)
        })
        .await;
    }

    async fn set_aa_exp_cmd(&mut self, id: u16, sep: &Sep) {
        let usage = "Usage: #set aa_exp [aa|group|raid] [Amount]";
        if sep.argnum < 3 || !sep.is_number(3) {
            self.gm_msg(id, usage);
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let kind = sep.a(2).to_lowercase();
        if !["aa", "group", "raid"].contains(&kind.as_str()) {
            self.gm_msg(id, usage);
            return;
        }
        let amount = to_int(&sep.a(3)) as u32;
        let group = match kind.as_str() {
            "aa" => {
                self.gm_set_aa_exp(t, amount).await;
                ""
            }
            "group" | "raid" => {
                // SetLeadershipEXP(amount, GetRaidEXP()) / SetLeadershipEXP(GetGroupEXP(), amount)
                if let Some(c) = self.entity.clients.get_mut(&t) {
                    let (g, r) = (
                        u64::from(c.pp.group_leadership_exp),
                        u64::from(c.pp.raid_leadership_exp),
                    );
                    let (g, r) = if kind == "group" {
                        (u64::from(amount), r)
                    } else {
                        (g, u64::from(amount))
                    };
                    crate::leadership::set_leadership_exp(c, g, r);
                }
                if kind == "group" { "Group " } else { "Raid " }
            }
            _ => unreachable!(),
        };
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} {group}AA Experience.",
                if t == id { "have" } else { "has" },
                commify(i64::from(amount))
            ),
        );
    }

    // ---- reload -------------------------------------------------------------------------

    /// #reload rules / quests (and #rq). The C++ sends the request to the world server, which
    /// answers every zone (or this one); here this zone reloads at once.
    async fn cmd_reload(&mut self, id: u16, sep: &Sep) {
        let arg0 = sep.a(0);
        let what = if arg0.contains("#rq") {
            "quest".to_string()
        } else if arg0.contains("#rl") {
            "logs".to_string()
        } else if arg0.contains("#opcode") {
            "opcodes".to_string()
        } else {
            sep.a(1).to_lowercase()
        };
        let global = sep.a(2) == "global" || sep.a(3) == "global";
        let how = |g: bool| if g { "globally" } else { "locally" };
        match what.as_str() {
            "rules" => {
                self.gm_msg(
                    id,
                    &format!(
                        "Attempting to reload [Rules] {} from command [#reload rules]",
                        how(global)
                    ),
                );
                if global {
                    self.send_reload(crate::hot_reload::kind::RULES, true);
                } else {
                    for l in self
                        .server_reload(crate::hot_reload::kind::RULES, Some(id))
                        .await
                    {
                        self.gm_msg(id, &l);
                    }
                }
            }
            "spells" | "items" | "npctypes" => {
                use crate::hot_reload::kind;
                let k = match what.as_str() {
                    "spells" => kind::SPELLS,
                    "npctypes" => kind::NPC_TYPES,
                    _ => kind::ITEMS,
                };
                self.gm_msg(
                    id,
                    &format!("Attempting to reload [{what}] {}", how(global)),
                );
                if global {
                    self.send_reload(k, true);
                } else {
                    for l in self.server_reload(k, Some(id)).await {
                        self.gm_msg(id, &l);
                    }
                }
            }
            "status" => {
                let m = format!(
                    "Content generation {}, {} background load(s) running, quest script watcher {}",
                    self.content_gen,
                    self.reload_jobs.len(),
                    if self.cfg.quest_watch { "on" } else { "off" }
                );
                self.gm_msg(id, &m);
            }
            "quest" | "quests" => {
                self.gm_msg(
                    id,
                    &format!(
                        "Attempting to reload [Quests] {} from command [#reload quest]",
                        how(global)
                    ),
                );
                use crate::hot_reload::kind;
                let reset = sep.a(2) == "reset" || sep.a(3) == "reset";
                let k = if reset {
                    kind::QUESTS_TIMER_RESET
                } else {
                    kind::QUESTS
                };
                if sep.a(2) == "hard" {
                    // the C++ way: the script thread and its Lua state are rebuilt, timers are lost
                    self.quests_stop();
                    // entity_list.ClearAreas (worldserver.cpp:4643)
                    self.quest_prox.areas.clear();
                    self.quests_start(true);
                    self.quest_flush_boxed().await;
                } else if global {
                    self.send_reload(k, true);
                } else {
                    for l in self.server_reload(k, Some(id)).await {
                        self.gm_msg(id, &l);
                    }
                }
            }
            _ => {
                // the types of ServerReload (gmcmd_rest32.rs); an unknown one lists them
                if !Box::pin(self.reload_by_slug(id, sep)).await {
                    self.send_reload_command_messages(id);
                }
            }
        }
    }

    // ---- #set ---------------------------------------------------------------------------

    async fn set_level_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set level [Level]");
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let level = to_int(&sep.a(2)) as u8;
        let status = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if t != Tgt::Client(id)
            && i64::from(status) < self.rules.i("GM:MinStatusToLevelTarget") as i64
        {
            self.gm_msg(
                id,
                "Your status is not high enough to change another person's level.",
            );
            return;
        }
        match t {
            Tgt::Client(i) => {
                Box::pin(self.client_set_level(i, level)).await;
                // the command's own `t->CastToClient()->SendLevelAppearance()`: the glow, to everybody near
                self.npc_level_glow(i);
            }
            Tgt::Npc(i) => self.npc_set_level(i, level),
        }
    }

    /// `NPC::SetLevel`: a higher level shows the level-up glow (`Mob::SendLevelAppearance`), then the zone is
    /// told the new level (AppearanceType::WhoLevel)
    pub(crate) fn npc_set_level(&mut self, id: u16, level: u8) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let up = level > n.level;
        n.level = level;
        if up {
            self.npc_level_glow(id);
        }
        // AppearanceType::WhoLevel
        self.send_appearance(id, 1, u32::from(level), true);
    }

    /// `Mob::SendLevelAppearance`: the level-up glow around an NPC (or a bot)
    pub(crate) fn npc_level_glow(&mut self, id: u16) {
        {
            // LevelAppearance_Struct: spawn id, then (parm, value a, value b) five times, parms 0x4D..0x51
            let p: [u32; 16] = [
                u32::from(id),
                0x4D,
                1,
                0,
                0x4E,
                2,
                0,
                0x4F,
                1,
                1,
                0x50,
                1,
                1,
                0x51,
                2,
                0,
            ];
            let b: Vec<u8> = p.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.entity
                .queue_close_clients(id, false, 200.0, eq_rof2::ops::OP_LevelAppearance, &b);
        }
    }

    /// Client::SetLevel(level, command = true), the skill caps and the who-level appearance
    pub(crate) async fn client_set_level(&mut self, i: u16, level: u8) {
        let Some(c) = self.entity.clients.get_mut(&i) else {
            return;
        };
        let old_level = c.pp.level;
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let r = &self.rules.formula;
        let exp_for = |l: u16| self.rules.f().exp_for_level(&m, r, l);
        let out = c.set_level(level, true, exp_for, &self.combat_data, &self.rules);
        let (class, lvl) = (c.class_, c.level);
        let mut skills = c.pp.skills;
        let mut reduced: Vec<Vec<u8>> = vec![];
        let mut saves: Vec<(u32, usize, u16)> = vec![];
        let cid = c.character_id;
        for (s, v) in skills
            .iter_mut()
            .enumerate()
            .take(crate::zonedb::MAX_PP_SKILL)
        {
            let max = u32::from(self.combat_data.cap(class, lvl, s));
            if *v > max {
                // `SetSkill` tells the client: OP_SkillUpdate {skill, value}
                let mut b = (s as u32).to_le_bytes().to_vec();
                b.extend(max.to_le_bytes());
                reduced.push(b);
                // SetSkill saves the row (`flush_skill_saves`)
                saves.push((cid, s, max as u16));
            }
            *v = (*v).min(max);
        }
        for b in reduced {
            c.queue(eq_rof2::ops::OP_SkillUpdate, b);
        }
        c.pp.skills = skills;
        // the exp bar follows the new level (SetEXP's tail)
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        crate::death::send_exp_bar(c, &m, &self.rules);
        // `SetSkill` saves each row, in the character's own queue (so a later `#set skill` lands after it)
        for (cid, skill, value) in saves {
            let sql = format!(
                "REPLACE INTO `{}` (id, skill_id, value) VALUES ({cid}, {skill}, {value})",
                self.db.t("character_skills")
            );
            self.queue_sql(cid, sql).await;
        }
        let done = !out.is_empty();
        for (typ, v) in out {
            self.send_appearance(
                i,
                typ,
                u32::from_le_bytes(v[..4].try_into().unwrap_or([0; 4])),
                false,
            );
        }
        if !done {
            return;
        }
        // the command: free AA points, the level-up quest event, who list and the character save
        self.auto_grant_aa_points(i);
        let new_level = self
            .entity
            .clients
            .get(&i)
            .map_or(old_level, |c| c.pp.level);
        if new_level > old_level {
            self.quest_event_player(
                crate::quest::Event::LevelUp,
                i,
                &(new_level - old_level).to_string(),
            );
        }
        if let Some(name) = self
            .entity
            .clients
            .get(&i)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
        {
            self.raid_update_level(&name, new_level as u8);
        }
        self.guild_member_level_update(i);
        // Client::SetLevel (exp.cpp:989): DoTributeUpdate
        Box::pin(self.do_tribute_update(i)).await;
        self.client_update_who(i, 0);
        self.client_save_character_data(i).await;
    }

    fn set_gm_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set gm [on|off]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let flag = to_bool(&sep.a(2));
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        c.pp.gm = u8::from(flag);
        c.items.inv.set_gm_inventory(flag);
        c.message(
            WHITE,
            &format!(
                "You are {} flagged as a GM.",
                if flag { "now" } else { "no longer" }
            ),
        );
        // AppearanceType::GM = 20
        self.send_appearance(t, 20, u32::from(flag), true);
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(
                id,
                &format!(
                    "{d} is {} flagged as a GM.",
                    if flag { "now" } else { "no longer" }
                ),
            );
        }
    }

    async fn set_invul_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set invulnerable [on|off]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let flag = to_bool(&sep.a(2));
        let Some(account) = self.entity.clients.get(&t).map(|c| c.account_id) else {
            return;
        };
        if !self
            .gm_write(
                id,
                &format!(
                    "UPDATE `{}` SET `invulnerable` = {} WHERE `id` = {account}",
                    self.db.t("account"),
                    u8::from(flag)
                ),
            )
            .await
        {
            return;
        }
        // only once stored: it would be gone at the next zone
        if let Some(c) = self.entity.clients.get_mut(&t) {
            c.gminvul = flag;
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} now {}vulnerable.",
                if t == id { "are" } else { "is" },
                if flag { "in" } else { "" }
            ),
        );
    }

    async fn set_hide_me_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set hide_me [on|off]");
            return;
        }
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0);
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) if gm => t,
            _ => id,
        };
        let flag = to_bool(&sep.a(2));
        let Some(admin) = self.entity.clients.get(&t).map(|c| c.admin) else {
            return;
        };
        if !self.set_hide_me(t, flag).await {
            self.gm_write_failed(id);
            return;
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} now {}visible to players below a status level of {admin}.",
                if t == id { "are" } else { "is" },
                if flag { "in" } else { "" }
            ),
        );
    }

    fn set_hp_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set hp [Amount]");
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let hp = to_int(&sep.a(2)).min(self.gm_max_hp(t));
        self.gm_set_hp(t, hp);
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("Set {d} to {} Health.", commify(hp)));
    }

    fn set_hp_full_cmd(&mut self, id: u16) {
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let max = self.gm_max_hp(t);
        self.gm_set_hp(t, max);
        let d = self.target_desc(id, t, false);
        self.gm_msg(id, &format!("Set {d} to full Health ({}).", commify(max)));
    }

    /// #set mana_full / endurance_full (SetManaFull, SetEnduranceFull): the target mob (an NPC too, or the GM) is
    /// filled and told "Set <who> to full Mana (<n>)."
    fn set_full_cmd(&mut self, id: u16, mana: bool) {
        let t = self.any_target(id);
        if mana && let Tgt::Npc(i) = t {
            // Mob::CalcMaxMana first
            self.npc_refresh_max_mana(i);
        }
        let full = match t {
            Tgt::Client(i) => self.entity.clients.get_mut(&i).map(|c| {
                let max = if mana { c.max_mana } else { c.max_end };
                if mana {
                    c.set_mana(max);
                } else {
                    c.set_endurance(max);
                }
                max
            }),
            Tgt::Npc(i) => self.entity.npcs.get_mut(&i).map(|n| {
                let max = if mana { n.max_mana } else { n.max_end };
                if mana {
                    n.mana = max;
                } else {
                    n.endurance = max;
                }
                max
            }),
        };
        let Some(full) = full else { return };
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Set {d} to full {} ({}).",
                if mana { "Mana" } else { "Endurance" },
                commify(full)
            ),
        );
    }

    async fn set_skill_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(2) || !sep.is_number(3) {
            self.gm_msg(id, "Usage: #set skill [Skill ID] [Skill Value]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let (skill, value) = (to_int(&sep.a(2)), to_int(&sep.a(3)) as u16);
        // HIGHEST_SKILL (and the skills a fork adds)
        let highest_skill = self.highest_skill() as i64;
        if !(0..=highest_skill).contains(&skill) {
            self.gm_msg(id, "Usage: #set skill [Skill ID] [Skill Value]");
            self.gm_msg(id, &format!("Skill ID: 0 to {highest_skill}"));
            return;
        }
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let max = self
            .combat_data
            .client_cap(c.class_, c.class_mask, c.level, skill as usize);
        let value = value.min(max);
        // Client::SetSkill: the value, OP_SkillUpdate {skill_id u32, value u32} and the character_skills row
        self.set_skill(t, skill as usize, value).await;
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            // EQ::skills::GetSkillName: the name of the skill, empty past the table
            let name = crate::gm_names::SKILL_NAMES
                .iter()
                .find(|(k, _)| i64::from(*k) == skill)
                .map_or("", |(_, n)| *n);
            self.gm_msg(id, &format!("Set {name} ({skill}) to {value} for {d}."));
        }
    }

    async fn set_exp_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(3) {
            self.gm_msg(id, "Usage: #set exp [aa|exp] [Amount]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let kind = sep.a(2).to_lowercase();
        let (is_aa, is_exp) = (kind == "aa", kind == "exp");
        if !is_aa && !is_exp {
            self.gm_msg(id, "Usage: #set exp [aa|exp] [Amount]");
            return;
        }
        let amount = to_int(&sep.a(3)) as u32;
        if is_aa {
            self.gm_set_aa_exp(t, amount).await;
        } else {
            self.client_set_exp(t, amount, crate::death::EXP_SOURCE_GM)
                .await;
        }
        let d = self.target_desc(id, Tgt::Client(t), true);
        self.gm_msg(
            id,
            &format!(
                "{d} now {} {} {}experience.",
                if t == id { "have" } else { "has" },
                commify(i64::from(amount)),
                if is_aa { "AA " } else { "" }
            ),
        );
    }

    /// Client::SetEXP(set_exp, same AA): the gain or loss message, then the level the experience is worth (the level
    /// messages, the experience bar and the GM line are `death::set_exp`'s)
    pub(crate) async fn client_set_exp(&mut self, t: u16, set_exp: u32, source: u8) {
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        let (old_exp, old_level) = (c.pp.exp, c.level);
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let r = &self.rules.formula;
        let span = u64::from(
            self.rules
                .f()
                .exp_for_level(&m, r, u16::from(old_level) + 1)
                .saturating_sub(self.rules.f().exp_for_level(&m, r, u16::from(old_level))),
        );
        // the experience a mod (a rule's rate for the source) lets through is what is compared and told
        let (xp, _) = crate::death::mod_set_exp(
            &self.rules,
            &m,
            source,
            (u64::from(old_exp), u64::from(set_exp)),
            (u64::from(c.pp.expAA), u64::from(c.pp.expAA)),
            false,
        );
        let new_exp = xp.min(u64::from(u32::MAX));
        if new_exp > u64::from(old_exp) {
            c.combat.exp_gain = Some((new_exp - u64::from(old_exp), 0));
        }
        crate::death::set_exp(
            c,
            &self.combat_data,
            &self.rules,
            u64::from(set_exp),
            source,
        );
        if new_exp < u64::from(old_exp) {
            self.send_exp_lost_message(t, u64::from(old_exp) - new_exp, span);
        }
        self.send_exp_message(t);
        // EVENT_LEVEL_UP / EVENT_LEVEL_DOWN, EVENT_EXP_GAIN; the new level to the zone, the guild and world
        self.client_exp_changed(t, old_level, old_exp).await;
    }

    fn set_time_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set time [Hour] [Minute]");
            let tod = self
                .zone
                .as_ref()
                .and_then(|z| z.zone_time.get_current_eq_time_of_day(crate::unix_now()));
            if let Some(t) = tod {
                self.gm_msg(
                    id,
                    &format!(
                        "It is currently {}.",
                        zone_time_string(t.hour.saturating_sub(1), t.minute)
                    ),
                );
            }
            return;
        }
        let hours = (to_int(&sep.a(2)).clamp(0, 24)) as u8;
        let minutes = if sep.is_number(3) {
            to_int(&sep.a(3)).clamp(0, 59) as u8
        } else {
            0
        };
        self.gm_msg(
            id,
            &format!(
                "Setting world time to {}.",
                zone_time_string(hours, minutes)
            ),
        );
        self.zone_set_time(hours, minutes, true);
    }

    fn set_weather_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #weather [0|1|2] - [Off|Rain|Snow]");
            self.gm_msg(
                id,
                "Usage: #weather 3 [Type] [Intensity] - Manually set weather type and intensity",
            );
            return;
        }
        let Some(z) = self.zone.as_mut() else { return };
        // WeatherTypes: None 0, Raining 1, Snowing 2
        let mut p = [0u8; 8];
        let msg;
        if sep.argnum == 2 {
            let w = to_int(&sep.a(2)) as u8;
            let (m, intensity) = match w {
                2 => ("Snowflakes begin to fall from the sky.", 2),
                1 => ("Raindrops begin to fall from the sky.", 1),
                _ => ("The sky clears.", 0),
            };
            z.zone_weather = if w == 1 || w == 2 { w } else { 0 };
            if w == 2 {
                p[0] = 2;
            }
            if z.zone_weather != 0 {
                p[4] = intensity;
            }
            msg = m.to_string();
        } else if sep.argnum == 4 {
            let command = to_int(&sep.a(2)) as u8;
            if z.zone_weather == 0 {
                let (w, intensity, m);
                if command > 2 {
                    w = to_int(&sep.a(3)) as u8;
                    intensity = to_int(&sep.a(4)) as u8;
                    m = format!(
                        "Sending {} ({w}) with an intensity of {intensity}.",
                        weather_type_name(w)
                    );
                } else if command == 2 {
                    (w, intensity, m) =
                        (2, 2, "Snowflakes begin to fall from the sky.".to_string());
                } else if command == 1 {
                    (w, intensity, m) = (1, 1, "Raindrops begin to fall from the sky.".to_string());
                } else {
                    (w, intensity, m) = (0, 0, String::new());
                }
                z.zone_weather = w;
                if w != 1 {
                    p[0] = w;
                }
                p[4] = intensity;
                msg = m;
            } else {
                let m = match z.zone_weather {
                    2 => {
                        p[0] = 1;
                        "The sky clears as the snow stops falling."
                    }
                    1 => "The sky clears as the rain ceases to fall.",
                    _ => "The sky clears.",
                };
                z.zone_weather = 0;
                msg = m.to_string();
            }
        } else {
            return;
        }
        self.gm_msg(id, &msg);
        self.queue_clients_weather(&p);
    }

    // ---- #find --------------------------------------------------------------------------

    async fn find_item(&mut self, id: u16, sep: &Sep) {
        let items = self.db.t("items");
        if sep.is_number(2) {
            let item_id = to_int(&sep.a(2)) as u32;
            self.load_items(vec![item_id]).await;
            match self.get_item(item_id) {
                Some(i) => {
                    let name = i.name();
                    self.gm_msg(id, &format!("X | {name} ({item_id})"));
                }
                None => self.gm_msg(id, &format!("Item ID {item_id} not found")),
            }
            return;
        }
        let crit = sep.plus(2).to_lowercase();
        let rows = self
            .db
            .raw(&format!(
                "SELECT `id`, `name` FROM {items} WHERE LOWER(`name`) LIKE '%{}%' ORDER BY id ASC LIMIT 50",
                escape(&crit)
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(
                id,
                &format!("No items were found matching '{}'.", sep.plus(2)),
            );
            return;
        }
        let cell =
            |c: &Option<Vec<u8>>| eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default());
        for r in &rows {
            self.gm_msg(id, &format!("X | {} ({})", cell(&r[1]), cell(&r[0])));
        }
        if rows.len() == 50 {
            self.gm_msg(
                id,
                &format!("50 Items found matching '{}', max reached.", sep.plus(2)),
            );
        } else {
            self.gm_msg(
                id,
                &format!(
                    "{} Item{} found matching '{}'.",
                    rows.len(),
                    if rows.len() != 1 { "s" } else { "" },
                    sep.plus(2)
                ),
            );
        }
    }

    async fn find_npctype(&mut self, id: u16, sep: &Sep) {
        let crit = sep.plus(2);
        let filter = if sep.is_number(2) {
            format!("id = {}", to_int(&sep.a(2)) as u32)
        } else {
            format!("`name` LIKE '%{}%'", escape(&crit))
        };
        let rows = self
            .db
            .raw(&format!(
                "SELECT `id`, `name` FROM {} WHERE {filter} ORDER BY `id` ASC LIMIT 50",
                self.db.t("npc_types")
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(id, &format!("No NPCs matching '{crit}' were found."));
            return;
        }
        let can_spawn = self
            .gm_commands
            .status_of("npctypespawn")
            .is_some_and(|s| self.entity.clients.get(&id).is_some_and(|c| c.admin >= s));
        let cell =
            |c: &Option<Vec<u8>>| eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default());
        for r in &rows {
            let spawn = if can_spawn { " | Spawn" } else { "" };
            self.gm_msg(id, &format!("NPC {} | {}{spawn}", cell(&r[0]), cell(&r[1])));
        }
        if rows.len() == 50 {
            self.gm_msg(
                id,
                &format!("50 NPCs found matching '{crit}', max reached."),
            );
        } else {
            self.gm_msg(
                id,
                &format!(
                    "{} NPC{} found matching '{crit}'.",
                    rows.len(),
                    if rows.len() != 1 { "s" } else { "" }
                ),
            );
        }
    }

    fn find_zone(&mut self, id: u16, sep: &Sep) {
        let crit = sep.plus(2).to_lowercase();
        let mut lines = vec![];
        for z in &self.store.zones {
            let hit = if sep.is_number(2) {
                i64::from(z.zoneidnumber) == to_int(&sep.a(2))
            } else {
                z.short_name.to_lowercase().contains(&crit)
                    || z.long_name.to_lowercase().contains(&crit)
            };
            if hit && z.version == 0 {
                lines.push(format!(
                    "{} | {} ({})",
                    z.zoneidnumber, z.long_name, z.short_name
                ));
            }
        }
        lines.truncate(50);
        if lines.is_empty() {
            self.gm_msg(
                id,
                &format!("No zones were found matching '{}'.", sep.plus(2)),
            );
            return;
        }
        let n = lines.len();
        for l in lines {
            self.gm_msg(id, &l);
        }
        self.gm_msg(
            id,
            &format!(
                "{n} Zone{} found matching '{}'.",
                if n != 1 { "s" } else { "" },
                sep.plus(2)
            ),
        );
    }

    // ---- #show --------------------------------------------------------------------------

    /// #show stats / npc_stats: a short form of Mob::ShowStats
    pub(crate) fn show_stats(&mut self, id: u16, npc_only: bool) {
        let t = if npc_only {
            self.gm_npc_target(id)
        } else {
            self.gm_target(id)
        };
        let t = match (t, npc_only) {
            (Some(Tgt::Npc(n)), _) => Tgt::Npc(n),
            (_, true) => {
                self.gm_msg(id, "You must target an NPC to use this command.");
                return;
            }
            (Some(x), false) => x,
            (None, false) => Tgt::Client(id),
        };
        let lines = match t {
            // Bot::IsNPC() is false: Mob::ShowStats takes the client / bot branch
            Tgt::Npc(i) if self.entity.npcs.get(&i).is_some_and(|n| n.bot.is_some()) => {
                self.show_bot_stats(id, i);
                return;
            }
            Tgt::Npc(i) => {
                self.npc_show_stats(id, i);
                return;
            }
            Tgt::Client(i) => {
                // Mob::ShowStats of a player: the stats window (or its chat form)
                if self.entity.clients.contains_key(&i) {
                    self.show_client_stats(id, i);
                    return;
                }
                let Some(c) = self.entity.clients.get(&i) else {
                    return;
                };
                vec![
                    format!(
                        "Client | {} | ID: {}",
                        eq_db_repos::latin1_decode(&c.name),
                        i
                    ),
                    format!(
                        "Level: {} | Class: {} | Race: {} | Gender: {}",
                        c.level, c.class_, c.race, c.gender
                    ),
                    format!(
                        "Health: {} / {} | Mana: {} / {} | Endurance: {} / {}",
                        commify(c.combat_hp()),
                        commify(c.max_hp),
                        commify(c.mana),
                        commify(c.max_mana),
                        commify(c.endurance),
                        commify(c.max_end)
                    ),
                    format!(
                        "Location: {:.2}, {:.2}, {:.2} | Heading: {:.2}",
                        c.position[0], c.position[1], c.position[2], c.position[3]
                    ),
                ]
            }
        };
        for l in lines {
            self.gm_msg(id, &l);
        }
    }

    /// #show who: characters that logged in during the last 10 minutes (no saylinks)
    async fn show_who(&mut self, id: u16, sep: &Sep) {
        if !self.gm_saves_written(id).await {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT cd.name, cd.zone_id, cd.level, cd.race, cd.class, \
                 COALESCE((SELECT a.status FROM `{a}` a WHERE a.id = cd.account_id LIMIT 1), 0) \
                 FROM `{cd}` cd WHERE cd.last_login > ({sql_unix} - 600) ORDER BY cd.name",
                a = self.db.t("account"),
                cd = self.db.t("character_data"),
                sql_unix = eq_clock::sql_unix_time()
            ))
            .await;
        if rows.is_empty() {
            return;
        }
        let crit = sep.a(2).to_lowercase();
        let cell =
            |c: &Option<Vec<u8>>| eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default());
        self.gm_msg(id, "Players in EverQuest:");
        self.gm_msg(id, "------------------------------");
        let mut found = 0;
        for r in &rows {
            let zone = self
                .store
                .zone_name(to_int(&cell(&r[1])) as u32)
                .unwrap_or("unknown")
                .to_string();
            let name = cell(&r[0]);
            if !crit.is_empty()
                && !name.to_lowercase().contains(&crit)
                && !zone.to_lowercase().contains(&crit)
            {
                continue;
            }
            let status = to_int(&cell(&r[5]));
            self.gm_msg(
                id,
                &format!(
                    "{}[{} {}] {name} ({}) zone: {zone}",
                    if status != 0 {
                        format!("* {status} * ")
                    } else {
                        String::new()
                    },
                    cell(&r[2]),
                    cell(&r[4]),
                    cell(&r[3])
                ),
            );
            found += 1;
        }
        self.gm_msg(
            id,
            &format!(
                "{found} {}{}.",
                if found == 1 { "player" } else { "players" },
                if crit.is_empty() {
                    String::new()
                } else {
                    format!(" matching '{crit}'")
                }
            ),
        );
    }
}

impl Server {
    /// Zone::SetTime(hour, minute, update_world): with `update_world` the time goes to world
    /// (ServerOP_SetWorldTime), which sets it for every zone and syncs them back, and this zone follows world's
    /// time again; without it this zone keeps the time itself ("localized") and its clients get it at once.
    pub(crate) fn zone_set_time(&mut self, hour: u8, minute: u8, update_world: bool) {
        if !self.world.connected() {
            return;
        }
        let Some(z) = self.zone.as_mut() else { return };
        let now = crate::unix_now();
        let Some(mut t) = z.zone_time.get_current_eq_time_of_day(now) else {
            return;
        };
        t.minute = minute;
        t.hour = hour.wrapping_add(1);
        if update_world {
            let p = crate::structs::emu::eqTimeOfDay {
                start_eqtime: t,
                start_realtime: now,
            };
            z.is_zone_time_localized = false;
            // ServerOP_SetWorldTime
            self.world.send(0x200B, crate::pod::bytes(&p));
            return;
        }
        z.zone_time.set_current_eq_time_of_day(t, now);
        z.is_zone_time_localized = true;
        if let Some(t) = z.zone_time.get_current_eq_time_of_day(now) {
            self.queue_clients_time_of_day(&t);
        }
    }
}

/// A hex field of a say link body (`std::stoul(.., 16)` over the field): 0 when it is not hex. The
/// field is read as the bytes the client sent. Fixed: it was cut out of the decoded text by byte
/// position, and a body with a byte over 0x7f (two bytes once decoded) cut a character in half.
pub(crate) fn link_hex(field: &[u8]) -> u32 {
    std::str::from_utf8(field)
        .ok()
        .and_then(|t| u32::from_str_radix(t, 16).ok())
        .unwrap_or(0)
}

/// Strings::ZoneTime(hour, minute)
pub(crate) fn zone_time_string(hour: u8, minute: u8) -> String {
    // Strings::ZoneTime: two digits, 12 for a multiple of 12, PM from hour 13 (noon reads AM)
    format!(
        "{:02}:{minute:02} {}",
        if hour.is_multiple_of(12) {
            12
        } else {
            hour % 12
        },
        if hour >= 13 { "PM" } else { "AM" }
    )
}

/// Strings::Escape for the LIKE searches
pub(crate) fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

// ---- #scribespells / #unscribespells (zone/gm_commands/scribespells.cpp, unscribespells.cpp) ----

/// EQ::skills::SkillTigerClaw
pub(crate) const SKILL_TIGER_CLAW: i32 = 52;

impl Server {
    /// The client the command works on: the GM's player target, else the caller.
    pub(crate) fn gm_client_target(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) if self.entity.clients.get(&id).is_some_and(|c| c.get_gm()) => t,
            _ => id,
        }
    }

    async fn cmd_memspell(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #memspell [Spell ID] [Spell Gem]");
            return;
        }
        let t = self.gm_client_target(id);
        let spell = to_int(&sep.a(1)) as u16;
        let Some(name) = self.spells.get(spell).map(|s| s.name.clone()) else {
            self.gm_msg(id, &format!("Spell ID {spell} could not be found."));
            return;
        };
        let Some(empty) = self.find_empty_mem_slot(t) else {
            let d = self.target_desc(id, Tgt::Client(t), true);
            let verb = if t == id { "do" } else { "does" };
            self.gm_msg(
                id,
                &format!("{d} {verb} not have a place to memorize {name} ({spell})."),
            );
            return;
        };
        let gem = if sep.is_number(2) {
            to_int(&sep.a(2)) as usize
        } else {
            empty
        };
        if gem > crate::spell_book::SPELL_GEM_COUNT {
            self.gm_msg(
                id,
                &format!(
                    "Spell Gems range from 0 to {}.",
                    crate::spell_book::SPELL_GEM_COUNT
                ),
            );
            return;
        }
        self.client_mem_spell(t, spell, gem).await;
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(
                id,
                &format!("{name} ({spell}) memorized to spell gem {gem} for {d}."),
            );
        }
    }

    async fn cmd_unmemspell(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #unmemspell [Spell ID]");
            return;
        }
        let t = self.gm_client_target(id);
        let spell = to_int(&sep.a(1)) as u16;
        let Some(name) = self.spells.get(spell).map(|s| s.name.clone()) else {
            self.gm_msg(id, &format!("Spell ID {spell} could not be found."));
            return;
        };
        let d = self.target_desc(id, Tgt::Client(t), false);
        let Some(gem) = self.find_memmed_spell(t, spell) else {
            let verb = if t == id { "do" } else { "does" };
            self.gm_msg(
                id,
                &format!("{d} {verb} not have {name} ({spell}) memorized."),
            );
            return;
        };
        self.client_unmem_spell(t, gem).await;
        if t != id {
            self.gm_msg(
                id,
                &format!("{name} ({spell}) unmemorized for {d} from spell gem {gem}."),
            );
        }
    }

    async fn cmd_castspell(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #castspell [Spell ID]  [Instant (0 = False, 1 = True, Default is 1 if Unused)]",
            );
            return;
        }
        let spell = to_int(&sep.a(1)) as u32;
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            self.gm_msg(id, "Invalid Spell ID.");
            return;
        };
        // a corpse is a target too (a rez aimed at it); `gm_target` only knows clients and NPCs
        let corpse = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .and_then(|t| self.entity.corpses.get(&t).map(|c| (t, c)))
            .map(|(t, c)| {
                let name =
                    String::from_utf8_lossy(&crate::pod::cstr(&c.spawn.spawn.name)).into_owned();
                let clean = crate::chat::clean_mob_name(name.as_bytes());
                (t, format!("{} ({t})", String::from_utf8_lossy(&clean)))
            });
        let target = self.gm_target(id).unwrap_or(Tgt::Client(id));
        let target_id = corpse.as_ref().map_or(target.id(), |c| c.0);
        let instant = if sep.is_number(2) {
            to_int(&sep.a(2)) != 0
        } else {
            true
        };
        // SpellFinished called directly (from_casted_spell false) asks the zone restrictions and then the checks on the
        // target itself (spells.cpp:2453-2462); a cast spell did that at its start
        // on the target DetermineSpellTargets settles on (a self spell: the caster; a point blank area, a ring and a beam:
        // none, which DoCastingChecksOnTarget lets through, spells.cpp:753-768); a spell with no target is refused (with
        // its message) by SpellFinished itself, before these checks
        let refused = instant
            && match self.spell_aim(id, target_id, &entry) {
                None => false,
                Some(aim) => {
                    let area_self = matches!(entry.formula.target_type, 2 | 4 | 44 | 45);
                    self.zone_restrictions_fail(id, &entry)
                        || (!area_self && self.target_restriction_fails(id, aim, &entry))
                }
            };
        if refused {
            // the command still reports the cast, as upstream does after SpellFinished returns false
        } else if instant {
            self.spell_finished_false = false;
            Box::pin(self.spell_finished(id, target_id, &entry)).await;
            // SpellFinished(spell_id, t) takes the spell's endurance cost too (spells.cpp:2772-2777; CastingSlot::Item,
            // no mana): a discipline's cast here drains the GM like a real one
            const ITEM_SLOT: i32 = 22;
            if !self.spell_finished_false {
                Box::pin(self.script_spell_costs(id, &entry, ITEM_SLOT, 0, false)).await;
            }
        } else {
            Box::pin(self.cast_spell_from_item_slot(
                id,
                target_id,
                &entry,
                -1,
                entry.formula.cast_time,
            ))
            .await;
        }
        let d = match corpse {
            Some(c) => c.1,
            None => self.target_desc(id, target, false),
        };
        self.gm_msg(
            id,
            &format!(
                "Cast {} ({}) on {}{}.",
                entry.name,
                entry.id,
                d,
                if instant { " instantly" } else { "" }
            ),
        );
    }

    async fn cmd_scribespells(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #scribespells [Max Level] [Min Level]");
            return;
        }
        let t = self.gm_client_target(id);
        let rule_max = self.rules.i("Character:MaxLevel") as u8;
        let mut max_level = to_int(&sep.a(1)) as u8;
        let mut min_level = if sep.is_number(2) {
            to_int(&sep.a(2)) as u8
        } else {
            1
        };
        if !self.entity.clients.get(&id).is_some_and(|c| c.get_gm()) {
            max_level = max_level.min(rule_max);
            min_level = min_level.min(rule_max);
        }
        if max_level < 1 || min_level < 1 {
            self.gm_msg(
                id,
                "Maximum Level and Minimum Level must be greater than 0.",
            );
            return;
        }
        if min_level > max_level {
            self.gm_msg(id, "Maximum Level must be greater than Minimum Level.");
            return;
        }
        let n = self.client_scribe_spells(t, min_level, max_level).await;
        if t != id {
            let d = self.target_desc(id, Tgt::Client(t), false);
            let m = if n == 0 {
                format!("No new spells scribed for {d}.")
            } else {
                format!(
                    "{n} New spell{} scribed for {d}.",
                    if n != 1 { "s" } else { "" }
                )
            };
            self.gm_msg(id, &m);
        }
    }

    /// Client::UnscribeSpellAll: every scribed slot is unscribed, then one SaveSpells
    async fn cmd_unscribespells(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        for slot in 0..crate::zonedb::SPELLBOOK_SIZE {
            if self
                .entity
                .clients
                .get(&t)
                .is_some_and(|c| c.pp.spell_book[slot] != u32::MAX)
            {
                self.client_unscribe_spell(t, slot);
            }
        }
        self.save_spells(t).await;
    }

    /// Client::UnscribeSpell(slot, update_client = true, defer_save = true)
    pub(crate) fn client_unscribe_spell(&mut self, t: u16, slot: usize) {
        let Some(c) = self.entity.clients.get_mut(&t) else {
            return;
        };
        // DeleteSpell_Struct {spell_slot, unknown[2], success, unknown[3]}
        let mut p = (slot as i16).to_le_bytes().to_vec();
        p.extend([0, 0, 1, 0, 0, 0]);
        c.queue(eq_rof2::ops::OP_DeleteSpell, p);
        let spell = c.pp.spell_book[slot];
        c.pp.spell_book[slot] = u32::MAX;
        // EVENT_UNSCRIBE_SPELL of Client::UnscribeSpell: "slot spell_id" (what the slot held).
        // Before, only the client's OP_DeleteSpell raised it, so `#unscribespell` and a quest's
        // `UnscribeSpell` left scripts unaware.
        if spell != u32::MAX {
            self.quest_event_player(
                crate::quest::Event::UnscribeSpell,
                t,
                &format!("{slot} {spell}"),
            );
        }
    }

    /// Client::SaveSpells: the book replaces the character's rows
    /// (`ZoneDatabase::SaveCharacterSpell`, `ZoneDatabase::DeleteCharacterSpell`: the whole book is rewritten)
    pub(crate) async fn save_spells(&mut self, t: u16) {
        use eq_db_repos::tables::character_spells::CharacterSpells;
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let cid = c.character_id;
        let book = c.pp.spell_book;
        let rows: Vec<CharacterSpells> = book
            .iter()
            .enumerate()
            .filter(|(_, s)| self.spells.is_valid(**s))
            .map(|(slot, &s)| CharacterSpells {
                id: cid,
                slot_id: slot as u16,
                spell_id: s as u16,
            })
            .collect();
        // Guard: one transaction (an insert that fails after the delete would lose the whole book), on
        // the character's queue (a spell scribed from a consumed scroll is tried again)
        let rows = std::sync::Arc::new(rows);
        self.writer
            .submit(cid, move |db| {
                let rows = rows.clone();
                async move {
                    let r: crate::db::R<()> = async {
                        let repo = db.repo::<CharacterSpells>();
                        let mut conn = db.conn().await?;
                        let mut tx = conn.start_transaction(Default::default()).await?;
                        repo.delete_where(&mut tx, &format!("id = {cid}")).await?;
                        if !rows.is_empty() {
                            repo.insert_many(&mut tx, &rows).await?;
                        }
                        tx.commit().await?;
                        Ok(())
                    }
                    .await;
                    crate::db::ok(r, "SaveSpells");
                }
            })
            .await;
    }

    /// Client::ScribeSpells(min_level, max_level) with Client::GetScribeableSpells, including the
    /// Spells:EnableSpellGlobals / EnableSpellBuckets checks (both off by default).
    pub(crate) async fn client_scribe_spells(
        &mut self,
        t: u16,
        min_level: u8,
        max_level: u8,
    ) -> u16 {
        let Some(c) = self.entity.clients.get(&t) else {
            return 0;
        };
        let class = usize::from(c.class_).saturating_sub(1).min(15);
        // Client::LoadSpellGroupCache
        // LoadSpellGroupCache: the top rank spells of every group the class can use in the range
        let sp = self.db.t("spells_new");
        let groups = self
            .db
            .raw(&format!(
                "SELECT a.spellgroup, a.id, a.rank FROM {sp} a INNER JOIN (SELECT spellgroup, MAX(`rank`) `rank` FROM {sp} GROUP BY spellgroup) b ON a.spellgroup = b.spellgroup AND a.rank = b.rank WHERE a.spellgroup IN (SELECT DISTINCT spellgroup FROM {sp} WHERE spellgroup != 0 and classes{} BETWEEN {min_level} AND {max_level}) ORDER BY `rank` DESC",
                class + 1,
            ))
            .await;
        let mut group_cache: std::collections::HashMap<u32, Vec<u16>> = Default::default();
        let num = |v: &Option<Vec<u8>>| {
            crate::strings::to_unsigned_int(&String::from_utf8_lossy(v.as_deref().unwrap_or(b"")))
        };
        for r in &groups {
            group_cache
                .entry(num(&r[0]))
                .or_default()
                .push(num(&r[1]) as u16);
        }
        let cha_hack = self.rules.b("Spells:UseCHAScribeHack");
        let book = c.pp.spell_book;
        let has = |s: u16| {
            book.iter()
                .any(|&b| self.spells.is_valid(b) && b == u32::from(s))
        };
        let mut ids: Vec<u16> = vec![];
        for sid in 0..self.spells.records.min(u32::from(u16::MAX)) as u16 {
            let Some(sp) = self.spells.get(sid) else {
                continue;
            };
            let f = &sp.formula;
            let lvl = f.classes[class];
            if self.rules.f().is_discipline(sid, f)
                || f.classes[0] == 0
                || (max_level != 0 && lvl > max_level)
                || (min_level > 1 && lvl < min_level)
                || f.skill == SKILL_TIGER_CLAW
                || (cha_hack && f.effect_id[11] == eq_formulas::spells::se::CHA)
                || has(sid)
            {
                continue;
            }
            if sp.spell_group != 0 {
                if let Some(g) = group_cache.get(&(sp.spell_group as u32)) {
                    for &s in g {
                        let l = self.spells.get(s).map_or(0, |x| x.formula.classes[class]);
                        if (min_level..=max_level).contains(&l) && s == sid {
                            ids.push(sid);
                        }
                    }
                }
            } else {
                ids.push(sid);
            }
        }
        // Spells:EnableSpellGlobals / EnableSpellBuckets
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        let mut allowed = Vec::with_capacity(ids.len());
        for sid in ids {
            if self.spell_learnable(sid, cid).await {
                allowed.push(sid);
            }
        }
        let ids = allowed;
        let mut slot = (0..crate::zonedb::SPELLBOOK_SIZE).find(|&i| !self.spells.is_valid(book[i]));
        let mut scribed = 0u16;
        for sid in ids {
            let Some(cur) = slot else {
                let name = self
                    .spells
                    .get(sid)
                    .map_or(String::new(), |s| s.name.clone());
                if let Some(c) = self.entity.clients.get_mut(&t) {
                    c.message(
                        crate::inventory::chat_color::RED,
                        &format!("Unable to scribe {name} ({sid}) to Spell Book because your Spell Book is full."),
                    );
                }
                break;
            };
            let stale = self
                .entity
                .clients
                .get(&t)
                .is_some_and(|c| c.pp.spell_book[cur] != u32::MAX);
            if stale {
                self.client_unscribe_spell(t, cur);
            }
            let Some(c) = self.entity.clients.get_mut(&t) else {
                return scribed;
            };
            c.pp.spell_book[cur] = u32::from(sid);
            // MemorizeSpell(slot, spell_id, memSpellScribing = 0)
            let mut p = (cur as u32).to_le_bytes().to_vec();
            p.extend(u32::from(sid).to_le_bytes());
            p.extend([0u8; 8]);
            c.queue(eq_rof2::ops::OP_MemorizeSpell, p);
            let cur_book = c.pp.spell_book;
            slot = (cur + 1..crate::zonedb::SPELLBOOK_SIZE)
                .find(|&i| !self.spells.is_valid(cur_book[i]));
            scribed += 1;
        }
        if scribed > 0 {
            let m = if scribed == 1 {
                "a new spell".to_string()
            } else {
                format!("{scribed} new spells")
            };
            if let Some(c) = self.entity.clients.get_mut(&t) {
                c.message(WHITE, &format!("You have learned {m}!"));
            }
            self.save_spells(t).await;
        }
        scribed
    }
}

#[cfg(test)]
mod tests {
    /// NPC::AI_Start saves the guard spot with `SaveGuardSpot`, which keeps a heading of 0 as 0.0001.
    #[tokio::test]
    async fn a_spawned_npc_facing_north_has_a_guard_spot() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = crate::npc_types::NpcType {
            npc_id: 100,
            max_hp: 100,
            current_hp: 100,
            level: 5,
            ..Default::default()
        };
        let z = s.zone.as_mut().unwrap();
        z.spawns.npctable.insert(100, std::sync::Arc::new(t));
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        s.cmd_npctypespawn(id, &super::Sep::new(b"#npctypespawn 100"))
            .await;
        let npc = s.entity.npcs.values().next().expect("an NPC");
        assert_eq!(npc.guard_point[3], 0.0001);
    }

    #[test]
    fn weather_type_names() {
        assert_eq!(super::weather_type_name(0), "None");
        assert_eq!(super::weather_type_name(2), "Snowing");
        assert_eq!(super::weather_type_name(3), "");
    }

    /// Zone::SetTime: by default (#set time, eq.set_time) the time goes to world (ServerOP_SetWorldTime, the hour
    /// one up) and the zone follows world's sync again; `update_world = false` keeps it in this zone only.
    /// Before, the time never went to world, so the other zones kept the old time.
    #[tokio::test(flavor = "current_thread")]
    async fn a_set_time_goes_to_world_unless_kept_local() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut start: crate::structs::emu::TimeOfDay_Struct = crate::pod::zeroed();
        start.hour = 1;
        start.day = 1;
        start.month = 1;
        start.year = 3100;
        let z = s.zone.as_mut().unwrap();
        z.zone_time
            .set_current_eq_time_of_day(start, crate::unix_now());
        z.is_zone_time_localized = true;
        s.zone_set_time(10, 30, true);
        let m = rx.try_recv().expect("a world message");
        let (op, d) = eq_servertalk::parse_message(&m[5..]).unwrap();
        assert_eq!(op, 0x200B);
        assert_eq!((d[0], d[1]), (11, 30));
        assert!(!s.zone.as_ref().unwrap().is_zone_time_localized);
        s.zone_set_time(4, 15, false);
        assert!(rx.try_recv().is_err(), "a local time stays in the zone");
        let z = s.zone.as_ref().unwrap();
        assert!(z.is_zone_time_localized);
        let t = z
            .zone_time
            .get_current_eq_time_of_day(crate::unix_now())
            .unwrap();
        assert_eq!((t.hour, t.minute), (5, 15));
    }

    /// The spell book is rewritten whole: an insert that fails leaves the stored one.
    #[tokio::test]
    async fn a_failed_spell_book_save_keeps_the_stored_book() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("character_spells", "")], |db| async move {
            let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            // (not the fixture's 0: the table numbers an inserted 0)
            s.cl(id).unwrap().character_id = 9;
            let cid = 9;
            let t = db.t("character_spells");
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {t} (id, slot_id, spell_id) VALUES ({cid}, 0, 5)"),
                format!("ALTER TABLE {t} ADD CONSTRAINT zz_book CHECK (spell_id <> 100)"),
            ] {
                c.query_drop(q).await.unwrap();
            }
            s.spells
                .insert_for_test(crate::spell_data::SpellData::from_row(
                    Default::default(),
                    100,
                ));
            s.cl(id).unwrap().pp.spell_book[1] = 100;
            s.save_spells(id).await;
            assert!(s.writer.flush(cid).await.is_err(), "the refusal is known");
            let stored: Vec<(u16, u16)> = c
                .query(format!("SELECT slot_id, spell_id FROM {t}"))
                .await
                .unwrap();
            assert_eq!(stored, [(0, 5)]);
        })
        .await;
    }

    /// AA points are not given back while the rows of the abilities cannot be deleted.
    #[tokio::test]
    async fn an_aa_reset_that_cannot_delete_the_rows_is_refused() {
        let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
        s.cl(id).unwrap().outbox.clear();
        s.reset_aa(id).await;
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .all(|(op, _)| *op != eq_rof2::ops::OP_ClearAA)
        );
    }

    /// The rows of the abilities and the points they give back are saved together or not at all.
    #[tokio::test]
    async fn an_aa_reset_keeps_the_rows_when_the_points_cannot_be_saved() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [
            ("character_alternate_abilities", ""),
            ("character_data", ""),
            ("aa_ability", ""),
        ];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.cl(id).unwrap().character_id = 9;
            let (rows, chars) = (
                db.t("character_alternate_abilities"),
                db.t("character_data"),
            );
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {rows} (id, aa_id, aa_value, charges) VALUES (9, 100, 1, 0)"),
                format!("INSERT INTO {chars} (id, name, aa_points) VALUES (9, 'Zzaa', 5)"),
                format!("ALTER TABLE {chars} ADD CONSTRAINT zz_aa CHECK (aa_points = 5)"),
            ] {
                c.query_drop(q).await.unwrap();
            }
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.reset_aa(id).await;
            let left: Option<i64> = c
                .query_first(format!("SELECT COUNT(*) FROM {rows}"))
                .await
                .unwrap();
            assert_eq!(left, Some(1));
        })
        .await;
    }

    /// A GM flag that cannot be stored is not set either: the answer says it failed.
    #[tokio::test]
    async fn a_refused_gm_flag_changes_nothing() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("account", "FALSE")], |db| async move {
            let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.cl(id).unwrap().account_id = 9;
            let t = db.t("account");
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {t} (id, name, charname) VALUES (9, 'zz', 'zz')"),
                format!(
                    "ALTER TABLE {t} ADD CONSTRAINT zz_flag CHECK (invulnerable = 0 AND hideme = 0)"
                ),
            ] {
                c.query_drop(q).await.unwrap();
            }
            s.set_invul_cmd(id, &super::Sep::new(b"#set invulnerable on"))
                .await;
            s.set_hide_me_cmd(id, &super::Sep::new(b"#set hide_me on"))
                .await;
            let c = &s.entity.clients[&id];
            assert_eq!((c.gminvul, c.gm_hide_me), (false, false));
        })
        .await;
    }
}
