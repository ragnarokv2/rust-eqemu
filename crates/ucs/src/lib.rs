//! rust-ucs: a port of EQEmu's ucs.exe (ucs/ucs.cpp main loop + Clientlist::Process). main.rs runs it as
//! the program `rust-ucs`, and `rust-server` runs it as one of its threads (`run_hosted`).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod db;
pub mod discord;
#[cfg(test)]
mod itest;
use eq_stream as proto;
mod rules;
mod servertalk;
mod text;
mod ucs;

use proto::Connection;
use rules::Rules;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use text::latin1;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use ucs::{Timer, Ucs};

/// `ServerReload::Type::Logs`
const RELOAD_LOGS: i32 = 13;

/// mail_opcodes.conf (RegularOpcodeManager::LoadOpcodes): "OP_Name=0x.." lines; ucs uses 1 byte opcodes.
#[derive(Default)]
pub struct Opcodes {
    by_name: HashMap<String, u16>,
    by_op: HashMap<u16, String>,
}

impl Opcodes {
    pub fn parse(text: &str) -> Opcodes {
        let mut o = Opcodes::default();
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("OP_") else {
                continue;
            };
            let Some((name, val)) = rest.split_once('=') else {
                continue;
            };
            let Some(hex) = val.trim().strip_prefix("0x") else {
                continue;
            };
            let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            let Ok(v) = u16::from_str_radix(&digits, 16) else {
                continue;
            };
            let name = format!("OP_{}", name.trim());
            o.by_op.insert(v, name.clone());
            o.by_name.insert(name, v);
        }
        o
    }
    /// EmuToEQ: 0 for an opcode the file does not list (OP_SessionReady goes out as 0).
    pub fn op(&self, name: &str) -> u8 {
        self.by_name.get(name).copied().unwrap_or(0) as u8
    }
    pub fn name(&self, op: u16) -> &str {
        self.by_op.get(&op).map_or("OP_Unknown", String::as_str)
    }
}

struct Peer {
    conn: Connection,
    cid: Option<u64>,
    /// when the session was opened (`LOGIN_WAIT`)
    born: Instant,
}

/// Fixed vs C++ (where a session that never logs in stays for the 10 minutes of the stale
/// connection timeout, and any number of them can be open): a session has this long to send its
/// login, as world gives a stream 30 s to identify itself (STREAM_IDENT_WAIT_MS), and no more than
/// `MAX_SESSIONS` are open at once. Every session costs work at each tick, so a flood of session
/// requests could otherwise stop the chat for everyone.
const LOGIN_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
const MAX_SESSIONS: usize = 4096;

/// EQStreamManager: reliable-UDP sessions keyed by peer address, each bound to a ucs Client.
pub struct Net {
    sock: Arc<UdpSocket>,
    peers: HashMap<SocketAddr, Peer>,
    by_cid: HashMap<u64, SocketAddr>,
    opts: proto::Opts,
    ops: Opcodes,
}

/// GetRemoteIP(): inet_addr() of the peer, the octets as a little endian u32 (INADDR_NONE for IPv6).
fn cpp_ip(a: &SocketAddr) -> u32 {
    match a {
        SocketAddr::V4(v) => u32::from_le_bytes(v.ip().octets()),
        SocketAddr::V6(_) => u32::MAX,
    }
}

impl Net {
    fn on_udp(&mut self, ucs: &mut Ucs, addr: SocketAddr, data: &[u8]) {
        if data.len() < 2 {
            return;
        }
        let now = eq_clock::real::now();
        if let Some(p) = self.peers.get_mut(&addr) {
            p.conn.process_packet(data, now);
        } else if data[0] == 0 && data[1] == proto::OP_SESSION_REQUEST {
            if self.peers.len() >= MAX_SESSIONS {
                return;
            }
            let Some(mut conn) = Connection::new_server(data, rand::random(), now, self.opts)
            else {
                return;
            };
            conn.process_packet(data, now);
            let cid = ucs.new_client(cpp_ip(&addr));
            eq_log::info!(
                "[client] New Client UDP connection from [{}] [{}]",
                addr.ip(),
                addr.port()
            );
            self.peers.insert(
                addr,
                Peer {
                    conn,
                    cid: Some(cid),
                    born: now,
                },
            );
            self.by_cid.insert(cid, addr);
        } else if data[1] != proto::OP_OUT_OF_SESSION {
            let _ = self.sock.try_send_to(&proto::out_of_session(), addr);
        }
    }

    fn tick(&mut self) {
        let now = eq_clock::real::now();
        let by_cid = &mut self.by_cid;
        self.peers.retain(|_, p| {
            let keep = p.conn.tick(now);
            if !keep && let Some(id) = p.cid {
                by_cid.remove(&id);
            }
            keep
        });
        self.flush();
    }

    fn flush(&mut self) {
        for (addr, p) in self.peers.iter_mut() {
            for d in p.conn.outgoing.drain(..) {
                let _ = self.sock.try_send_to(&d, *addr);
            }
        }
    }

    /// Close streams whose Client is gone, then move every outbox onto its stream.
    fn pump(&mut self, ucs: &mut Ucs) {
        let now = eq_clock::real::now();
        let live: std::collections::HashSet<u64> = ucs.clients.iter().map(|c| c.id).collect();
        for p in self.peers.values_mut() {
            if let Some(id) = p.cid
                && !live.contains(&id)
            {
                p.conn.close(now);
                p.cid = None;
                self.by_cid.remove(&id);
            }
        }
        for c in ucs.clients.iter_mut() {
            let addr = self.by_cid.get(&c.id);
            for (op, payload) in c.outbox.drain(..) {
                if let Some(p) = addr.and_then(|a| self.peers.get_mut(a)) {
                    let mut app = vec![self.ops.op(op)];
                    app.extend(payload);
                    p.conn.queue_packet(&app, now);
                }
            }
        }
        // packets for a stream with no Client (closing) are dropped, as after ReleaseFromUse
        for p in self.peers.values_mut().filter(|p| p.cid.is_none()) {
            p.conn.incoming.clear();
        }
    }
}

/// Clientlist::Process
async fn process_clients(ucs: &mut Ucs, net: &mut Net) {
    let ids: Vec<u64> = ucs.clients.iter().map(|c| c.id).collect();
    for id in ids {
        if ucs.client(id).is_none() {
            continue;
        }
        ucs.account_update(id).await;
        let Some(addr) = net
            .by_cid
            .get(&id)
            .copied()
            .filter(|a| net.peers.contains_key(a))
        else {
            eq_log::info!("[client] Client connection closed");
            ucs.delete_client(id).await;
            continue;
        };
        let mut valid = true;
        while valid && ucs.client(id).is_some_and(|c| !c.force_disconnect) {
            let Some(app) = net
                .peers
                .get_mut(&addr)
                .and_then(|p| p.conn.incoming.pop_front())
            else {
                break;
            };
            let Some((&op, payload)) = app.split_first() else {
                continue;
            };
            let name = net.ops.name(op as u16).to_string();
            valid = ucs.handle_packet(id, &name, payload).await;
        }
        let force = ucs.client(id).is_some_and(|c| c.force_disconnect);
        if ucs.client(id).is_some() && (!valid || force) {
            eq_log::info!(
                "[client] Force disconnecting client: [{addr}], KeyValid=[{valid}], GetForceDisconnect()=[{force}]"
            );
            ucs.delete_client(id).await;
        }
        // no login in time (`LOGIN_WAIT`)
        if ucs.client(id).is_some_and(|c| c.chars.is_empty())
            && net
                .peers
                .get(&addr)
                .is_some_and(|p| p.born.elapsed() >= LOGIN_WAIT)
        {
            eq_log::info!("[client] No login from [{addr}] in time, closing connection.");
            ucs.delete_client(id).await;
        }
    }
    // once for all clients: what one client's packets put into the outboxes of the others goes out
    // in the same order either way, and a pump after each client made the tick's work grow with the
    // square of the sessions
    net.pump(ucs);
}

async fn on_world(ucs: &mut Ucs, op: u16, d: &[u8]) {
    use servertalk::*;
    match op {
        0 | OP_KEEPALIVE => {}
        OP_UCS_MESSAGE => ucs.world_ucs_message(d).await,
        OP_UCS_MAIL_MESSAGE => ucs.world_mail_message(d).await,
        OP_SERVER_RELOAD_REQUEST => {
            // ucs/worldserver.cpp: ServerReload::Type::Logs reloads the log settings (PlayerEventLogs are not ported)
            let t = d
                .get(..4)
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            if t == Some(RELOAD_LOGS) {
                ucs.load_event_settings().await;
                match ucs.db.conn().await {
                    Some(mut c) => {
                        if let Err(e) = eq_log::instance().reload(&mut c).await {
                            eq_log::log!(General, MySQLError, "Reloading log settings failed: {e}");
                        }
                    }
                    None => {
                        eq_log::error!("[world] cannot reload log settings, no database connection")
                    }
                }
            } else {
                eq_log::info!("[world] ServerReloadRequest type [{t:?}] (nothing to reload)");
            }
        }
        OP_PLAYER_EVENT => ucs.player_event(d),
        OP_DISCORD_WEBHOOK_MESSAGE => {
            // DiscordWebhookMessage_Struct { uint32 webhook_id; char message[2000] }
            if d.len() >= 4 {
                let id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                let m = &d[4..];
                let m = &m[..m.iter().position(|&c| c == 0).unwrap_or(m.len())];
                ucs.discord
                    .queue_message(id, String::from_utf8_lossy(m).into_owned());
            }
        }
        _ => eq_log::info!("[world] Received Opcode: {op:#06x}"),
    }
}

/// UCSDatabase::LoadChatChannels (+ the name filter and reserved name lists).
pub async fn load_chat_channels(ucs: &mut Ucs) -> bool {
    fn uniq(v: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = vec![];
        for n in v.into_iter().filter(|n| !n.is_empty()) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }
    if !ucs.rules.channels_ignore_name_filter {
        ucs.filtered = uniq(ucs.db.names("name_filter").await);
        eq_log::info!(
            "[channel] Loaded [{}] filtered channel name(s)",
            ucs.filtered.len()
        );
    }
    ucs.blocked = uniq(ucs.db.names("chatchannel_reserved_names").await);
    eq_log::info!(
        "[channel] Loaded [{}] reserved channel name(s)",
        ucs.blocked.len()
    );
    eq_log::info!("[channel] Loading chat channels from the database");
    let Some(rows) = ucs.db.chat_channels().await else {
        return false;
    };
    for (name, owner, pw, min_status) in rows {
        if ucs.find_channel(&name).is_none() {
            ucs.create_channel(&name, &owner, &pw, true, min_status, false)
                .await;
        }
    }
    true
}

pub struct World {
    pub host: String,
    pub port: u16,
    pub key: String,
}

/// The ucs main loop: 60 Hz stream ticks, the 32 ms process timer, and the world link.
pub async fn serve(sock: UdpSocket, mut ucs: Ucs, ops: Opcodes, world: World) {
    let r = &ucs.rules;
    let opts = proto::Opts {
        resend_delay_ms: r.resend_delay_base_ms as f64,
        resend_delay_factor: r.resend_delay_factor as f64,
        resend_delay_min: r.resend_delay_min_ms.max(0) as u64,
        resend_delay_max: r.resend_delay_max_ms.max(0) as u64,
        stale_connection_ms: 600000,
        max_fragment_total: 64 * 1024,
        // ucs leaves outgoing_data_rate at the manager default
        outgoing_data_rate: 0.0,
        ..proto::Opts::default()
    };
    let sock = Arc::new(sock);
    let (tx, mut udp_rx) = mpsc::channel(UDP_QUEUE);
    tokio::spawn(udp_reader(sock.clone(), tx));
    let (wtx, mut world_rx) = mpsc::unbounded_channel();
    tokio::spawn(servertalk::run(world.host, world.port, world.key, wtx));

    let mut net = Net {
        sock,
        peers: HashMap::new(),
        by_cid: HashMap::new(),
        opts,
        ops,
    };
    let start = eq_clock::Instant::now();
    let mut channel_timer = Timer::new(60000, 0);
    let mut prune_timer = Timer::new(60000, 0);
    let mut ping_timer = Timer::new(10000, 0);
    let mut discord_timer = Timer::new(1000, 0);
    ucs.load_event_settings().await;
    let mut stream_tick = eq_clock::interval(Duration::from_micros(16_667));
    stream_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut process_tick = eq_clock::interval(Duration::from_millis(32));
    process_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = stream_tick.tick() => net.tick(),
            _ = process_tick.tick() => {
                ucs.now = start.elapsed().as_millis() as u32;
                if ping_timer.check(true, ucs.now) {
                    ucs.db.ping().await;
                }
                process_clients(&mut ucs, &mut net).await;
                if discord_timer.check(true, ucs.now) {
                    ucs.process_discord();
                }
                if channel_timer.check(true, ucs.now) {
                    ucs.process_channels();
                }
                if prune_timer.check(true, ucs.now) {
                    let ids: Vec<u64> = ucs.clients.iter().map(|c| c.id).collect();
                    for id in ids {
                        ucs.send_keepalive(id);
                    }
                }
            }
            Some((a, d)) = udp_rx.recv() => net.on_udp(&mut ucs, a, &d),
            Some((op, d)) = world_rx.recv() => on_world(&mut ucs, op, &d).await,
        }
        net.pump(&mut ucs);
    }
}

fn jstr(v: &serde_json::Value, path: &[&str], default: &str) -> String {
    let mut cur = v;
    for p in path {
        match cur.get(p) {
            Some(n) => cur = n,
            None => return default.to_string(),
        }
    }
    match cur {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => default.to_string(),
        other => other.to_string(),
    }
}

/// `rust-ucs [--config eqemu_config.json] [--opcodes mail_opcodes.conf]`
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<(String, Option<String>), String> {
    let mut config = "eqemu_config.json".to_string();
    let mut opcodes: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" => config = args.next().ok_or("--config needs a path")?,
            "--opcodes" => opcodes = Some(args.next().ok_or("--opcodes needs a path")?),
            _ => {
                return Err(
                    "usage: rust-ucs [--config eqemu_config.json] [--opcodes mail_opcodes.conf]"
                        .into(),
                );
            }
        }
    }
    Ok((config, opcodes))
}

fn exit_code(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eq_log::error!("{e}");
            1
        }
    }
}

/// The chat server as a program of its own, with the program's arguments (without its name). Returns
/// the exit code when it cannot start; once started it runs until the process ends.
pub async fn run(args: impl Iterator<Item = String>) -> i32 {
    eq_log::init(eq_log::Platform::Ucs);
    match parse_args(args) {
        Ok((config, opcodes)) => exit_code(start(&config, opcodes, false).await),
        Err(e) => exit_code(Err(e)),
    }
}

/// The chat server as a thread of a process that runs other programs too (`rust-server`): it logs as
/// "UCS" on its own thread (the caller runs it on a current-thread runtime), takes the log settings the
/// process already loaded, and never ends the process. Dropping the future (and its runtime) stops it.
pub async fn run_hosted(config: &str) -> i32 {
    eq_log::instance().enter_thread_scope(eq_log::Platform::Ucs);
    exit_code(start(config, None, true).await)
}

async fn start(config: &str, opcodes: Option<String>, hosted: bool) -> Result<(), String> {
    eq_log::info!("[main] Starting EQEmu Universal Chat Server (rust-ucs)");
    let cfg: serde_json::Value = std::fs::read_to_string(config)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or_else(|| format!("Loading server configuration failed ({config})"))?;
    let server_dir = std::path::Path::new(config)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let g = |p: &[&str], d: &str| jstr(&cfg, p, d);

    eq_log::info!("[main] Connecting to MySQL");
    let db = db::Db::connect(
        &g(&["server", "database", "host"], "localhost"),
        text::to_int(g(&["server", "database", "port"], "3306").as_bytes()) as u16,
        &g(&["server", "database", "username"], "eq"),
        &g(&["server", "database", "password"], "eq"),
        &g(&["server", "database", "db"], "eq"),
    );
    if !db.ping().await {
        return Err("Cannot continue without a database connection".into());
    }
    // ucs.cpp: SetLogPath()->LoadLogDatabaseSettings()->StartFileLogs()
    if hosted {
        // the process loaded the settings; this thread only opens its own log file
        eq_log::instance().start_file_logs("");
    } else if let Some(mut c) = db.conn().await {
        let logs =
            eq_log::resolve_log_path(&server_dir, &g(&["server", "directories", "logs"], "logs/"));
        eq_log::start(eq_log::Platform::Ucs, &logs, &mut c, false).await;
    }
    let mut rules = Rules::default();
    let set = db.get_variable("RuleSet").await;
    let set = set.as_deref().unwrap_or("default");
    if !db.load_rules(&mut rules, set).await {
        eq_log::error!("[rules] Failed to load ruleset [{set}], falling back to defaults");
    }
    db.expire_mail(&rules).await;

    // C++: <server path>/<files.mail_opcodes>. This server leaves that key empty and keeps the file
    // under directories.opcodes, so fall back there.
    let opcodes = opcodes.unwrap_or_else(|| {
        let f = g(&["server", "files", "mail_opcodes"], "mail_opcodes.conf");
        let direct = server_dir.join(&f);
        if !f.is_empty() && direct.is_file() {
            return direct.to_string_lossy().into_owned();
        }
        let f = if f.is_empty() {
            "mail_opcodes.conf".to_string()
        } else {
            f
        };
        server_dir
            .join(g(&["server", "directories", "opcodes"], "./"))
            .join(f)
            .to_string_lossy()
            .into_owned()
    });
    eq_log::info!("[main] Loading [{opcodes}]");
    let ops = Opcodes::parse(
        &std::fs::read_to_string(&opcodes).map_err(|_| format!("cannot load {opcodes}"))?,
    );

    let port = text::to_int(g(&["server", "ucs", "port"], "7778").as_bytes()) as u16;
    // Rust-only: server.ucs.bind_address, default all interfaces like C++
    let bind = g(&["server", "ucs", "bind_address"], "0.0.0.0");
    let sock = UdpSocket::bind((bind.as_str(), port))
        .await
        .map_err(|e| format!("cannot bind UDP {port}: {e}"))?;
    eq_log::info!("[main] chat and mail clients on UDP {port}");

    let short = g(&["server", "world", "shortname"], "");
    let mut u = Ucs::new(rules, db, &text::from_latin1(&short));
    load_chat_channels(&mut u).await;
    let world = World {
        host: g(&["server", "world", "tcp", "ip"], "127.0.0.1"),
        port: text::to_int(g(&["server", "world", "tcp", "port"], "9000").as_bytes()) as u16,
        key: g(&["server", "world", "key"], ""),
    };
    eq_log::info!(
        "[main] world link to {}:{} as UCS, short name [{}]",
        world.host,
        world.port,
        latin1(&u.short_name)
    );
    serve(sock, u, ops, world).await;
    Ok(())
}

/// Datagrams waiting for the main loop. The C++ handles each one in the receive callback; here a
/// flood while the loop awaits MySQL is dropped once this many wait (bounded memory).
const UDP_QUEUE: usize = 4096;

/// The receive task: queues each datagram, dropping (and counting) them while the queue is full.
async fn udp_reader(sock: Arc<UdpSocket>, tx: mpsc::Sender<(SocketAddr, Vec<u8>)>) {
    let mut buf = vec![0u8; 65536];
    let mut dropped: u64 = 0;
    loop {
        let Ok((n, a)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        match tx.try_send((a, buf[..n].to_vec())) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                dropped += 1;
                if dropped.is_power_of_two() {
                    eq_log::info!("[net] UDP queue full: {dropped} datagrams dropped so far");
                }
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn udp_flood_is_dropped_when_the_queue_is_full() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let to = sock.local_addr().unwrap();
        let (tx, mut rx) = mpsc::channel(2);
        tokio::spawn(udp_reader(sock, tx));
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for i in 0..10u8 {
            peer.send_to(&[0, i], to).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut got = vec![];
        while let Ok((_, d)) = rx.try_recv() {
            got.push(d);
        }
        assert_eq!(got, vec![vec![0, 0], vec![0, 1]]);
    }

    /// A session that does not log in within `LOGIN_WAIT` loses its client and is closed; one that
    /// just opened stays. At `MAX_SESSIONS` open sessions a session request opens no further one.
    #[tokio::test]
    async fn a_session_without_a_login_is_closed_and_the_sessions_are_capped() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mut net = Net {
            sock,
            peers: HashMap::new(),
            by_cid: HashMap::new(),
            opts: proto::Opts::default(),
            ops: Opcodes::parse("OP_MailLogin=0x01\nOP_Mail=0x02\n"),
        };
        let mut ucs = Ucs::new(Rules::default(), crate::db::Db::none(), b"devsrv");
        // OP_SessionRequest: protocol version 2, connect code, max packet size 512
        let request = [
            0,
            proto::OP_SESSION_REQUEST,
            0,
            0,
            0,
            2,
            0,
            0,
            0,
            9,
            0,
            0,
            2,
            0,
        ];
        let addr = |port: u16| SocketAddr::from(([127, 0, 0, 1], port));
        net.on_udp(&mut ucs, addr(4001), &request);
        net.on_udp(&mut ucs, addr(4002), &request);
        assert_eq!((net.peers.len(), ucs.clients.len()), (2, 2));
        // the first has been open for longer than the wait
        let long_ago = Instant::now().checked_sub(LOGIN_WAIT).unwrap();
        net.peers.get_mut(&addr(4001)).unwrap().born = long_ago;
        process_clients(&mut ucs, &mut net).await;
        assert_eq!(
            ucs.clients.len(),
            1,
            "the session without a login lost its client"
        );
        assert!(net.peers[&addr(4001)].cid.is_none());
        assert!(net.peers[&addr(4002)].cid.is_some());

        for port in 5000..5000 + MAX_SESSIONS as u16 {
            net.on_udp(&mut ucs, addr(port), &request);
        }
        assert_eq!(net.peers.len(), MAX_SESSIONS);
        assert!(
            !net.peers
                .contains_key(&addr(5000 + MAX_SESSIONS as u16 - 1))
        );
    }

    #[test]
    fn opcodes_parse_mail_file() {
        let o = Opcodes::parse(
            "#Mail\nOP_MailLogin=0x01\nOP_Mail=0x02 # x\nbad line\nOP_Ignore=0x15\n",
        );
        assert_eq!(o.op("OP_MailLogin"), 1);
        assert_eq!(o.op("OP_Mail"), 2);
        assert_eq!(o.op("OP_SessionReady"), 0);
        assert_eq!(o.name(0x15), "OP_Ignore");
        assert_eq!(o.name(0x99), "OP_Unknown");
        assert_eq!(cpp_ip(&"127.0.0.1:1".parse().unwrap()), 0x0100007f);
        assert_eq!(
            format!("{:08X}", cpp_ip(&"192.168.1.20:1".parse().unwrap())),
            "1401A8C0"
        );
    }

    #[test]
    fn config_values() {
        let v: serde_json::Value =
            serde_json::from_str(r#"{"server":{"ucs":{"port":7778},"world":{"shortname":"x"}}}"#)
                .unwrap();
        assert_eq!(jstr(&v, &["server", "ucs", "port"], "1"), "7778");
        assert_eq!(jstr(&v, &["server", "world", "shortname"], ""), "x");
        assert_eq!(
            jstr(
                &v,
                &["server", "files", "mail_opcodes"],
                "mail_opcodes.conf"
            ),
            "mail_opcodes.conf"
        );
    }
}
