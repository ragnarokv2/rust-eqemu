//! More telnet console commands (world/console.cpp): czcast, czmove, wwcast, wwmove, wwmarquee, reloadzonequests,
//! zonebootup, zonelock and api. The cross zone packets use the fixed layouts the zones read (zone `czww.rs`).
//!
//! Fixed vs C++ (memory safety): upstream's `czmove` writes `std::string` members into a raw packet buffer that
//! never constructed them; here the packet is the fixed layout of `czww.rs`, so the command works.
//! `api`: get_zone_list, get_server_counts, lock_status, get_reload_types, reload, get_client_list (also `full`),
//! get_database_schema and get_guild_details are ported (the JSON is written as jsoncpp does (`jsoncpp.rs`: tab indent, byte for byte;
//! the telnet line ends are SendLine's); get_guild_details reads the guild's leader, motd, ranks and permissions from the
//! database, as world keeps only a guild's name and tribute).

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
        // CZSpell_Struct (packed): type, subtype (0 cast), identifier at 2, spell id at 6, client name [64] at 10
        let mut b = vec![0u8; 74];
        b[0] = update_type;
        b[2..6].copy_from_slice(&ident.to_le_bytes());
        b[6..10].copy_from_slice(&spell.to_le_bytes());
        put(&mut b, 10, &name, 64);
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
        // WWSpell_Struct (packed): type (0 cast), spell id at 1, min and max status at 5
        let mut b = vec![0u8; 7];
        b[1..5].copy_from_slice(&spell.to_le_bytes());
        b[5] = min;
        b[6] = max;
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
        // WWMove_Struct (packed): type, zone [32] at 1, instance u16 at 33, min and max status at 35
        let mut b = vec![0u8; 37];
        b[0] = u8::from(instance != 0);
        put(&mut b, 1, &zone, 32);
        b[33..35].copy_from_slice(&instance.to_le_bytes());
        b[35] = min;
        b[36] = max;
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
        // `payload << root` (tab indent, a final newline) and then the line end of SendLine
        self.cline(id, &crate::jsoncpp::styled(&v));
    }

    /// `ClientList::GetClientList` row
    fn api_client_row(&self, c: &crate::cle::Cle, full: bool) -> Value {
        let mut row = json!({
            "id": c.id,
            "name": lossy(&c.name),
            "level": c.level,
            "ip": crate::text::long2ip(c.ip),
            "gm": c.gm,
            "race": c.race,
            "class": c.class_,
            "client_version": c.client_version,
            "admin": c.admin,
            "account_id": c.account_id,
            "account_name": lossy(&c.account_name),
            "character_id": c.char_id,
            "anon": c.anon,
            "guild_id": c.guild_id,
        });
        let o = row.as_object_mut().expect("an object");
        if full {
            o.insert("loginserver_account_id".into(), c.ls_id.into());
            o.insert(
                "loginserver_name".into(),
                lossy(&c.login_account_name).into(),
            );
            o.insert("online".into(), (c.online as u8).into());
            o.insert("world_admin".into(), c.world_admin.into());
            o.insert("guild_rank".into(), c.guild_rank.into());
            o.insert("guild_tribute_opt_in".into(), c.guild_tribute_opt_in.into());
            o.insert("instance".into(), c.instance.into());
            o.insert("is_local_client".into(), c.is_local.into());
            o.insert("lfg".into(), c.lfg.into());
            o.insert("lfg_comments".into(), lossy(&c.lfg_comments).into());
            o.insert("lfg_from_level".into(), c.lfg_from_level.into());
            o.insert("lfg_match_filter".into(), c.lfg_match_filter.into());
            o.insert("lfg_to_level".into(), c.lfg_to_level.into());
            o.insert("tells_off".into(), c.tells_off.into());
            o.insert("zone".into(), c.zone.into());
        }
        o.insert("server".into(), self.api_server_row(c.server, full));
        row
    }

    fn api_server_row(&self, server: Option<u32>, full: bool) -> Value {
        let Some(z) = server.and_then(|s| self.zone(s)) else {
            return Value::Null;
        };
        let mut s = json!({
            "zone_id": z.zone_id,
            "zone_long_name": lossy(&z.long_name),
            "zone_name": lossy(&z.zone_name),
            "zone_os_pid": z.os_pid,
            "id": z.id,
        });
        if full {
            let o = s.as_object_mut().expect("an object");
            o.insert("client_address".into(), lossy(&z.client_address).into());
            o.insert(
                "client_local_address".into(),
                lossy(&z.client_local_address).into(),
            );
            o.insert("client_port".into(), z.client_port.into());
            o.insert("instance_id".into(), z.instance_id.into());
            o.insert("ip".into(), z.peer.ip().to_string().into());
            o.insert("is_booting".into(), z.is_booting_up.into());
            o.insert("launch_name".into(), lossy(&z.launcher_name).into());
            o.insert("launched_name".into(), lossy(&z.launched_name).into());
            o.insert("number_players".into(), z.num_players.into());
            o.insert("port".into(), z.peer.port().into());
            o.insert("previous_zone_id".into(), z.prev_zone_id.into());
            o.insert("static_zone".into(), z.is_static.into());
        }
        s
    }

    /// `ClientList::GetGuildClientList` row
    fn api_guild_member_row(&self, c: &crate::cle::Cle) -> Value {
        json!({
            "account_id": c.account_id,
            "account_name": lossy(&c.account_name),
            "admin": c.admin,
            "id": c.id,
            "ip": crate::text::long2ip(c.ip),
            "loginserver_account_id": c.ls_id,
            "loginserver_name": lossy(&c.login_account_name),
            "online": c.online as u8,
            "world_admin": c.world_admin,
            "server": self.api_server_row(c.server, true),
        })
    }

    /// `EQEmuApiWorldDataService::callGetGuildDetails`: the guild's members in the game, then the guild's row.
    /// World keeps only a guild's name and tribute; the leader, status, motd, url, channel, rank names and
    /// permission functions are read from the database here (GuildBase's cache in the C++).
    async fn api_guild_details(&self, a: &[String]) -> Value {
        let c = a.get(1).cloned().unwrap_or_default();
        if c.is_empty() {
            return Value::Null;
        }
        let gid = eq_db_repos::ext::to_uint(&c) as u32;
        // upstream: a bad or unknown id sets a local string that is never returned
        let Some(g) = (gid != 0).then(|| self.guilds.guilds.get(&gid)).flatten() else {
            return Value::Null;
        };
        let mut rows: Vec<Value> = self
            .cles
            .iter()
            .filter(|c| c.guild_id == gid)
            .map(|c| self.api_guild_member_row(c))
            .collect();
        let str_at = |r: &mysql_async::Row, i: usize| -> String {
            r.get::<Option<Vec<u8>>, _>(i)
                .flatten()
                .map(|b| eq_db_repos::latin1_decode(&b))
                .unwrap_or_default()
        };
        let num_at = |r: &mysql_async::Row, i: usize| -> i64 {
            r.get::<Option<i64>, _>(i).flatten().unwrap_or(0)
        };
        let info = self
            .db
            .rows(&format!(
                "SELECT leader, minstatus, motd, motd_setter, url, channel FROM {} WHERE id = {gid}",
                self.db.t("guilds")
            ))
            .await;
        let (leader, min_status, motd, motd_setter, url, channel) = info.first().map_or(
            (
                0,
                0,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
            |r| {
                (
                    num_at(r, 0),
                    num_at(r, 1),
                    str_at(r, 2),
                    str_at(r, 3),
                    str_at(r, 4),
                    str_at(r, 5),
                )
            },
        );
        // Ranks[GUILD_LEADER (1) ..= GUILD_RECRUIT (8)]: index 0 stays null, as jsoncpp fills it
        let mut ranks = vec![Value::Null; 9];
        for r in self
            .db
            .rows(&format!(
                "SELECT `rank`, title FROM {} WHERE guild_id = {gid}",
                self.db.t("guild_ranks")
            ))
            .await
        {
            let i = num_at(&r, 0);
            if (1..=8).contains(&i) {
                ranks[i as usize] = str_at(&r, 1).into();
            }
        }
        for v in ranks.iter_mut().skip(1) {
            if v.is_null() {
                *v = "".into();
            }
        }
        // functions[1 ..= GUILD_MAX_FUNCTIONS (30)], by perm_id; a missing one reads zero
        let mut functions = vec![Value::Null; 31];
        for v in functions.iter_mut().skip(1) {
            *v = json!({"db_id": 0, "perm_id": 0, "guild_id": 0, "perm_value": 0});
        }
        for r in self
            .db
            .rows(&format!(
                "SELECT id, perm_id, guild_id, permission FROM {} WHERE guild_id = {gid}",
                self.db.t("guild_permissions")
            ))
            .await
        {
            let p = num_at(&r, 1);
            if (1..=30).contains(&p) {
                functions[p as usize] = json!({
                    "db_id": num_at(&r, 0),
                    "perm_id": p,
                    "guild_id": num_at(&r, 2),
                    "perm_value": num_at(&r, 3),
                });
            }
        }
        let t = &g.tribute;
        rows.push(json!({
            "guild_id": c,
            "guild_name": lossy(&g.name),
            "leader_id": leader,
            "min_status": min_status,
            "motd": motd,
            "motd_setter": motd_setter,
            "url": url,
            "channel": channel,
            "Ranks": ranks,
            "functions": functions,
            "tribute": {
                "favor": t.favor,
                "id1": t.id_1,
                "id1_tier": t.id_1_tier,
                "id2": t.id_2,
                "id2_tier": t.id_2_tier,
                "time_remaining": t.time_remaining,
                "enabled": t.enabled,
            },
        }));
        Value::Array(rows)
    }

    async fn api_data(&mut self, method: &str, a: &[String]) -> Value {
        match method {
            // callGetZoneList
            "get_zone_list" => Value::Array(
                self.zs
                    .iter()
                    .map(|z| {
                        json!({
                            "booting_up": z.is_booting_up,
                            "client_address": lossy(&z.client_address),
                            "client_local_address": lossy(&z.client_local_address),
                            "client_port": z.client_port,
                            "compile_version": crate::cli::SERVER_VERSION,
                            // COMPILE_DATE: the build date is not known to the binary
                            "compile_date": "",
                            "compile_time": lossy(&z.compiled),
                            "id": z.id,
                            "instance_id": z.instance_id,
                            "ip": z.peer.ip().to_string(),
                            "is_static_zone": z.is_static,
                            "launch_name": lossy(&z.launcher_name),
                            "launched_name": lossy(&z.launched_name),
                            "number_players": z.num_players,
                            "port": z.peer.port(),
                            "previous_zone_id": z.prev_zone_id,
                            "uuid": z.uuid,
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
            "get_client_list" => {
                let full = a.get(1).is_some_and(|s| s == "full");
                Value::Array(
                    self.cles
                        .iter()
                        .map(|c| self.api_client_row(c, full))
                        .collect(),
                )
            }
            "get_database_schema" => {
                use crate::schema_tables as t;
                let list = |l: &[&str]| Value::Array(l.iter().map(|s| Value::from(*s)).collect());
                let cols: serde_json::Map<String, Value> = t::CHARACTER_TABLES
                    .iter()
                    .map(|(a, b)| ((*a).to_string(), Value::from(*b)))
                    .collect();
                json!([{
                    "character_table_columns": cols,
                    "content_tables": list(t::CONTENT_TABLES),
                    "login_tables": list(t::LOGIN_TABLES),
                    "player_tables": list(t::PLAYER_TABLES),
                    "server_tables": list(t::SERVER_TABLES),
                    "state_tables": list(t::STATE_TABLES),
                    "version_tables": list(t::VERSION_TABLES),
                }])
            }
            "get_guild_details" => self.api_guild_details(a).await,
            "lock_status" => json!({ "locked": self.cfg.locked }),
            "get_reload_types" => Value::Array(
                RELOAD_NAMES
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, n)| json!({ "command": i.to_string(), "description": n }))
                    .collect(),
            ),
            // EQEmuApiWorldDataService::reload
            "reload" => {
                // the C++ compares the type name lowered with the argument as given
                let c = a.get(1).cloned().unwrap_or_default();
                if c.is_empty() {
                    let all: Vec<String> = (1..RELOAD_NAMES.len()).map(|i| i.to_string()).collect();
                    return json!({ "message": format!(
                        "Need to provide a type ID to reload. Example(s) [{}]",
                        all.join("|")
                    ) });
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
                    // upstream's found flag is set on every type, so an unknown type answers nothing
                    None => Value::Null,
                }
            }
            _ => Value::Null,
        }
    }
}
