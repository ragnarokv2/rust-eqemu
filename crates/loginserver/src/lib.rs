//! rust-login: EQEmu's loginserver in Rust. See README.md.
//! lib.rs is the event loop (main.cpp, client_manager.cpp, client.cpp, world_server*.cpp glue); main.rs
//! runs it as the program `rust-login`, and `rust-server` runs it as one of its threads (`run_hosted`).

/// LogInfo / LogError through the EQEmu log system (eq-log): console, file and settings as upstream.
macro_rules! log {
    ($($a:tt)*) => { eq_log::info!($($a)*) };
}
macro_rules! elog {
    ($($a:tt)*) => { eq_log::error!($($a)*) };
}

mod auth;
mod cli;
mod crypto;
mod db;
mod default_opcodes;
#[cfg(test)]
mod fuzz;
mod login;
mod lspx;
use eq_stream as proto;
mod web;
mod world;

use auth::{LoginOutcome, Opts, WorldReg};
use login::{Creds, Opcodes, Version};
use proto::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

/// EQ::JsonConfigFile semantics: a value of the wrong JSON type falls back to the default (jsoncpp throws).
struct Config(Value);

impl Config {
    fn v(&self, s: &str, k: &str) -> Option<&Value> {
        self.0.get(s)?.get(k)
    }
    fn int(&self, s: &str, k: &str, d: i64) -> i64 {
        match self.v(s, k) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(d),
            Some(Value::Bool(b)) => *b as i64,
            _ => d,
        }
    }
    fn bool(&self, s: &str, k: &str, d: bool) -> bool {
        match self.v(s, k) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
            _ => d,
        }
    }
    fn str(&self, s: &str, k: &str, d: &str) -> String {
        match self.v(s, k) {
            Some(Value::String(x)) => x.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => d.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CStatus {
    NotSentSessionReady,
    WaitingForLogin,
    /// waiting for the DB task (C++ does this synchronously; packets stay queued meanwhile)
    Checking,
    FailedToLogin,
    LoggedIn,
}

struct Client {
    conn: Connection,
    /// told apart from a later session of the same address
    serial: u64,
    port: usize,
    status: CStatus,
    base: [u8; 10],
    account_id: u32,
    account_name: String,
    loginserver: String,
    key: String,
    play_seq: u32,
    play_server: u32,
    /// dropped with the session: a login of it that still waits for its turn is not checked
    gone: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct WorldConn {
    tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    peer_ip: String,
    reader: world::FrameReader,
    identified: bool,
    logged_in: bool,
    long_name: String,
    short_name: String,
    local_ip: String,
    remote_ip: String,
    reg: WorldReg,
    status: i32,
    players: i32,
    zones: i32,
    /// when the world last sent LSStatus (every 15 s from a C++ world)
    last_status: Option<Instant>,
}

impl WorldConn {
    fn send(&self, op: u16, data: &[u8]) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(world::message(op, data));
        }
    }
    /// Dropping the sender stops the writer, which closes the socket and ends the reader (tcp_world).
    fn disconnect(&mut self) {
        self.tx = None;
    }
}

enum Ev {
    /// port, sender, datagram, and its place in the queue (freed when the event is dropped)
    Udp(usize, SocketAddr, Vec<u8>, OwnedSemaphorePermit),
    TcpOpen(u64, SocketAddr, mpsc::UnboundedSender<Vec<u8>>),
    TcpData(u64, Vec<u8>),
    /// connection id and why it ended
    TcpClosed(u64, String),
    /// the session's key and serial, and what the check of its login found
    LoginDone((usize, SocketAddr), u64, LoginOutcome),
    WorldRegistered(u64, WorldReg),
    ApiServerList(oneshot::Sender<Value>),
}

struct Port {
    sock: Arc<UdpSocket>,
    version: Version,
    ops: Opcodes,
}

/// Datagrams waiting for the main loop, over all ports. The C++ handles each one in the receive callback;
/// here a flood while the loop is busy is dropped once this many wait (bounded memory), as in world.
const UDP_QUEUE: usize = 4096;
/// The queue of the loopback address, so that a flood from outside cannot make the health check of the web
/// API go unanswered (which ends the process).
const LOOPBACK_UDP_QUEUE: usize = 64;

/// The receive task of port `port`: queues each datagram while there is a place in `queue` (`local` for the
/// loopback address), dropping and counting the rest.
async fn udp_reader(
    port: usize,
    sock: Arc<UdpSocket>,
    tx: mpsc::UnboundedSender<Ev>,
    queue: Arc<Semaphore>,
    local: Arc<Semaphore>,
) {
    let mut buf = vec![0u8; 65536];
    let mut dropped: u64 = 0;
    loop {
        let Ok((n, addr)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        let from = if addr.ip().to_canonical().is_loopback() {
            &local
        } else {
            &queue
        };
        let Ok(place) = from.clone().try_acquire_owned() else {
            dropped += 1;
            if dropped.is_power_of_two() {
                log!("[net] UDP queue full: {dropped} datagrams dropped so far");
            }
            continue;
        };
        if tx
            .send(Ev::Udp(port, addr, buf[..n].to_vec(), place))
            .is_err()
        {
            return;
        }
    }
}

struct Server {
    ports: Vec<Port>,
    clients: HashMap<(usize, SocketAddr), Client>,
    worlds: BTreeMap<u64, WorldConn>,
    db: db::Db,
    opts: Opts,
    show_player_count: bool,
    display_expansions: bool,
    max_expansions: i32,
    allow_token_login: bool,
    reject_duplicates: bool,
    next_serial: u64,
    /// each address' turns at the password check, while a login of it waits or is checked
    checking: HashMap<std::net::IpAddr, Weak<Semaphore>>,
    /// the sessions open of each address
    per_address: HashMap<std::net::IpAddr, usize>,
    sessions_per_address: usize,
    ev: mpsc::UnboundedSender<Ev>,
}

impl Server {
    fn send_app(&mut self, key: (usize, SocketAddr), name: &str, payload: &[u8]) {
        let op = self.ports[key.0].ops.op(name);
        if let Some(c) = self.clients.get_mut(&key) {
            c.conn
                .queue_packet(&login::app(op, payload), eq_clock::real::now());
        }
    }

    fn flush_udp(&mut self) {
        for ((port, addr), c) in self.clients.iter_mut() {
            for d in c.conn.outgoing.drain(..) {
                let _ = self.ports[*port].sock.try_send_to(&d, *addr);
            }
        }
    }

    fn on_udp(&mut self, port: usize, addr: SocketAddr, data: &[u8]) {
        if data.len() < 2 {
            return;
        }
        let now = eq_clock::real::now();
        let key = (port, addr);
        if let Some(c) = self.clients.get_mut(&key) {
            c.conn.process_packet(data, now);
        } else if data[0] == 0 && data[1] == proto::OP_SESSION_REQUEST {
            // loopback has a few places past the cap: the web API's health check ends the process if refused
            let loopback = addr.ip().to_canonical().is_loopback();
            let reserve = if loopback { LOOPBACK_SESSIONS } else { 0 };
            let held = self.per_address.get(&addr.ip()).copied().unwrap_or(0);
            if self.clients.len() >= MAX_SESSIONS + reserve
                || (!loopback && held >= self.sessions_per_address)
            {
                let n = SESSIONS_REFUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    log!(
                        "[client] too many sessions are open, {held} of {}: {n} session requests refused so far",
                        addr.ip()
                    );
                }
                return;
            }
            let Some(mut conn) =
                Connection::new_server(data, rand::random(), now, proto::Opts::default())
            else {
                return;
            };
            log!(
                "[client] new {:?} session from {addr}",
                self.ports[port].version
            );
            conn.process_packet(data, now);
            *self.per_address.entry(addr.ip()).or_default() += 1;
            self.next_serial += 1;
            self.clients.insert(
                key,
                Client {
                    conn,
                    serial: self.next_serial,
                    port,
                    status: CStatus::NotSentSessionReady,
                    base: [0; 10],
                    account_id: 0,
                    account_name: String::new(),
                    loginserver: String::new(),
                    key: String::new(),
                    play_seq: 0,
                    play_server: 0,
                    gone: None,
                },
            );
        } else if data[1] != proto::OP_OUT_OF_SESSION {
            let _ = self.ports[port]
                .sock
                .try_send_to(&proto::out_of_session(), addr);
        }
        self.process_client(key);
    }

    /// Client::Process: handle queued app packets unless a DB check is pending.
    fn process_client(&mut self, key: (usize, SocketAddr)) {
        loop {
            let Some(c) = self.clients.get_mut(&key) else {
                return;
            };
            if c.status == CStatus::Checking {
                return;
            }
            let Some(p) = c.conn.incoming.pop_front() else {
                return;
            };
            if c.status == CStatus::FailedToLogin || p.len() < 2 {
                continue;
            }
            let op = u16::from_le_bytes([p[0], p[1]]);
            let name = self.ports[key.0].ops.name(op).unwrap_or("").to_string();
            self.on_app(key, &name, &p[2..]);
        }
    }

    fn on_app(&mut self, key: (usize, SocketAddr), name: &str, payload: &[u8]) {
        let size = payload.len() + 2; // EQApplicationPacket::Size()
        let ip = key.1.ip().to_string();
        let Some(c) = self.clients.get_mut(&key) else {
            return;
        };
        match name {
            "OP_SessionReady" => {
                if c.status != CStatus::NotSentSessionReady {
                    log!("[client] session ready received again after already being received");
                    return;
                }
                if size < 4 {
                    return;
                }
                log!("[client] session ready from {ip}");
                c.status = CStatus::WaitingForLogin;
                self.send_app(key, "OP_ChatMessage", &login::handshake_reply());
            }
            "OP_Login" => {
                if c.status != CStatus::WaitingForLogin {
                    log!("[client] login received after already having logged in");
                    return;
                }
                let (header, creds) = match login::parse_login(payload) {
                    Ok(x) => x,
                    Err(e) => return log!("[client] {e}"),
                };
                c.base = header;
                match creds {
                    Creds::Token => {
                        // C++: token login is a TODO that always fails when allowed, and is ignored otherwise
                        if self.allow_token_login {
                            log!(
                                "[client] token login attempt (not implemented in C++ either), failing"
                            );
                            self.send_failed_login(key);
                        }
                    }
                    Creds::Password { user, pass } => {
                        let (mut ls, mut user) = (default_loginserver().to_string(), user);
                        let parts: Vec<&str> = user.split(':').collect();
                        if parts.len() == 2 {
                            (ls, user) = (parts[0].to_string(), parts[1].to_string());
                        }
                        if user == "healthcheckuser" {
                            self.send_failed_login(key);
                            return;
                        }
                        log!(
                            "[client] attempting password login user [{user}] loginserver [{ls}] from {ip}"
                        );
                        c.status = CStatus::Checking;
                        let serial = c.serial;
                        let (gone, left) = oneshot::channel();
                        c.gone = Some(gone);
                        let turns = self.turns_of(key.1.ip());
                        let (db, o, ev) = (self.db.clone(), self.opts.clone(), self.ev.clone());
                        tokio::spawn(async move {
                            let _turn = tokio::select! {
                                biased;
                                _ = left => return,
                                turn = turns.acquire_owned() => turn,
                            };
                            let r = auth::password_login(&db, &o, &user, &pass, &ls, &ip).await;
                            let _ = ev.send(Ev::LoginDone(key, serial, r));
                        });
                    }
                }
            }
            "OP_ServerListRequest" => {
                if size < 4 {
                    return elog!("[client] server list request too small, discarding");
                }
                let seq = login::le32_lossy(payload, 0);
                let version = self.ports[key.0].version;
                let entries: Vec<_> = self
                    .worlds
                    .values()
                    .filter(|w| w.identified && w.reg.authorized)
                    .map(|w| {
                        let local = w.peer_ip == ip || login::is_rfc1918(&ip);
                        login::ServerEntry {
                            ip: if local {
                                w.local_ip.clone()
                            } else {
                                w.remote_ip.clone()
                            },
                            list_type: w.reg.list_type,
                            id: w.reg.id,
                            long_name: w.reg.long_name.clone(),
                            status: w.status,
                            zones: w.zones,
                            players: w.players as u32,
                        }
                    })
                    .collect();
                log!(
                    "[client] server list sent to {ip} ({} servers)",
                    entries.len()
                );
                let pkt = login::server_list(seq, &entries, version);
                self.send_app(key, "OP_ServerListResponse", &pkt);
            }
            "OP_PlayEverquestRequest" => {
                if size < 14 {
                    return elog!("[client] play received but it is too small, discarding");
                }
                if c.status != CStatus::LoggedIn {
                    return log!("[client] play request when not logged in, discarding");
                }
                c.play_seq = login::le32_lossy(payload, 0);
                c.play_server = login::le32_lossy(payload, 10);
                log!(
                    "[client] play request from [{}] server [{}] sequence [{}]",
                    c.account_name,
                    c.play_server,
                    c.play_seq
                );
                let req = world::user_to_world_request(c.account_id, c.play_server, &c.loginserver);
                let sid = c.play_server;
                match self
                    .worlds
                    .values()
                    .find(|w| w.identified && w.reg.id == sid)
                {
                    Some(w) => {
                        log!(
                            "[client] user to world request sent to world server id [{sid}] (last status {})",
                            w.last_status.map_or("never".into(), |t| format!(
                                "{}s ago",
                                t.elapsed().as_secs()
                            ))
                        );
                        w.send(world::OP_USER_TO_WORLD_REQ, &req)
                    }
                    None => elog!("[client] user to world request for invalid server id {sid}"),
                }
            }
            _ => {}
        }
    }

    /// The semaphore the logins of `address` wait at before they are checked.
    fn turns_of(&mut self, address: std::net::IpAddr) -> Arc<Semaphore> {
        if let Some(turns) = self.checking.get(&address).and_then(Weak::upgrade) {
            return turns;
        }
        self.checking.retain(|_, w| w.strong_count() > 0);
        let turns = Arc::new(Semaphore::new(CHECKS_PER_ADDRESS));
        self.checking.insert(address, Arc::downgrade(&turns));
        turns
    }

    fn send_failed_login(&mut self, key: (usize, SocketAddr)) {
        let Some(c) = self.clients.get_mut(&key) else {
            return;
        };
        let h = login::base_header(
            i32::from_le_bytes([c.base[0], c.base[1], c.base[2], c.base[3]]),
            0,
            c.base[5],
            [0; 4],
        );
        c.status = CStatus::FailedToLogin;
        let r = login::PlayerLoginReply {
            error_str_id: login::ERROR_BAD_CREDENTIALS,
            ..Default::default()
        };
        self.send_app(key, "OP_LoginAccepted", &login::login_accepted(h, &r));
    }

    fn on_login_done(&mut self, key: (usize, SocketAddr), serial: u64, r: LoginOutcome) {
        let Some(c) = self.clients.get_mut(&key).filter(|c| c.serial == serial) else {
            return;
        };
        c.status = CStatus::WaitingForLogin;
        match r {
            LoginOutcome::Failed => {
                elog!("[client] login failed from {}", key.1);
                self.send_failed_login(key);
            }
            LoginOutcome::Success(a) => {
                log!(
                    "[client] login ok user [{}] id [{}] loginserver [{}]",
                    a.account_name,
                    a.id,
                    a.source_loginserver
                );
                // ClientManager::RemoveExistingClient
                self.clients.retain(|k, o| {
                    *k == key || !(o.account_id == a.id && o.loginserver == a.source_loginserver)
                });
                let Some(c) = self.clients.get_mut(&key) else {
                    return;
                };
                c.key = login::random_key();
                c.account_id = a.id;
                c.account_name = a.account_name.clone();
                c.loginserver = a.source_loginserver.clone();
                let mut r = login::PlayerLoginReply {
                    success: true,
                    error_str_id: login::ERROR_NONE,
                    lsid: a.id as i32,
                    key: c.key.clone(),
                    show_player_count: self.show_player_count,
                    offer_min_days: 99,
                    offer_min_views: -1,
                    web_offer_min_days: 99,
                    web_offer_min_views: -1,
                };
                let b = c.base;
                let h = login::base_header(
                    i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    0,
                    b[5],
                    [b[6], b[7], b[8], b[9]],
                );
                c.status = CStatus::LoggedIn;
                if self.display_expansions {
                    match self.ports[c.port].version {
                        Version::Sod => {
                            let e = login::expansion_packet(self.max_expansions);
                            self.send_app(key, "OP_LoginExpansionPacketData", &e);
                        }
                        Version::Titanium => {
                            login::titanium_expansion_fields(&mut r, self.max_expansions)
                        }
                        Version::Larion => {}
                    }
                }
                self.send_app(key, "OP_LoginAccepted", &login::login_accepted(h, &r));
            }
        }
        self.process_client(key);
    }

    fn on_tcp(&mut self, id: u64, data: &[u8]) {
        let Some(w) = self.worlds.get_mut(&id) else {
            return;
        };
        let Ok(frames) = w.reader.push(data) else {
            return self.drop_world(id, "oversized servertalk frame");
        };
        for (kind, p) in frames {
            let Some(w) = self.worlds.get_mut(&id) else {
                return;
            };
            match kind {
                world::CLIENT_HELLO => {
                    if let Some(tx) = &w.tx {
                        let _ = tx.send(world::server_hello());
                    }
                }
                world::CLIENT_HANDSHAKE | world::CLIENT_DOWNGRADE_HANDSHAKE => {
                    match world::check_handshake(&p, b"") {
                        // the loginserver's ServertalkServerOptions.credentials is never set, so it is ""
                        world::Handshake::Accepted(ident) => {
                            if ident == b"World" {
                                log!("[world] new world server connection from {}", w.peer_ip);
                                w.identified = true;
                            }
                        }
                        _ => {
                            return self.drop_world(id, "invalid servertalk handshake");
                        }
                    }
                }
                world::MESSAGE if w.identified => {
                    if let Some((op, d)) = world::parse_message(&p) {
                        let d = d.to_vec();
                        self.on_world_message(id, op, &d);
                    }
                }
                _ => {}
            }
        }
    }

    fn on_world_message(&mut self, id: u64, op: u16, d: &[u8]) {
        let Some(w) = self.worlds.get_mut(&id) else {
            return;
        };
        match op {
            world::OP_NEW_LS_INFO => {
                let Some(mut r) = world::parse_new_ls_info(d) else {
                    return elog!("[world] NewLSInfo too small, discarded");
                };
                log!(
                    "[world] new world server info name [{}] shortname [{}] remote [{}] local [{}] account [{}] server_type [{}]",
                    r.long_name,
                    r.short_name,
                    r.remote_ip,
                    r.local_ip,
                    r.account,
                    r.process_type
                );
                if w.logged_in {
                    return log!("[world] already marked as logged in, returning");
                }
                // HandleNewWorldserverValidation
                let too_long = r.account.len() >= 30
                    || r.password.len() >= 30
                    || r.long_name.len() >= 200
                    || r.short_name.len() >= 50
                    || r.server_version.len() >= 64
                    || r.protocol_version.len() >= 25
                    || r.local_ip.len() > 125;
                if too_long {
                    return elog!("[world] failed validation rules");
                }
                // Fixed vs C++: HandleNewLoginserverInfoUnregisteredAllowed copies the registration's addresses over
                // these defaults, so an empty address is listed empty (no client can connect); the defaults stay
                w.local_ip = if r.local_ip.is_empty() {
                    "127.0.0.1".into()
                } else {
                    r.local_ip.clone()
                };
                w.remote_ip = if r.remote_ip.is_empty() || r.remote_ip.len() > 125 {
                    w.peer_ip.clone()
                } else {
                    r.remote_ip.clone()
                };
                r.long_name = world::sanitize_world_name(&r.long_name);
                w.long_name = r.long_name.clone();
                w.short_name = r.short_name.clone();
                w.logged_in = true;
                w.reg.long_name = r.long_name.clone();
                let (long, short) = (r.long_name.clone(), r.short_name.clone());
                let remote = w.remote_ip.clone();
                let dup: Vec<u64> = self
                    .worlds
                    .iter()
                    .filter(|(k, o)| {
                        **k != id && o.identified && o.long_name == long && o.short_name == short
                    })
                    .map(|(k, _)| *k)
                    .collect();
                if !dup.is_empty() {
                    if self.reject_duplicates {
                        return log!(
                            "[world] tried to login but a server with that name already exists"
                        );
                    }
                    for k in dup {
                        self.drop_world(k, "duplicate world server");
                    }
                }
                let (db, o, ev) = (self.db.clone(), self.opts.clone(), self.ev.clone());
                tokio::spawn(async move {
                    let reg = auth::register_world(&db, &o, &r, &remote).await;
                    let _ = ev.send(Ev::WorldRegistered(id, reg));
                });
            }
            world::OP_LS_STATUS => {
                if let Some((s, p, z)) = world::parse_status(d) {
                    (w.status, w.players, w.zones) = (s, p, z);
                    w.last_status = Some(eq_clock::real::now());
                }
            }
            world::OP_USER_TO_WORLD_RESP | world::OP_USER_TO_WORLD_RESP_LEG => {
                let parsed = if op == world::OP_USER_TO_WORLD_RESP {
                    world::parse_user_to_world_response(d)
                } else {
                    (d.len() >= 17).then(|| {
                        (
                            u32::from_le_bytes([d[0], d[1], d[2], d[3]]),
                            d[8] as i8,
                            default_loginserver().to_string(),
                        )
                    })
                };
                let Some((acct, response, ls)) = parsed else {
                    return elog!("[world] UsertoWorldResp too small, discarded");
                };
                log!("[world] user to world response account [{acct}] response [{response}]");
                let world_ip = w.peer_ip.clone();
                let Some((&key, c)) = self
                    .clients
                    .iter()
                    .find(|(_, c)| c.account_id == acct && c.loginserver == ls)
                else {
                    return log!(
                        "[world] user to world response for [{acct}] but the client is gone"
                    );
                };
                if response > 0 {
                    let client_ip = key.1.ip().to_string();
                    let local = client_ip == world_ip || login::is_rfc1918(&client_ip);
                    let octets = match key.1.ip() {
                        std::net::IpAddr::V4(v) => v.octets(),
                        _ => [0; 4],
                    };
                    let auth = world::client_auth(
                        c.account_id,
                        &c.loginserver,
                        &c.account_name,
                        &c.key,
                        octets,
                        local,
                    );
                    log!(
                        "[world] sending client auth for [{}] (local network {local})",
                        c.account_name
                    );
                    if let Some(w) = self.worlds.get(&id) {
                        w.send(world::OP_LS_CLIENT_AUTH, &auth);
                    }
                }
                let pkt = login::play_response(c.play_seq, response, c.play_server);
                log!("[client] play response sent to [{}]", c.account_name);
                self.send_app(key, "OP_PlayEverquestResponse", &pkt);
            }
            world::OP_LS_ACCOUNT_UPDATE => {
                if let Some((user, pass, email)) = world::parse_account_update(d)
                    && w.reg.trusted
                {
                    let db = self.db.clone();
                    tokio::spawn(
                        async move { auth::account_update(&db, &user, &pass, &email).await },
                    );
                }
            }
            _ => {}
        }
    }

    /// WorldServerManager's OnConnectionRemoved (TCPConnection::Disconnect on EOF, read or write error).
    fn drop_world(&mut self, id: u64, why: &str) {
        if let Some(mut w) = self.worlds.remove(&id) {
            if w.identified {
                log!(
                    "[world] world server id [{}] [{}] disconnected ({why}), removing",
                    w.reg.id,
                    w.long_name
                );
            } else {
                log!("[world] connection from {} dropped ({why})", w.peer_ip);
            }
            w.disconnect();
        }
    }

    fn api_server_list(&self) -> Value {
        let rows: Vec<Value> = self
            .worlds
            .values()
            .filter(|w| w.identified)
            .map(|w| {
                serde_json::json!({
                    "server_long_name": w.reg.long_name, "server_short_name": w.short_name,
                    "server_list_type_id": w.reg.list_type, "server_status": w.status, "zones_booted": w.zones,
                    "local_ip": w.local_ip, "remote_ip": w.remote_ip, "players_online": w.players, "world_id": w.reg.id,
                })
            })
            .collect();
        Value::Array(rows)
    }

    fn on_event(&mut self, e: Ev) {
        match e {
            Ev::Udp(p, a, d, _place) => self.on_udp(p, a, &d),
            Ev::TcpOpen(id, peer, tx) => {
                self.worlds.insert(
                    id,
                    WorldConn {
                        tx: Some(tx),
                        peer_ip: peer.ip().to_string(),
                        ..Default::default()
                    },
                );
            }
            Ev::TcpData(id, d) => self.on_tcp(id, &d),
            Ev::TcpClosed(id, why) => self.drop_world(id, &why),
            Ev::LoginDone(k, n, r) => self.on_login_done(k, n, r),
            Ev::WorldRegistered(id, reg) => {
                if let Some(w) = self.worlds.get_mut(&id) {
                    log!(
                        "[world] world registered id [{}] name [{}] authorized [{}]",
                        reg.id,
                        reg.long_name,
                        reg.authorized
                    );
                    w.reg = reg;
                }
            }
            Ev::ApiServerList(r) => {
                let _ = r.send(self.api_server_list());
            }
        }
    }

    fn tick(&mut self) {
        let now = eq_clock::real::now();
        let mut gone = vec![];
        for (k, c) in self.clients.iter_mut() {
            if !c.conn.tick(now) {
                gone.push(*k);
            }
        }
        self.flush_udp();
        for k in gone {
            if self.clients.remove(&k).is_some() {
                log!("[client] {} disconnected, removing client", k.1);
            }
        }
        self.per_address.clear();
        for (_, address) in self.clients.keys() {
            *self.per_address.entry(address.ip()).or_default() += 1;
        }
        let keys: Vec<_> = self.clients.keys().copied().collect();
        for k in keys {
            self.process_client(k);
        }
    }
}

/// Fixed vs C++ (any number of sessions): the sessions open at once. Each costs work at every tick
/// of the stream manager, and a session needs no login to be opened, so a flood of session requests
/// could slow the process for everyone. A request over the limit is not answered; the count of
/// those is logged at 1, 2, 4, 8, ... of them.
const MAX_SESSIONS: usize = 8192;
/// places past `MAX_SESSIONS` for sessions from this machine (the web API's health check, one at a time)
const LOOPBACK_SESSIONS: usize = 16;
static SESSIONS_REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Fixed vs C++ (one check at a time, in the loop): the password checks of one address at once (many
/// players can share one); its other logins wait. As many as hash at once (`crypto`), so another
/// address' login is at most this many of one address behind in the hasher's queue.
const CHECKS_PER_ADDRESS: usize = 4;
/// Fixed vs C++: the sessions one address may hold, so that it cannot take all of `MAX_SESSIONS`
/// (`general.max_sessions_per_address`: raise it where a proxy gives every player one address).
const SESSIONS_PER_ADDRESS: i64 = 1024;

/// The wait after an accept that failed: an error that stays (no file descriptor left) would
/// otherwise be tried again without a pause.
const ACCEPT_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// The C++ TCPConnection disconnects on EOF, a read error or a failed write (uv_write callback);
/// all three end this connection and remove the world.
async fn tcp_world(
    id: u64,
    stream: tokio::net::TcpStream,
    peer: SocketAddr,
    ev: mpsc::UnboundedSender<Ev>,
) {
    let (mut rd, wr) = stream.into_split();
    let (tx, mut writer) = world::spawn_writer(wr);
    // sent before the reader starts, so the world's first frames never arrive before its TcpOpen
    let _ = ev.send(Ev::TcpOpen(id, peer, tx));
    tokio::spawn(async move {
        let mut buf = vec![0u8; 16384];
        let why = loop {
            tokio::select! {
                r = rd.read(&mut buf) => match r {
                    Ok(0) => break "closed by world".to_string(),
                    Err(e) => break format!("read error: {e}"),
                    Ok(n) => {
                        let _ = ev.send(Ev::TcpData(id, buf[..n].to_vec()));
                    }
                },
                // the writer ends on a write error, or when the loginserver dropped this world
                w = &mut writer => break match w {
                    Ok(Err(e)) => format!("write error: {e}"),
                    _ => "closed by loginserver".to_string(),
                },
            }
        };
        let _ = ev.send(Ev::TcpClosed(id, why));
    });
}

/// The loginserver as a program of its own: `dir` holds login.json and the opcode files. Returns the
/// exit code when it cannot start; once started it runs until the process ends.
/// Whether an argument starts the account command handler (`cli.rs`)
pub use cli::is_command;

/// `LoginserverCommandHandler::CommandHandler`: one account command, then the exit code
pub async fn run_command(dir: &str, args: &[String]) -> i32 {
    cli::run(dir, args).await
}

pub async fn run(dir: &str) -> i32 {
    run_with(dir, false).await
}

/// The loginserver as a thread of a process that runs other programs too (`rust-server`): it logs as
/// "Login" on its own thread (the caller runs it on a current-thread runtime), takes the log settings
/// the process already loaded, and never ends the process. Dropping the future (and its runtime) stops it.
pub async fn run_hosted(dir: &str) -> i32 {
    run_with(dir, true).await
}

fn db_of(cfg: &Config) -> db::Db {
    db::Db::connect(
        &cfg.str("database", "host", "localhost"),
        cfg.int("database", "port", 3306) as u16,
        &cfg.str("database", "user", "root"),
        &cfg.str("database", "password", ""),
        &cfg.str("database", "db", "peq"),
        db::Tables::configured(),
    )
}

fn opts_of(cfg: &Config) -> Opts {
    Opts {
        mode: cfg.int("security", "mode", 13) as i32,
        auto_create: cfg.bool("account", "auto_create_accounts", true),
        unregistered_allowed: cfg.bool("worldservers", "unregistered_allowed", true),
        dev_test_bottom: cfg.bool("worldservers", "dev_test_servers_list_bottom", false),
        special_bottom: cfg.bool("worldservers", "special_character_start_list_bottom", false),
        lspx: std::env::var_os("LSPX").map(|_| {
            cfg.str(
                "general",
                "eqemu_loginserver_address",
                "login.eqemulator.net:5999",
            )
        }),
    }
}

async fn run_with(dir: &str, hosted: bool) -> i32 {
    crypto::return_big_blocks_to_os();
    if hosted {
        eq_log::instance().enter_thread_scope(eq_log::Platform::Login);
    } else {
        eq_log::init(eq_log::Platform::Login);
    }
    let read = |f: &str| std::fs::read_to_string(std::path::Path::new(dir).join(f));
    let cfg = match read("login.json").map(|t| serde_json::from_str(&t)) {
        Ok(Ok(v)) => Config(v),
        _ => {
            elog!("cannot read {dir}/login.json");
            return 1;
        }
    };
    let db = db_of(&cfg);
    // main.cpp: SetLogPath("logs")->LoadLogDatabaseSettings()->StartFileLogs()
    match db.pool.get_conn().await {
        // hosted: the process loaded the settings; this thread only opens its own log file
        Ok(_) if hosted => eq_log::instance().start_file_logs(""),
        Ok(mut c) => {
            eq_log::start(
                eq_log::Platform::Login,
                &format!("{dir}/logs"),
                &mut c,
                false,
            )
            .await;
        }
        Err(e) => elog!("[db] log settings not loaded, no database connection: {e}"),
    }
    let opts = opts_of(&cfg);
    log!(
        "[config] security mode [{}] auto create [{}] unregistered allowed [{}] token login [{}]",
        opts.mode,
        opts.auto_create,
        opts.unregistered_allowed,
        cfg.bool("security", "allow_token_login", false)
    );

    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<Ev>();
    // all interfaces like C++; tests set general.bind_address to 127.0.0.1 to avoid firewall prompts
    let bind_addr = cfg.str("general", "bind_address", "0.0.0.0");
    let mut ports = vec![];
    let specs = [
        (
            Version::Titanium,
            cfg.int("client_configuration", "titanium_port", 5998),
            "login_opcodes.conf",
        ),
        (
            Version::Sod,
            cfg.int("client_configuration", "sod_port", 5999),
            "login_opcodes_sod.conf",
        ),
        (
            Version::Larion,
            cfg.int("client_configuration", "larion_port", 15900),
            "login_opcodes_larion.conf",
        ),
    ];
    let udp_queue = Arc::new(Semaphore::new(UDP_QUEUE));
    let loopback_queue = Arc::new(Semaphore::new(LOOPBACK_UDP_QUEUE));
    for (i, (version, port, file)) in specs.iter().enumerate() {
        // a missing opcode file is written with the defaults (`Check*OpcodeFile`), as the C++ does
        let path = std::path::Path::new(dir).join(file);
        if !path.exists() {
            let _ = std::fs::write(&path, default_opcodes::DEFAULTS[i]);
        }
        let Ok(text) = read(file) else {
            elog!("cannot load opcodes {dir}/{file}");
            return 1;
        };
        let sock = match UdpSocket::bind((bind_addr.as_str(), *port as u16)).await {
            Ok(s) => Arc::new(s),
            Err(e) => {
                elog!("cannot bind UDP {port}: {e}");
                return 1;
            }
        };
        log!("[net] {version:?} clients on UDP {port} ({file})");
        tokio::spawn(udp_reader(
            i,
            sock.clone(),
            ev_tx.clone(),
            udp_queue.clone(),
            loopback_queue.clone(),
        ));
        ports.push(Port {
            sock,
            version: *version,
            ops: Opcodes::parse(&text),
        });
    }

    let listen_port = cfg.int("general", "listen_port", 5998);
    let listener = match TcpListener::bind((bind_addr.as_str(), listen_port as u16)).await {
        Ok(l) => l,
        Err(e) => {
            elog!("cannot bind TCP {listen_port}: {e}");
            return 1;
        }
    };
    log!("[world] loginserver listening for world servers on TCP {listen_port}");
    let tx = ev_tx.clone();
    tokio::spawn(async move {
        let mut next = 1u64;
        // Fixed: the loop ended at the first accept that failed (no file descriptor left, a
        // connection reset before it was taken), and no world server could connect after that.
        loop {
            match listener.accept().await {
                Ok((s, peer)) => {
                    tcp_world(next, s, peer, tx.clone()).await;
                    next += 1;
                }
                Err(e) => {
                    elog!("[world] accept failed on TCP {listen_port}: {e}");
                    eq_clock::real::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    });

    if cfg.bool("web_api", "enabled", true) {
        let web_port = cfg.int("web_api", "port", 6000) as u16;
        let tokens = match db.api_tokens().await {
            Ok(t) => t.into_iter().map(|t| (t.token.clone(), t)).collect(),
            Err(e) => {
                elog!("[api] could not load api tokens: {e}");
                HashMap::new()
            }
        };
        log!(
            "[api] loaded [{}] API token(s); web API on port {web_port}",
            tokens.len()
        );
        let (sl_tx, mut sl_rx) = mpsc::unbounded_channel::<oneshot::Sender<Value>>();
        let tx = ev_tx.clone();
        tokio::spawn(async move {
            while let Some(r) = sl_rx.recv().await {
                let _ = tx.send(Ev::ApiServerList(r));
            }
        });
        let api = Arc::new(web::Api {
            db: db.clone(),
            opts: opts.clone(),
            tokens,
            sod_port: cfg.int("client_configuration", "sod_port", 5999) as u16,
            server_list: sl_tx,
            hosted,
        });
        match tokio::net::TcpListener::bind((bind_addr.as_str(), web_port)).await {
            Ok(l) => {
                tokio::spawn(async move {
                    let _ = axum::serve(l, web::router(api)).await;
                });
            }
            Err(e) => elog!("[api] cannot bind web API port {web_port}: {e}"),
        }
    }

    let mut s = Server {
        ports,
        clients: HashMap::new(),
        worlds: BTreeMap::new(),
        db,
        opts,
        show_player_count: cfg.bool("worldservers", "show_player_count", false),
        display_expansions: cfg.bool("client_configuration", "display_expansions", false),
        max_expansions: cfg.int("client_configuration", "max_expansions_mask", 67108863) as i32,
        allow_token_login: cfg.bool("security", "allow_token_login", false),
        reject_duplicates: cfg.bool("worldservers", "reject_duplicate_servers", false),
        next_serial: 0,
        checking: HashMap::new(),
        per_address: HashMap::new(),
        sessions_per_address: cfg
            .int("general", "max_sessions_per_address", SESSIONS_PER_ADDRESS)
            .max(1) as usize,
        ev: ev_tx,
    };
    log!("[main] server started");
    // the reliable stream manager ticks at 60 Hz
    let mut tick = eq_clock::real::interval(Duration::from_micros(16_667));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = tick.tick() => s.tick(),
            Some(e) = ev_rx.recv() => {
                s.on_event(e);
                s.flush_udp();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_server(ev: mpsc::UnboundedSender<Ev>) -> Server {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let ops = Opcodes::parse(include_str!("../tests/sod_opcodes.conf"));
        let opts = Opts {
            mode: 14,
            auto_create: false,
            unregistered_allowed: true,
            dev_test_bottom: false,
            special_bottom: false,
            lspx: None,
        };
        let db = db::Db::connect("127.0.0.1", 1, "x", "x", "x", db::Tables::real()); // never queried here
        Server {
            ports: vec![Port {
                sock,
                version: Version::Sod,
                ops,
            }],
            clients: HashMap::new(),
            worlds: BTreeMap::new(),
            db,
            opts,
            show_player_count: false,
            display_expansions: true,
            max_expansions: 0,
            allow_token_login: false,
            reject_duplicates: false,
            next_serial: 0,
            checking: HashMap::new(),
            per_address: HashMap::new(),
            sessions_per_address: SESSIONS_PER_ADDRESS as usize,
            ev,
        }
    }

    /// A logged-in client "bob" (account 7) at 192.168.1.50:4000.
    fn add_client(s: &mut Server) -> (usize, SocketAddr) {
        let addr: SocketAddr = "192.168.1.50:4000".parse().unwrap();
        let key = (0, addr);
        let req = proto::session_request(1, 512);
        let conn =
            Connection::new_server(&req, 9, eq_clock::real::now(), proto::Opts::default()).unwrap();
        s.clients.insert(
            key,
            Client {
                conn,
                serial: 0,
                port: 0,
                status: CStatus::LoggedIn,
                base: [0; 10],
                account_id: 7,
                account_name: "bob".into(),
                loginserver: "local".into(),
                key: "ABCDEFGHIJ".into(),
                play_seq: 0,
                play_server: 0,
                gone: None,
            },
        );
        key
    }

    #[tokio::test]
    async fn loopback_sessions_open_past_the_cap() {
        let (ev, _rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        s.sessions_per_address = MAX_SESSIONS;
        let req = proto::session_request(1, 512);
        for n in 0..MAX_SESSIONS {
            s.on_udp(0, SocketAddr::from(([10, 0, 0, 1], n as u16 + 1)), &req);
        }
        assert_eq!(s.clients.len(), MAX_SESSIONS);
        s.on_udp(0, "10.0.0.2:1".parse().unwrap(), &req);
        assert_eq!(s.clients.len(), MAX_SESSIONS);
        // the health check of the web API, which has a few places of its own
        for port in 1..=40 {
            s.on_udp(0, SocketAddr::from(([127, 0, 0, 1], port)), &req);
        }
        assert_eq!(s.clients.len(), MAX_SESSIONS + 16);
    }

    /// A new session at 10.0.0.9:`port`, past OP_SessionReady, with its password login sent.
    fn start_login(s: &mut Server, port: u16) -> (usize, SocketAddr) {
        start_login_from(s, 9, port)
    }

    /// The same from 10.0.0.`host`.
    fn start_login_from(s: &mut Server, host: u8, port: u16) -> (usize, SocketAddr) {
        let key = (0, SocketAddr::from(([10, 0, 0, host], port)));
        s.on_udp(0, key.1, &proto::session_request(1, 512));
        s.on_app(key, "OP_SessionReady", &[0, 0]);
        let mut login = login::base_header(3, 0, 2, [0; 4]).to_vec();
        login.extend(crypto::des_encrypt(b"bob\0pw\0"));
        s.on_app(key, "OP_Login", &login);
        key
    }

    #[tokio::test]
    async fn a_login_result_is_not_applied_to_a_later_session_of_the_address() {
        let (ev, mut rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        let key = start_login(&mut s, 1);
        // its check has begun: the session ending does not stop it any more
        tokio::task::yield_now().await;
        s.clients.remove(&key);
        s.on_udp(0, key.1, &proto::session_request(2, 512));
        // no database: the check of the first session comes back as failed
        s.on_event(rx.recv().await.unwrap());
        assert_eq!(s.clients[&key].status, CStatus::NotSentSessionReady);
    }

    /// One address has a few password checks at once; its other logins wait, however many, and none is
    /// refused. A session that ends while it waits is not checked.
    #[tokio::test]
    async fn an_address_has_its_turns_at_the_password_check_and_the_others_wait() {
        let (ev, mut rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        let keys: Vec<_> = (1..=100).map(|port| start_login(&mut s, port)).collect();
        for k in &keys {
            assert_eq!(s.clients[k].status, CStatus::Checking);
        }
        for k in &keys[..90] {
            s.clients.remove(k);
        }
        let other = start_login_from(&mut s, 10, 1);
        let turns = s.checking[&keys[0].1.ip()].upgrade().unwrap();
        let _held: Vec<_> = (0..CHECKS_PER_ADDRESS)
            .map(|_| turns.clone().try_acquire_owned().unwrap())
            .collect();
        // every turn of the first address is taken: the other address is checked all the same
        let e = eq_clock::real::timeout(Duration::from_secs(20), rx.recv()).await;
        s.on_event(e.unwrap().unwrap());
        assert_eq!(
            s.clients[&other].status,
            CStatus::FailedToLogin,
            "no database"
        );
        assert!(rx.try_recv().is_err(), "the first address waits");
        drop(_held);
        for _ in 0..10 {
            let e = eq_clock::real::timeout(Duration::from_secs(60), rx.recv()).await;
            s.on_event(e.unwrap().unwrap());
        }
        for k in &keys[90..] {
            assert_eq!(s.clients[k].status, CStatus::FailedToLogin);
        }
        let more = eq_clock::real::timeout(Duration::from_millis(200), rx.recv()).await;
        assert!(more.is_err(), "a session that is gone was checked");
    }

    /// One address holds at most its share of the sessions.
    #[tokio::test]
    async fn an_address_has_its_share_of_the_sessions() {
        let (ev, _rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        s.sessions_per_address = 2;
        let req = proto::session_request(1, 512);
        for port in 1..=5 {
            s.on_udp(0, SocketAddr::from(([10, 0, 0, 1], port)), &req);
        }
        s.on_udp(0, "10.0.0.2:1".parse().unwrap(), &req);
        assert_eq!(s.clients.len(), 3);
        // a session that ended frees its place
        s.clients.remove(&(0, "10.0.0.1:1".parse().unwrap()));
        s.tick();
        s.on_udp(0, "10.0.0.1:9".parse().unwrap(), &req);
        assert_eq!(s.clients.len(), 3);
    }

    /// The health probe of the web API ends the session it opened.
    #[tokio::test]
    async fn the_login_probe_closes_its_session() {
        let (ev, _rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        let sock = s.ports[0].sock.clone();
        let to = sock.local_addr().unwrap();
        let probe = tokio::spawn(crate::lspx::login_probe(
            to,
            "healthcheckuser",
            b"healthcheckpassword",
            Duration::from_secs(5),
        ));
        let mut buf = [0u8; 2048];
        loop {
            match eq_clock::real::timeout(Duration::from_millis(16), sock.recv_from(&mut buf)).await
            {
                Ok(Ok((n, a))) => s.on_udp(0, a, &buf[..n]),
                _ if probe.is_finished() => break,
                _ => {}
            }
            s.tick();
        }
        assert!(probe.await.unwrap().is_some(), "the probe is answered");
        assert!(
            s.clients
                .values()
                .all(|c| c.conn.status != proto::Status::Connected),
            "its session is closed"
        );
    }

    /// PlayEverquestRequest for server id 2, sequence 5.
    fn play(s: &mut Server, key: (usize, SocketAddr)) {
        let mut play = 5u32.to_le_bytes().to_vec();
        play.extend([0; 6]);
        play.extend(2u32.to_le_bytes());
        s.on_app(key, "OP_PlayEverquestRequest", &play);
    }

    /// PlayEverquestRequest -> UsertoWorldReq to world -> UsertoWorldResp -> ClientAuth + PlayEverquestResponse
    #[tokio::test]
    async fn play_request_round_trip_through_world() {
        let (ev, _rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev).await;
        let (wtx, mut wrx) = mpsc::unbounded_channel();
        let reg = WorldReg {
            authorized: true,
            id: 2,
            list_type: 3,
            long_name: "W".into(),
            ..Default::default()
        };
        s.worlds.insert(
            1,
            WorldConn {
                tx: Some(wtx),
                peer_ip: "127.0.0.1".into(),
                identified: true,
                reg,
                ..Default::default()
            },
        );
        let key = add_client(&mut s);
        play(&mut s, key);
        let sent = wrx.try_recv().expect("UsertoWorldReq");
        let (op, d) = world::parse_message(&sent[5..]).unwrap();
        assert_eq!(op, world::OP_USER_TO_WORLD_REQ);
        assert_eq!(d, &world::user_to_world_request(7, 2, "local")[..]);

        let mut resp = 7u32.to_le_bytes().to_vec();
        resp.extend(2u32.to_le_bytes());
        resp.push(1);
        resp.extend([0; 8]);
        resp.extend(b"local");
        resp.resize(81, 0);
        s.on_world_message(1, world::OP_USER_TO_WORLD_RESP, &resp);
        let auth = wrx.try_recv().expect("ClientAuth");
        let (op, d) = world::parse_message(&auth[5..]).unwrap();
        assert_eq!(op, world::OP_LS_CLIENT_AUTH);
        assert_eq!(
            d,
            &world::client_auth(7, "local", "bob", "ABCDEFGHIJ", [192, 168, 1, 50], true)[..]
        );
        // the play response is queued on the client's stream (opcode 0x0022, 20 byte payload)
        let c = s.clients.get_mut(&key).unwrap();
        c.conn.tick(eq_clock::real::now());
        let d = c.conn.outgoing.pop().unwrap();
        assert_eq!(&d[..4], &[0, 9, 0, 0]);
        assert_eq!(&d[4..6], &0x22u16.to_le_bytes());
        assert_eq!(&d[6..d.len() - 2], &login::play_response(5, 1, 2)[..]);
    }

    /// Run the loginserver's event loop until `done`, failing after 5 s.
    async fn pump(
        s: &mut Server,
        rx: &mut mpsc::UnboundedReceiver<Ev>,
        done: impl Fn(&Server) -> bool,
    ) {
        let end = eq_clock::real::now() + Duration::from_secs(5);
        while !done(s) {
            let left = end.saturating_duration_since(eq_clock::real::now());
            match eq_clock::real::timeout(left, rx.recv()).await {
                Ok(Some(e)) => s.on_event(e),
                _ => panic!("timed out"),
            }
        }
    }

    /// A fake world connects over TCP (ephemeral port), handshakes like world.exe, is registered
    /// as server id 2 and receives a UsertoWorldReq for a play request. Returns its socket.
    async fn registered_world(
        s: &mut Server,
        rx: &mut mpsc::UnboundedReceiver<Ev>,
        ev: &mpsc::UnboundedSender<Ev>,
        key: (usize, SocketAddr),
    ) -> tokio::net::TcpStream {
        use tokio::io::AsyncWriteExt;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut w = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (a, peer) = listener.accept().await.unwrap();
        tcp_world(1, a, peer, ev.clone()).await;
        // ServertalkClient::SendHandshake("World", ""), sent right after connecting
        w.write_all(&world::handshake("World", "")).await.unwrap();
        pump(s, rx, |s| s.worlds.get(&1).is_some_and(|w| w.identified)).await;
        let reg = WorldReg {
            authorized: true,
            id: 2,
            long_name: "W".into(),
            ..Default::default()
        };
        s.on_event(Ev::WorldRegistered(1, reg));
        play(s, key);
        // frame header (5) + message header (6) + UsertoWorldRequest (144)
        let mut b = [0u8; 155];
        eq_clock::real::timeout(Duration::from_secs(5), w.read_exact(&mut b))
            .await
            .unwrap()
            .unwrap();
        let (op, _) = world::parse_message(&b[5..]).unwrap();
        assert_eq!(op, world::OP_USER_TO_WORLD_REQ);
        w
    }

    /// Once the link is gone the world is off the list, and a play request for it is only logged
    /// ("invalid id"), like WorldServerManager::SendUserLoginToWorldRequest: the C++ sends the
    /// client nothing either.
    fn assert_world_removed(s: &mut Server, key: (usize, SocketAddr)) {
        assert!(s.worlds.is_empty());
        assert_eq!(s.api_server_list(), Value::Array(vec![]));
        play(s, key);
        let c = s.clients.get_mut(&key).unwrap();
        c.conn.tick(eq_clock::real::now());
        assert!(c.conn.outgoing.is_empty());
    }

    #[tokio::test]
    async fn world_that_closes_is_removed() {
        let (ev, mut rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev.clone()).await;
        let key = add_client(&mut s);
        let w = registered_world(&mut s, &mut rx, &ev, key).await;
        drop(w); // FIN
        pump(&mut s, &mut rx, |s| s.worlds.is_empty()).await;
        assert_world_removed(&mut s, key);
    }

    #[tokio::test]
    async fn world_that_resets_is_removed() {
        let (ev, mut rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev.clone()).await;
        let key = add_client(&mut s);
        let w = registered_world(&mut s, &mut rx, &ev, key).await;
        // linger 0: the socket goes away with a RST and no FIN, like a killed process
        w.set_zero_linger().unwrap();
        drop(w);
        pump(&mut s, &mut rx, |s| s.worlds.is_empty()).await;
        assert_world_removed(&mut s, key);
    }

    /// The loginserver dropping a world (here: a bad handshake) closes the socket, so the world
    /// sees EOF and reconnects, as after the C++ Disconnect().
    #[tokio::test]
    async fn dropped_world_sees_the_socket_close() {
        use tokio::io::AsyncWriteExt;
        let (ev, mut rx) = mpsc::unbounded_channel();
        let mut s = test_server(ev.clone()).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut w = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (a, peer) = listener.accept().await.unwrap();
        tcp_world(1, a, peer, ev.clone()).await;
        pump(&mut s, &mut rx, |s| !s.worlds.is_empty()).await;
        w.write_all(&world::handshake("World", "wrong"))
            .await
            .unwrap();
        pump(&mut s, &mut rx, |s| s.worlds.is_empty()).await;
        let mut b = [0u8; 1];
        let n = eq_clock::real::timeout(Duration::from_secs(5), w.read(&mut b))
            .await
            .unwrap();
        assert!(matches!(n, Ok(0) | Err(_)));
    }

    /// Datagrams beyond what may wait for the main loop are dropped, and the queue takes new ones once it
    /// was read, as world, zone and ucs do.
    #[tokio::test]
    async fn a_udp_flood_is_dropped_when_the_queue_is_full() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let to = sock.local_addr().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        // the sender is on the loopback address, which waits in a queue of its own: full queues of others
        // do not drop the health check
        let (remote, local) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(2)));
        tokio::spawn(udp_reader(0, sock, tx, remote, local));
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let waiting = |rx: &mut mpsc::UnboundedReceiver<Ev>| {
            let mut v = vec![];
            while let Ok(Ev::Udp(_, _, data, _)) = rx.try_recv() {
                v.push(data);
            }
            v
        };
        for i in 0..10u8 {
            peer.send_to(&[0, i], to).await.unwrap();
        }
        eq_clock::real::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(waiting(&mut rx), [vec![0, 0], vec![0, 1]]);
        peer.send_to(&[0, 99], to).await.unwrap();
        eq_clock::real::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(waiting(&mut rx), [vec![0, 99]]);
    }
}

/// The account source of a login without an `ls:` prefix (Client::Handle_Login, WorldServer's legacy
/// UsertoWorldResp): "eqemu" (the external EQEmu loginserver) when the LSPX environment variable is set, else
/// "local".
fn default_loginserver() -> &'static str {
    loginserver_for(std::env::var_os("LSPX").is_some())
}

fn loginserver_for(lspx: bool) -> &'static str {
    if lspx { "eqemu" } else { "local" }
}

#[cfg(test)]
mod default_loginserver_tests {
    /// With LSPX a bare user name is an EQEmu loginserver account, as upstream; before, always "local".
    #[test]
    fn lspx_makes_a_bare_login_an_eqemu_account() {
        assert_eq!(super::loginserver_for(true), "eqemu");
        assert_eq!(super::loginserver_for(false), "local");
    }
}
