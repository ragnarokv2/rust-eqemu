//! The commands of the world telnet console (world/console.cpp RegisterConsoleFunctions) and the glue between the
//! sockets (console.rs) and the world loop. Ported: acceptmessages, auction, broadcast, echo, emote, flag, gmsay,
//! guildsay, kick, lock, lsreconnect, md5, ooc, ping, quit, exit, setpass, tell, unlock, version, whoami,
//! worldshutdown, zoneshutdown, zonelock list, iplookup is not (it needs the client list's ip view).
//! Not ported: who, zonestatus, uptime, api, czcast, czmove, wwcast, wwmove, wwmarquee, reloadworld,
//! reloadzonequests, signalcharbyname, zonebootup, zonelock lock/unlock; "Command not found" answers them.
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

const CHAN_GUILD: u16 = 0;
const CHAN_AUCTION: u16 = 4;
const CHAN_OOC: u16 = 5;
const CHAN_BROADCAST: u16 = 6;
const CHAN_TELL: u16 = 7;
const CHAN_GMSAY: u16 = 11;

/// (name, status required, help line) in the C++ registration (std::map) order
const COMMANDS: &[(&str, i16, &str)] = &[
    ("acceptmessages", 50, "acceptmessages [on/off]"),
    ("auction", 50, "auction [message]"),
    ("broadcast", 50, "broadcast [message]"),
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
    ("kick", 150, "kick [charname]"),
    ("lock", 150, "lock"),
    ("lsreconnect", 50, "LSReconnect"),
    ("md5", 50, "md5"),
    ("ooc", 50, "ooc [message]"),
    ("ping", 50, "ping"),
    ("quit", 50, "quit"),
    ("setpass", 200, "setpass [account_name] [new_password]"),
    ("tell", 50, "tell [name] [message]"),
    ("unlock", 150, "unlock"),
    ("version", 50, "version"),
    ("whoami", 50, "whoami"),
    ("worldshutdown", 200, "worldshutdown"),
    (
        "zoneshutdown",
        150,
        "zoneshutdown [zone_short_name or zone_server_id]",
    ),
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

    fn cline(&mut self, id: u64, m: &str) {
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

    async fn console_run(&mut self, id: u64, cmd: &str, a: &[String], user: &str, admin: i16) {
        let join = |from: usize| a[from.min(a.len())..].join(" ");
        match cmd {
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
            _ => {}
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
}
