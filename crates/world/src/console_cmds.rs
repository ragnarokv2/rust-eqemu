//! The commands of the world telnet console (world/console.cpp RegisterConsoleFunctions) and the glue between the
//! sockets (console.rs) and the world loop. Ported: acceptmessages, auction, broadcast, echo, emote, flag, gmsay,
//! guildsay, iplookup, kick, lock, lsreconnect, md5, ooc, ping, quit, exit, setpass, signalcharbyname, tell,
//! unlock, version, who, whoami, worldshutdown, zoneshutdown, zonestatus, uptime, reloadworld; console_cmds2.rs has
//! api, czcast, czmove, wwcast, wwmove, wwmarquee, reloadzonequests, zonebootup and zonelock.
//! Kept C++ behavior: the account password is compared as plain text or MD5 (Database::CheckLogin).

use crate::console::{Action, ConsoleEv, Session, split_command};
use crate::pod::{self, to_vec};
use crate::structs::emu::ServerChannelMessage_Struct;
use crate::world::World;
use tokio::sync::mpsc::UnboundedSender;

pub struct ConsoleConn {
    pub session: Session,
    pub tx: UnboundedSender<Vec<u8>>,
}

/// the CZ update types by the name the console uses
pub(crate) const CZ_UPDATE_TYPES: [(&str, u8); 6] = [
    ("character", 0),
    ("group", 1),
    ("raid", 2),
    ("guild", 3),
    ("expedition", 4),
    ("name", 5),
];
const WORLD_REPOP: i32 = 32;
const CZ_UPDATE_TYPE_CLIENT_NAME: u8 = 5;
const CHAN_GUILD: u16 = 0;
const CHAN_AUCTION: u16 = 4;
const CHAN_OOC: u16 = 5;
const CHAN_BROADCAST: u16 = 6;
const CHAN_TELL: u16 = 7;
const CHAN_GMSAY: u16 = 11;

/// (name, status required, help line) in the C++ registration (std::map) order
const COMMANDS: &[(&str, i16, &str)] = &[
    ("acceptmessages", 50, "acceptmessages [on/off]"),
    ("api", 200, "api"),
    ("auction", 50, "auction [message]"),
    ("broadcast", 50, "broadcast [message]"),
    ("czcast", 50, "czcast [type] [identifier] [spell_id]"),
    (
        "czmove",
        50,
        "czmove [type] [identifier] [instance_id|zone_short_name] - instance_id and zone_short_name are interchangeable",
    ),
    ("echo", 50, "echo [on/off]"),
    (
        "emote",
        50,
        "emote [zonename or charname or world] [type] [message]",
    ),
    ("exit", 50, "exit"),
    ("flag", 200, "flag [status] [accountname]"),
    ("gmsay", 50, "gmsay [message]"),
    (
        "guildsay",
        50,
        "guildsay [Character Name] [Guild ID] [Message]",
    ),
    ("iplookup", 50, "iplookup [name]"),
    ("kick", 150, "kick [charname]"),
    ("lock", 150, "lock"),
    ("lsreconnect", 50, "LSReconnect"),
    ("md5", 50, "md5"),
    ("ooc", 50, "ooc [message]"),
    ("ping", 50, "ping"),
    ("quit", 50, "quit"),
    ("reloadworld", 200, "reloadworld"),
    (
        "reloadzonequests",
        200,
        "reloadzonequests [zone_short_name]",
    ),
    ("setpass", 200, "setpass [account_name] [new_password]"),
    ("signalcharbyname", 50, "signalcharbyname charname ID"),
    ("tell", 50, "tell [name] [message]"),
    ("unlock", 150, "unlock"),
    ("uptime", 50, "uptime [zone_server_id]"),
    ("version", 50, "version"),
    ("who", 50, "who"),
    ("whoami", 50, "whoami"),
    ("worldshutdown", 200, "worldshutdown"),
    (
        "wwcast",
        50,
        "wwcast [spell_id] [min_status] [max_status] - min_status and max_status are optional",
    ),
    ("wwmarquee", 50, "wwmarquee <type> <message>"),
    (
        "wwmove",
        50,
        "wwmove [instance_id|zone_short_name] [min_status] [max_status] -  min_status and max_status are optional, instance_id and zone_short_name are interchangeable",
    ),
    (
        "zonebootup",
        150,
        "zonebootup [zone_server_id] [zone_short_name]",
    ),
    (
        "zonelock",
        150,
        "zonelock [list|lock|unlock] [zone_short_name]",
    ),
    (
        "zoneshutdown",
        150,
        "zoneshutdown [zone_short_name or zone_server_id]",
    ),
    ("zonestatus", 50, "zonestatus"),
];

impl World {
    pub async fn console_event(&mut self, ev: ConsoleEv) {
        match ev {
            ConsoleEv::Open(id, addr, tx) => {
                let session = Session::new(&addr);
                self.console.insert(id, ConsoleConn { session, tx });
                self.console_flush(id);
            }
            ConsoleEv::Lines(id, data) => {
                let acts = match self.console.get_mut(&id) {
                    Some(c) => c.session.on_read(&data),
                    None => return,
                };
                for a in acts {
                    self.console_action(id, a).await;
                }
                self.console_flush(id);
            }
            ConsoleEv::Closed(id) => {
                self.console.remove(&id);
            }
        }
    }

    pub(crate) fn console_flush(&mut self, id: u64) {
        let Some(c) = self.console.get_mut(&id) else {
            return;
        };
        if !c.session.out.is_empty() {
            let _ = c.tx.send(std::mem::take(&mut c.session.out));
        }
        if c.session.disconnect {
            let _ = c.tx.send(vec![]);
            self.console.remove(&id);
        }
    }

    async fn console_action(&mut self, id: u64, a: Action) {
        match a {
            Action::Login(user, pass) => {
                // ParseAccountString: "loginserver:account", the loginserver defaults to "eqemu"
                let (ls, acct) = match user.split_once(':') {
                    Some((l, a)) if !a.contains(':') => (l.to_string(), a.to_string()),
                    _ => ("eqemu".to_string(), user.clone()),
                };
                let (aid, name, status) = self.db.check_login(&acct, &pass, &ls).await;
                if let Some(c) = self.console.get_mut(&id) {
                    c.session.login_result(aid, name, status);
                }
            }
            Action::Command(line) => self.console_command(id, &line).await,
        }
    }

    pub(crate) fn cline(&mut self, id: u64, m: &str) {
        if let Some(c) = self.console.get_mut(&id) {
            c.session.send_line(m);
        }
    }

    /// ConsoleServer::ProcessCommand
    pub async fn console_command(&mut self, id: u64, line: &str) {
        let Some((cmd, args)) = split_command(line) else {
            return;
        };
        let (admin, user) = match self.console.get(&id) {
            Some(c) => (c.session.admin, c.session.user.clone()),
            None => return,
        };
        if cmd == "help" || cmd == "?" {
            self.cline(id, "Commands:");
            for (_, st, h) in COMMANDS.iter().filter(|(_, st, _)| *st <= admin) {
                let _ = st;
                self.cline(id, &format!("  {h}"));
            }
        } else if let Some(&(_, need, _)) = COMMANDS.iter().find(|(n, _, _)| *n == cmd) {
            if admin >= need {
                self.console_run(id, &cmd, &args, &user, admin).await;
            } else {
                self.cline(id, &format!("Access denied for command: {cmd}"));
            }
        } else {
            self.cline(id, &format!("Command not found: {cmd}"));
        }
        if let Some(c) = self.console.get_mut(&id)
            && !c.session.disconnect
        {
            c.session.send_prompt();
        }
        self.console_flush(id);
    }

    fn console_scm(&self, user: &str, to: &str, chan: u16, msg: &str) {
        let mut scm: ServerChannelMessage_Struct = pod::zeroed();
        pod::set_cstr(&mut scm.from, format!("*{user}").as_bytes());
        pod::set_cstr(&mut scm.to, to.as_bytes());
        pod::set_cstr(&mut scm.deliverto, to.as_bytes());
        scm.lang_skill = 100;
        scm.chan_num = chan;
        let mut b = to_vec(&scm);
        // the C++ formats into a 1024 byte buffer
        let m = &msg.as_bytes()[..msg.len().min(1023)];
        b.extend_from_slice(m);
        b.push(0);
        self.zones_send_all(crate::ops::ChannelMessage, &b);
    }

    /// A block of text to the console: lines split at `^` (zone emote style) and at CR LF
    fn console_text(&mut self, id: u64, text: &str) {
        for l in text.split('^').flat_map(|p| p.split("\r\n")) {
            self.cline(id, l);
        }
    }

    /// ConsoleWho -> ClientList::ConsoleSendWhoAll
    fn console_who(&mut self, id: u64, args: &[String], admin: i16) {
        let (mut gm, mut lo, mut hi, mut whom) = (false, 0xFFFFu32, 0xFFFFu32, String::new());
        for a in args {
            if a.eq_ignore_ascii_case("gm") {
                gm = true;
            } else if let Ok(n) = a.parse::<u32>() {
                if lo == 0xFFFF {
                    lo = n;
                    hi = n;
                } else if n > lo {
                    hi = n;
                } else {
                    lo = n;
                }
            } else {
                whom = a.chars().take(63).collect();
            }
        }
        let pre = |s: &[u8]| {
            s.len() >= whom.len() && s[..whom.len()].eq_ignore_ascii_case(whom.as_bytes())
        };
        let mut out = String::from("Players on server:\r\n");
        let mut x = 0u32;
        for c in &self.cles {
            let zone = self.zone_name(c.zone);
            let hit = c.online >= crate::cle::Status::Zoning
                && ((c.admin >= 80 && c.gm != 0) || !gm)
                && (lo == 0xFFFF || (u32::from(c.level) >= lo && u32::from(c.level) <= hi))
                && (whom.is_empty()
                    || zone.is_some_and(pre)
                    || pre(&c.name)
                    || pre(&self.guild_name(c.guild_id))
                    || (admin >= 100 && pre(&c.account_name)));
            if !hit {
                continue;
            }
            let label = [
                (250, "* GM-Impossible * "),
                (200, "* GM-Mgmt * "),
                (180, "* GM-Coder * "),
                (170, "* GM-Areas * "),
                (160, "* QuestMaster * "),
                (150, "* GM-Lead Admin * "),
                (100, "* GM-Admin * "),
                (95, "* GM-Staff * "),
                (90, "* EQ Support * "),
                (85, "* GM-Tester * "),
                (81, "* Senior Guide * "),
                (80, "* QuestTroupe * "),
                (50, "* Guide * "),
                (20, "* Apprentice Guide * "),
                (10, "* Steward * "),
            ]
            .iter()
            .find(|(s, _)| c.admin >= *s)
            .map_or("", |(_, l)| *l);
            let guild = self
                .guilds
                .name(c.guild_id)
                .map_or(String::new(), |g| format!(" <{}>", crate::text::lossy(&g)));
            let lfg = if c.lfg { " LFG" } else { "" };
            let acc = if admin >= 150 && admin >= c.admin {
                format!(
                    " AccID: {} AccName: {} LSID: {} Status: {}",
                    c.account_id,
                    crate::text::lossy(&c.account_name),
                    c.ls_id,
                    c.admin
                )
            } else {
                String::new()
            };
            let name = crate::text::lossy(&c.name);
            let zname = zone.map_or("(null)".to_string(), crate::text::lossy);
            let (cl, rc) = (
                crate::names::class_name_level(c.class_, c.level),
                crate::names::race_name(c.race),
            );
            let line = if c.anon == 2 {
                if admin >= 100 && admin >= c.admin {
                    format!(
                        "  {label}[RolePlay {} {cl}] {name} ({rc}){guild} zone: {zname}{lfg}{acc}",
                        c.level
                    )
                } else if c.admin >= 80 && admin < 80 && c.gm != 0 {
                    continue;
                } else {
                    format!("  {label}[ANONYMOUS] {name}{guild}{lfg}{acc}")
                }
            } else if c.anon == 1 {
                if admin >= 100 && admin >= c.admin {
                    format!(
                        "  {label}[ANON {} {cl}] {name} ({rc}){guild} zone: {zname}{lfg}{acc}",
                        c.level
                    )
                } else if c.admin >= 80 && c.gm != 0 {
                    continue;
                } else {
                    format!("  {label}[ANONYMOUS] {name}{lfg}{acc}")
                }
            } else {
                format!(
                    "  {label}[{} {cl}] {name} ({rc}){guild} zone: {zname}{lfg}{acc}",
                    c.level
                )
            };
            out += &line;
            out += "\r\n";
            x += 1;
            if x >= 20 && admin < 80 {
                break;
            }
        }
        if x >= 20 && admin < 80 {
            out += "too many results...20 players shown";
        } else {
            out += &format!("{x} players online");
        }
        if admin >= 100 && gm {
            out += "\r\n";
        }
        self.console_text(id, &out);
    }

    async fn console_run(&mut self, id: u64, cmd: &str, a: &[String], user: &str, admin: i16) {
        let join = |from: usize| a[from.min(a.len())..].join(" ");
        match cmd {
            "who" => self.console_who(id, a, admin),
            "zonestatus" => {
                let lines = std::cell::RefCell::new(vec![]);
                self.zone_status_to(admin, &|m| lines.borrow_mut().push(m.to_string()));
                for l in lines.into_inner() {
                    self.console_text(id, &l);
                }
            }
            "iplookup" if !a.is_empty() => {
                let lines = std::cell::RefCell::new(vec![]);
                self.cle_list_to(admin, Some(a[0].as_bytes()), &|m| {
                    lines.borrow_mut().push(m.to_string())
                });
                for l in lines.into_inner() {
                    self.console_text(id, &l);
                }
            }
            "uptime" => match a
                .first()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&n| n > 0)
            {
                Some(n) => {
                    if let Some(z) = self.zone(n).map(|z| z.id) {
                        let mut u: crate::structs::emu::ServerUptime_Struct = pod::zeroed();
                        pod::set_cstr(&mut u.adminname, format!("*{user}").as_bytes());
                        u.zoneserverid = n;
                        self.zone_send(z, crate::ops::Uptime, &to_vec(&u));
                    } else {
                        self.cline(id, "Zoneserver not found.");
                    }
                }
                None if a.is_empty() => {}
                None => {
                    let t = crate::zones::ms_to_time(crate::timer::now_ms());
                    self.cline(id, &format!("Worldserver Uptime | {t}"));
                }
            },
            "reloadworld" => {
                self.cline(id, "Reloading World...");
                // ServerReload::Type::WorldRepop
                self.send_server_reload(WORLD_REPOP, None).await;
            }
            "signalcharbyname" if a.len() >= 2 => {
                self.cline(
                    id,
                    &format!(
                        "Signal Sent to {} with ID {}",
                        a[0],
                        a[1].parse::<i32>().unwrap_or(0)
                    ),
                );
                // CZSignal_Struct (packed): u8 update_type, i32 identifier, i32 signal_id, client_name[64]
                let mut b = vec![0u8; 73];
                b[0] = CZ_UPDATE_TYPE_CLIENT_NAME;
                b[5..9].copy_from_slice(&a[1].parse::<i32>().unwrap_or(0).to_le_bytes());
                let name = a[0].as_bytes();
                let n = name.len().min(63);
                b[9..9 + n].copy_from_slice(&name[..n]);
                self.zones_send_all(crate::ops::CZSignal, &b);
            }
            "whoami" => {
                self.cline(id, &format!("You are logged in as '{user}'"));
                self.cline(id, &format!("You are known as '*{user}'"));
                self.cline(id, &format!("AccessLevel: '{admin}'"));
            }
            "version" => {
                self.cline(id, &format!("Current version information. \n  {} \n  Compiled on: {} \n  Last modified on: {}", "rust-world", "n/a", "n/a"));
            }
            "md5" => {
                if let Some(s) = a.first() {
                    let h = self.db.md5(s).await;
                    self.cline(id, &format!("MD5: {h}"));
                }
            }
            "acceptmessages" => match a.first().map(|s| s.to_lowercase()).as_deref() {
                Some("on") | Some("off") => {
                    let on = a[0].eq_ignore_ascii_case("on");
                    if let Some(c) = self.console.get_mut(&id) {
                        c.session.accept_messages = on;
                    }
                }
                _ => self.cline(id, "Usage: acceptmessages [on/off]"),
            },
            "quit" | "exit" => {
                if let Some(c) = self.console.get_mut(&id) {
                    c.session.disconnect = true;
                }
            }
            "tell" if a.len() >= 2 => self.console_scm(user, &a[0], CHAN_TELL, &join(1)),
            "broadcast" if !a.is_empty() => self.console_scm(user, "", CHAN_BROADCAST, &join(0)),
            "gmsay" if !a.is_empty() => self.console_scm(user, "", CHAN_GMSAY, &join(0)),
            "ooc" if !a.is_empty() => self.console_scm(user, "", CHAN_OOC, &join(0)),
            "auction" if !a.is_empty() => self.console_scm(user, "", CHAN_AUCTION, &join(0)),
            "guildsay" if a.len() >= 2 => {
                let guild: u32 = a[1].parse().unwrap_or(0);
                if guild != 0 {
                    let m = format!("{} tells the guild, '{}'", a[0], join(2));
                    self.send_emote(
                        b"",
                        guild,
                        crate::zones::status::PLAYER,
                        CHAN_GUILD_EMOTE,
                        &m,
                    );
                }
            }
            "emote" if a.len() >= 3 => {
                let ty: u32 = a[1].parse().unwrap_or(0);
                let m = join(2);
                let to: &[u8] = if a[0].eq_ignore_ascii_case("world") {
                    b""
                } else {
                    a[0].as_bytes()
                };
                self.send_emote(to, 0, crate::zones::status::PLAYER, ty, &m);
            }
            "kick" if !a.is_empty() => {
                let mut k: crate::structs::emu::ServerKickPlayer_Struct = pod::zeroed();
                pod::set_cstr(&mut k.adminname, format!("*{user}").as_bytes());
                pod::set_cstr(&mut k.name, a[0].as_bytes());
                k.adminrank = admin;
                self.zones_send_all(crate::ops::KickPlayer, &to_vec(&k));
            }
            "lock" | "unlock" => {
                self.cfg.locked = cmd == "lock";
                let past = if self.cfg.locked {
                    "locked"
                } else {
                    "unlocked"
                };
                self.ls_send_status_all();
                let up = self.ls.iter().any(|l| l.tx.is_some());
                self.cline(
                    id,
                    &if up {
                        format!("World {past}.")
                    } else {
                        format!("World {past}, but login server not connected.")
                    },
                );
            }
            "flag" => {
                if a.len() < 2 || a[0].parse::<i32>().is_err() {
                    self.cline(id, "Usage: flag [status] [accountname]");
                } else {
                    let status: i32 = a[0].parse().unwrap_or(0);
                    if status > i32::from(admin) {
                        self.cline(id, "You cannot set people's status to higher than your own");
                    } else if !self.db.set_account_status(&a[1], status).await {
                        self.cline(id, "Unable to flag account!");
                    } else {
                        self.cline(id, "Account Flaged");
                    }
                }
            }
            "setpass" => {
                if a.len() != 2 {
                    self.cline(id, "Format: setpass accountname password");
                } else {
                    let (name, pass) = (&a[0], &a[1]);
                    let (ls, acct) = match name.split_once(':') {
                        Some((l, n)) => (l.to_string(), n.to_string()),
                        None => ("eqemu".to_string(), name.clone()),
                    };
                    // kept: upstream looks the account up and then does nothing with the password
                    if self.db.account_id_by_name(&acct, &ls).await == 0 {
                        self.cline(id, "Error: Account not found");
                    }
                    let _ = pass;
                }
            }
            "zoneshutdown" => {
                if a.is_empty() {
                    self.cline(id, "Usage: zoneshutdown zoneshortname");
                } else {
                    let mut s: crate::structs::emu::ServerZoneStateChange_Struct = pod::zeroed();
                    pod::set_cstr(&mut s.admin_name, format!("*{user}").as_bytes());
                    let target = match a[0].parse::<u32>() {
                        Ok(n) => {
                            s.zone_server_id = n;
                            self.zone(n).map(|z| z.id)
                        }
                        Err(_) => self.find_zone_by_name(a[0].as_bytes()),
                    };
                    match target {
                        Some(t) => self.zone_send(t, crate::ops::ZoneShutdown, &to_vec(&s)),
                        None => self.cline(id, "Error: ZoneShutdown: zoneserver not found"),
                    }
                }
            }
            "worldshutdown" => {
                let usage = "Usage: worldshutdown [now] [disable] ([time] [interval])";
                let num = |s: &String| s.parse::<u32>().ok().filter(|&n| n > 0);
                match a.len() {
                    2 => match (num(&a[0]), num(&a[1])) {
                        (Some(t), Some(i)) => self.world_shutdown(t, i),
                        _ => self.cline(id, usage),
                    },
                    1 if a[0].eq_ignore_ascii_case("now") => self.world_shutdown(0, 0),
                    1 if a[0].eq_ignore_ascii_case("disable") => {
                        self.cline(id, "[SYSTEM] World shutdown has been aborted.");
                        self.send_emote(
                            b"",
                            0,
                            crate::zones::status::PLAYER,
                            crate::zones::chat::YELLOW,
                            "[SYSTEM] World shutdown has been aborted.",
                        );
                        self.shutdown_timer.disable();
                        self.reminder.disable();
                    }
                    _ => self.cline(id, usage),
                }
            }
            // echo, ping, lsreconnect: ConsoleNull; the rest of the table with too few arguments does nothing
            _ => {
                self.console_run_more(id, cmd, a, user, admin).await;
            }
        }
    }

    /// ConsoleSendChannelMessage: chat the C++ also prints on every console that accepts messages. A tell
    /// to `*name` goes to that console only.
    pub fn console_channel_message(
        &mut self,
        chan: u16,
        from: &str,
        to: &str,
        guild: u32,
        msg: &str,
    ) {
        let ooc = self.rules.b("Chat:ServerWideOOC");
        let auction = self.rules.b("Chat:ServerWideAuction");
        let text = match chan {
            CHAN_GUILD => format!("{from} tells the guild [{guild}], '{msg}'"),
            CHAN_AUCTION if auction => format!("{from} auctions, '{msg}'"),
            CHAN_OOC if ooc => format!("{from} says ooc, '{msg}'"),
            CHAN_BROADCAST => format!("{from} BROADCASTS, '{msg}'"),
            CHAN_TELL => format!("[{from}] tells {to}, '{msg}'"),
            CHAN_GMSAY => format!("{from} GMSAYS, '{msg}'"),
            _ => return,
        };
        let ids: Vec<u64> = self.console.keys().copied().collect();
        for id in ids {
            if let Some(c) = self.console.get_mut(&id) {
                c.session.queue_message(&text);
            }
            self.console_flush(id);
        }
    }
}

/// Chat::Guild
const CHAN_GUILD_EMOTE: u32 = 259;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    fn world() -> World {
        let cfg = Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = unbounded_channel();
        World::new(cfg, Rules::default(), Db::offline(), tx)
    }

    async fn open(w: &mut World, addr: &str) -> UnboundedReceiver<Vec<u8>> {
        let (tx, rx) = unbounded_channel();
        w.console_event(ConsoleEv::Open(1, addr.parse().unwrap(), tx))
            .await;
        rx
    }

    fn text(rx: &mut UnboundedReceiver<Vec<u8>>) -> String {
        let mut s = String::new();
        while let Ok(b) = rx.try_recv() {
            s += &String::from_utf8_lossy(&b);
        }
        s
    }

    #[tokio::test]
    async fn localhost_gets_help_and_whoami_and_unknown_commands_are_refused() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        assert!(text(&mut rx).contains("assuming admin"));
        w.console_event(ConsoleEv::Lines(1, b"whoami\r\nnope\r\nhelp\r\n".to_vec()))
            .await;
        let t = text(&mut rx);
        assert!(t.contains("AccessLevel: '255'"), "{t}");
        assert!(t.contains("Command not found: nope"));
        assert!(t.contains("  kick [charname]"));
    }

    #[tokio::test]
    async fn a_low_status_account_is_denied_the_admin_commands() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        w.console.get_mut(&1).unwrap().session.admin = 60;
        w.console_event(ConsoleEv::Lines(
            1,
            b"kick bob\nlock\nacceptmessages\n".to_vec(),
        ))
        .await;
        let t = text(&mut rx);
        assert!(t.contains("Access denied for command: kick"), "{t}");
        assert!(t.contains("Access denied for command: lock"));
        assert!(t.contains("Usage: acceptmessages [on/off]"));
        assert!(!w.cfg.locked);
    }

    #[tokio::test]
    async fn lock_and_quit_work_and_chat_reaches_consoles_that_accept_it() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        w.console_event(ConsoleEv::Lines(1, b"lock\n".to_vec()))
            .await;
        assert!(w.cfg.locked);
        assert!(text(&mut rx).contains("World locked, but login server not connected."));
        w.console_channel_message(CHAN_BROADCAST, "Bob", "", 0, "hi");
        assert_eq!(text(&mut rx), "");
        w.console_event(ConsoleEv::Lines(1, b"acceptmessages on\n".to_vec()))
            .await;
        text(&mut rx);
        w.console_channel_message(CHAN_BROADCAST, "Bob", "", 0, "hi");
        assert!(text(&mut rx).contains("Bob BROADCASTS, 'hi'"));
        w.console_event(ConsoleEv::Lines(1, b"quit\n".to_vec()))
            .await;
        assert!(w.console.is_empty());
    }

    #[tokio::test]
    async fn the_cross_zone_commands_check_their_arguments_and_say_what_they_sent() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        w.console_event(ConsoleEv::Lines(
            1,
            b"czcast\nczcast group 0 5\nczcast name 5 5\nczcast group 3 x\nczcast group 3 77\nwwcast\nwwcast 0\nwwcast 12 1 200\nwwmarquee 5\nwwmarquee 5 hello world\nreloadzonequests\nzonelock list\nzonelock bogus\nczmove group 3 nowhere\n"
                .to_vec(),
        ))
        .await;
        let t = text(&mut rx);
        assert!(
            t.contains("czcast character [character_id] [spell_id]"),
            "{t}"
        );
        assert!(t.contains("Identifier is invalid for 'group'."));
        assert!(t.contains("Empty name is invalid."));
        assert!(t.contains("Spell ID is invalid."));
        assert!(t.contains("Casting spell ID 77 across zones by group with an identifier of 3."));
        assert!(t.contains("wwcast [spell_id] [min_status] [max_status]"));
        assert!(t.contains("Spell ID 0 is invalid."));
        assert!(t.contains(
            "Casting spell ID 12 world wide for players with a status between 1 and 200."
        ));
        assert!(t.contains("Usage: wwmarquee <type> <message>"));
        assert!(t.contains("Sent world marquee type 5: hello world"));
        assert!(t.contains("[zone_short_name] required as argument"));
        assert!(t.contains("There are no zones locked."));
        assert!(t.contains("#zonelock sub-commands"));
        assert!(t.contains("No zone with the short name 'nowhere' exists."));
    }

    /// What the console sends is what a zone reads (`common/servertalk.h`, packed). Before, the signal, spell
    /// and move packets were written as if the structs were not packed.
    #[tokio::test]
    async fn a_zone_reads_what_the_cross_zone_commands_send() {
        use rust_zone::czww::{Msg, What, Who, parse};
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        let mut zone = crate::adventure::tests::add_zone(&mut w, 1, 1, 0);
        w.console_event(ConsoleEv::Lines(
            1,
            b"signalcharbyname Alice 42\nczcast group 3 77\nczcast name Alice 77\nczmove group 3 5\nwwcast 12 1 200\nwwmove 5 1 200\nwwmarquee 5 hello world\n"
                .to_vec(),
        ))
        .await;
        let mut got = vec![];
        while let Ok(f) = zone.try_recv() {
            let (op, body) = eq_servertalk::parse_message(&f[5..]).unwrap();
            got.push(parse(op, body).unwrap_or_else(|| panic!("opcode {op:#x} is not read")));
        }
        let msg = |who, what| Msg { who, what };
        let spell = |spell_id| What::Spell {
            cast: true,
            spell_id,
        };
        let everyone = Who::Status { min: 1, max: 200 };
        let to = |instance_id| What::MoveInstance {
            instance_id,
            pos: [0.0; 4],
        };
        assert_eq!(
            got,
            vec![
                msg(Who::Name("Alice".into()), What::Signal(42)),
                msg(Who::Group(3), spell(77)),
                msg(Who::Name("Alice".into()), spell(77)),
                msg(Who::Group(3), to(5)),
                msg(everyone.clone(), spell(12)),
                msg(everyone, to(5)),
                msg(
                    Who::Status { min: 0, max: 0 },
                    What::Marquee {
                        typ: 5,
                        priority: 510,
                        fade_in: 0,
                        fade_out: 0,
                        duration: 5000,
                        text: "hello world".into(),
                    },
                ),
            ]
        );
    }

    #[tokio::test]
    async fn api_answers_in_json_and_an_empty_method_is_an_error() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        w.console_event(ConsoleEv::Lines(
            1,
            b"api\napi lock_status\napi get_server_counts\n".to_vec(),
        ))
        .await;
        let t = text(&mut rx);
        assert!(t.contains("\"error\" : \"No method specified\""), "{t}");
        // jsoncpp's own layout: a tab per level, and an object value starts on the line after its key
        assert!(
            t.contains("\"data\" : \n\t{\n\t\t\"locked\" : false\n\t},"),
            "{t}"
        );
        assert!(t.contains("\"zone_count\" : 0"));
    }

    #[tokio::test]
    async fn api_lists_clients_the_schema_and_a_guild() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        let mut c = crate::cle::Cle::blank(7);
        c.name = b"Bob".to_vec();
        c.level = 20;
        c.guild_id = 3;
        c.online = crate::cle::Status::InZone;
        w.cles.push(c);
        w.guilds.guilds.insert(
            3,
            crate::guilds::GuildInfo {
                name: b"Rats".to_vec(),
                ..Default::default()
            },
        );
        w.console_event(ConsoleEv::Lines(
            1,
            b"api get_client_list\napi get_client_list full\napi get_database_schema\napi get_guild_details 3\napi get_guild_details 99\n".to_vec(),
        ))
        .await;
        let t = text(&mut rx);
        assert!(t.contains("\"name\" : \"Bob\""), "{t}");
        assert!(
            t.contains("\"lfg_to_level\""),
            "full list carries the lfg fields"
        );
        assert!(t.contains("\"character_table_columns\""));
        assert!(t.contains("\"guild_name\" : \"Rats\""));
        assert!(t.contains("\"id1_tier\""));
        // the guild's row has the C++ keys; what the database does not answer reads zero / empty
        for k in [
            "leader_id",
            "min_status",
            "motd_setter",
            "Ranks",
            "functions",
            "perm_value",
        ] {
            assert!(t.contains(&format!("\"{k}\"")), "{k}: {t}");
        }
    }

    /// `reload` without a type lists every type id; an unknown type answers nothing (upstream's found flag is
    /// always set).
    #[tokio::test]
    async fn api_reload_help_and_the_zone_list() {
        let mut w = world();
        let mut rx = open(&mut w, "127.0.0.1:5000").await;
        text(&mut rx);
        w.console_event(ConsoleEv::Lines(
            1,
            b"api reload
api reload nosuchtype
api get_zone_list
"
            .to_vec(),
        ))
        .await;
        let t = text(&mut rx);
        assert!(
            t.contains("Need to provide a type ID to reload. Example(s) [1|2|"),
            "{t}"
        );
        assert!(t.contains("\"data\" : null,\n\t\"execution_time\""), "{t}");
        assert!(!t.contains("Need to provide a type to reload."));
    }
}
