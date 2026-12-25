//! GM commands: the dispatcher of zone/command.cpp (command_init, command_realdispatch, #help),
//! the Seperator argument parser of common/seperator.h and the command_settings /
//! command_subsettings status levels and aliases. The commands themselves are in gmcmd_cmds.rs.
//!
//! Not ported: saylinks in messages (plain text instead), bot commands (Bots are off). The EVENT_COMMAND /
//! EVENT_GM_COMMAND quest events and the GM command player event logs (`pe_gm_command`) are raised below.

use std::collections::HashMap;

use eq_db_repos::tables::command_subsettings::CommandSubsettings;

use crate::Server;
use crate::gmcmd_table::COMMANDS;
use crate::log;
use crate::worldserver::chat::WHITE;

/// Seperator(message, ' ', 10, 100, true): the arguments of a command line. Index 0 is the
/// command itself (`#zone`); an argument past the last one is empty.
pub struct Sep {
    pub msg: Vec<u8>,
    pub argnum: usize,
    arg: Vec<Vec<u8>>,
    plus: Vec<usize>,
}

/// command_reload: `#rl` and `#opcode` are `#reload logs` and `#reload opcodes`; their own arguments are
/// dropped. Before, they fell through to the list of reload types.
fn reload_alias(message: &[u8]) -> &[u8] {
    match Sep::new(message).a(0).as_str() {
        "#rl" => b"#reload logs",
        "#opcode" => b"#reload opcodes",
        _ => message,
    }
}

const MAX_ARGS: usize = 10;
const ARG_LEN: usize = 100;

fn is_div(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == 0
}

impl Sep {
    pub fn new(message: &[u8]) -> Sep {
        let m = message;
        let len = m.len();
        let arglen = ARG_LEN.min(len + 1);
        let at = |i: usize| m.get(i).copied().unwrap_or(0);
        let mut s = Sep {
            msg: m.to_vec(),
            argnum: 0,
            arg: vec![vec![]; MAX_ARGS + 2],
            plus: vec![len; MAX_ARGS + 2],
        };
        let (mut start, mut inarg) = (0usize, !is_div(at(0)));
        let mut inquote = at(0) == b'"' || at(0) == b'\'';
        s.plus[0] = 0;
        if len == 0 {
            return s;
        }
        let mut i = 0;
        while i < len {
            if inarg {
                let c = at(i);
                let quote_end = inquote && (c == b'\'' || c == b'"') && is_div(at(i + 1));
                if (!inquote && is_div(c)) || quote_end {
                    inquote = false;
                    let l = (i - start).min(arglen);
                    s.arg[s.argnum] = m[s.plus[s.argnum]..s.plus[s.argnum] + l].to_vec();
                    s.argnum += 1;
                    inarg = false;
                }
            } else if at(i) == b'"' || at(i) == b'\'' {
                inquote = true;
            } else {
                start = i;
                s.plus[s.argnum] = start;
                if !is_div(at(i)) {
                    inarg = true;
                }
            }
            if s.argnum > MAX_ARGS {
                break;
            }
            i += 1;
        }
        if inarg && s.argnum <= MAX_ARGS {
            let l = (i - start).min(arglen);
            s.arg[s.argnum] = m[s.plus[s.argnum]..s.plus[s.argnum] + l].to_vec();
        }
        s
    }

    /// arg[i] as text (latin1)
    pub fn a(&self, i: usize) -> String {
        eq_db_repos::latin1_decode(self.arg.get(i).map_or(&[][..], |v| &v[..]))
    }

    /// argplus[i]: the rest of the line from argument i
    pub fn plus(&self, i: usize) -> String {
        let p = self.plus.get(i).copied().unwrap_or(self.msg.len());
        eq_db_repos::latin1_decode(&self.msg[p.min(self.msg.len())..])
    }

    /// Seperator::IsNumber(i)
    pub fn is_number(&self, i: usize) -> bool {
        is_number(&self.a(i))
    }
}

/// Seperator::IsNumber(const char*)
pub fn is_number(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() {
        return false;
    }
    let mut dec = false;
    for (i, &c) in b.iter().enumerate() {
        if c.is_ascii_digit() {
            continue;
        }
        if c == b'.' && !dec {
            dec = true;
        } else if i == 0 && (c == b'-' || c == b'+') && b.len() > 1 {
        } else {
            return false;
        }
    }
    true
}

/// Strings::ToInt / ToUnsignedInt / ToBigInt (atoi-like: a leading number, else 0)
pub fn to_int(s: &str) -> i64 {
    let t = s.trim_start();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n: i64 = t.bytes().take_while(u8::is_ascii_digit).fold(0i64, |a, d| {
        a.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    });
    if neg { -n } else { n }
}

/// Strings::ToFloat
pub fn to_float(s: &str) -> f32 {
    let t = s.trim_start();
    let end = t
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && (c == '-' || c == '+')))
        .last()
        .map_or(0, |(i, _)| i + 1);
    t[..end].parse().unwrap_or(0.0)
}

/// Strings::ToBool: "1", "true", "on", "yes", "y", "enable(d)" and any non-zero number
pub fn to_bool(s: &str) -> bool {
    let l = s.to_lowercase();
    matches!(
        l.as_str(),
        "true" | "on" | "yes" | "y" | "enable" | "enabled"
    ) || to_int(&l) != 0
}

/// Strings::Commify
pub fn commify(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The level `command_add` gives `#set`, `#show` and `#find` (AccountStatus::Guide).
const SUB_LEVEL: i16 = 50;

struct Rec {
    desc: &'static str,
    admin: i16,
    func: &'static str,
}

/// The command list (commandlist and its aliases) and the command_subsettings.
#[derive(Default)]
pub struct Commands {
    pub loaded: bool,
    recs: Vec<Rec>,
    names: HashMap<String, usize>,
    subs: Vec<CommandSubsettings>,
    /// the `command_settings` rows of names the server has no command for: status and aliases
    pub(crate) other_rows: HashMap<String, (i16, Vec<String>)>,
}

impl Commands {
    #[cfg(test)]
    pub(crate) fn set_status_for_test(&mut self, name: &str, status: i16) {
        let i = self.names[name];
        self.recs[i].admin = status;
    }

    /// The status a command (or alias) needs.
    pub fn status_of(&self, name: &str) -> Option<i16> {
        self.names.get(name).map(|&i| self.recs[i].admin)
    }
}

impl Server {
    /// command_init: the code's list, then the status levels and aliases of command_settings.
    /// Commands missing from the table are inserted with their default status, rows of commands
    /// that no longer exist are deleted.
    /// False: `command_settings` could not be read and the running table stays (the built-in access
    /// levels would replace the server's).
    pub async fn command_init(&mut self) -> bool {
        let mut cmds = Commands {
            loaded: true,
            ..Default::default()
        };
        let mut order = vec![];
        // command_init adds `bot` after `bugs` only with Bots:Enabled (command.cpp:109)
        let mut list: Vec<(&str, &str, i16, &str)> = COMMANDS.to_vec();
        if self.rules.b("Bots:Enabled")
            && let Some(i) = list.iter().position(|c| c.0 == "bugs")
        {
            list.insert(
                i + 1,
                (
                    "bot",
                    "Type \"#bot help\" or \"^help\" to the see the list of available commands for bots.",
                    0,
                    "command_bot",
                ),
            );
        }
        for (n, d, a, f) in list {
            if cmds.names.contains_key(n) {
                log!(
                    Error,
                    "command_add() - Command [{n}] is a duplicate command name"
                );
                continue;
            }
            cmds.names.insert(n.to_string(), cmds.recs.len());
            order.push(n.to_string());
            cmds.recs.push(Rec {
                desc: d,
                admin: a,
                func: f,
            });
        }
        // Rust-only, and only with metrics on: the command table (and so command_settings) of a
        // server without metrics is the upstream list.
        if self.metrics.is_some() {
            cmds.names.insert("perf".into(), cmds.recs.len());
            order.push("perf".to_string());
            cmds.recs.push(Rec {
                desc: "perf - the zone's tick time, load, database queue and slowest opcodes and Lua scripts (metrics)",
                admin: 100,
                func: "command_perf",
            });
        }
        let table = self.db.t("command_settings");
        let rows = self
            .db
            .raw_ok(&format!(
                "SELECT `command`, `access`, `aliases` FROM `{table}`"
            ))
            .await;
        if rows.is_none() && self.gm_commands.loaded {
            return false;
        }
        let rows = rows.unwrap_or_default();
        let text =
            |c: &Option<Vec<u8>>| eq_db_repos::latin1_decode(c.as_deref().unwrap_or_default());
        let mut settings: HashMap<String, (i16, Vec<String>)> = HashMap::new();
        for r in &rows {
            if r.len() < 3 {
                continue;
            }
            let e = settings.entry(text(&r[0])).or_default();
            e.0 = to_int(&text(&r[1])) as u8 as i16;
            e.1 = text(&r[2])
                .split('|')
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .collect();
        }
        let subs = async {
            let mut c = self.db.conn().await?;
            self.db.repo::<CommandSubsettings>().get_all(&mut c).await
        }
        .await;
        match crate::db::ok(subs.map(Some), "command_subsettings") {
            Some(s) => cmds.subs = s,
            None if self.gm_commands.loaded => return false,
            None => {}
        }
        // static sub command aliases: #fi routes to #find item
        for (cmd, cs) in settings.iter_mut() {
            for e in cmds.subs.iter().filter(|e| &e.parent_command == cmd) {
                cs.1.extend(
                    e.top_level_aliases
                        .split('|')
                        .filter(|a| !a.is_empty())
                        .map(str::to_string),
                );
            }
        }
        let orphans: Vec<&String> = settings
            .keys()
            .filter(|c| !cmds.names.contains_key(*c) && *c != "perf")
            .collect();
        // the row of a script's command stays, also while its script is off or does not load
        let scripted = || {
            self.quests
                .as_ref()
                .is_some_and(|q| q.registers_commands(&self.cfg.dir.join("mods")))
        };
        if !orphans.is_empty() && !scripted() {
            let list = orphans
                .iter()
                .map(|c| format!("'{}'", eq_db_repos::escape(c)))
                .collect::<Vec<_>>()
                .join(",");
            log!(
                Info,
                "Deleting orphaned entries from `command_settings`: {list}"
            );
            let _ = self
                .db
                .raw_ok(&format!(
                    "DELETE FROM `{table}` WHERE `command` IN ({list})"
                ))
                .await;
        }
        let mut injected = vec![];
        for name in &order {
            let idx = cmds.names[name];
            let Some(cs) = settings.get(name) else {
                injected.push((name.clone(), cmds.recs[idx].admin));
                continue;
            };
            cmds.recs[idx].admin = cs.0;
            for a in &cs.1 {
                if cmds.names.contains_key(a) {
                    log!(
                        Info,
                        "command_init(): Warning: Alias [{a}] already exists as a command - skipping!"
                    );
                    continue;
                }
                cmds.names.insert(a.clone(), idx);
            }
        }
        if !injected.is_empty() {
            let values = injected
                .iter()
                .map(|(c, a)| format!("('{}', {a})", eq_db_repos::escape(c)))
                .collect::<Vec<_>>()
                .join(",");
            let _ = self
                .db
                .raw_ok(&format!(
                    "INSERT INTO `{table}` (`command`, `access`) VALUES {values}"
                ))
                .await;
        }
        log!(
            Info,
            "Loaded [{}] commands and aliases, [{}] sub command settings, [{}] command settings rows",
            cmds.names.len(),
            cmds.subs.len(),
            settings.len()
        );
        settings.retain(|c, _| !cmds.names.contains_key(c));
        cmds.other_rows = settings;
        self.gm_commands = cmds;
        true
    }

    /// The checks of command_realdispatch before a command runs: the command's index, or the code
    /// (-1 refused, -2 not a command) and the message the client gets.
    pub fn command_access(
        &self,
        id: u16,
        message: &[u8],
        ignore_status: bool,
    ) -> Result<usize, (i32, Option<&'static str>)> {
        let sep = Sep::new(message);
        let command: String = sep.a(0).chars().skip(1).collect();
        let Some(&idx) = self.gm_commands.names.get(&command) else {
            return Err((-2, None));
        };
        let admin = self.gm_commands.recs[idx].admin;
        let Some(c) = self.entity.clients.get(&id) else {
            return Err((-1, None));
        };
        let status = c.admin;
        let (mut is_sub, mut can_sub) = (false, false);
        if sep.argnum > 0 {
            // The dispatch ignores the case (`Strings::ToLower(sep->arg[1])`) and takes any alias of the parent, so the
            // level does too. The C++ compares exactly here: `#show Ip_lookup` ran at the level of `#show`.
            let rec = &self.gm_commands.recs[idx];
            let has_subs = matches!(rec.func, "command_set" | "command_show" | "command_find");
            let parent = if has_subs {
                &rec.func["command_".len()..]
            } else {
                command.as_str()
            };
            let sub = sep.a(1).to_lowercase();
            // `#showaas x`: cmd_parent rewrites it to `#show aas x`, which comes back here
            let rewritten = parent != command && crate::gmcmd_cmds::sub_alias(parent, &command);
            if let Some(e) = self.gm_commands.subs.iter().find(|e| {
                !rewritten && e.parent_command == parent && e.sub_command.to_lowercase() == sub
            }) {
                (is_sub, can_sub) = (true, status >= e.access_level as i16);
            } else if has_subs && !rewritten && status >= admin {
                // `content_flags`, `zone_data` ... have no level of their own (the C++ knows other names for some, and
                // deletes a row it does not know): a parent opened to players does not open these
                (is_sub, can_sub) = (true, status >= SUB_LEVEL);
            }
        }
        if !ignore_status {
            if !is_sub && status < admin {
                return Err((
                    -1,
                    Some("Your status is not high enough to use this command."),
                ));
            }
            if is_sub && !can_sub {
                return Err((
                    -1,
                    Some("Your status is not high enough to use this subcommand."),
                ));
            }
        }
        Ok(idx)
    }

    /// command_realdispatch (command_dispatch): 0 = ran, -1 = refused, -2 = not a command.
    pub async fn command_dispatch(&mut self, id: u16, message: &[u8], ignore_status: bool) -> i32 {
        if !self.gm_commands.loaded {
            Box::pin(self.command_init()).await;
        }
        let message = reload_alias(message);
        let sep = Sep::new(message);
        let command: String = sep.a(0).chars().skip(1).collect();
        let idx = match self.command_access(id, message, ignore_status) {
            Ok(idx) => idx,
            Err((-2, _)) => return self.script_command_dispatch(id, message, ignore_status),
            Err((code, text)) => {
                if let (Some(text), Some(c)) = (text, self.cl(id)) {
                    c.message(WHITE, text);
                }
                return code;
            }
        };
        let (admin, func) = (
            self.gm_commands.recs[idx].admin,
            self.gm_commands.recs[idx].func,
        );
        self.command_used(id, &command, admin, message);
        Box::pin(self.run_command(id, func, &sep)).await;
        0
    }

    /// What command_realdispatch does with a command that is about to run: the log, the player event
    /// and EVENT_GM_COMMAND.
    pub(crate) fn command_used(&mut self, id: u16, command: &str, admin: i16, message: &[u8]) {
        if admin >= COMMANDS_LOGGING_MIN_STATUS {
            let c = self.cl(id).map(|c| {
                (
                    eq_db_repos::latin1_decode(&c.name),
                    eq_db_repos::latin1_decode(&c.account_name),
                )
            });
            if let Some((n, a)) = c {
                log!(
                    Info,
                    "[{n}] ([{a}]) used command: [{}]",
                    eq_db_repos::latin1_decode(message)
                );
            }
        }
        self.pe_gm_command(id, command, message);
        // EVENT_GM_COMMAND
        if self
            .quests
            .as_ref()
            .is_some_and(|q| q.event_mentioned("gm_command"))
        {
            let text = eq_db_repos::latin1_decode(message);
            self.quest_event_player(crate::quest::Event::GmCommand, id, &text);
        }
    }

    /// Client::SendGMCommand
    pub async fn send_gm_command(&mut self, id: u16, message: &str, ignore_status: bool) -> bool {
        Box::pin(self.command_dispatch(id, &eq_db_repos::latin1_encode(message), ignore_status))
            .await
            >= 0
    }

    /// command_help: the commands this status may use, optionally filtered; each name is a silent saylink
    /// (`Saylink::Silent("#name")`) that runs the command when clicked
    pub fn command_help<'a>(
        &'a mut self,
        id: u16,
        sep: &'a Sep,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let search = sep.plus(1).to_lowercase();
            let Some(status) = self.cl(id).map(|c| c.admin) else {
                return;
            };
            let mut lines = vec![];
            let mut list = self.script_command_help();
            list.extend(self.gm_commands.names.iter().map(|(n, &i)| {
                let r = &self.gm_commands.recs[i];
                (n.clone(), r.desc.to_string(), r.admin)
            }));
            list.sort();
            for (n, desc, admin) in list {
                if !search.is_empty() && !n.contains(&search) && !desc.contains(&search) {
                    continue;
                }
                if status < admin {
                    continue;
                }
                let phrase = format!("#{n}");
                let link = crate::data_bucket::saylink_text(&self.db, &phrase, true, &phrase).await;
                lines.push(format!("{link} | {desc}"));
            }
            let Some(c) = self.cl(id) else { return };
            for l in &lines {
                c.message(WHITE, l);
            }
            c.message(
                WHITE,
                &format!(
                    "{} Command{} listed{}.",
                    lines.len(),
                    if lines.len() != 1 { "s" } else { "" },
                    if search.is_empty() {
                        String::new()
                    } else {
                        format!(" matching '{search}'")
                    }
                ),
            );
        })
    }
}

/// `COMMANDS_LOGGING_MIN_STATUS` (common/features.h): a command anybody may use is not logged
const COMMANDS_LOGGING_MIN_STATUS: i16 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separator_splits_like_the_c_class() {
        let s = Sep::new(b"#zone  qeynos 10 20");
        assert_eq!(s.argnum, 3); // the index of the last argument
        assert_eq!(
            (s.a(0), s.a(1), s.a(3)),
            ("#zone".into(), "qeynos".into(), "20".into())
        );
        assert_eq!(s.a(4), "");
        assert_eq!(s.plus(2), "10 20");
        assert!(s.is_number(2) && !s.is_number(1));
        // quotes group a "three word argument"
        let q = Sep::new(b"#spawn \"a b c\" 5");
        assert_eq!((q.argnum, q.a(1), q.a(2)), (2, "a b c".into(), "5".into()));
        // nothing after the command
        let e = Sep::new(b"#kill");
        assert_eq!((e.argnum, e.a(1)), (0, String::new()));
    }

    #[test]
    fn number_helpers() {
        assert!(is_number("-5") && is_number("1.5") && !is_number("-") && !is_number("1.2.3"));
        assert_eq!((to_int("12abc"), to_int("-7"), to_int("x")), (12, -7, 0));
        assert!(to_bool("on") && to_bool("1") && !to_bool("off") && !to_bool("0"));
        assert_eq!(
            (commify(1234567), commify(-999), commify(1000)),
            ("1,234,567".into(), "-999".into(), "1,000".into())
        );
    }

    #[test]
    fn command_list_matches_upstream_levels() {
        let find = |n: &str| COMMANDS.iter().find(|c| c.0 == n).map(|c| c.2);
        assert_eq!(find("zone"), Some(50)); // Guide
        assert_eq!(find("summonitem"), Some(200)); // GMMgmt
        assert_eq!(find("kill"), Some(100));
        assert_eq!(find("help"), Some(0));
        assert_eq!(find("worldshutdown"), Some(200));
    }

    use crate::client::{Client, ClientState, ConnState};

    /// A server and a connected client of the given account status.
    fn gm(status: i16) -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = status;
        let id = s.entity.add_client(c);
        (s, id)
    }

    /// The text of the OP_ChannelMessage packets the client got.
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| {
                // speak/journal/language bytes, type, target, "" sender, 3 x i32, then the text
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    /// `Mob::SendWearChangeAndLighting` at zone-in: a wear change per texture slot and the light appearance.
    /// Before, a client zoning in sent neither.
    #[tokio::test(flavor = "current_thread")]
    async fn wear_changes_and_light_go_out() {
        let (mut s, id) = gm(0);
        // a player has a race: the cache of the looks a client was sent (mob_appearance.cpp:399) keys on it
        s.entity.clients.get_mut(&id).unwrap().race = 1;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        // (a client has a race: the look's key holds it, and a key of 0 is "already sent")
        s.entity.clients.get_mut(&id).unwrap().race = 1;
        s.send_wear_change_and_lighting(id);
        let ops: Vec<eq_rof2::EmuOp> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(op, _)| *op)
            .collect();
        let wear = ops
            .iter()
            .filter(|&&op| op == eq_rof2::ops::OP_WearChange)
            .count();
        assert_eq!(wear, 9, "{ops:?}");
        assert!(ops.contains(&eq_rof2::ops::OP_SpawnAppearance));
    }

    /// `NPC::SetLevel` (Lua SetLevel, #level on an NPC): a higher level plays the level-up glow to the clients
    /// near, every change tells the zone the new level. Before, only the number changed.
    #[tokio::test(flavor = "current_thread")]
    async fn an_npc_level_change_shows_the_glow_going_up() {
        let (mut s, id) = gm(250);
        let t = std::sync::Arc::new(crate::npc_types::NpcType {
            level: 10,
            ..Default::default()
        });
        let npc = s.add_npc(crate::npc::Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None));
        let ops = |s: &mut Server| -> Vec<eq_rof2::EmuOp> {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.outbox.drain(..).map(|(op, _)| op).collect()
        };
        ops(&mut s);
        s.npc_set_level(npc, 20);
        let sent = ops(&mut s);
        assert!(sent.contains(&eq_rof2::ops::OP_LevelAppearance), "{sent:?}");
        assert!(sent.contains(&eq_rof2::ops::OP_SpawnAppearance));
        assert_eq!(s.entity.npcs[&npc].level, 20);
        s.npc_set_level(npc, 5);
        let sent = ops(&mut s);
        assert!(!sent.contains(&eq_rof2::ops::OP_LevelAppearance));
        assert!(sent.contains(&eq_rof2::ops::OP_SpawnAppearance));
    }

    /// `#gearup` without the optional `tool_gearup_armor_sets` table names the SQL file to source (upstream
    /// downloads and runs it). Before, the command was unknown.
    #[tokio::test(flavor = "current_thread")]
    async fn gearup_without_its_table_names_the_sql_file() {
        let (mut s, id) = gm(250);
        said(&mut s, id);
        s.command_dispatch(id, b"#gearup", false).await;
        let t = said(&mut s, id);
        assert!(
            t.iter()
                .any(|l| l.contains("2020_07_20_tool_gearup_armor_sets.sql")),
            "{t:?}"
        );
    }

    /// `#spawn`: a missing gender is the race's default (Mob::GetDefaultGender), "-" is 0
    #[tokio::test(flavor = "current_thread")]
    async fn spawn_takes_the_race_default_gender() {
        let (mut s, id) = gm(250);
        for (cmd, want) in [
            ("#spawn Bob 54", "Gender | Neuter (2)"),
            ("#spawn Bob 1 1 0 10 -", "Gender | Male (0)"),
            ("#spawn Bob 1 1 0 10 1", "Gender | Female (1)"),
        ] {
            said(&mut s, id);
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            let g = said(&mut s, id)
                .into_iter()
                .find(|t| t.starts_with("Gender | "));
            assert_eq!(g.as_deref(), Some(want), "{cmd}");
        }
        // the race and class lines name them, as `NPC::SpawnNPC` does: "Race | Human (1)", "Class | Warrior (1)"
        said(&mut s, id);
        s.command_dispatch(id, b"#spawn Bob 1 1", false).await;
        let t = said(&mut s, id);
        assert!(t.contains(&"Race | Human (1)".to_string()), "{t:?}");
        assert!(t.contains(&"Class | Warrior (1)".to_string()), "{t:?}");
        assert_eq!(t.last().map(String::as_str), Some("New NPC spawned!"));
        // the weapon, merchant and body type lines come between the texture and the closing line
        said(&mut s, id);
        s.command_dispatch(id, b"#spawn Bob 1 1 0 10 1 1 5 6 7 3", false)
            .await;
        let t = said(&mut s, id);
        let tail = &t[t.len() - 4..];
        assert_eq!(tail[0], "Weapon Item Number | Primary: 5 Secondary: 6");
        assert_eq!(tail[1], "Merchant ID | 7");
        assert_eq!(tail[2], "Body Type | Undead (3)");
        assert_eq!(tail[3], "New NPC spawned!");
    }

    /// `#summonitem` with a link whose body holds bytes over 0x7f: the hex fields are read from the
    /// bytes (it took them out of the decoded text by byte position and cut a character in half,
    /// a panic of the zone).
    #[tokio::test(flavor = "current_thread")]
    async fn a_link_with_high_bytes_does_not_crash_summonitem() {
        let (mut s, id) = gm(250);
        let mut cmd = b"#summonitem \x12".to_vec();
        // 56 body bytes: every second one is over 0x7f
        cmd.extend((0..56).map(|i| if i % 2 == 0 { 0xe9 } else { b'1' }));
        cmd.extend(b"Sword\x12");
        s.command_dispatch(id, &cmd, false).await;
        assert_eq!(crate::gmcmd_cmds::link_hex(b"0001F"), 31);
        assert_eq!(
            crate::gmcmd_cmds::link_hex(&[b'1', 0xe9, b'1', b'1', b'1']),
            0
        );
        assert_eq!(crate::gmcmd_cmds::link_hex(b"zzzzz"), 0);
    }

    /// Client:SendGMCommand: command_access answers before the command runs (as command_dispatch
    /// would), and the script's command runs through quest_do. Before, the method was missing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_script_sends_a_gm_command() {
        let (mut s, id) = gm(0);
        s.command_init().await;
        assert_eq!(
            s.command_access(id, b"#kill", false).err().map(|e| e.0),
            Some(-1)
        );
        assert!(s.command_access(id, b"#kill", true).is_ok());
        assert_eq!(
            s.command_access(id, b"#nosuch", true).err().map(|e| e.0),
            Some(-2)
        );
        s.quest_do(eq_quest_lua::HostAction::MobOp {
            id: u32::from(id),
            op: eq_quest_lua::MobOp::GmCommand {
                message: "#kill".into(),
                ignore_status: true,
            },
        })
        .await;
        assert_eq!(said(&mut s, id)[0], "#kill - Kills your target");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn status_below_the_command_is_refused_like_upstream() {
        let (mut s, id) = gm(0);
        assert_eq!(s.command_dispatch(id, b"#kill", false).await, -1);
        assert_eq!(
            said(&mut s, id),
            ["Your status is not high enough to use this command."]
        );
        // status 100 may #kill (no target: usage), 99 may not
        let (mut s, id) = gm(99);
        assert_eq!(s.command_dispatch(id, b"#kill", false).await, -1);
        let (mut s2, id2) = gm(100);
        assert_eq!(s2.command_dispatch(id2, b"#kill", false).await, 0);
        assert_eq!(said(&mut s2, id2)[0], "#kill - Kills your target");
        // ignore_status (SendGMCommand from a script) skips the check
        assert_eq!(s.command_dispatch(id, b"#kill", true).await, 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_commands_and_ported_stubs() {
        let (mut s, id) = gm(255);
        assert_eq!(s.command_dispatch(id, b"#nosuchcommand", false).await, -2);
        // every command of the table is ported now (#gearup was the last one this test used as a stub)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn perf_exists_only_with_metrics_and_needs_status() {
        // metrics off: not a command
        let (mut s, id) = gm(255);
        assert_eq!(s.command_dispatch(id, b"#perf", false).await, -2);
        // metrics on: status 100 and up
        let (mut s, id) = gm(99);
        s.metrics = Some(crate::metrics::ZoneMetrics::new());
        s.gm_commands = Default::default();
        assert_eq!(s.command_dispatch(id, b"#perf", false).await, -1);
        let (mut s, id) = gm(100);
        let m = crate::metrics::ZoneMetrics::new();
        m.tick_done(
            std::time::Duration::from_micros(2500),
            std::time::Duration::from_micros(2000),
        );
        m.opcode_in("OP_Jump", 40);
        m.lua_event(
            "npc_12",
            "event_say",
            std::time::Duration::from_micros(900),
            false,
        );
        s.metrics = Some(m);
        assert_eq!(s.command_dispatch(id, b"#perf", false).await, 0);
        let out = said(&mut s, id);
        assert_eq!(out.len(), 4, "{out:?}");
        assert!(
            out[0].starts_with("Tick, last minute (1 ticks): p50 2.50 ms")
                && out[0].contains("p99 2.50 ms"),
            "{out:?}"
        );
        assert_eq!(out[1], "Clients 1, NPCs 0, DB queue 0");
        assert!(out[2].contains("OP_Jump 0.0 ms/1"), "{out:?}");
        assert!(out[3].contains("npc_12 0.9 ms/1"), "{out:?}");
    }

    /// A server that opens `#show` to everyone (`command_settings` 0) and one sub command with it: the others keep their
    /// level in any spelling, also behind an alias.
    #[tokio::test(flavor = "current_thread")]
    async fn a_sub_command_keeps_its_level_in_any_case_and_behind_an_alias() {
        for (status, runs) in [(0, false), (80, true)] {
            let (mut s, id) = gm(status);
            s.command_dispatch(id, b"#show", false).await;
            let show = s.gm_commands.names["show"];
            s.gm_commands.recs[show].admin = 0;
            for (sub, access_level, alias) in [
                ("ip_lookup", 80, "iplookup"),
                ("aas", 80, "showaas"),
                ("stats", 0, "showstats"),
                ("uptime", 80, "theirs"),
            ] {
                s.gm_commands.subs.retain(|e| e.sub_command != sub);
                s.gm_commands.subs.push(
                    eq_db_repos::tables::command_subsettings::CommandSubsettings {
                        parent_command: "show".into(),
                        sub_command: sub.into(),
                        access_level,
                        ..Default::default()
                    },
                );
                s.gm_commands.names.insert(alias.into(), show);
            }
            const REFUSED: &str = "Your status is not high enough to use this subcommand.";
            for line in [
                "#show ip_lookup",
                "#show Ip_lookup",
                "#show IP_LOOKUP",
                "#iplookup",
                "#iplookup aas",
                "#showaas",
                "#theirs uptime",
                "#theirs Aas",
                "#show \"Ip_lookup\"",
                "#show content_flags",
                "#show Zone_Data",
                "#theirs zone_data",
            ] {
                said(&mut s, id);
                s.command_dispatch(id, line.as_bytes(), false).await;
                let out = said(&mut s, id);
                assert_eq!(out.iter().any(|t| t == REFUSED), !runs, "{line}: {out:?}");
                let unknown = out.iter().any(|t| t.starts_with("Command not found"));
                assert!(!unknown, "{line}: {out:?}");
            }
            for line in ["#show stats", "#show STATS", "#showstats", "#showstats aas"] {
                said(&mut s, id);
                s.command_dispatch(id, line.as_bytes(), false).await;
                let out = said(&mut s, id);
                assert!(out.iter().all(|t| t != REFUSED), "{line}: {out:?}");
            }
            // a script may run any of them for the player
            assert_eq!(s.command_dispatch(id, b"#theirs Ip_lookup", true).await, 0);
            let out = said(&mut s, id);
            assert!(out.iter().all(|t| t != REFUSED), "{out:?}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn scribespells_fills_the_book_and_unscribespells_empties_it() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        // a level 5 spell of class 1 (warrior slot 0 set, as GetScribeableSpells requires)
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.formula.classes[0] = 5;
        sp.formula.effect_id = [254; 12];
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 1;
        c.pp.spell_book = [u32::MAX; crate::zonedb::SPELLBOOK_SIZE];
        assert_eq!(s.command_dispatch(id, b"#scribespells", false).await, 0);
        assert_eq!(
            said(&mut s, id),
            ["Usage: #scribespells [Max Level] [Min Level]"]
        );
        assert_eq!(s.command_dispatch(id, b"#scribespells 4", false).await, 0);
        let book = s.entity.clients[&id].pp.spell_book;
        assert_eq!(book[0], u32::MAX);
        assert_eq!(s.command_dispatch(id, b"#scribespells 10", false).await, 0);
        let sent = |s: &Server, op| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(o, _)| *o == op)
                .count()
        };
        assert_eq!(sent(&s, eq_rof2::ops::OP_MemorizeSpell), 1);
        assert_eq!(said(&mut s, id), ["You have learned a new spell!"]);
        let book = s.entity.clients[&id].pp.spell_book;
        assert_eq!((book[0], book[1]), (10, u32::MAX));
        // already scribed: nothing new
        assert_eq!(s.command_dispatch(id, b"#scribespells 10", false).await, 0);
        assert_eq!(said(&mut s, id), Vec::<String>::new());
        assert_eq!(s.command_dispatch(id, b"#unscribespells", false).await, 0);
        let book = s.entity.clients[&id].pp.spell_book;
        assert_eq!(book[0], u32::MAX);
        assert_eq!(sent(&s, eq_rof2::ops::OP_DeleteSpell), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn memspell_unmemspell_and_castspell() {
        memspell_body().await;
    }

    /// `#castspell` is `SpellFinished` called directly, which asks the zone restrictions first (spells.cpp:2453-2455):
    /// a detrimental spell in a no combat zone is refused with "You cannot cast detrimental spells here." and
    /// does not land (found by the `spfx` differential scenario in freeportwest).
    #[tokio::test(flavor = "current_thread")]
    async fn castspell_asks_the_zone_restrictions_like_spell_finished() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = false;
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.name = "Test Hex".into();
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        sp.formula.detrimental = true;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        s.command_dispatch(id, b"#castspell 10", false).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        let told: Vec<String> = c
            .outbox
            .drain(..)
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .collect();
        let told = told.join("|");
        assert!(
            told.contains("You cannot cast detrimental spells here."),
            "{told}"
        );
        assert!(
            told.contains("Cast Test Hex (10) on yourself instantly."),
            "{told}"
        );
        s.zone.as_mut().unwrap().can_combat = true;
        s.command_dispatch(id, b"#castspell 10", false).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        let told: Vec<String> = c
            .outbox
            .drain(..)
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .collect();
        assert!(!told.join("|").contains("cannot cast detrimental"));
    }

    /// `Group::CastGroupSpell` hands every member to `SpellOnTarget` (groups.cpp:826-848), and `SpellFinished` casts on
    /// an ungrouped caster itself (spells.cpp:2700): a harmful group spell, a bard's group dispel, reaches the caster,
    /// whom it may attack ("you can attack yourself", aggro.cpp:739). Before, the group spell lost every target that was
    /// on the caster's side, the caster included, and did nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn castspell_of_a_harmful_group_spell_lands_on_the_caster() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = true;
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = 27; // cancel magic
        sp.formula.target_type = 41; // ST_Group
        sp.formula.good_effect = 1;
        sp.formula.detrimental = true;
        sp.aoe_range = 25.0;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        s.command_dispatch(id, b"#castspell 10", false).await;
        let c = &s.entity.clients[&id];
        assert!(c.outbox.iter().any(|(o, _)| *o == eq_rof2::ops::OP_Action));
    }

    /// `#castspell` is `SpellFinished(spell_id, t)`, which takes the spell's endurance cost (spells.cpp:2772-2777): a
    /// discipline with a cost drains the GM, never below 0 (found by the `spfx` scenario: Unflinching Will's 1785 left
    /// too little for the next discipline's upkeep upstream).
    #[tokio::test(flavor = "current_thread")]
    async fn castspell_takes_the_endurance_cost() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        sp.formula.good_effect = 1;
        sp.formula.detrimental = false;
        sp.formula.endurance_cost = 300;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        // the pool a recalculation keeps (the test data has no base endurance)
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.aa.bonuses.endurance = 1000;
        (c.max_end, c.endurance) = (1000, 500);
        s.command_dispatch(id, b"#castspell 10", false).await;
        assert_eq!(s.entity.clients[&id].endurance, 200);
        s.command_dispatch(id, b"#castspell 10", false).await;
        assert_eq!(s.entity.clients[&id].endurance, 0);
    }

    /// `SpellFinished` returns false for a beneficial buff that does not take hold (spells.cpp:2590), before it takes
    /// the endurance cost: Unflinching Will (1785) cast over a stronger discipline drains nothing (found by `spst`: the
    /// drain faded Sanctification at its upkeep in Rust only).
    #[tokio::test(flavor = "current_thread")]
    async fn castspell_of_a_blocked_buff_takes_no_endurance() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        for (sid, value, cost) in [(10, 10000, 0), (11, 100, 300)] {
            let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), sid);
            sp.formula.effect_id = [254; 12];
            sp.formula.effect_id[0] = 180;
            sp.formula.formula[0] = 100;
            sp.formula.base_value[0] = value;
            sp.formula.target_type = 6;
            sp.formula.good_effect = 1;
            sp.formula.detrimental = false;
            sp.formula.buff_duration_formula = 11;
            sp.formula.buff_duration = 3;
            sp.formula.endurance_cost = cost;
            sp.extra.ints.is_discipline = -1;
            sp.short_buff = false; // the discipline slot, not the song window
            s.spells.insert_for_test(sp);
        }
        s.spells.records = 12;
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.aa.bonuses.endurance = 1000;
        (c.max_end, c.endurance) = (1000, 500);
        s.command_dispatch(id, b"#castspell 10", false).await;
        s.command_dispatch(id, b"#castspell 11", false).await;
        assert!(s.entity.clients[&id].buffs.slots[crate::buffs::DISC_SLOT].is_some());
        assert_eq!(s.entity.clients[&id].endurance, 500);
    }

    /// A refused `SpellFinished` (no target, spells.cpp:2447) takes nothing; a landed buff whose nested recourse is
    /// the one that did not take hold still returns true (the answer is this target's own).
    #[tokio::test(flavor = "current_thread")]
    async fn spell_finished_false_is_this_targets_own_answer() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        for (sid, value, recourse) in [(10, 10000, 0), (11, 100, 0), (12, 20000, 11)] {
            let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), sid);
            sp.formula.effect_id = [254; 12];
            sp.formula.effect_id[0] = 180;
            sp.formula.formula[0] = 100;
            sp.formula.base_value[0] = value;
            sp.formula.target_type = 6;
            sp.formula.good_effect = 1;
            sp.formula.detrimental = false;
            sp.formula.buff_duration_formula = 11;
            sp.formula.buff_duration = 3;
            sp.extra.ints.is_discipline = -1;
            sp.extra.ints.recourse_link = recourse;
            s.spells.insert_for_test(sp);
        }
        s.spells.records = 13;
        let spell = |s: &Server, n| s.spells.get(n).unwrap().clone();
        s.spell_finished(id, id, &spell(&s, 10)).await;
        assert!(!s.spell_finished_false);
        // a weaker discipline: refused
        s.spell_finished(id, id, &spell(&s, 11)).await;
        assert!(s.spell_finished_false);
        // a single target spell with no such target: refused before anything lands
        let mut one = (*spell(&s, 10)).clone();
        one.formula.target_type = 5;
        s.spell_finished(id, 0x7fff, &std::sync::Arc::new(one))
            .await;
        assert!(s.spell_finished_false);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .buffs
            .slots
            .fill(None);
        // 12 lands; its recourse 11 is then refused by 12's own, stronger buff: still true for 12
        s.spell_finished(id, id, &spell(&s, 12)).await;
        assert!(!s.spell_finished_false);
    }

    /// The checks on the target run on the target `DetermineSpellTargets` settles on: a self spell is checked against the
    /// caster, not against the NPC the GM happens to have targeted (spells.cpp:2447-2462, 753-768).
    #[tokio::test(flavor = "current_thread")]
    async fn castspell_checks_the_resolved_target_not_the_selected_one() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = true;
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let npc = s.add_npc(crate::npc::Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None));
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(npc);
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.name = "Test Self Buff".into();
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        // players only: the NPC that is targeted would refuse it
        sp.pcnpc_only = 1;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        s.command_dispatch(id, b"#castspell 10", false).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        let told: String = c
            .outbox
            .drain(..)
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .collect();
        assert!(!told.contains("only works on other PCs"), "{told}");
        assert!(told.contains("Cast Test Self Buff (10)"), "{told}");
    }

    /// The cast path of #castspell on a 512 KB thread: the debug frames of the GM dispatch and the cast
    /// futures must not creep back to the 2 MB of a test thread.
    #[test]
    fn castspell_runs_on_a_512_kb_stack() {
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(memspell_body());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    async fn memspell_body() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = gm(255);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        // a combat zone (the zone restrictions of a cast)
        s.zone.as_mut().unwrap().can_combat = true;
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 10);
        sp.name = "Test Bolt".into();
        sp.formula.classes[0] = 5;
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        sp.formula.cast_time = 2000;
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.pp.mem_spells = [u32::MAX; 12];
        // usage and unknown ids
        assert_eq!(s.command_dispatch(id, b"#memspell", false).await, 0);
        assert_eq!(
            said(&mut s, id),
            ["Usage: #memspell [Spell ID] [Spell Gem]"]
        );
        s.command_dispatch(id, b"#memspell 9999", false).await;
        assert_eq!(said(&mut s, id), ["Spell ID 9999 could not be found."]);
        // into the first empty gem, then an explicit one (the old spell leaves it)
        s.command_dispatch(id, b"#memspell 10", false).await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[0], 10);
        s.command_dispatch(id, b"#memspell 10 3", false).await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[3], 10);
        s.command_dispatch(id, b"#unmemspell 10", false).await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[0], u32::MAX);
        s.command_dispatch(id, b"#unmemspell 10", false).await;
        s.command_dispatch(id, b"#unmemspell 10", false).await;
        assert_eq!(
            said(&mut s, id).last().unwrap(),
            "yourself do not have Test Bolt (10) memorized."
        );
        // #castspell: instantly on yourself, or with the cast time
        s.command_dispatch(id, b"#castspell 99999", false).await;
        assert_eq!(said(&mut s, id), ["Invalid Spell ID."]);
        s.command_dispatch(id, b"#castspell 10", false).await;
        assert_eq!(
            said(&mut s, id),
            ["Cast Test Bolt (10) on yourself instantly."]
        );
        assert!(!s.entity.clients[&id].casting.is_casting());
        s.command_dispatch(id, b"#castspell 10 0", false).await;
        assert_eq!(said(&mut s, id), ["Cast Test Bolt (10) on yourself."]);
        assert!(s.entity.clients[&id].casting.is_casting());
        // a corpse target is the target (a rez), not the caster
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut spawn.spawn.name, b"Bob's_corpse7");
        let corpse = s.add_player_corpse(
            crate::death::Corpse {
                position: [0.0; 4],
                spawn,
                decay: crate::timer::Timer::new(600_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: Some(crate::player_corpse::PlayerCorpseData::new(
                    7,
                    1,
                    b"Bob".to_vec(),
                    1000,
                )),
            },
            None,
        );
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(corpse);
        s.command_dispatch(id, b"#castspell 10", false).await;
        assert_eq!(
            said(&mut s, id),
            [format!(
                "Cast Test Bolt (10) on Bobscorpse ({corpse}) instantly."
            )]
        );
    }

    /// The level, the GM flag and the anonymous flag a GM sets reach the zone under their own appearance
    /// types (AppearanceType::WhoLevel 1, GM 20, Anonymous 21): type 22 is the guild's id, 14 the animation.
    #[tokio::test(flavor = "current_thread")]
    async fn set_level_gm_and_anon_go_out_under_their_own_appearance_types() {
        let (mut s, id) = gm(255);
        let mut w = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        w.client_state = ClientState::Connected;
        w.conn_state = ConnState::ClientConnectFinished;
        w.name = b"Watcher".to_vec();
        let watcher = s.entity.add_client(w);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 1;
        c.level = 5;
        c.pp.level = 5;
        // SpawnAppearance_Struct {spawn_id, type, parameter} of the GM as the watcher got them
        let seen = |s: &mut Server| -> Vec<(u16, u32)> {
            s.entity
                .clients
                .get_mut(&watcher)
                .unwrap()
                .outbox
                .drain(..)
                .filter(|(op, d)| {
                    *op == eq_rof2::ops::OP_SpawnAppearance && d[..2] == id.to_le_bytes()
                })
                .map(|(_, d)| {
                    (
                        u16::from_le_bytes([d[2], d[3]]),
                        u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                    )
                })
                .collect()
        };
        s.command_dispatch(id, b"#set level 12", false).await;
        assert_eq!(seen(&mut s), [(1, 12)]);
        s.command_dispatch(id, b"#set gm on", false).await;
        assert_eq!(seen(&mut s), [(20, 1)]);
        s.command_dispatch(id, b"#set anon 1", false).await;
        assert_eq!(seen(&mut s), [(21, 1)]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn set_level_welcomes_updates_the_exp_bar_and_who() {
        let (mut s, id) = gm(255);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 1;
        c.level = 5;
        c.pp.level = 5;
        // a skill above what level 12 allows (the test zone has no skill caps): the command lowers it and says so
        c.pp.skills[0] = 250;
        c.character_id = 1;
        let submitted = s.writer.submitted(1);
        s.command_dispatch(id, b"#set level 12", false).await;
        let c = &s.entity.clients[&id];
        assert_eq!((c.level, c.pp.level), (12, 12));
        let ops: Vec<_> = c.outbox.iter().map(|(o, _)| *o).collect();
        assert!(ops.contains(&eq_rof2::ops::OP_LevelUpdate));
        assert!(
            ops.contains(&eq_rof2::ops::OP_SkillUpdate),
            "SetSkill reports a lowered skill"
        );
        assert!(
            s.writer.submitted(1) > submitted,
            "and saves it with the character's other skills"
        );
        // the command's own SendLevelAppearance and the tribute update of Client::SetLevel
        assert!(ops.contains(&eq_rof2::ops::OP_LevelAppearance));
        assert!(ops.contains(&eq_rof2::ops::OP_TributeUpdate));
        assert!(
            ops.contains(&eq_rof2::ops::OP_ExpUpdate),
            "the exp bar is refreshed"
        );
        assert!(said(&mut s, id).contains(&"Welcome to level 12!".to_string()));
    }

    /// `#set exp exp` is `Client::SetEXP`: the gain says GAIN_XP, a loss "You have lost experience."
    #[tokio::test(flavor = "current_thread")]
    async fn set_exp_tells_a_gain_and_a_loss() {
        let (mut s, id) = gm(255);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 1;
        c.level = 5;
        c.pp.level = 5;
        c.pp.exp = 1000;
        s.command_dispatch(id, b"#set exp exp 1200", false).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage),
            "GAIN_XP"
        );
        c.outbox.clear();
        s.command_dispatch(id, b"#set exp exp 1100", false).await;
        let t = said(&mut s, id);
        assert!(t.iter().any(|l| l == "You have lost experience."), "{t:?}");
    }

    /// `#set exp aa` and `#set aa_exp aa` are `Client::SetEXP` too: AA experience worth a point or more becomes ability
    /// points. Before, the number was only written to the profile.
    #[tokio::test(flavor = "current_thread")]
    async fn set_aa_exp_turns_experience_into_points() {
        let (mut s, id) = gm(255);
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.class_, c.level, c.pp.level) = (1, 60, 60);
        let required = {
            let c = &s.entity.clients[&id];
            let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
            let exp = s.rules.f().exp_for_level(&m, &s.rules.formula, 60);
            let required = s.rules.f().required_aa_experience(&m, &s.rules.formula);
            s.entity.clients.get_mut(&id).unwrap().pp.exp = exp;
            required
        };
        for (line, points) in [("#set exp aa", 2), ("#set aa_exp aa", 4)] {
            let line = format!("{line} {}", required * 2 + 7);
            s.entity.clients.get_mut(&id).unwrap().outbox.clear();
            s.command_dispatch(id, line.as_bytes(), false).await;
            let c = &s.entity.clients[&id];
            // exp.cpp:652 before :754: the experience message, then the points it was worth
            let at = |op| c.outbox.iter().position(|(o, _)| *o == op).unwrap();
            assert!(
                at(eq_rof2::ops::OP_SimpleMessage) < at(eq_rof2::ops::OP_FormattedMessage),
                "{line}"
            );
            assert_eq!(({ c.pp.aapoints }, { c.pp.expAA }), (points, 7), "{line}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn help_lists_only_what_the_status_may_use() {
        let (mut s, id) = gm(0);
        assert_eq!(s.command_dispatch(id, b"#help acceptrules", false).await, 0);
        let out = said(&mut s, id);
        // the name is a silent saylink: its text is still the command, between the link marks
        assert!(
            out[0].contains("#acceptrules") && out[0].contains("| "),
            "{out:?}"
        );
        assert!(out[0].starts_with('\u{12}'), "a saylink: {out:?}");
        assert_eq!(
            out.last().unwrap(),
            "1 Command listed matching 'acceptrules'."
        );
        // a player may not see #aggrozone
        assert_eq!(s.command_dispatch(id, b"#help aggrozone", false).await, 0);
        assert_eq!(
            said(&mut s, id),
            ["0 Commands listed matching 'aggrozone'."]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn set_alias_without_a_command_settings_row_is_not_a_command() {
        // command_init only adds the aliases of commands that have a command_settings row
        let (mut s, id) = gm(255);
        assert_eq!(s.command_dispatch(id, b"#level 5", false).await, -2);
    }
}
