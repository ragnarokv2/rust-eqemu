//! Client (world/client.cpp): one RoF2 client from login to zone hand-off, and the UDP side
//! (EQStreamManager on port 9000 + EQStreamIdentifier, RoF2 only).
//!
//! Packets are handled as emu opcode + emu struct bytes; eq-rof2 translates to and from the wire.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use eq_rof2::{EmuOp, ops as op};

use eq_stream::{Connection, Status as NetStatus};
use tokio::net::UdpSocket;

use crate::charsel;
use crate::cle::Status;
use crate::ops;
use crate::pod::{cstr, read_padded, set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::text::{bytes, cpy, long2ip, lossy};
use crate::timer::Timer;
use crate::world::{Ev, World};

/// Datagrams waiting for the main loop. The C++ handles each one in the receive callback; here a
/// flood while the loop awaits the database is dropped once this many wait (bounded memory).
const UDP_QUEUE: usize = 4096;

/// The receive task: queues each datagram as an event unless `cap` are already waiting
/// (`queued` counts them; udp_in takes one off), dropping and counting the rest.
async fn udp_reader(
    sock: Arc<UdpSocket>,
    tx: tokio::sync::mpsc::UnboundedSender<Ev>,
    queued: Arc<AtomicUsize>,
    cap: usize,
) {
    let mut buf = vec![0u8; 65536];
    let mut dropped: u64 = 0;
    loop {
        let Ok((n, addr)) = sock.recv_from(&mut buf).await else {
            continue;
        };
        if queued.load(Ordering::Relaxed) >= cap {
            dropped += 1;
            if dropped.is_power_of_two() {
                eq_log::info!("[net] UDP queue full: {dropped} datagrams dropped so far");
            }
            continue;
        }
        queued.fetch_add(1, Ordering::Relaxed);
        let data = buf[..n].to_vec();
        if tx.send(Ev::Udp { addr, data }).is_err() {
            return;
        }
    }
}

/// character_create_allocations / combos and the level-1 skill caps (loaded at boot)
#[derive(Default)]
pub struct CharCreateData {
    pub allocations: Vec<RaceClassAllocation>,
    pub combos: Vec<RaceClassCombos>,
    pub skill_caps: crate::charcreate::SkillCaps,
}

pub struct Client {
    pub id: u64,
    pub addr: SocketAddr,
    /// GetIP(): inet_addr byte order
    pub ip: u32,
    pub port: u16,
    pub cle: Option<u32>,
    pub char_name: Vec<u8>,
    /// the new name OP_ApproveName granted, for one OP_CharacterCreate (the C++ keeps it in
    /// char_name, which entering the world also sets)
    approved_name: Vec<u8>,
    pub charid: u32,
    pub zone_id: u32,
    pub instance_id: u32,
    pub is_player_zoning: bool,
    pub zone_waiting_for_bootup: u32,
    pub enter_world_triggered: bool,
    pub seen_character_select: bool,
    pub start_in_tutorial: bool,
    pub autobootup_timeout: Timer,
    pub outbox: Vec<(EmuOp, Vec<u8>)>,
    /// eqs->Close()
    pub close: bool,
}

/// how many names OP_RandomNameGenerator tries against the name filter and the taken names
const RANDOM_NAME_TRIES: u32 = 100;

/// RoF2 OP_SendLoginInfo signature: sizeof(structs::LoginInfo_Struct)
const LOGIN_INFO_SIZE: usize = 464;
/// STREAM_IDENT_WAIT_MS
const IDENT_WAIT_MS: u32 = 30000;

/// Fixed vs C++ (any number of sessions): the sessions open at once. Each costs work at every tick
/// of the stream manager, and a session needs no login to be opened, so a flood of session requests
/// could slow the process for everyone. A request over the limit is not answered; the count of
/// those is logged at 1, 2, 4, 8, ... of them.
const MAX_SESSIONS: usize = 8192;
static SESSIONS_REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct Peer {
    conn: Connection,
    client: Option<u64>,
    /// still being identified (EQStreamIdentifier Record)
    ident: Option<Timer>,
}

/// EQStreamManager + EQStreamIdentifier: sessions by address, each bound to a Client once its
/// first packet matches the RoF2 signature.
pub struct Net {
    sock: Arc<UdpSocket>,
    peers: HashMap<SocketAddr, Peer>,
    /// the peers of each address
    per_address: HashMap<std::net::IpAddr, usize>,
    opts: eq_stream::Opts,
}

/// GetRemoteIP(): inet_addr of the peer (first octet in the low byte)
fn cpp_ip(a: &SocketAddr) -> u32 {
    match a {
        SocketAddr::V4(v) => u32::from_le_bytes(v.ip().octets()),
        SocketAddr::V6(_) => u32::MAX,
    }
}

impl World {
    pub fn client(&self, id: u64) -> Option<&Client> {
        self.clients.iter().find(|c| c.id == id)
    }
    pub fn client_mut(&mut self, id: u64) -> Option<&mut Client> {
        self.clients.iter_mut().find(|c| c.id == id)
    }
    pub fn client_cle(&self, id: u64) -> Option<&crate::cle::Cle> {
        self.client(id)
            .and_then(|c| c.cle)
            .and_then(|c| self.cle(c))
    }
    pub fn client_account_id(&self, id: u64) -> u32 {
        self.client_cle(id).map_or(0, |c| c.account_id)
    }
    pub fn client_admin(&self, id: u64) -> i16 {
        self.client_cle(id).map_or(0, |c| c.admin)
    }
    fn client_ls_id(&self, id: u64) -> u32 {
        self.client_cle(id).map_or(0, |c| c.ls_id)
    }
    fn client_ls_key(&self, id: u64) -> Vec<u8> {
        self.client_cle(id)
            .map_or(b"NOKEY".to_vec(), |c| c.key.clone())
    }

    pub fn queue(&mut self, id: u64, o: EmuOp, data: Vec<u8>) {
        if let Some(c) = self.client_mut(id) {
            c.outbox.push((o, data));
        }
    }

    fn close_client(&mut self, id: u64) {
        if let Some(c) = self.client_mut(id) {
            c.close = true;
        }
    }

    // ---- UDP ----

    /// EQStreamManager(9000): bind and start reading datagrams into the event loop
    pub async fn start_client_listener(&mut self, bind: &str, port: u16) {
        let sock = match UdpSocket::bind((bind, port)).await {
            Ok(s) => Arc::new(s),
            Err(e) => {
                eq_log::error!("[client] cannot bind UDP {port}: {e}");
                std::process::exit(1);
            }
        };
        self.attach_client_socket(sock);
    }

    /// The UDP side on an already bound socket (tests bind an ephemeral port)
    pub fn attach_client_socket(&mut self, sock: Arc<UdpSocket>) {
        let r = &self.rules;
        let opts = eq_stream::Opts {
            resend_delay_ms: r.i("Network:ResendDelayBaseMS") as f64,
            resend_delay_factor: r.r("Network:ResendDelayFactor") as f64,
            resend_delay_min: r.i("Network:ResendDelayMinMS").max(0) as u64,
            resend_delay_max: r.i("Network:ResendDelayMaxMS").max(0) as u64,
            outgoing_data_rate: r.r("Network:ClientDataRate") as f64,
            ..eq_stream::Opts::default()
        };
        tokio::spawn(udp_reader(
            sock.clone(),
            self.ev_tx.clone(),
            self.udp_queued.clone(),
            UDP_QUEUE,
        ));
        self.net = Some(Net {
            sock,
            peers: HashMap::new(),
            per_address: HashMap::new(),
            opts,
        });
    }

    pub fn udp_in(&mut self, addr: SocketAddr, data: &[u8]) {
        let q = &self.udp_queued;
        let _ = q.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        let Some(net) = self.net.as_mut() else { return };
        if data.len() < 2 {
            return;
        }
        let now = eq_clock::real::now();
        let share = self.cfg.max_sessions_per_address;
        if let Some(p) = net.peers.get_mut(&addr) {
            p.conn.process_packet(data, now);
        } else if data[0] == 0 && data[1] == eq_stream::OP_SESSION_REQUEST {
            let held = net.per_address.get(&addr.ip()).copied().unwrap_or(0);
            let loopback = addr.ip().to_canonical().is_loopback();
            if net.peers.len() >= MAX_SESSIONS || (!loopback && held >= share) {
                let n = SESSIONS_REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    eq_log::info!(
                        "[net] too many sessions are open, {held} of {}: {n} session requests refused so far",
                        addr.ip()
                    );
                }
                return;
            }
            let Some(mut conn) = Connection::new_server(data, rand::random(), now, net.opts) else {
                return;
            };
            conn.process_packet(data, now);
            eq_log::info!(
                "[client] New [EverQuest Client] connection from IP [{}:{}]",
                addr.ip(),
                addr.port()
            );
            *net.per_address.entry(addr.ip()).or_default() += 1;
            net.peers.insert(
                addr,
                Peer {
                    conn,
                    client: None,
                    ident: Some(Timer::new(IDENT_WAIT_MS)),
                },
            );
        } else if data[1] != eq_stream::OP_OUT_OF_SESSION {
            let _ = net.sock.try_send_to(&eq_stream::out_of_session(), addr);
        }
    }

    /// The client's packets are handled when its datagram arrives, not at the next 32 ms process tick: a
    /// zoning client asks world twice in a row and waits for each answer.
    pub(crate) async fn client_datagram(&mut self, addr: SocketAddr) {
        let Some(p) = self.net.as_ref().and_then(|n| n.peers.get(&addr)) else {
            return;
        };
        if p.conn.incoming.is_empty() {
            return;
        }
        if p.ident.is_some() {
            self.identify_streams().await;
        }
        let Some(id) = self
            .net
            .as_ref()
            .and_then(|n| n.peers.get(&addr))
            .and_then(|p| p.client)
        else {
            return;
        };
        if !Box::pin(self.client_process(id)).await {
            self.client_remove(id).await;
        }
    }

    /// the stream manager tick (60 Hz)
    pub fn net_tick(&mut self) {
        let Some(net) = self.net.as_mut() else { return };
        let now = eq_clock::real::now();
        net.peers.retain(|_, p| p.conn.tick(now));
        net.per_address.clear();
        for a in net.peers.keys() {
            *net.per_address.entry(a.ip()).or_default() += 1;
        }
        for (a, p) in net.peers.iter_mut() {
            for d in p.conn.outgoing.drain(..) {
                let _ = net.sock.try_send_to(&d, *a);
            }
        }
    }

    /// EQStreamIdentifier::Process: match the first packet against the RoF2 signature
    async fn identify_streams(&mut self) {
        let Some(net) = self.net.as_mut() else { return };
        let wire = eq_rof2::opcodes().emu_to_eq(op::OP_SendLoginInfo);
        let mut found = vec![];
        let mut done = vec![];
        for (a, p) in net.peers.iter_mut() {
            let Some(t) = p.ident.as_mut() else { continue };
            if t.check_no_reset() {
                eq_log::error!("[client] Unable to identify stream from [{a}] before timeout");
                p.conn.close(eq_clock::real::now());
                done.push(*a);
                continue;
            }
            if p.conn.status != NetStatus::Connected {
                done.push(*a);
                continue;
            }
            let Some(first) = p.conn.incoming.front() else {
                continue;
            };
            let opcode = if first.len() >= 2 {
                u16::from_le_bytes([first[0], first[1]])
            } else {
                first.first().copied().unwrap_or(0) as u16
            };
            let len = first.len().saturating_sub(2);
            if opcode == wire && (len == LOGIN_INFO_SIZE || len == 0) {
                found.push(*a);
            } else {
                // MatchFailed for the only patch: the C++ releases the stream (it then times out)
                eq_log::error!("[client] Unable to identify stream from [{a}], no match found");
                p.conn.close(eq_clock::real::now());
                done.push(*a);
            }
        }
        for a in done.iter().chain(found.iter()) {
            if let Some(p) = self.net.as_mut().and_then(|n| n.peers.get_mut(a)) {
                p.ident = None;
            }
        }
        for a in found {
            let ip = cpp_ip(&a);
            if self.rules.b("World:UseBannedIPsTable") {
                if self.db.check_banned_ip(&long2ip(ip)).await {
                    eq_log::error!(
                        "[client] Connection from [{}] failed banned IPs check. Closing connection",
                        long2ip(ip)
                    );
                    if let Some(p) = self.net.as_mut().and_then(|n| n.peers.get_mut(&a)) {
                        p.conn.close(eq_clock::real::now());
                    }
                    continue;
                }
            } else {
                eq_log::info!(
                    "[client] New connection from [{}]:[{}], processing connection",
                    a.ip(),
                    a.port()
                );
            }
            let id = self.next_client_id;
            self.next_client_id += 1;
            let t = Timer::disabled(self.rules.i("World:ZoneAutobootTimeoutMS") as u32);
            self.clients.insert(
                0,
                Client {
                    id,
                    addr: a,
                    ip,
                    port: a.port(),
                    cle: None,
                    char_name: vec![],
                    approved_name: vec![],
                    charid: 0,
                    zone_id: 0,
                    instance_id: 0,
                    is_player_zoning: false,
                    zone_waiting_for_bootup: 0,
                    enter_world_triggered: false,
                    seen_character_select: false,
                    start_in_tutorial: false,
                    autobootup_timeout: t,
                    outbox: vec![],
                    close: false,
                },
            );
            self.numclients += 1;
            if let Some(p) = self.net.as_mut().and_then(|n| n.peers.get_mut(&a)) {
                p.client = Some(id);
            }
        }
    }

    /// Move every client's queued packets onto its stream (through eq-rof2), close what asked to.
    pub fn net_pump(&mut self) {
        let Some(net) = self.net.as_mut() else { return };
        let now = eq_clock::real::now();
        let ctx = eq_rof2::Context {
            now: eq_db_repos::now(),
            items: None,
            ..Default::default()
        };
        for c in self.clients.iter_mut() {
            let Some(p) = net.peers.get_mut(&c.addr) else {
                c.outbox.clear();
                continue;
            };
            let answered = !c.outbox.is_empty();
            for (o, data) in c.outbox.drain(..) {
                match eq_rof2::encode(&ctx, o, &data) {
                    Ok(pk) => {
                        for k in pk {
                            let mut app = k.wire.to_le_bytes().to_vec();
                            app.extend(k.data);
                            p.conn.queue_packet(&app, now);
                        }
                    }
                    Err(e) => eq_log::error!("[client] encode {o:?} failed: {e}"),
                }
            }
            // not held for the next stream tick
            if answered {
                p.conn.flush_held(now);
            }
            if c.close {
                p.conn.close(now);
            }
        }
        for (a, p) in net.peers.iter_mut() {
            for d in p.conn.outgoing.drain(..) {
                let _ = net.sock.try_send_to(&d, *a);
            }
        }
    }

    fn pop_packet(&mut self, id: u64) -> Option<(EmuOp, Vec<u8>)> {
        let addr = self.client(id)?.addr;
        let p = self.net.as_mut()?.peers.get_mut(&addr)?;
        let app = p.conn.incoming.pop_front()?;
        if app.len() < 2 {
            // the C++ reads a 2-byte opcode from it regardless (past the end)
            return Some((EmuOp(0), vec![]));
        }
        let wire = u16::from_le_bytes([app[0], app[1]]);
        Some(eq_rof2::decode(wire, &app[2..]).unwrap_or((EmuOp(0), vec![])))
    }

    fn client_established(&self, id: u64) -> bool {
        let Some(c) = self.client(id) else {
            return false;
        };
        self.net
            .as_ref()
            .and_then(|n| n.peers.get(&c.addr))
            .is_some_and(|p| p.conn.status == NetStatus::Connected)
    }

    // ---- ClientList::Process ----

    pub async fn clients_process(&mut self) {
        self.identify_streams().await;
        if self.stale_timer.check() {
            self.cl_check_stale();
        }
        if self.poll_cache_timer.check() {
            self.rebuild_zone_server_caches();
        }
        let ids: Vec<u64> = self.clients.iter().map(|c| c.id).collect();
        for id in ids {
            if !Box::pin(self.client_process(id)).await {
                self.client_remove(id).await;
            }
        }
    }

    /// ~Client
    pub(crate) async fn client_remove(&mut self, id: u64) {
        if self.client(id).is_none() {
            return;
        }
        let h = self.hooks.clone();
        h.client_dropped(self, id).await;
        let Some(i) = self.clients.iter().position(|c| c.id == id) else {
            return;
        };
        let c = self.clients.remove(i);
        eq_log::info!(
            "[client] Removing client from [{}]:[{}]",
            long2ip(c.ip),
            c.port
        );
        if self.run
            && c.zone_id == 0
            && let Some(cle) = c.cle
        {
            self.cle_set_online(cle, Status::Offline);
        }
        self.numclients = self.numclients.saturating_sub(1);
        if let Some(p) = self.net.as_mut().and_then(|n| n.peers.get_mut(&c.addr)) {
            p.conn.close(eq_clock::real::now());
            p.client = None;
        }
    }

    /// Client::Process
    async fn client_process(&mut self, id: u64) -> bool {
        let timed_out = self
            .client_mut(id)
            .is_some_and(|c| c.autobootup_timeout.check());
        if timed_out {
            eq_log::error!("[client] Zone bootup timer expired, bootup failed or too slow");
            self.tell_client_zone_unavailable(id).await;
        }
        if let Some(cle) = self.client(id).and_then(|c| c.cle)
            && let Some(c) = self.cle_mut(cle)
        {
            c.stale = 0;
        }
        let mut ret = true;
        while ret {
            if self.client(id).is_some_and(|c| c.close) {
                break;
            }
            let Some((o, data)) = self.pop_packet(id) else {
                break;
            };
            ret = Box::pin(self.client_handle_packet(id, o, data)).await;
        }
        if !self.client_established(id) || self.client(id).is_some_and(|c| c.close) {
            if self.cfg.update_stats {
                let mut p: ServerLSPlayerLeftWorld_Struct = zeroed();
                set_cstr(&mut p.key, &self.client_ls_key(id));
                p.lsaccount_id = self.client_ls_id(id);
                self.ls_send_all(ops::LSPlayerLeftWorld, &to_vec(&p));
            }
            eq_log::info!("[client] Client disconnected (not active in process)");
            return false;
        }
        ret
    }

    /// Client::HandlePacket
    pub(crate) async fn client_handle_packet(&mut self, id: u64, o: EmuOp, d: Vec<u8>) -> bool {
        if !self.client_established(id) {
            eq_log::info!("[client] Client disconnected (net inactive on send)");
            return false;
        }
        let account = self.client_account_id(id);
        if self.rules.b("World:GMAccountIPList")
            && self.client_admin(id) as i32 >= self.rules.i("World:MinGMAntiHackStatus")
        {
            let ip = long2ip(self.client(id).map_or(0, |c| c.ip));
            if !self.db.check_gm_ip(&ip, account).await {
                eq_log::info!(
                    "[client] GM Account not permited from source address [{ip}] and accountid [{account}]"
                );
                self.close_client(id);
            }
        }
        if account == 0 && o != op::OP_SendLoginInfo {
            eq_log::info!("[client] Expecting OP_SendLoginInfo, got [{o:?}]");
            return false;
        }
        if o == op::OP_AckPacket {
            return true;
        }
        let h = self.hooks.clone();
        if let Some(keep) = h.client_packet(self, id, o, &d).await {
            return keep;
        }
        match o {
            op::OP_World_Client_CRC1 | op::OP_World_Client_CRC2 | op::OP_World_Client_CRC3 => {
                if let Some(c) = self.client_mut(id) {
                    c.start_in_tutorial = false;
                }
                self.handle_checksum(id, o, &d).await
            }
            op::OP_SendLoginInfo => self.handle_login_info(id, &d).await,
            op::OP_ApproveName => self.handle_name_approval(id, &d).await,
            op::OP_RandomNameGenerator => self.handle_random_name(id, d).await,
            op::OP_CharacterCreateRequest => {
                let p = self.char_create_request_payload();
                self.queue(id, op::OP_CharacterCreateRequest, p);
                true
            }
            op::OP_CharacterCreate => self.handle_char_create(id, &d).await,
            op::OP_EnterWorld => self.handle_enter_world(id, &d).await,
            op::OP_DeleteCharacter => {
                let name = lossy(crate::text::cstr_at(&d));
                if self.db.account_id_by_char(&name).await == account {
                    eq_log::info!("[client] Delete character: [{name}]");
                    // one that failed changed nothing: the list shows the character still there
                    if self
                        .db
                        .delete_character(&name, &self.rules, self.hooks.extra_character_tables())
                        .await
                    {
                        let h = self.hooks.clone();
                        h.after_delete(self, id, &name).await;
                    }
                    self.send_char_info(id).await;
                }
                true
            }
            op::OP_WorldComplete => {
                self.close_client(id);
                true
            }
            op::OP_WorldLogout => {
                self.close_client(id);
                if let Some(c) = self.client(id).and_then(|c| c.cle) {
                    self.cle_set_online(c, Status::Offline);
                }
                false
            }
            // RoF+ echo the zone change back
            op::OP_ZoneChange => {
                self.queue(id, op::OP_ZoneChange, d);
                true
            }
            // "Essentially we are just 'eating' these packets, indicating they are handled."
            op::OP_LoginUnknown1
            | op::OP_LoginUnknown2
            | op::OP_CrashDump
            | op::OP_WearChange
            | op::OP_LoginComplete
            | op::OP_ApproveWorld
            | op::OP_WorldClientReady => true,
            _ => {
                eq_log::log!(General, Netcode, "Received unknown EQApplicationPacket");
                true
            }
        }
    }

    async fn handle_checksum(&mut self, id: u64, o: EmuOp, d: &[u8]) -> bool {
        let cs: Checksum_Struct = read_padded(d);
        let sum = cs.checksum;
        let acct = self.client_account_id(id);
        let h = self.hooks.clone();
        h.client_checksum(self, acct, o, sum).await;
        let field = match o {
            op::OP_World_Client_CRC1 => "crc_eqgame",
            op::OP_World_Client_CRC2 => "crc_skillcaps",
            _ => "crc_basedata",
        };
        if !self.rules.b("World:EnableChecksumVerification") {
            return true;
        }
        self.db.set_account_crc(acct, field, sum).await;
        let ok = match self.variable(field) {
            Some(v) => eq_db_repos::cparse::strtoull(v.as_bytes()) == sum,
            None => true,
        };
        ok || self.client_admin(id) as i32
            >= self.rules.i("GM:MinStatusToBypassCheckSumVerification")
    }

    /// HandleSendLoginInfoPacket
    async fn handle_login_info(&mut self, id: u64, d: &[u8]) -> bool {
        if d.len() != size::<LoginInfo>() {
            return false;
        }
        let r: LoginInfo = read_padded(d);
        let raw: Vec<u8> = r.login_info.iter().map(|&c| c as u8).collect();
        let name = cpy(&raw, 18);
        let password = cpy(raw.get(name.len() + 1..).unwrap_or(&[]), 15);
        if password.len() <= 1 {
            eq_log::info!("[client] Login without a password");
            return false;
        }
        let zoning = r.zoning == 1;
        if let Some(c) = self.client_mut(id) {
            c.is_player_zoning = zoning;
        }
        let ls_id = eq_db_repos::ext::to_int(&lossy(&name)) as u32;
        if ls_id == 0 {
            eq_log::info!(
                "[client] Receiving login info packet from client | account_id is 0 - disconnecting"
            );
            return false;
        }
        let Some(cle) = self.cl_check_auth(ls_id, &password).await else {
            eq_log::info!("[client] Bad/Expired session key [{}]", lossy(&name));
            return false;
        };
        if let Some(c) = self.client_mut(id) {
            c.cle = Some(cle);
        }
        if !zoning {
            let first = self.cle(cle).is_some_and(|c| c.online == Status::Never);
            self.cle_set_online(cle, Status::CharSelect);
            let h = self.hooks.clone();
            h.client_connected(self, id).await;
            let c = self.cle(cle);
            eq_log::info!(
                "[client] Account ({}) Logging ({}) to character select :: LSID [{}]",
                lossy(&c.map_or(vec![], |c| c.account_name.clone())),
                if first { "in" } else { "out" },
                c.map_or(0, |c| c.ls_id)
            );
        } else {
            self.cle_set_online(cle, Status::Online);
        }
        if self.cfg.update_stats {
            let mut p: ServerLSPlayerJoinWorld_Struct = zeroed();
            set_cstr(&mut p.key, &self.client_ls_key(id));
            p.lsaccount_id = self.client_ls_id(id);
            self.ls_send_all(ops::LSPlayerJoinWorld, &to_vec(&p));
        }
        if !zoning {
            let g = self.guilds.make_guild_list();
            self.queue(id, op::OP_GuildsList, g);
        }
        self.send_log_server(id);
        self.queue(id, op::OP_ApproveWorld, charsel::approve_world());
        self.send_enter_world(id).await;
        // OP_PostEnterWorld: allocated with 1 byte, sent with size 0
        self.queue(id, op::OP_PostEnterWorld, vec![]);
        if !zoning {
            let mut skip = false;
            let supported = self.rules.s("World:SupportedClients").to_string();
            if !supported.is_empty() && !supported.split(',').any(|c| c == "RoF2") {
                self.queue(
                    id,
                    op::OP_SendCharInfo,
                    charsel::unsupported_client(&format!(
                        "Client Not In Supported List [{supported}]"
                    )),
                );
                skip = true;
            }
            let key = self.rules.s("World:CustomFilesKey").to_string();
            if !skip
                && !key.is_empty()
                && (self.client_admin(id) as i32) < self.rules.i("World:CustomFilesAdminLevel")
            {
                let client_key = lossy(crate::text::cstr_at(&r.unknown064));
                if client_key != key {
                    let url = self.rules.s("World:CustomFilesUrl").to_string();
                    self.queue(
                        id,
                        op::OP_SendCharInfo,
                        charsel::unsupported_client(&format!("Missing Files [{url}]")),
                    );
                    skip = true;
                }
            }
            if !skip {
                self.send_expansion_info(id);
                self.send_char_info(id).await;
                let ip = long2ip(self.client(id).map_or(0, |c| c.ip));
                let acct = self.client_account_id(id);
                self.db.login_ip(acct, &ip).await;
            }
        }
        let ip = self.client(id).map_or(0, |c| c.ip);
        if let Some(c) = self.cle_mut(cle) {
            c.ip = ip;
        }
        true
    }

    fn send_log_server(&mut self, id: u64) {
        let admin = self.client_admin(id);
        let fv = match self.rules.i("World:FVNoDropFlag") {
            0 => false,
            1 => true,
            2 => admin as i32 >= self.rules.i("Character:MinStatusForNoDropExemptions"),
            n => {
                eq_log::error!("[client] Invalid value {n} set for FVNoDropFlag");
                false
            }
        };
        let p = charsel::log_server(
            &self.cfg.short_name,
            self.rules.b("Mail:EnableMailSystem"),
            self.rules.b("Chat:EnableVoiceMacros"),
            self.rules.i("World:PVPSettings"),
            self.rules.b("World:IsGMPetitionWindowEnabled"),
            fv,
        );
        self.queue(id, op::OP_LogServer, p);
    }

    /// SendEnterWorld: the character to log straight in with (zoning or auto login)
    async fn send_enter_world(&mut self, id: u64) {
        let acct = self.client_account_id(id);
        let zoning = self.client(id).is_some_and(|c| c.is_player_zoning);
        let mut live = String::new();
        if zoning {
            live = self.db.live_char(acct).await;
            if self.db.account_id_by_char(&live).await != acct {
                self.close_client(id);
                return;
            }
            eq_log::info!("[client] Zoning with live_name [{live}] account_id [{acct}]");
        }
        if !zoning && self.rules.b("World:EnableAutoLogin") {
            live = self.db.auto_login_char(acct).await;
        }
        let mut b = bytes(&live);
        b.push(0);
        self.queue(id, op::OP_EnterWorld, b);
    }

    fn send_expansion_info(&mut self, id: u64) {
        let mut e: ExpansionInfo_Struct = zeroed();
        e.Expansions = expansions_mask(&self.rules);
        self.queue(id, op::OP_ExpansionInfo, to_vec(&e));
    }
}

/// `Client::SendExpansionInfo`'s mask: the character select setting, else the client's own (RoF2), else the
/// server's
fn expansions_mask(rules: &crate::rules::Rules) -> u32 {
    let cs = rules.i("World:CharacterSelectExpansionSettings");
    if cs != -1 {
        cs as u32
    } else if rules.b("World:UseClientBasedExpansionSettings") {
        // EQ::expansions::ConvertClientVersionToExpansionsMask(RoF2): RoF2::constants::EXPANSIONS_MASK = maskRoF
        0x0007_FFFF
    } else {
        rules.i("World:ExpansionSettings") as u32
    }
}

impl World {
    /// Client::SendCharInfo
    pub async fn send_char_info(&mut self, id: u64) {
        if let Some(cle) = self.client(id).and_then(|c| c.cle) {
            self.cle_set_online(cle, Status::CharSelect);
        }
        // RoF and later
        let mut mc: MaxCharacters_Struct = zeroed();
        mc.max_chars = charsel::CHARACTER_CREATION_LIMIT as u32;
        self.queue(id, op::OP_SendMaxCharacters, to_vec(&mc));
        self.queue(id, op::OP_SendMembership, charsel::membership());
        self.queue(
            id,
            op::OP_SendMembershipDetails,
            charsel::membership_details(),
        );
        let Some(c) = self.client_mut(id) else { return };
        c.seen_character_select = true;
        let acct = self.client_account_id(id);
        let stock = self.db.characters_for_account(acct).await;
        let h = self.hooks.clone();
        let chars = h.char_select_characters(self, id, acct, stock).await;
        for (o, d) in h.before_char_info(self, id).await {
            self.queue(id, o, d);
        }
        let p = self.char_select_info(&chars).await;
        self.queue(id, op::OP_SendCharInfo, p);
    }

    /// HandleNameApprovalPacket
    async fn handle_name_approval(&mut self, id: u64, d: &[u8]) -> bool {
        let acct = self.client_account_id(id);
        if acct == 0 {
            return false;
        }
        let n: NameApproval_Struct = read_padded(d);
        let name = cpy(&cstr(&n.name), 64);
        if let Some(c) = self.client_mut(id) {
            c.char_name = name.clone();
            c.approved_name.clear();
        }
        let length = cstr(&n.name).len();
        if !crate::charcreate::is_player_race(n.race_id) {
            eq_log::error!("[client] Invalid Race ID.");
            return false;
        }
        if !(1..=16).contains(&{ n.class_id }) {
            eq_log::error!("[client] Invalid Class ID.");
            return false;
        }
        let s = lossy(&name);
        let mut ok = (4..=15).contains(&length)
            && !name.first().is_some_and(|c| c.is_ascii_lowercase())
            && !name.contains(&b' ')
            && self
                .db
                .check_name_filter(&s, |c| self.hooks.name_char_ok(c))
                .await
            && !name.iter().skip(1).any(|c| c.is_ascii_uppercase());
        if ok {
            ok = self.db.reserve_name(acct, &s, &self.rules).await;
        }
        self.queue(id, op::OP_ApproveName, vec![ok as u8]);
        if let Some(c) = self.client_mut(id) {
            if ok {
                c.approved_name = name;
            } else {
                c.char_name.clear();
            }
        }
        true
    }

    /// HandleGenerateRandomNamePacket: a free, filter-clean name written into the request
    async fn handle_random_name(&mut self, id: u64, mut d: Vec<u8>) -> bool {
        use rand::Rng;
        let cons = b"bcdfghjklmnpqrstvwxyz";
        let vows = b"aeou";
        let all = b"aeiou";
        let end: [&[u8]; 15] = [
            b"a", b"e", b"i", b"o", b"u", b"os", b"as", b"us", b"is", b"y", b"an", b"en", b"in",
            b"on", b"un",
        ];
        let mut tries = 0;
        let name = loop {
            tries += 1;
            let n = {
                let mut r = rand::rng();
                let mut n: Vec<u8> = vec![];
                if r.random_range(0..=1) == 0 {
                    n.push(vows[r.random_range(0..vows.len())]);
                    n.push(cons[r.random_range(0..cons.len())]);
                } else {
                    n.push(cons[r.random_range(0..cons.len())]);
                    n.push(all[r.random_range(0..all.len())]);
                }
                n[0] = n[0].to_ascii_uppercase();
                // `len < lenDist(gen) - 1` draws a new length on every test (kept)
                while (n.len() as i32) < r.random_range(5..=10) - 1 {
                    if n.len().is_multiple_of(2) {
                        n.push(cons[r.random_range(0..cons.len())]);
                    } else {
                        n.push(all[r.random_range(0..all.len())]);
                    }
                }
                for &c in end[r.random_range(0..end.len())] {
                    if n.len() < 10 {
                        n.push(c);
                    }
                }
                n
            };
            let s = lossy(&n);
            if self
                .db
                .check_name_filter(&s, |c| self.hooks.name_char_ok(c))
                .await
                && self
                    .db
                    .rows(&format!(
                        "SELECT `name` FROM `{}` WHERE `name` = '{}'",
                        self.db.t("character_data"),
                        s
                    ))
                    .await
                    .is_empty()
            {
                break n;
            }
            if self.db.pool.is_none() {
                break n;
            }
            // Fixed vs C++ (it tries for ever): a name_filter row that matches every name, such as
            // an empty one, kept this loop and with it the whole of world from ever going on.
            if tries >= RANDOM_NAME_TRIES {
                eq_log::error!(
                    "[client] No random name passed the name filter in {tries} tries: check name_filter for a row that matches every name"
                );
                break n;
            }
        };
        // NameGeneration_Struct: name[64] first; the C++ writes into the client's packet
        if d.len() < 64 {
            d.resize(64, 0);
        }
        d[..64].fill(0);
        d[..name.len()].copy_from_slice(&name);
        self.queue(id, op::OP_RandomNameGenerator, d);
        true
    }

    /// HandleCharacterCreatePacket
    async fn handle_char_create(&mut self, id: u64, d: &[u8]) -> bool {
        if self.client_account_id(id) == 0 {
            eq_log::error!("[client] Account ID not set; unable to create character");
            return false;
        }
        if d.len() != size::<CharCreate_Struct>() {
            eq_log::info!(
                "[client] Wrong size on OP_CharacterCreate. Got: [{}], Expected: [{}]",
                d.len(),
                size::<CharCreate_Struct>()
            );
            return true;
        }
        let cc: CharCreate_Struct = read_padded(d);
        // Fixed vs C++ (the name approved earlier stayed on the connection and nothing looked at
        // whose row it names: after a failed create freed the name and another account took it, a
        // second OP_CharacterCreate replaced or deleted that account's character). The approved
        // name is used once, and only while its reserved row is this account's.
        let name = lossy(
            &self
                .client_mut(id)
                .map_or(vec![], |c| std::mem::take(&mut c.approved_name)),
        );
        if name.is_empty() || self.db.account_id_by_char(&name).await != self.client_account_id(id)
        {
            eq_log::error!("[client] OP_CharacterCreate without a name reserved by the account");
            self.queue(id, op::OP_ApproveName, vec![0]);
            return true;
        }
        if !self.op_char_create(id, &name, cc).await {
            if self
                .db
                .delete_character(&name, &self.rules, self.hooks.extra_character_tables())
                .await
            {
                let h = self.hooks.clone();
                h.after_delete(self, id, &name).await;
            }
            self.queue(id, op::OP_ApproveName, vec![0]);
        } else {
            self.send_char_info(id).await;
        }
        true
    }

    /// HandleEnterWorldPacket
    async fn handle_enter_world(&mut self, id: u64, d: &[u8]) -> bool {
        let acct = self.client_account_id(id);
        if acct == 0 {
            eq_log::info!("[client] Enter world with no logged in account.");
            self.close_client(id);
            return true;
        }
        if self.client_admin(id) < 0 {
            eq_log::info!("[client] Account [{acct}] is banned or suspended.");
            self.close_client(id);
            return true;
        }
        if (self.rules.b("World:EnableIPExemptions") || self.rules.i("World:MaxClientsPerIP") > 0)
            && self
                .client(id)
                .is_some_and(|c| self.hooks.enter_world_ip_check(c.zone_id))
        {
            let ip = self.client(id).map_or(0, |c| c.ip);
            self.cl_check_ip_limits(ip).await;
        }
        let ew: EnterWorld_Struct = read_padded(d);
        let name = cpy(&cstr(&ew.name), 64);
        if let Some(c) = self.client_mut(id) {
            c.char_name = name.clone();
            // a name approved before is not created from within the world
            c.approved_name.clear();
        }
        let sname = lossy(&name);
        let Some(e) = self.db.character_by_name(&sname).await else {
            eq_log::error!("[client] Could not get CharInfo for [{sname}]");
            self.close_client(id);
            return true;
        };
        // Fixed vs C++ (which looks at the name alone): a soft deleted character keeps its row under another
        // name, and is not played again, or past the limit of characters, by asking for that name
        // (a live row's NULL reads as -1)
        if e.deleted_at > 0 {
            eq_log::info!("[client] Enter world refused: [{sname}] is a deleted character");
            self.close_client(id);
            return true;
        }
        // WorldContentService::FindZone: logs the remap; the instance id below stays the character's (as C++)
        let (want_zone, want_instance) = (e.zone_id, self.client(id).map_or(0, |c| c.instance_id));
        self.log_static_instance_remap(&sname, want_zone, want_instance)
            .await;
        if e.account_id as u32 != acct {
            eq_log::info!(
                "[client] Account [{acct}] does not own the character named [{sname}] from account [{}]",
                e.account_id
            );
            self.close_client(id);
            return true;
        }
        let (charid, mut zone_id, mut instance_id) = (e.id, e.zone_id, e.zone_instance);
        // back in the game, whatever a zone last said (camped to character select): an expedition it joins
        // next can give it the lead (upstream adds a member as Online). A link-dead mark stays until the zone-in
        if self.dz_away.get(&charid) == Some(&crate::dz_process::OFFLINE) {
            self.dz_away.remove(&charid);
        }
        let zoning = self.client(id).is_some_and(|c| c.is_player_zoning);
        if !zoning {
            let roster = self
                .db
                .account_roster(acct, charsel::CHARACTER_CREATION_LIMIT)
                .await;
            let me = roster.iter().find(|r| r.0.eq_ignore_ascii_case(&sname));
            if ew.return_home != 0 && ew.tutorial == 0 {
                let now = eq_db_repos::now() as i32;
                let home = self.rules.b("World:EnableReturnHomeButton")
                    && me.is_some_and(|r| {
                        now.wrapping_sub(r.2) >= self.rules.i("World:MinOfflineTimeToReturnHome")
                    });
                if home {
                    zone_id = self.db.move_character_to_bind(charid, 4).await;
                } else {
                    eq_log::info!("[client] [{sname}] is trying to go home before they're able.");
                    self.record_possible_hack(
                        id,
                        charid,
                        "[MQGoHome] player tried to go home before they were able",
                    )
                    .await;
                    self.close_client(id);
                    return true;
                }
            }
            let tut = self.client(id).is_some_and(|c| c.start_in_tutorial);
            if self.rules.b("World:EnableTutorialButton") && (ew.tutorial != 0 || tut) {
                if me.is_some_and(|r| r.1 <= self.rules.i("World:MaxLevelForTutorial")) {
                    zone_id = self.rules.i("World:TutorialZoneID") as u32;
                    self.db.move_character_to_zone(charid, zone_id).await;
                } else {
                    eq_log::info!(
                        "[client] [{sname}] is trying to go to the Tutorial but they are not allowed."
                    );
                    self.record_possible_hack(
                        id,
                        charid,
                        "[MQTutorial] player tried to enter the tutorial without having tutorial enabled for this character",
                    )
                    .await;
                    self.close_client(id);
                    return true;
                }
            }
        }
        if zone_id == 0 || self.zone_name(zone_id).is_none() {
            // the C++ moves the character in the database but keeps zone_id (kept)
            let arena = self.zone_id_by_name(b"arena");
            self.db.move_character_to_zone(charid, arena).await;
            eq_log::info!("[client] Zone [{zone_id}] not found, moving [{sname}] to Arena.");
        }
        if instance_id != 0
            && (!self.db.verify_instance_alive(instance_id, charid).await
                || !self.db.verify_zone_instance(zone_id, instance_id).await)
        {
            zone_id = self
                .db
                .move_character_to_instance_safe_return(charid, zone_id, instance_id)
                .await;
            instance_id = 0;
        }
        if let Some(c) = self.client_mut(id) {
            c.charid = charid;
            c.zone_id = zone_id;
            c.instance_id = instance_id;
        }
        let group = if zoning {
            crate::hooks::FreshLoginGroup {
                delete_rows: false,
                send_leader_hint: true,
            }
        } else {
            let g = self.hooks.fresh_login_group(self, charid, &sname);
            if g.delete_rows {
                self.db.delete_group_id_rows(charid, &sname).await;
            }
            self.db.set_login_flags(charid, 1).await;
            g
        };
        if group.send_leader_hint
            && let Some(leader) = self.db.group_leader_for_login(&sname).await
        {
            let mut gj: GroupJoin_Struct = zeroed();
            gj.action = 8;
            set_cstr(&mut gj.yourname, &name);
            set_cstr(&mut gj.membername, &bytes(&leader));
            self.queue(id, op::OP_GroupUpdate, to_vec(&gj));
        }
        let mut motd = self.rules.s("World:MOTD").to_string();
        if motd.is_empty() {
            motd = self.variable("MOTD").unwrap_or_default();
        }
        let mut m = bytes(&motd);
        m.push(0);
        self.queue(id, op::OP_MOTD, m);
        let mail_key: i32 = rand::Rng::random_range(&mut rand::rng(), 1..=i32::MAX);
        let ip = self.client(id).map_or(0, |c| c.ip);
        self.db
            .set_mail_key(
                charid,
                ip,
                mail_key,
                self.rules.b("Chat:EnableMailKeyIPVerification"),
            )
            .await;
        if self.ucs_available {
            // ucsRoF2Combined = 'G' for both; a local client gets the LocalAddress when it is set
            let local = self.client_cle(id).is_some_and(|c| c.is_local);
            let ucs_addr = if local && !self.cfg.local_address.is_empty() {
                self.cfg.local_address.clone()
            } else {
                self.cfg.ucs_host.clone()
            };
            let b = format!(
                "{},{},{}.{},G{:08X}",
                ucs_addr, self.cfg.ucs_port, self.cfg.short_name, sname, mail_key as u32
            );
            let mut p = bytes(&b);
            p.push(0);
            self.queue(id, op::OP_SetChatServer, p.clone());
            self.queue(id, op::OP_SetChatServer2, p);
        }
        self.client_enter_world(id, true).await;
        true
    }

    async fn record_possible_hack(&mut self, id: u64, charid: u32, message: &str) {
        // PlayerEventLogs::IsEventEnabled(POSSIBLE_HACK = 20): player_event_log_settings
        let on = self
            .db
            .rows(&format!(
                "SELECT event_enabled FROM {} WHERE id = 20",
                self.db.t("player_event_log_settings")
            ))
            .await
            .first()
            .is_some_and(|r| eq_db_repos::Cells(r).i32(0, 0) != 0);
        if !on {
            return;
        }
        let data = serde_json::json!({ "message": message }).to_string();
        let acct = self.client_account_id(id);
        self.db
            .exec(&format!(
                "INSERT INTO {} (account_id, character_id, event_type_id, event_type_name, event_data, created_at) VALUES ({}, {}, 20, 'Possible Hack', '{}', FROM_UNIXTIME({}))",
                self.db.t("player_event_logs"),
                acct,
                charid,
                eq_db_repos::escape(&data),
                eq_db_repos::now()
            ))
            .await;
    }

    /// Client::EnterWorld(TryBootup)
    pub async fn client_enter_world(&mut self, id: u64, try_bootup: bool) {
        let Some(c) = self.client(id) else { return };
        let (zone_id, instance_id, charid) = (c.zone_id, c.instance_id, c.charid);
        if zone_id == 0 {
            return;
        }
        let zs = if instance_id > 0 {
            if !self.db.verify_instance_alive(instance_id, charid).await
                || !self.db.verify_zone_instance(zone_id, instance_id).await
            {
                if let Some(c) = self.client_mut(id) {
                    c.instance_id = 0;
                }
                // the C++ passes the already-zeroed instance id (kept)
                self.db
                    .move_character_to_instance_safe_return(charid, zone_id, 0)
                    .await;
                self.tell_client_zone_unavailable(id).await;
                return;
            }
            self.find_zone_by_instance_id(instance_id)
        } else {
            self.find_zone_by_zone_id(zone_id)
        };
        let zname = lossy(&self.zone_name_or_unknown(zone_id));
        let Some(zs) = zs else {
            if try_bootup {
                eq_log::info!(
                    "[client] Attempting autobootup of [{zname}] [{zone_id}] [{instance_id}]"
                );
                if let Some(c) = self.client_mut(id) {
                    c.autobootup_timeout.restart();
                }
                let w = self.zones_trigger_bootup(zone_id, instance_id);
                if let Some(c) = self.client_mut(id) {
                    c.zone_waiting_for_bootup = w;
                }
                if w == 0 {
                    eq_log::info!("[client] No zoneserver available to boot up");
                    self.tell_client_zone_unavailable(id).await;
                }
            } else {
                eq_log::info!("[client] Requested zone [{zname}] is not running");
                self.tell_client_zone_unavailable(id).await;
            }
            return;
        };
        // (guard) a zone that is shutting down takes nobody: wait until it has let go
        if self.zone(zs).is_some_and(|z| z.ending != 0) {
            if let Some(c) = self.client_mut(id) {
                c.zone_waiting_for_bootup = zs;
                c.autobootup_timeout.restart();
            }
            return;
        }
        if self.client(id).is_some_and(|c| !c.enter_world_triggered) {
            let ls = self.client_ls_id(id);
            self.zones_drop_client(ls, zs);
            self.zone_incoming_client(zs, id);
            if let Some(c) = self.client_mut(id) {
                c.enter_world_triggered = true;
            }
        }
        if let Some(c) = self.client_mut(id) {
            c.zone_waiting_for_bootup = 0;
        }
        if self.client_admin(id) < 80 && self.is_zone_locked(zone_id as u16) {
            eq_log::error!("[client] Enter world failed. Zone is locked");
            self.tell_client_zone_unavailable(id).await;
            return;
        }
        let Some(cle) = self.client(id).and_then(|c| c.cle) else {
            self.tell_client_zone_unavailable(id).await;
            return;
        };
        let name = self.client(id).map_or(vec![], |c| c.char_name.clone());
        self.cle_take_over_character(cle, charid);
        if let Some(c) = self.cle_mut(cle) {
            c.char_id = charid;
            c.name = cpy(&name, 64);
        }
        let acct = self.client_account_id(id);
        self.db.update_live_char(&lossy(&name), acct).await;
        let seen = self.client(id).is_some_and(|c| c.seen_character_select);
        eq_log::info!(
            "[client] ({}) [{}] [{zname}] (Zone ID [{zone_id}]: Instance ID: [{instance_id}])",
            lossy(&name),
            if seen {
                "Zoning from character select"
            } else {
                "Zoning to"
            }
        );
        if seen {
            // (guard, the C++ waits for ever) a zone that never answers: the client gets zone unavailable
            if let Some(c) = self.client_mut(id) {
                c.autobootup_timeout.restart();
            }
            let w = WorldToZone_Struct {
                account_id: acct,
                response: 0,
            };
            self.zone_send(zs, ops::AcceptWorldEntrance, &to_vec(&w));
        } else {
            self.client_clearance(id, 1);
        }
    }

    /// ZoneServer::IncomingClient
    fn zone_incoming_client(&mut self, zs: u32, id: u64) {
        let Some(c) = self.client(id) else { return };
        let cle = self.client_cle(id);
        let Some(z) = self.zone(zs) else { return };
        let mut s: ServerZoneIncomingClient_Struct = zeroed();
        s.zoneid = z.zone_id;
        s.instanceid = z.instance_id as u16;
        s.wid = c.cle.unwrap_or(0);
        s.ip = c.ip;
        s.accid = cle.map_or(0, |c| c.account_id);
        s.admin = cle.map_or(0, |c| c.admin);
        s.charid = c.charid;
        s.lsid = cle.map_or(0, |c| c.ls_id);
        s.tellsoff = cle.map_or(0, |c| c.tells_off);
        set_cstr(&mut s.charname, &c.char_name);
        set_cstr(
            &mut s.lskey,
            &cle.map_or(b"NOKEY".to_vec(), |c| c.key.clone()),
        );
        let b = to_vec(&s);
        if let Some(z) = self.zone_mut(zs) {
            z.is_booting_up = true;
        }
        self.zone_send(zs, ops::ZoneIncClient, &b);
    }

    /// Client::Clearance: the zone accepted (or refused) the character; tell the client where to go
    pub fn client_clearance(&mut self, id: u64, response: i8) {
        let Some(c) = self.client(id) else { return };
        let (zone_id, instance_id) = (c.zone_id, c.instance_id);
        let zs = if instance_id > 0 {
            self.find_zone_by_instance_id(instance_id)
        } else {
            self.find_zone_by_zone_id(zone_id)
        };
        let Some(zs) = zs.filter(|_| response != -1 && response != 0) else {
            if zs.is_none() {
                eq_log::error!("[client] Unable to find zoneserver in Client::Clearance!!");
            } else {
                eq_log::error!("[client] Invalid response [{response}] in Client::Clearance");
            }
            self.clients_pending_unavail.push(id);
            return;
        };
        if zone_id == 0 || self.zone_name(zone_id).is_none() {
            eq_log::info!("[client] zonename is nullptr in Client::Clearance!!");
            self.clients_pending_unavail.push(id);
            return;
        }
        let Some(z) = self.zone(zs) else { return };
        let local = self.client_cle(id).is_some_and(|c| c.is_local);
        let addr = if local {
            if !z.client_local_address.is_empty() {
                lossy(&z.client_local_address)
            } else {
                let mut a = self.conn_ip(z.conn);
                if a.is_empty() || a == "127.0.0.1" {
                    a = self.cfg.local_address.clone();
                }
                a
            }
        } else if !z.client_address.is_empty() {
            lossy(&z.client_address)
        } else {
            self.cfg.world_address.clone()
        };
        let mut zsi: ZoneServerInfo_Struct = zeroed();
        set_cstr(&mut zsi.ip, &bytes(&addr));
        zsi.port = z.client_port;
        // ZoneName(zone_id), as the C++ logs it: the zone process's own name is still "UNKNOWN"
        // while it boots an instance
        eq_log::info!(
            "[client] Sending client to zone [{}] ([{zone_id}]:[{instance_id}]) at [{addr}]:[{}]",
            lossy(&self.zone_name_or_unknown(zone_id)),
            { zsi.port }
        );
        self.queue(id, op::OP_ZoneServerInfo, to_vec(&zsi));
        if let Some(c) = self.client_mut(id) {
            c.autobootup_timeout.disable();
        }
        if let Some(cle) = self.client(id).and_then(|c| c.cle) {
            self.cle_set_online(cle, Status::Zoning);
        }
    }

    /// TellClientZoneUnavailable
    pub async fn tell_client_zone_unavailable(&mut self, id: u64) {
        let zone = self.client(id).map_or(0, |c| c.zone_id);
        let mut ua: ZoneUnavail_Struct = zeroed();
        if let Some(n) = self.zone_name(zone) {
            set_cstr(&mut ua.zonename, n);
        }
        self.queue(id, op::OP_ZoneUnavail, to_vec(&ua));
        if let Some(c) = self.client_mut(id) {
            c.zone_id = 0;
            c.zone_waiting_for_bootup = 0;
            c.enter_world_triggered = false;
            c.autobootup_timeout.disable();
        }
        self.send_char_info(id).await;
    }

    /// ClientList::ZoneBootup: clients waiting for this zone enter, others waiting on it give up
    /// (run from the main loop right after, because both need the database)
    pub fn clients_zone_bootup(&mut self, zs: u32) {
        let Some(z) = self.zone(zs) else { return };
        let (zid, inst) = (z.zone_id, z.instance_id);
        let ids: Vec<(u64, bool, u32)> = self
            .clients
            .iter()
            .filter(|c| c.zone_waiting_for_bootup != 0)
            .map(|c| {
                (
                    c.id,
                    c.zone_id == zid && c.instance_id == inst,
                    c.zone_waiting_for_bootup,
                )
            })
            .collect();
        for (id, ready, waiting) in ids {
            if ready {
                self.clients_pending_enter.push(id);
            } else if waiting == zs {
                self.clients_pending_unavail.push(id);
            }
        }
    }

    /// The deferred EnterWorld(false) / TellClientZoneUnavailable calls
    pub async fn clients_pending(&mut self) {
        for id in std::mem::take(&mut self.clients_pending_enter) {
            // may boot: a client held for an ending zone finds it gone
            self.client_enter_world(id, true).await;
        }
        for id in std::mem::take(&mut self.clients_pending_unavail) {
            self.tell_client_zone_unavailable(id).await;
        }
    }

    pub fn find_client_by_account_id(&self, account_id: u32) -> Option<u64> {
        self.clients
            .iter()
            .find(|c| c.cle.and_then(|x| self.cle(x)).map_or(0, |x| x.account_id) == account_id)
            .map(|c| c.id)
    }

    /// ClientList::GetCLEIP: the per-IP limits (MaxClientsPerIP, exemptions)
    pub async fn cl_check_ip_limits(&mut self, ip: u32) {
        let exempt = self.rules.i("World:ExemptMaxClientsStatus");
        let max = self.rules.i("World:MaxClientsPerIP");
        let add_status = self.rules.i("World:AddMaxClientsStatus");
        let add_max = self.rules.i("World:AddMaxClientsPerIP");
        let disconnect_all = self.rules.b("World:IPLimitDisconnectAll");
        let exemptions = self.rules.b("World:EnableIPExemptions");
        let by_status = self.rules.b("World:MaxClientsSetByStatus");
        let ip_s = long2ip(ip);
        let mut count = 0;
        let ids: Vec<u32> = self.cles.iter().map(|c| c.id).collect();
        for cid in ids {
            let Some(c) = self.cle(cid) else { continue };
            let exempt_zone = match self.hooks.ip_exempt(self, c) {
                Some(x) => x,
                None => {
                    c.zone != 0
                        && self
                            .rules
                            .s("World:IPExemptionZones")
                            .split(',')
                            .any(|z| eq_db_repos::ext::to_uint(z) == c.zone)
                }
            };
            if exempt_zone {
                continue;
            }
            if c.ip != ip || !((c.admin as i32) < exempt || exempt < 0) {
                continue;
            }
            count += 1;
            let admin = c.admin as i32;
            let over = if exemptions {
                let ex = self.ip_exemption(&ip_s, max).await;
                ex > 0 && self.hooks.ip_over_limit(count, ex, true)
            } else if max > 0 && self.hooks.ip_over_limit(count, max, false) {
                if by_status {
                    count > admin
                } else if admin < add_status || add_status < 0 {
                    true
                } else {
                    add_max > 0 && self.hooks.ip_over_limit(count, add_max, false)
                }
            } else {
                false
            };
            if over {
                if disconnect_all {
                    self.disconnect_by_ip(ip);
                    return;
                }
                self.cle_set_online(cid, Status::Offline);
                self.cle_remove(cid);
            }
        }
    }

    /// GetIPExemption: the row's amount, else MaxClientsPerIP
    async fn ip_exemption(&self, ip: &str, max: i32) -> i32 {
        self.db
            .rows(&format!(
                "SELECT exemption_amount FROM {} WHERE `exemption_ip` = '{}'",
                self.db.t("ip_exemptions"),
                eq_db_repos::escape(ip)
            ))
            .await
            .first()
            .map_or(max, |r| eq_db_repos::Cells(r).i32(0, 0))
    }

    /// DisconnectByIP: kick the characters on it, drop their entries
    fn disconnect_by_ip(&mut self, ip: u32) {
        let ids: Vec<u32> = self
            .cles
            .iter()
            .filter(|c| c.ip == ip)
            .map(|c| c.id)
            .collect();
        for cid in ids {
            if let Some(name) = self.cle(cid).map(|c| c.name.clone())
                && !name.is_empty()
            {
                let mut k: ServerKickPlayer_Struct = zeroed();
                set_cstr(&mut k.adminname, b"SessionLimit");
                set_cstr(&mut k.name, &name);
                k.adminrank = 255;
                self.zones_send_all(ops::KickPlayer, &to_vec(&k));
            }
            self.cle_set_online(cid, Status::Offline);
            self.cle_remove(cid);
        }
    }
}

#[cfg(test)]
impl World {
    /// A client with an established session for the tests (after `attach_client_socket`): on port
    /// `40000 + n` of 127.0.0.1, logged in to `account`, or not logged in yet with account 0.
    pub(crate) fn add_test_client(&mut self, n: u16, account: u32) -> u64 {
        let addr: SocketAddr = ([127, 0, 0, 1], 40000 + n).into();
        let mut req = vec![0u8; 14];
        req[1] = eq_stream::OP_SESSION_REQUEST;
        req[10..14].copy_from_slice(&512u32.to_be_bytes());
        let id = self.next_client_id;
        self.next_client_id += 1;
        let net = self.net.as_mut().expect("attach_client_socket first");
        let conn =
            Connection::new_server(&req, 1, eq_clock::real::now(), net.opts).expect("a request");
        net.peers.insert(
            addr,
            Peer {
                conn,
                client: Some(id),
                ident: None,
            },
        );
        let cle = (account != 0).then(|| {
            let cle_id = 9000 + u32::from(n);
            self.cles.retain(|c| c.id != cle_id);
            let mut c = crate::cle::Cle::blank(cle_id);
            c.account_id = account;
            c.ls_id = account;
            c.account_name = format!("fuzz{account}").into_bytes();
            c.online = Status::CharSelect;
            self.cles.push(c);
            cle_id
        });
        let t = Timer::disabled(self.rules.i("World:ZoneAutobootTimeoutMS") as u32);
        self.clients.insert(
            0,
            Client {
                id,
                addr,
                ip: cpp_ip(&addr),
                port: addr.port(),
                cle,
                char_name: vec![],
                approved_name: vec![],
                charid: 0,
                zone_id: 0,
                instance_id: 0,
                is_player_zoning: false,
                zone_waiting_for_bootup: 0,
                enter_world_triggered: false,
                seen_character_select: false,
                start_in_tutorial: false,
                autobootup_timeout: t,
                outbox: vec![],
                close: false,
            },
        );
        self.numclients += 1;
        id
    }
}

#[cfg(test)]
mod udp_queue_tests {
    use super::*;

    /// A client's packet is handled when its datagram is, not at the next process tick.
    #[tokio::test]
    async fn a_clients_packet_is_handled_when_its_datagram_arrives() {
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let rules = crate::rules::Rules::default();
        let mut w = World::new(cfg, rules, crate::db::Db::offline(), tx);
        w.attach_client_socket(Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()));
        // not logged in: any packet but the login info ends it
        let id = w.add_test_client(1, 0);
        let addr: SocketAddr = ([127, 0, 0, 1], 40001).into();
        let p = w.net.as_mut().unwrap().peers.get_mut(&addr).unwrap();
        assert_eq!(p.conn.status, NetStatus::Connected);
        let wire = eq_rof2::opcodes().emu_to_eq(op::OP_EnterWorld);
        p.conn.incoming.push_back(wire.to_le_bytes().to_vec());
        let data = vec![0, eq_stream::OP_KEEPALIVE];
        w.on_event(Ev::Udp { addr, data }).await;
        assert!(w.client(id).is_none());
    }

    #[tokio::test]
    async fn udp_flood_is_dropped_when_the_queue_is_full() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let to = sock.local_addr().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        tokio::spawn(udp_reader(sock, tx, queued.clone(), 2));
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for i in 0..10u8 {
            peer.send_to(&[0, i], to).await.unwrap();
        }
        eq_clock::real::sleep(std::time::Duration::from_millis(200)).await;
        let mut got = vec![];
        while let Ok(Ev::Udp { data, .. }) = rx.try_recv() {
            got.push(data);
        }
        assert_eq!(got, vec![vec![0, 0], vec![0, 1]]);
        assert_eq!(queued.load(Ordering::Relaxed), 2);
    }
}

#[cfg(test)]
mod tests {
    /// The RoF2 client's own expansions are maskRoF (0x7FFFF), when the rules ask for the client's.
    #[test]
    fn the_client_based_expansion_mask_is_mask_rof() {
        let mut r = crate::rules::Rules::default();
        r.set("World:CharacterSelectExpansionSettings", "-1", false);
        r.set("World:UseClientBasedExpansionSettings", "true", false);
        assert_eq!(super::expansions_mask(&r), 0x7FFFF);
        r.set("World:CharacterSelectExpansionSettings", "5", false);
        assert_eq!(super::expansions_mask(&r), 5);
    }
}

#[cfg(test)]
mod enter_world_tests {
    use super::*;

    /// A zone reported the character offline or link-dead and nothing cleared it (it logged off inside an
    /// expedition that then ended): entering the world does.
    #[test]
    fn entering_the_world_clears_what_a_zone_last_said_of_the_character() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eprintln!("EQEMU_SERVER_DIR not set, skipping the enter world test");
            return;
        };
        crate::run_big_stack(async move {
            use mysql_async::prelude::Queryable;
            let Ok(opts) =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
            else {
                return;
            };
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the enter world test");
            };
            let prefix = format!("zz_rustworld_ew{}_", std::process::id());
            let table = format!("{prefix}character_data");
            for q in [
                format!("DROP TABLE IF EXISTS {table}"),
                format!("CREATE TABLE {table} LIKE character_data"),
                // IGNORE: the columns left out take their type's default
                format!(
                    "INSERT IGNORE INTO {table} (id, account_id, name) VALUES (100, 1, 'Alice')"
                ),
            ] {
                c.query_drop(q).await.unwrap();
            }
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k"},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
            let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
            w.attach_client_socket(sock);
            let id = w.add_test_client(1, 1);
            w.dz_away.extend([(100, 2), (200, 4)]);
            let mut d = vec![0u8; size::<EnterWorld_Struct>()];
            d[..5].copy_from_slice(b"Alice");
            w.client_handle_packet(id, op::OP_EnterWorld, d).await;
            c.query_drop(format!("DROP TABLE IF EXISTS {table}"))
                .await
                .unwrap();
            drop(c);
            pool.disconnect().await.ok();
            assert_eq!(w.dz_away.into_iter().collect::<Vec<_>>(), [(200, 4)]);
        });
    }
}

#[cfg(test)]
mod ip_limit_tests {
    use super::*;

    /// ClientList::GetCLEIP (clientlist.cpp:95-210): three logins from one address, and how many stay
    /// under each World: rule.
    #[tokio::test]
    async fn the_per_address_limits_follow_their_rules() {
        // (World: rules, account status, zone, logins left)
        type Case<'a> = (&'a [(&'a str, &'a str)], i16, u32, usize);
        let cases: &[Case] = &[
            (&[], 0, 0, 3),
            (&[("World:MaxClientsPerIP", "2")], 0, 0, 2),
            // a status at or over ExemptMaxClientsStatus is not counted
            (
                &[
                    ("World:MaxClientsPerIP", "1"),
                    ("World:ExemptMaxClientsStatus", "0"),
                ],
                0,
                0,
                3,
            ),
            (
                &[
                    ("World:MaxClientsPerIP", "1"),
                    ("World:IPExemptionZones", "4,5"),
                ],
                0,
                5,
                3,
            ),
            (
                &[
                    ("World:MaxClientsPerIP", "1"),
                    ("World:MaxClientsSetByStatus", "true"),
                ],
                2,
                0,
                2,
            ),
            (
                &[
                    ("World:MaxClientsPerIP", "1"),
                    ("World:AddMaxClientsStatus", "5"),
                    ("World:AddMaxClientsPerIP", "2"),
                ],
                10,
                0,
                2,
            ),
            (
                &[
                    ("World:MaxClientsPerIP", "2"),
                    ("World:IPLimitDisconnectAll", "true"),
                ],
                0,
                0,
                0,
            ),
        ];
        for &(rules, admin, zone, left) in cases {
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k"},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::offline();
            let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            for (name, value) in rules {
                w.rules.set(name, value, false);
            }
            for id in 1..=3 {
                let mut c = crate::cle::Cle::blank(id);
                (c.ip, c.admin, c.zone) = (7, admin, zone);
                w.cles.push(c);
            }
            w.cl_check_ip_limits(7).await;
            assert_eq!(w.cles.len(), left, "{rules:?}");
        }
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    /// One address holds at most its share of the sessions; loopback has no share.
    #[tokio::test]
    async fn an_address_has_its_share_of_the_sessions() {
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"max_sessions_per_address":"2"}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut w = World::new(cfg, Default::default(), crate::db::Db::offline(), tx);
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        w.attach_client_socket(Arc::new(sock));
        let mut req = vec![0u8; 14];
        req[1] = eq_stream::OP_SESSION_REQUEST;
        req[10..14].copy_from_slice(&512u32.to_be_bytes());
        for port in 1..=5 {
            w.udp_in(([10, 0, 0, 1], port).into(), &req);
            w.udp_in(([127, 0, 0, 1], port).into(), &req);
        }
        w.udp_in(([10, 0, 0, 2], 1).into(), &req);
        assert_eq!(w.net.as_ref().unwrap().peers.len(), 2 + 5 + 1);
    }
}
