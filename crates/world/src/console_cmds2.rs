//! More telnet console commands (world/console.cpp): czcast, czmove, wwcast, wwmove, wwmarquee, reloadzonequests,
//! zonebootup, zonelock and api. The cross zone packets use the fixed layouts the zones read (zone `czww.rs`).
//!
//! Fixed vs C++ (memory safety): upstream's `czmove` writes `std::string` members into a raw packet buffer that
//! never constructed them; here the packet is the fixed layout of `czww.rs`, so the command works.
//! `api`: get_zone_list, get_server_counts, lock_status, get_reload_types and reload are ported (the JSON is
//! pretty printed with three spaces as jsoncpp does, but not byte for byte); not ported: get_client_list,
//! get_database_schema, get_guild_details (they answer with an empty `data`).

use crate::console_cmds::CZ_UPDATE_TYPES;
use crate::text::lossy;
use crate::world::World;
use serde_json::{Value, json};

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Strings::UcFirst(Strings::ToLower(s))
fn uc_first(s: &str) -> String {
    let l = s.to_lowercase();
    let mut c = l.chars();
    c.next().map_or(String::new(), |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

fn put(b: &mut [u8], at: usize, s: &str, max: usize) {
    let n = s.len().min(max - 1);
    b[at..at + n].copy_from_slice(&s.as_bytes()[..n]);
}

/// ServerReload::Type names, by number
const RELOAD_NAMES: [&str; 34] = [
    "None",
    "AA Data",
    "Alternate Currencies",
    "Base Data",
    "Blocked Spells",
    "Commands",
    "Content Flags",
    "Data Buckets Cache",
    "Doors",
    "Dz Templates",
    "Factions",
    "Ground Spawns",
    "Level EXP Mods",
    "Logs",
    "Loot",
    "Maps",
    "Merchants",
    "NPC Emotes",
    "NPC Spells",
    "Objects",
    "Opcodes",
    "Perl Export Settings",
    "Quests",
    "Quests Timer Reset",
    "Rules",
    "Skill Caps",
    "Static Zone Data",
    "Tasks",
    "Titles",
    "Traps",
    "Variables",
    "Veteran Rewards",
    "World Repop",
    "World With Respawn",
];

impl World {
    /// The commands of this file; false when `cmd` is not one of them.
    pub(crate) async fn console_run_more(
        &mut self,
        id: u64,
        cmd: &str,
        a: &[String],
        user: &str,
        admin: i16,
    ) -> bool {
        match cmd {
            "czcast" => self.console_czcast(id, a),
            "czmove" => self.console_czmove(id, a),
            "wwcast" => self.console_wwcast(id, a),
            "wwmove" => self.console_wwmove(id, a),
            "wwmarquee" => self.console_wwmarquee(id, a),
            "reloadzonequests" => {
                if a.is_empty() {
                    self.cline(id, "[zone_short_name] required as argument");
                } else {
                    // a one second debounce upstream; the zones reload the scripts of the named zone
                    self.cline(id, &format!("Reloading Zone [{}]...", a[0]));
                    let mut b = vec![0u8; 200];
                    put(&mut b, 0, &a[0], 200);
                    self.zones_send_all(crate::ops::HotReloadQuests, &b);
                }
            }
            "zonebootup" if a.len() >= 2 => {
                if !is_number(&a[0]) {
                    self.cline(id, "Usage: zonebootup ZoneServerID# zoneshortname");
                } else {
                    let st = a.len() > 2 && a[1].eq_ignore_ascii_case("static");
                    self.sop_zone_bootup(
                        format!("*{user}").as_bytes(),
                        a[0].parse().unwrap_or(0),
                        a[1].as_bytes(),
                        st,
                    );
                }
            }
            "zonelock" if !a.is_empty() => self.console_zonelock(id, a, admin),
            "api" => self.console_api(id, a).await,
            _ => return false,
        }
        true
    }

    fn zone_long_short(&self, id_: u32) -> (String, String) {
        let short = lossy(&self.zone_name_or_unknown(id_));
        let long = lossy(&self.zone_long_name_or_unknown(id_));
        (long, short)
    }

    fn console_czcast(&mut self, id: u64, a: &[String]) {
        const USAGE: [&str; 6] = [
            "czcast character [character_id] [spell_id]",
            "czcast expedition [expedition_id] [spell_id]",
            "czcast group [group_id] [spell_id]",
            "czcast guild [guild_id] [spell_id]",
            "czcast name [character_name] [spell_id]",
            "czcast raid [raid_id] [spell_id]",
        ];
        let usage = |w: &mut World| {
            for l in USAGE {
                w.cline(id, l);
            }
        };
        if a.len() < 3 {
            return usage(self);
        }
        let ty = a[0].to_lowercase();
        let Some(update_type) = CZ_UPDATE_TYPES
            .iter()
            .find(|(n, _)| *n == ty)
            .map(|(_, t)| *t)
        else {
            return usage(self);
        };
        let is_name = ty == "name";
        let (mut ident, mut name) = (0i32, String::new());
        if !is_name {
            if is_number(&a[1]) {
                ident = a[1].parse().unwrap_or(0);
            }
            if ident == 0 {
                return self.cline(id, &format!("Identifier is invalid for '{ty}'."));
            }
        } else {
            if !is_number(&a[1]) {
                name = uc_first(&a[1]);
            }
            if name.is_empty() {
                return self.cline(id, "Empty name is invalid.");
            }
        }
        let spell: u32 = if is_number(&a[2]) {
            a[2].parse().unwrap_or(0)
        } else {
            0
        };
        if spell == 0 {
            return self.cline(id, "Spell ID is invalid.");
        }
        // CZSpell_Struct: type, subtype (0 cast), identifier at 4, spell id at 8, client name [64] at 12
        let mut b = vec![0u8; 76];
        b[0] = update_type;
        b[4..8].copy_from_slice(&ident.to_le_bytes());
        b[8..12].copy_from_slice(&spell.to_le_bytes());
        put(&mut b, 12, &name, 64);
        self.zones_send_all(crate::ops::CZSpell, &b);
        let who = if is_name { name } else { ident.to_string() };
        self.cline(
            id,
            &format!("Casting spell ID {spell} across zones by {ty} with an identifier of {who}."),
        );
    }

    fn console_czmove(&mut self, id: u64, a: &[String]) {
        const USAGE: [&str; 12] = [
            "czmove character [character_id] [instance_id]",
            "czmove character [character_id] [zone_short_name]",
            "czmove expedition [expedition_id] [instance_id]",
            "czmove expedition [expedition_id] [zone_short_name]",
            "czmove group [group_id] [instance_id]",
            "czmove group [group_id] [zone_short_name]",
            "czmove guild [guild_id] [instance_id]",
            "czmove guild [guild_id] [zone_short_name]",
            "czmove name [character_name] [instance_id]",
            "czmove name [character_name] [zone_short_name]",
            "czmove raid [raid_id] [instance_id]",
            "czmove raid [raid_id] [zone_short_name]",
        ];
        let usage = |w: &mut World| {
            for l in USAGE {
                w.cline(id, l);
            }
        };
        if a.len() < 3 {
            return usage(self);
        }
        let ty = a[0].to_lowercase();
        let Some(update_type) = CZ_UPDATE_TYPES
            .iter()
            .find(|(n, _)| *n == ty)
            .map(|(_, t)| *t)
        else {
            return usage(self);
        };
        let is_name = ty == "name";
        let (mut ident, mut name) = (0u32, String::new());
        if !is_name {
            if is_number(&a[1]) {
                ident = a[1].parse().unwrap_or(0);
            }
            if ident == 0 {
                return self.cline(id, &format!("Identifier invalid for '{ty}'."));
            }
        } else {
            if !is_number(&a[1]) {
                name = uc_first(&a[1]);
            }
            if name.is_empty() {
                return self.cline(id, "Empty name is invalid.");
            }
        }
        let zone = if !is_number(&a[2]) {
            a[2].clone()
        } else {
            String::new()
        };
        let instance: u16 = if is_number(&a[2]) {
            a[2].parse().unwrap_or(0)
        } else {
            0
        };
        let zid = if zone.is_empty() {
            0
        } else {
            self.zone_id_by_name(zone.as_bytes())
        };
        if !zone.is_empty() && zid == 0 {
            return self.cline(id, &format!("No zone with the short name '{zone}' exists."));
        }
        // the fixed layout of the zone's czww.rs: type, subtype, instance u16, identifier u32, x y z h, name [64], zone [32]
        let mut b = vec![0u8; 120];
        b[0] = update_type;
        b[1] = u8::from(instance != 0);
        b[2..4].copy_from_slice(&instance.to_le_bytes());
        b[4..8].copy_from_slice(&ident.to_le_bytes());
        put(&mut b, 24, &name, 64);
        put(&mut b, 88, &zone, 32);
        self.zones_send_all(crate::ops::CZMove, &b);
        let (long, short) = self.zone_long_short(zid);
        let to = if instance == 0 {
            format!("{long} ({short})")
        } else {
            format!("Instance ID {instance}")
        };
        let who = if is_name { name } else { ident.to_string() };
        self.cline(
            id,
            &format!("Moving player(s) to {to} by {ty} with an identifier of {who}."),
        );
    }

    fn console_wwcast(&mut self, id: u64, a: &[String]) {
        if a.is_empty() {
            for l in [
                "wwcast [spell_id]",
                "wwcast [spell_id] [min_status]",
                "wwcast [spell_id] [min_status] [max_status]",
            ] {
                self.cline(id, l);
            }
            return;
        }
        let spell: u32 = if is_number(&a[0]) {
            a[0].parse().unwrap_or(0)
        } else {
            0
        };
        if spell == 0 {
            return self.cline(id, "Spell ID 0 is invalid.");
        }
        let st = |i: usize| -> u8 {
            a.get(i)
                .filter(|s| is_number(s))
                .map_or(0, |s| s.parse::<u32>().unwrap_or(0) as u8)
        };
        let (min, max) = (st(1), st(2));
        // WWSpell_Struct: type (0 cast), spell id at 4, min and max status at 8
        let mut b = vec![0u8; 12];
        b[4..8].copy_from_slice(&spell.to_le_bytes());
        b[8] = min;
        b[9] = max;
        self.zones_send_all(crate::ops::WWSpell, &b);
        self.cline(id, &format!("Casting spell ID {spell} world wide for players with a status between {min} and {max}."));
    }

    fn console_wwmove(&mut self, id: u64, a: &[String]) {
        if a.is_empty() {
            for l in [
                "wwmove [instance_id]",
                "wwmove [instance_id] [min_status]",
                "wwmove [instance_id] [min_status] [max_status]",
                "wwmove [zone_short_name]",
                "wwmove [zone_short_name] [min_status]",
                "wwmove [zone_short_name] [min_status] [max_status]",
            ] {
                self.cline(id, l);
            }
            return;
        }
        let zone = if !is_number(&a[0]) {
            a[0].clone()
        } else {
            String::new()
        };
        let instance: u16 = if is_number(&a[0]) {
            a[0].parse().unwrap_or(0)
        } else {
            0
        };
        let zid = if zone.is_empty() {
            0
        } else {
            self.zone_id_by_name(zone.as_bytes())
        };
        if !zone.is_empty() && zid == 0 {
            return self.cline(id, &format!("No zone with the short name '{zone}' exists."));
        }
        let st = |i: usize| -> u8 {
            a.get(i)
                .filter(|s| is_number(s))
                .map_or(0, |s| s.parse::<u32>().unwrap_or(0) as u8)
        };
        let (min, max) = (st(1), st(2));
        // WWMove_Struct: type, zone [32] at 1, instance u16 at 34, min and max status at 36
        let mut b = vec![0u8; 38];
        b[0] = u8::from(instance != 0);
        put(&mut b, 1, &zone, 32);
        b[34..36].copy_from_slice(&instance.to_le_bytes());
        b[36] = min;
        b[37] = max;
        self.zones_send_all(crate::ops::WWMove, &b);
        let (long, short) = self.zone_long_short(zid);
        let to = if instance == 0 {
            format!("{long} ({short})")
        } else {
            format!("Instance ID {instance}")
        };
        self.cline(
            id,
            &format!("Moving player(s) to {to} for players with a status between {min} and {max}."),
        );
    }

    fn console_wwmarquee(&mut self, id: u64, a: &[String]) {
        if a.len() < 2 {
            return self.cline(id, "Usage: wwmarquee <type> <message>");
        }
        let ty: u32 = if is_number(&a[0]) {
            a[0].parse().unwrap_or(0)
        } else {
            0
        };
        let msg = a[1..].join(" ");
        if msg.is_empty() {
            return self.cline(id, "Message cannot be empty.");
        }
        // WWMarquee_Struct: type, priority 510, fade in 0, fade out 0, duration 5000, message [512], min, max status
        let mut b = vec![0u8; 534];
        b[0..4].copy_from_slice(&ty.to_le_bytes());
        b[4..8].copy_from_slice(&510u32.to_le_bytes());
        b[16..20].copy_from_slice(&5000u32.to_le_bytes());
        put(&mut b, 20, &msg, 512);
        self.zones_send_all(crate::ops::WWMarquee, &b);
        self.cline(id, &format!("Sent world marquee type {ty}: {msg}"));
    }

    fn console_zonelock(&mut self, id: u64, a: &[String], admin: i16) {
        let sub = a[0].to_lowercase();
        match sub.as_str() {
            "list" => {
                let mut n = 0;
                let ids: Vec<u16> = self
                    .locked_zones
                    .iter()
                    .copied()
                    .filter(|z| *z != 0)
                    .collect();
                for zid in ids {
                    n += 1;
                    let (long, short) = self.zone_long_short(u32::from(zid));
                    self.cline(id, &format!("Zone {n} | Name: {long} ({short}) ID: {zid}"));
                }
                let m = if n > 0 {
                    format!("{n} Zones are locked.")
                } else {
                    "There are no zones locked.".into()
                };
                self.cline(id, &m);
            }
            "lock" | "unlock" if admin >= 101 => {
                if a.len() < 2 {
                    return;
                }
                let lock = sub == "lock";
                let z = self.zone_id_by_name(a[1].as_bytes()) as u16;
                if z == 0 {
                    return self.cline(id, &format!("Usage: #zonelock {sub} [zonename]"));
                }
                if self.set_locked_zone(z, lock) {
                    let name = lossy(&self.zone_name_or_unknown(u32::from(z)));
                    self.send_emote(
                        b"",
                        0,
                        crate::zones::status::QUEST_TROUPE,
                        crate::zones::chat::YELLOW,
                        &format!("Zone {}: {name}", if lock { "locked" } else { "unlocked" }),
                    );
                } else {
                    self.cline(id, "Failed to change lock");
                }
            }
            _ => {
                self.cline(id, "#zonelock sub-commands");
                self.cline(id, "  list");
                if admin >= 101 {
                    self.cline(id, "  lock [zonename]");
                    self.cline(id, "  unlock [zonename]");
                }
            }
        }
    }

    /// ConsoleApi / EQEmuApiWorldDataService::get
    async fn console_api(&mut self, id: u64, a: &[String]) {
        let started = std::time::Instant::now();
        let method = a.first().cloned().unwrap_or_default();
        let mut root = serde_json::Map::new();
        root.insert("method".into(), method.clone().into());
        if method.is_empty() {
            root.insert("data".into(), Value::Null);
            root.insert("error".into(), "No method specified".into());
        } else {
            let data = self.api_data(&method, a).await;
            root.insert("data".into(), data);
        }
        root.insert(
            "execution_time".into(),
            format!("{:.6}", started.elapsed().as_secs_f64()).into(),
        );
        let v = Value::Object(root);
        // jsoncpp indents by three spaces
        let text: String = serde_json::to_string_pretty(&v)
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let n = l.len() - l.trim_start().len();
                format!("{}{}", " ".repeat(n / 2 * 3), l.trim_start())
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.cline(id, &text.replace('\n', "\r\n"));
    }

    async fn api_data(&mut self, method: &str, a: &[String]) -> Value {
        match method {
            "get_zone_list" => Value::Array(
                self.zs
                    .iter()
                    .map(|z| {
                        json!({
                            "booting_up": z.is_booting_up,
                            "client_address": lossy(&z.client_address),
                            "client_local_address": lossy(&z.client_local_address),
                            "client_port": z.client_port,
                            "compile_version": lossy(&z.compiled),
                            "id": z.id,
                            "instance_id": z.instance_id,
                            "ip": z.peer.ip().to_string(),
                            "is_static_zone": z.is_static,
                            "launch_name": lossy(&z.launcher_name),
                            "launched_name": lossy(&z.launched_name),
                            "number_players": z.num_players,
                            "port": z.peer.port(),
                            "previous_zone_id": z.prev_zone_id,
                            "zone_id": z.zone_id,
                            "zone_long_name": lossy(&z.long_name),
                            "zone_name": lossy(&z.zone_name),
                            "zone_os_pid": z.os_pid,
                        })
                    })
                    .collect(),
            ),
            "get_server_counts" => json!({
                "zone_count": self.zs.len(),
                "client_count": self.cles.iter().filter(|c| c.online >= crate::cle::Status::Zoning).count(),
            }),
            "lock_status" => json!({ "locked": self.cfg.locked }),
            "get_reload_types" => Value::Array(
                RELOAD_NAMES
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, n)| json!({ "command": i.to_string(), "description": n }))
                    .collect(),
            ),
            "reload" => {
                let c = a.get(1).cloned().unwrap_or_default().to_lowercase();
                if c.is_empty() {
                    return json!({ "message": "Need to provide a type ID to reload. Example(s) [1|2|3]" });
                }
                let hit = RELOAD_NAMES
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(i, n)| i.to_string() == c || n.to_lowercase() == c);
                match hit {
                    Some((i, n)) => {
                        self.send_server_reload(i as i32, None).await;
                        json!({ "message": format!("Reloading [{n}] globally") })
                    }
                    None => json!({ "message": "Need to provide a type to reload." }),
                }
            }
            _ => Value::Null,
        }
    }
}
