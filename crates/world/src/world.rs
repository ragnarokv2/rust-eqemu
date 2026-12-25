//! The world process state and its single-threaded event loop (world/main.cpp loop_fn): every
//! socket is read by its own task, which hands parsed frames to this loop, so the state is only
//! touched here, in order, like the C++ event loop.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::time::Duration;

use eq_servertalk::{
    CLIENT_DOWNGRADE_HANDSHAKE, CLIENT_HANDSHAKE, CLIENT_HELLO, FrameReader, Handshake, MESSAGE,
    SERVER_HELLO, check_handshake, handshake, message, parse_message, server_hello, spawn_writer,
};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

use crate::cle::Cle;
use crate::client::{Client, Net};
use crate::config::Config;
use crate::db::{Db, ZoneRow};
use crate::eqtime::EqTime;
use crate::guilds::Guilds;
use crate::launchers::Launchers;
use crate::lfp::LfpList;
use crate::login::LoginServer;
use crate::ops;
use crate::rules::Rules;
use crate::timer::Timer;
use crate::zones::ZoneServer;

pub type ConnId = u64;

/// Something an IO task saw.
pub enum Ev {
    /// a telnet console socket (console.rs)
    Console(crate::console::ConsoleEv),
    /// a servertalk peer connected (not identified yet)
    TcpOpen {
        id: ConnId,
        peer: SocketAddr,
        tx: UnboundedSender<Vec<u8>>,
        kill: oneshot::Sender<()>,
    },
    /// handshake accepted: "Zone", "Launcher", "QueryServ", "UCS", "WebInterface", ...
    TcpIdent {
        id: ConnId,
        ident: Vec<u8>,
    },
    TcpMsg {
        id: ConnId,
        op: u16,
        data: Vec<u8>,
    },
    TcpClosed {
        id: ConnId,
    },
    /// the loginserver link `idx` connected (or got a server hello)
    LsUp {
        idx: usize,
        tx: UnboundedSender<Vec<u8>>,
        local_ip: String,
    },
    LsMsg {
        idx: usize,
        op: u16,
        data: Vec<u8>,
    },
    LsDown {
        idx: usize,
    },
    Udp {
        addr: SocketAddr,
        data: Vec<u8>,
    },
    /// a log line for the GMs of every zone (log_relay.rs)
    LogGmsay {
        color: u32,
        lines: Vec<String>,
    },
    /// a log message for a Discord webhook (log_relay.rs)
    LogDiscord {
        webhook_id: u32,
        text: String,
    },
    Shutdown,
}

pub struct Conn {
    pub tx: UnboundedSender<Vec<u8>>,
    pub kill: Option<oneshot::Sender<()>>,
    pub ident: Option<Vec<u8>>,
    pub peer: SocketAddr,
}

pub const MAX_LOCKED_ZONES: usize = 10;

pub struct World {
    pub cfg: Config,
    pub rules: Rules,
    pub db: Db,
    pub variables: HashMap<String, String>,
    pub zone_rows: Vec<ZoneRow>,
    pub conns: HashMap<ConnId, Conn>,
    pub ev_tx: UnboundedSender<Ev>,
    /// Ev::Udp events not handled yet (the client UDP queue bound, see client.rs)
    pub udp_queued: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub run: bool,

    // ZSList
    pub zs: Vec<ZoneServer>,
    pub next_zs_id: u32,
    pub cur_group_id: u32,
    pub locked_zones: [u16; MAX_LOCKED_ZONES],
    pub ports_free: VecDeque<u16>,
    pub shutdown_timer: Timer,
    pub reminder: Timer,
    pub worldclock: EqTime,
    pub numzones: u32,

    // UCS / QueryServ
    pub ucs: Option<ConnId>,
    pub ucs_available: bool,
    pub qs: Vec<ConnId>,

    pub launchers: Launchers,
    pub ls: Vec<LoginServer>,

    // ClientList
    pub cles: Vec<Cle>,
    /// refused bazaar parcel purchases (buyer's character id, the message) whose buyer is between zones: each
    /// carries coin to give back
    pub bazaar_held: Vec<(u32, Vec<u8>)>,
    pub next_cle_id: u32,
    pub clients: Vec<Client>,
    pub next_client_id: u64,
    pub numplayers: u32,
    pub numclients: u32,
    pub stale_timer: Timer,
    pub poll_cache_timer: Timer,
    pub gm_zone_server_ids: BTreeSet<u32>,
    pub guild_zone_server_ids: HashMap<u32, BTreeSet<u32>>,

    pub guilds: Guilds,
    pub shared_tasks: crate::shared_tasks::SharedTasks,
    pub lfp: LfpList,
    pub adventures: crate::adventure::AdventureManager,
    pub net: Option<Net>,
    pub hooks: std::sync::Arc<dyn crate::hooks::WorldHooks>,
    /// optional metrics (`server.metrics.port`; None = off)
    pub metrics: Option<std::sync::Arc<crate::metrics::WorldMetrics>>,
    /// optional live feed of the player events (`server.api.port`; None = off)
    pub events: Option<std::sync::Arc<eq_events::Hub>>,
    pub char_create: crate::client::CharCreateData,
    /// content_flags rows (flag_name, enabled) for ContentFilterCriteria
    pub content_flags: Vec<(String, bool)>,
    /// EnterWorld(false) / TellClientZoneUnavailable deferred from synchronous paths
    pub clients_pending_enter: Vec<u64>,
    pub clients_pending_unavail: Vec<u64>,

    // main loop timers
    pub purge_instance_timer: Timer,
    /// `DynamicZoneManager::m_process_throttle_timer` (`DynamicZone:WorldProcessRate`)
    pub dz_process_timer: Timer,
    pub dz_proc: HashMap<u32, crate::dz_process::DzProc>,
    /// Characters last known in the game, for dynamic zone member statuses (`dz_in_game`)
    pub dz_online: HashSet<u32>,
    /// Characters a zone last reported linkdead or offline, with that status: they cannot be given a dynamic
    /// zone's lead, and a zone asking is told it (upstream's cached member status)
    pub dz_away: HashMap<u32, u8>,
    pub eqtime_timer: Timer,
    pub parcel_prune_timer: Timer,
    /// WorldEventScheduler (scheduler.rs)
    pub scheduler: eq_db_repos::scheduler::Scheduler,
    pub scheduler_loaded: bool,
    pub interserver_timer: Timer,
    /// PlayerEventLogs (player_events.rs)
    pub pe: rust_queryserv::events::PlayerEvents,
    pub pe_batch_timer: Timer,
    /// the telnet console connections (console_cmds.rs)
    pub console: HashMap<u64, crate::console_cmds::ConsoleConn>,
    pub pe_retention_timer: Timer,
}

impl World {
    pub fn new(cfg: Config, rules: Rules, db: Db, ev_tx: UnboundedSender<Ev>) -> World {
        let ports_free = (cfg.zone_port_low..=cfg.zone_port_high).collect();
        // DynamicZoneManager::m_process_throttle_timer
        let dz_rate = rules.i("DynamicZone:WorldProcessRate") as u32;
        World {
            ls: cfg.logins.iter().map(LoginServer::new).collect(),
            cfg,
            rules,
            db,
            variables: HashMap::new(),
            zone_rows: vec![],
            conns: HashMap::new(),
            ev_tx,
            udp_queued: Default::default(),
            run: true,
            zs: vec![],
            next_zs_id: 1,
            cur_group_id: 1,
            locked_zones: [0; MAX_LOCKED_ZONES],
            ports_free,
            shutdown_timer: Timer::disabled(60000),
            reminder: Timer::disabled(20000),
            worldclock: EqTime::new(eq_db_repos::now()),
            numzones: 0,
            ucs: None,
            ucs_available: false,
            qs: vec![],
            launchers: Launchers::default(),
            cles: vec![],
            bazaar_held: vec![],
            next_cle_id: 1,
            clients: vec![],
            next_client_id: 1,
            numplayers: 0,
            numclients: 0,
            stale_timer: Timer::new(10000),
            poll_cache_timer: Timer::new(6000),
            gm_zone_server_ids: BTreeSet::new(),
            guild_zone_server_ids: HashMap::new(),
            guilds: Guilds::default(),
            shared_tasks: Default::default(),
            lfp: LfpList::default(),
            adventures: Default::default(),
            net: None,
            hooks: std::sync::Arc::new(crate::hooks::Vanilla),
            metrics: None,
            events: None,
            char_create: Default::default(),
            content_flags: vec![],
            clients_pending_enter: vec![],
            clients_pending_unavail: vec![],
            pe: rust_queryserv::events::PlayerEvents::new(),
            pe_batch_timer: Timer::new(5000),
            console: HashMap::new(),
            pe_retention_timer: Timer::new(3600000),
            purge_instance_timer: Timer::new(450000),
            dz_process_timer: Timer::new(dz_rate),
            dz_proc: HashMap::new(),
            dz_online: HashSet::new(),
            dz_away: HashMap::new(),
            eqtime_timer: Timer::new(600000),
            parcel_prune_timer: Timer::new(86400000),
            scheduler: eq_db_repos::scheduler::Scheduler::new(),
            scheduler_loaded: false,
            interserver_timer: {
                let mut t = Timer::new(10000);
                t.trigger();
                t
            },
        }
    }

    /// Database::GetVariable (the cache LoadVariables filled at boot; names are lower-cased)
    pub fn variable(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        self.variables.get(&name.to_ascii_lowercase()).cloned()
    }

    /// false when there is no such connection or its writer is gone (the message was not queued)
    pub fn conn_send(&self, id: ConnId, op: u16, data: &[u8]) -> bool {
        self.conns
            .get(&id)
            .is_some_and(|c| c.tx.send(message(op, data)).is_ok())
    }

    /// Handle()->Disconnect(): the reader task ends and reports TcpClosed.
    pub fn conn_disconnect(&mut self, id: ConnId) {
        if let Some(c) = self.conns.get_mut(&id) {
            c.kill.take();
        }
    }

    pub fn conn_ip(&self, id: ConnId) -> String {
        self.conns
            .get(&id)
            .map_or(String::new(), |c| c.peer.ip().to_string())
    }

    // ---- UCS / QueryServ (world/ucs.cpp, world/queryserv.cpp) ----

    pub fn ucs_send(&self, op: u16, data: &[u8]) {
        if let Some(id) = self.ucs {
            self.conn_send(id, op, data);
        }
    }

    /// UCSConnection::SendMessage(from, message): two C strings
    pub fn ucs_send_message(&self, from: &[u8], msg: &[u8]) {
        let mut b = from.to_vec();
        b.push(0);
        b.extend_from_slice(msg);
        b.push(0);
        self.ucs_send(ops::UCSMessage, &b);
    }

    pub fn qs_send(&self, op: u16, data: &[u8]) {
        for id in &self.qs {
            self.conn_send(*id, op, data);
        }
    }

    /// ZSList::UpdateUCSServerAvailable
    pub fn update_ucs_available(&mut self, available: bool) {
        self.ucs_available = available;
        let mut p = vec![0u8; 5];
        p[0] = available as u8;
        p[1..5].copy_from_slice(&crate::timer::now_ms().to_le_bytes());
        self.zones_send_all(ops::UCSServerStatusReply, &p);
    }

    async fn on_ident(&mut self, id: ConnId, ident: Vec<u8>) {
        let peer = match self.conns.get_mut(&id) {
            Some(c) => {
                c.ident = Some(ident.clone());
                c.peer
            }
            None => return,
        };
        match &ident[..] {
            b"Zone" => {
                self.numzones += 1;
                eq_log::info!(
                    "[world] New Zone Server connection from [{}] at [{}] zone_count [{}]",
                    peer.ip(),
                    peer.port(),
                    self.numzones
                );
                self.zones_add(id, peer);
            }
            b"Launcher" => {
                eq_log::info!(
                    "[world] New Launcher connection from [{}] at [{}]",
                    peer.ip(),
                    peer.port()
                );
                self.launchers.add(id);
            }
            b"QueryServ" => {
                eq_log::info!(
                    "[world] New Query Server connection from [{}] at [{}]",
                    peer.ip(),
                    peer.port()
                );
                self.qs.push(id);
            }
            b"UCS" => {
                eq_log::info!(
                    "[world] New UCS Server connection from [{}] at [{}]",
                    peer.ip(),
                    peer.port()
                );
                if let Some(old) = self.ucs
                    && old != id
                {
                    eq_log::info!(
                        "[world] Incoming UCS Connection while we were already connected to a UCS"
                    );
                    self.conn_disconnect(old);
                }
                self.ucs = Some(id);
                self.update_ucs_available(true);
            }
            b"WebInterface" => {
                // its ServerOP_WebInterfaceCall requests are answered in web_interface.rs
                eq_log::info!("[world] WebInterface connection from [{}]", peer.ip());
            }
            other => eq_log::info!(
                "[world] servertalk connection identified as [{}]; nothing handles it",
                crate::text::lossy(other)
            ),
        }
    }

    async fn on_closed(&mut self, id: ConnId) {
        let Some(c) = self.conns.remove(&id) else {
            return;
        };
        match c.ident.as_deref() {
            Some(b"Zone") => {
                self.numzones = self.numzones.wrapping_sub(1);
                self.zones_remove(id).await;
                eq_log::info!(
                    "[world] Removed Zone Server connection total zone_count [{}]",
                    self.numzones
                );
            }
            Some(b"Launcher") => {
                eq_log::info!("[world] Removed Launcher connection");
                self.launchers.remove(id);
            }
            Some(b"QueryServ") => {
                eq_log::info!("[world] Removed Query Server connection");
                self.qs.retain(|q| *q != id);
            }
            Some(b"UCS") => {
                eq_log::info!("[world] Connection lost from UCS Server");
                if self.ucs == Some(id) {
                    eq_log::info!("[world] Removing currently active UCS connection");
                    self.ucs = None;
                    self.update_ucs_available(false);
                }
            }
            _ => {}
        }
    }

    async fn on_msg(&mut self, id: ConnId, op: u16, data: Vec<u8>) {
        let Some(ident) = self.conns.get(&id).and_then(|c| c.ident.clone()) else {
            return;
        };
        match &ident[..] {
            b"Zone" => {
                if let Some(zs) = self.zone_by_conn(id) {
                    Box::pin(self.zone_handle_message(zs, op, &data)).await;
                }
            }
            b"Launcher" => Box::pin(self.launcher_message(id, op, &data)).await,
            b"QueryServ" => match op {
                // HandleGenericMessage: zone id, instance id (GetUInt32 throws when short)
                ops::QueryServGeneric if data.len() >= 8 => {
                    let zone = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    let inst = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as u16;
                    self.zones_send_to_zone_instance(zone, inst as u32, op, &data);
                }
                ops::LFGuildUpdate => self.zones_send_all(op, &data),
                _ => {}
            },
            b"WebInterface" => match op {
                ops::WebInterfaceCall => self.web_interface_call(id, &data),
                0 | ops::KeepAlive => {}
                _ => {}
            },
            b"UCS" => match op {
                0 | ops::KeepAlive => {}
                ops::ZAAuth => {
                    eq_log::info!(
                        "[world] Got authentication from UCS when they are already authenticated"
                    )
                }
                _ => eq_log::info!(
                    "[world] Unknown ServerOPcode from UCS {op:#06x}, size [{}]",
                    data.len()
                ),
            },
            _ => {}
        }
    }

    /// One event from an IO task.
    pub async fn on_event(&mut self, ev: Ev) {
        match ev {
            Ev::Console(e) => self.console_event(e).await,
            Ev::TcpOpen { id, peer, tx, kill } => {
                self.conns.insert(
                    id,
                    Conn {
                        tx,
                        kill: Some(kill),
                        ident: None,
                        peer,
                    },
                );
            }
            Ev::TcpIdent { id, ident } => self.on_ident(id, ident).await,
            Ev::TcpMsg { id, op, data } => self.on_msg(id, op, data).await,
            Ev::TcpClosed { id } => self.on_closed(id).await,
            Ev::LsUp { idx, tx, local_ip } => self.ls_connected(idx, tx, local_ip),
            Ev::LsMsg { idx, op, data } => Box::pin(self.ls_message(idx, op, &data)).await,
            Ev::LsDown { idx } => self.ls_down(idx),
            Ev::Udp { addr, data } => {
                self.udp_in(addr, &data);
                Box::pin(self.client_datagram(addr)).await;
            }
            Ev::LogGmsay { color, lines } => self.log_gmsay(color, &lines),
            Ev::LogDiscord { webhook_id, text } => self.log_discord(webhook_id, &text),
            Ev::Shutdown => {
                eq_log::info!("[world] Caught signal");
                self.run = false;
            }
        }
    }

    /// loop_fn: the 32 ms process timer, in the C++ order.
    pub async fn process(&mut self) {
        self.clients_process().await;
        self.guilds_process().await;
        self.shared_tasks_process().await;
        if self.parcel_prune_timer.check()
            && self.rules.b("Parcel:EnableParcelMerchants")
            && self.rules.b("Parcel:EnablePruning")
        {
            self.zones_send_booted(ops::ParcelPrune, &[]);
            self.db.purge_character_parcels(&self.rules).await;
        }
        if self.dz_process_timer.check() {
            self.dz_process().await;
        }
        if self.purge_instance_timer.check() {
            self.db.purge_expired_instances(&self.rules).await;
            self.db.purge_deleted_data_buckets().await;
            self.db.purge_timers().await;
        }
        if self.eqtime_timer.check()
            && let Some(t) = self.worldclock.at(eq_db_repos::now())
            && !self
                .db
                .save_time(t.minute, t.hour, t.day, t.month, t.year as u16)
                .await
        {
            eq_log::error!("[eqtime] Failed to save eqtime");
        }
        self.player_events_process().await;
        self.scheduler_process().await;
        self.zones_process();
        self.launchers_process();
        self.lfp_process();
        self.adventure_process().await;
        // (SharedTaskManager::Process is shared_tasks_process above, DynamicZoneManager::Process dz_process below)
        if self.interserver_timer.check() {
            self.db.ping().await;
        }
        // separate EQ::Timers in the C++ (loginserver status every 15 s)
        self.ls_process();
        if let Some(m) = &self.metrics {
            m.update(self);
        }
    }
}

// ---- IO tasks ----

/// ServertalkServer: accept, answer hellos, check the handshake key, pass identified messages on.
pub async fn servertalk_server(listener: TcpListener, key: Vec<u8>, ev: UnboundedSender<Ev>) {
    let mut next: ConnId = 1;
    loop {
        let Ok((s, peer)) = listener.accept().await else {
            // an error that stays (no file descriptor left) is not tried again without a pause
            eq_clock::real::sleep(std::time::Duration::from_millis(100)).await;
            continue;
        };
        let id = next;
        next += 1;
        tokio::spawn(servertalk_conn(id, s, peer, key.clone(), ev.clone()));
    }
}

async fn servertalk_conn(
    id: ConnId,
    s: TcpStream,
    peer: SocketAddr,
    key: Vec<u8>,
    ev: UnboundedSender<Ev>,
) {
    let _ = s.set_nodelay(true);
    let (mut rd, wr) = s.into_split();
    let (tx, writer) = spawn_writer(wr);
    let (kill_tx, mut kill_rx) = oneshot::channel();
    if ev
        .send(Ev::TcpOpen {
            id,
            peer,
            tx: tx.clone(),
            kill: kill_tx,
        })
        .is_err()
    {
        return;
    }
    let mut fr = FrameReader::default();
    let mut identified = false;
    let mut buf = vec![0u8; 65536];
    let mut killed = false;
    'conn: loop {
        let n = tokio::select! {
            _ = &mut kill_rx => {
                killed = true;
                break;
            }
            r = rd.read(&mut buf) => match r {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
        };
        let Ok(frames) = fr.push(&buf[..n]) else {
            eq_log::error!("[servertalk] oversized frame from {peer}, dropping the connection");
            break;
        };
        for (kind, p) in frames {
            match kind {
                CLIENT_HELLO => {
                    let _ = tx.send(server_hello());
                }
                CLIENT_HANDSHAKE | CLIENT_DOWNGRADE_HANDSHAKE => match check_handshake(&p, &key) {
                    Handshake::Accepted(ident) => {
                        // shortcut: a second handshake is ignored (the C++ only renames the
                        // connection's identifier; it stays registered under the first one)
                        if !identified {
                            identified = true;
                            let _ = ev.send(Ev::TcpIdent { id, ident });
                        }
                    }
                    Handshake::Malformed => {
                        eq_log::error!(
                            "[servertalk] Error parsing handshake from client, dropping connection."
                        );
                        break 'conn;
                    }
                    Handshake::BadCredentials => {
                        eq_log::error!(
                            "[servertalk] Got incoming connection with invalid credentials during handshake, dropping connection."
                        );
                        break 'conn;
                    }
                },
                MESSAGE if identified => {
                    if let Some((op, d)) = parse_message(&p) {
                        let _ = ev.send(Ev::TcpMsg {
                            id,
                            op,
                            data: d.to_vec(),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    if killed {
        // a Disconnect() right after a SendPacket (ShutdownAll before world exits) still delivers it
        eq_servertalk::close_writer(&tx, writer).await;
    } else {
        writer.abort();
    }
    let _ = ev.send(Ev::TcpClosed { id });
}

/// ServertalkClient("World", "") to a loginserver: connect, handshake, reconnect (100 ms, then longer
/// while the link keeps failing or keeps being dropped, see `Backoff`).
pub async fn ls_client(idx: usize, host: String, port: u16, ev: UnboundedSender<Ev>) {
    let mut logged = false;
    let mut backoff = eq_servertalk::Backoff::new();
    loop {
        let s = match TcpStream::connect((host.as_str(), port)).await {
            Ok(s) => s,
            Err(_) => {
                if !logged {
                    eq_log::error!(
                        "[login] Error connecting to {host}:{port}, attempting to reconnect..."
                    );
                    logged = true;
                }
                eq_clock::real::sleep(backoff.next(None)).await;
                continue;
            }
        };
        logged = false;
        let connected_at = eq_clock::real::now();
        let local_ip = s
            .local_addr()
            .map(|a| a.ip().to_string())
            .unwrap_or_default();
        let (mut rd, wr) = s.into_split();
        let (tx, writer) = spawn_writer(wr);
        let hs = handshake("World", "");
        let _ = tx.send(hs.clone());
        if ev
            .send(Ev::LsUp {
                idx,
                tx: tx.clone(),
                local_ip: local_ip.clone(),
            })
            .is_err()
        {
            return;
        }
        let mut fr = FrameReader::default();
        let mut buf = vec![0u8; 65536];
        loop {
            let n = match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let Ok(frames) = fr.push(&buf[..n]) else {
                break;
            };
            for (kind, p) in frames {
                match kind {
                    SERVER_HELLO => {
                        let _ = tx.send(hs.clone());
                        let _ = ev.send(Ev::LsUp {
                            idx,
                            tx: tx.clone(),
                            local_ip: local_ip.clone(),
                        });
                    }
                    MESSAGE => {
                        if let Some((op, d)) = parse_message(&p) {
                            let _ = ev.send(Ev::LsMsg {
                                idx,
                                op,
                                data: d.to_vec(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        writer.abort();
        eq_log::info!("[login] Connection lost to {host}:{port}, attempting to reconnect...");
        let _ = ev.send(Ev::LsDown { idx });
        eq_clock::real::sleep(backoff.next(Some(connected_at.elapsed()))).await;
    }
}

/// The main loop: IO events as they come, the 32 ms process tick, the 60 Hz stream tick.
pub async fn run(mut w: World, mut ev_rx: UnboundedReceiver<Ev>) -> World {
    let mut process = eq_clock::interval(Duration::from_millis(32));
    process.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stream = eq_clock::interval(Duration::from_micros(16_667));
    stream.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while w.run {
        tokio::select! {
            Some(ev) = ev_rx.recv() => Box::pin(w.on_event(ev)).await,
            _ = process.tick() => Box::pin(w.process()).await,
            _ = stream.tick() => w.net_tick(),
        }
        Box::pin(w.clients_pending()).await;
        w.net_pump();
    }
    eq_log::info!("[world] World main loop completed");
    eq_log::info!("[world] Shutting down zone connections (if any)");
    w.zones_kill_all();
    w
}

#[cfg(test)]
mod ls_backoff_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// live test 4: a stray second world and rust-world fought for the loginserver slot and rust-world
    /// reconnected about 2,100 times in a tight loop. A peer that drops every connection at once
    /// now sees waits of 100, 200, 400, 800 ms.
    #[tokio::test(flavor = "current_thread")]
    async fn the_loginserver_link_backs_off_when_it_is_dropped_at_once() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicU32::new(0));
        let a = accepts.clone();
        let acceptor = tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                a.fetch_add(1, Ordering::SeqCst);
                drop(s);
            }
        });
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let link = tokio::spawn(ls_client(0, "127.0.0.1".into(), port, tx));
        eq_clock::real::sleep(Duration::from_millis(1200)).await;
        link.abort();
        acceptor.abort();
        let n = accepts.load(Ordering::SeqCst);
        assert!((2..=5).contains(&n), "{n} connections in 1.2 s");
    }
}
