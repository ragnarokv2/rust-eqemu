//! The client UDP side: EQ::Net::EQStreamManager (one eq-stream Connection per peer),
//! EQStreamIdentifier (common/eq_stream_ident.cpp, with the RoF2 signatures of
//! common/patches/rof2.cpp Register) and EQStreamProxy (RoF2 translation through eq-rof2).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use eq_rof2::{EmuOp, OpcodeMap, ops};
use eq_stream::{Connection, Opts, Status};
use tokio::net::UdpSocket;

use crate::log;
use crate::timer::Timer;

/// STREAM_IDENT_WAIT_MS
const STREAM_IDENT_WAIT_MS: u32 = 30000;

/// Not an emu opcode: an outbox entry with this number carries a packet with an opcode bypass
/// (`EQApplicationPacket::SetOpcodeBypass`, which only a script's `Packet` sets), laid out by
/// [`wire_packet`].
pub const OP_WIRE: EmuOp = EmuOp(u16::MAX);

/// The data of an [`OP_WIRE`] entry: the opcode for the wire, the emu opcode, the body.
pub fn wire_packet(bypass: u16, op: EmuOp, body: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(4 + body.len());
    d.extend_from_slice(&bypass.to_le_bytes());
    d.extend_from_slice(&op.0.to_le_bytes());
    d.extend_from_slice(body);
    d
}
/// sizeof(RoF2::structs::LoginInfo_Struct) (rof2_structs.h: ends at 488)
const ROF2_LOGIN_INFO_SIZE: usize = 488;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ident {
    /// waiting for the first packet (EQStreamIdentifier::Record, expires after 30 s)
    Waiting,
    /// RoF2_zone or RoF2_world matched; the stream belongs to a Client
    Identified,
    /// no patch matched or it closed first: released, waiting for the stream to go away
    Released,
}

pub struct Peer {
    pub conn: Connection,
    pub ident: Ident,
    expire: Timer,
    /// GetRemoteIP(): the IPv4 octets as a little-endian u32 (in_addr.s_addr)
    pub ip: u32,
    pub port: u16,
}

/// One translated packet from a client: (emu opcode, emu struct bytes, wire opcode).
pub type AppIn = (EmuOp, Vec<u8>, u16);

pub struct Net {
    pub sock: Arc<UdpSocket>,
    pub peers: HashMap<SocketAddr, Peer>,
    pub opts: Opts,
    pub ops: OpcodeMap,
    /// streams identified since the last pop (EQStreamIdentifier::PopIdentified)
    pub identified: Vec<SocketAddr>,
    /// wire opcodes of the opcode file that no emu opcode is mapped to, already logged
    unmapped_seen: std::collections::HashSet<u16>,
    /// counts the packets sent per opcode (None = metrics off)
    pub metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
    /// the opcode and body of the packet being queued, kept for the next one
    app: Vec<u8>,
}

pub fn cpp_ip(a: &SocketAddr) -> u32 {
    match a {
        std::net::SocketAddr::V4(v) => u32::from_le_bytes(v.ip().octets()),
        std::net::SocketAddr::V6(_) => u32::MAX,
    }
}

/// Fixed vs C++ (any number of sessions): the sessions open at once. Each costs work at every tick
/// of the stream manager, and a session needs no login to be opened, so a flood of session requests
/// could slow the process for everyone. A request over the limit is not answered; the count of
/// those is logged at 1, 2, 4, 8, ... of them.
pub const MAX_SESSIONS: usize = 4096;
static SESSIONS_REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Net {
    pub fn new(sock: UdpSocket, opts: Opts, ops: OpcodeMap) -> Net {
        Net {
            sock: Arc::new(sock),
            peers: HashMap::new(),
            opts,
            ops,
            identified: vec![],
            unmapped_seen: Default::default(),
            metrics: None,
            app: Vec::new(),
        }
    }

    /// A datagram from the socket (DaybreakConnectionManager::ProcessPacket).
    pub fn on_udp(&mut self, addr: SocketAddr, data: &[u8]) {
        if data.len() < 2 {
            return;
        }
        let now = eq_clock::real::now();
        if let Some(p) = self.peers.get_mut(&addr) {
            p.conn.process_packet(data, now);
        } else if data[0] == 0 && data[1] == eq_stream::OP_SESSION_REQUEST {
            if self.peers.len() >= MAX_SESSIONS {
                let n = SESSIONS_REFUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if n.is_power_of_two() {
                    log!(
                        Warning,
                        "{MAX_SESSIONS} sessions are open: {n} session requests refused so far"
                    );
                }
                return;
            }
            let Some(mut conn) = Connection::new_server(data, rand::random(), now, self.opts)
            else {
                return;
            };
            conn.process_packet(data, now);
            log!(
                Info,
                "New connection from address [{}] port [{}]",
                addr.ip(),
                addr.port()
            );
            self.peers.insert(
                addr,
                Peer {
                    conn,
                    ident: Ident::Waiting,
                    expire: Timer::new(STREAM_IDENT_WAIT_MS),
                    ip: cpp_ip(&addr),
                    port: addr.port(),
                },
            );
        } else if data[1] != eq_stream::OP_OUT_OF_SESSION {
            let _ = self.sock.try_send_to(&eq_stream::out_of_session(), addr);
        }
    }

    /// Stream ticks (resends, keepalives, timeouts); dead streams are dropped. Returns them so
    /// the caller can tell their clients.
    pub fn tick(&mut self) -> Vec<SocketAddr> {
        let now = eq_clock::real::now();
        let mut gone = vec![];
        self.peers.retain(|a, p| {
            let keep = p.conn.tick(now);
            if !keep {
                gone.push(*a);
            }
            keep
        });
        self.flush();
        gone
    }

    /// Puts what the stream of `addr` has to send on the wire; `held` sends the packets waiting to be
    /// combined at the next stream tick too.
    pub fn send_now(&mut self, addr: &SocketAddr, held: bool) {
        let Some(p) = self.peers.get_mut(addr) else {
            return;
        };
        if held {
            p.conn.flush_held(eq_clock::real::now());
        }
        for d in p.conn.outgoing.drain(..) {
            let _ = self.sock.try_send_to(&d, *addr);
        }
    }

    /// A stream not identified yet (EQStreamIdentifier still holds it).
    pub fn waiting(&self, addr: &SocketAddr) -> bool {
        self.peers
            .get(addr)
            .is_some_and(|p| p.ident == Ident::Waiting)
    }

    /// Whether an application packet waits to be popped from the stream of `addr`.
    pub fn has_input(&self, addr: &SocketAddr) -> bool {
        self.peers
            .get(addr)
            .is_some_and(|p| !p.conn.incoming.is_empty())
    }

    /// Whether the next packet of the stream of `addr` is an `op`.
    pub fn next_is(&self, addr: &SocketAddr, op: EmuOp) -> bool {
        let wire = self.ops.emu_to_eq(op).to_le_bytes();
        self.peers
            .get(addr)
            .and_then(|p| p.conn.incoming.front())
            .is_some_and(|a| a.starts_with(&wire))
    }

    /// Whether `f` takes the next packet of the stream of `addr`, decoded; it stays in the queue.
    pub fn next_where(&self, addr: &SocketAddr, f: impl Fn(EmuOp, &[u8]) -> bool) -> bool {
        let Some([a, b, body @ ..]) = self
            .peers
            .get(addr)
            .and_then(|p| p.conn.incoming.front())
            .map(|app| &app[..])
        else {
            return false;
        };
        let op = self.ops.eq_to_emu(u16::from_le_bytes([*a, *b]));
        eq_rof2::decode_emu(op, body).is_ok_and(|(op, d)| f(op, &d))
    }

    /// The decoded body of an `op` waiting in the stream of `addr`; it stays in the queue.
    pub fn queued(&self, addr: &SocketAddr, op: EmuOp) -> Option<Vec<u8>> {
        let wire = self.ops.emu_to_eq(op).to_le_bytes();
        let p = self.peers.get(addr)?;
        // shortcut: the first 64 only, so a flood costs no scan of its whole backlog at every datagram;
        // a request behind them waits for the tick
        let app = p
            .conn
            .incoming
            .iter()
            .take(64)
            .find(|a| a.starts_with(&wire))?;
        eq_rof2::decode_emu(op, &app[2..]).ok().map(|(_, d)| d)
    }

    /// The largest `Connection::backlog` over the peers.
    pub fn backlog_max(&self) -> usize {
        self.peers
            .values()
            .map(|p| p.conn.backlog())
            .max()
            .unwrap_or(0)
    }

    pub fn flush(&mut self) {
        for (addr, p) in self.peers.iter_mut() {
            for d in p.conn.outgoing.drain(..) {
                let _ = self.sock.try_send_to(&d, *addr);
            }
        }
    }

    /// EQStreamIdentifier::Process: match the first packet against the RoF2 signatures.
    pub fn identify(&mut self) {
        let want = Signatures::of(&self.ops);
        for (addr, p) in self.peers.iter_mut() {
            if p.ident != Ident::Waiting {
                continue;
            }
            if p.expire.check_reset(false) {
                log!(
                    Netcode,
                    "[StreamIdentify] Unable to identify stream from [{}:{}] before timeout",
                    addr.ip(),
                    addr.port()
                );
                p.conn.close(eq_clock::real::now());
                p.ident = Ident::Released;
                continue;
            }
            match_signature(&want, *addr, p, &mut self.identified);
        }
    }

    /// `identify` for the stream of `addr` alone, between ticks (the timeout is the tick's).
    pub fn identify_one(&mut self, addr: &SocketAddr) {
        let want = Signatures::of(&self.ops);
        if let Some(p) = self.peers.get_mut(addr)
            && p.ident == Ident::Waiting
        {
            match_signature(&want, *addr, p, &mut self.identified);
        }
    }

    /// EQStreamProxy::PopPacket: the next client packet, decoded to its emu form. A packet the
    /// RoF2 decoder rejects comes out as OP_Unknown (the C++ invalidates it), with its raw bytes.
    pub fn pop(&mut self, addr: &SocketAddr) -> Option<AppIn> {
        let p = self.peers.get_mut(addr)?;
        loop {
            let app = p.conn.incoming.pop_front()?;
            if app.len() < 2 {
                continue;
            }
            let wire = u16::from_le_bytes([app[0], app[1]]);
            let body = &app[2..];
            let emu = self.ops.eq_to_emu(wire);
            if emu == ops::OP_Unknown && self.unmapped_seen.insert(wire) {
                // a client opcode the patch file does not name: upstream drops it too
                log!(
                    Info,
                    "Client sent the unmapped wire opcode 0x{wire:04x} ({} bytes)",
                    app.len() - 2
                );
            }
            return Some(match eq_rof2::decode_emu(emu, body) {
                Ok((op, d)) => (op, d, wire),
                Err(e) => {
                    log!(Netcode, "RoF2 decode of [{}] failed: {e}", emu.name());
                    (ops::OP_Unknown, body.to_vec(), wire)
                }
            });
        }
    }

    /// EQStreamProxy::QueuePacket: translate an emu packet and queue the result reliably.
    /// `items` resolves the item instances the item packets point at.
    pub fn send(
        &mut self,
        addr: &SocketAddr,
        op: EmuOp,
        data: &[u8],
        items: Option<&dyn eq_rof2::ItemResolver>,
        extra_aa: &[eq_rof2::structs::emu::AA_Array],
    ) {
        let Some(p) = self.peers.get_mut(addr) else {
            return;
        };
        if matches!(p.conn.status, Status::Disconnecting | Status::Disconnected) {
            return;
        }
        // EQStream::QueuePacket: a packet with an opcode bypass goes through the patch's encoder
        // for its emu opcode like any other and then leaves with the bypass as its opcode. The
        // encoders of upstream that reuse the packet they were given keep the bypass and the few
        // that build a new one lose it; here every packet the encoder returns under the same emu
        // opcode keeps it.
        let (op, data, bypass) = match (op == OP_WIRE, data) {
            (false, _) => (op, data, 0),
            (true, [b0, b1, o0, o1, body @ ..]) => (
                EmuOp(u16::from_le_bytes([*o0, *o1])),
                body,
                u16::from_le_bytes([*b0, *b1]),
            ),
            (true, _) => return,
        };
        if let Some(m) = &self.metrics {
            m.opcode_out(op.name());
        }
        let ctx = eq_rof2::Context {
            now: crate::unix_now(),
            items,
            extra_aa,
        };
        let out = match eq_rof2::encode(&ctx, op, data) {
            Ok(v) => v,
            Err(e) => {
                log!(Netcode, "RoF2 encode of [{}] dropped: {e}", op.name());
                return;
            }
        };
        let now = eq_clock::real::now();
        for pk in out {
            let wire = if bypass != 0 && pk.emu == op {
                bypass
            } else {
                self.ops.emu_to_eq(pk.emu)
            };
            if wire == 0 {
                // no opcode in patch_RoF2.conf: the C++ sends opcode 0, which the client ignores
                log!(Netcode, "No RoF2 opcode for [{}]; sent as 0", pk.emu.name());
            }
            self.app.clear();
            self.app.extend_from_slice(&wire.to_le_bytes());
            self.app.extend_from_slice(&pk.data);
            p.conn.queue_packet(&self.app, now);
        }
    }

    pub fn close(&mut self, addr: &SocketAddr) {
        if let Some(p) = self.peers.get_mut(addr) {
            p.conn.close(eq_clock::real::now());
        }
    }

    /// CheckState(ESTABLISHED)
    pub fn established(&self, addr: &SocketAddr) -> bool {
        self.peers
            .get(addr)
            .is_some_and(|p| p.conn.status == Status::Connected)
    }
}

/// The wire opcodes (and the entry's size) a stream is identified by.
struct Signatures {
    ack: u16,
    zone_entry: u16,
    login_info: u16,
    zone_entry_len: usize,
}

impl Signatures {
    fn of(ops: &OpcodeMap) -> Signatures {
        Signatures {
            ack: ops.emu_to_eq(ops::OP_AckPacket),
            zone_entry: ops.emu_to_eq(ops::OP_ZoneEntry),
            login_info: ops.emu_to_eq(ops::OP_SendLoginInfo),
            zone_entry_len: size_of::<crate::structs::rof2::ClientZoneEntry_Struct>(),
        }
    }
}

fn match_signature(
    want: &Signatures,
    addr: SocketAddr,
    p: &mut Peer,
    identified: &mut Vec<SocketAddr>,
) {
    let &Signatures {
        ack,
        zone_entry,
        login_info,
        zone_entry_len,
    } = want;
    match p.conn.status {
        Status::Connecting => return,
        Status::Connected => {}
        _ => {
            log!(
                Netcode,
                "[StreamIdentify] Unable to identify stream from [{}:{}] before it closed",
                addr.ip(),
                addr.port()
            );
            p.ident = Ident::Released;
            return;
        }
    }
    // RoF2_world (OP_SendLoginInfo) then RoF2_zone (OP_ZoneEntry, skipping one OP_AckPacket)
    let world = signature(&p.conn, 0, login_info, ROF2_LOGIN_INFO_SIZE);
    let zone = signature(&p.conn, ack, zone_entry, zone_entry_len);
    let name = match (world, zone) {
        (Match::Yes, _) => Some("RoF2_world"),
        (_, Match::Yes) => Some("RoF2_zone"),
        (Match::NotReady, _) | (_, Match::NotReady) => return,
        _ => None,
    };
    match name {
        Some(n) => {
            log!(
                Netcode,
                "[StreamIdentify] Identified stream [{}:{}] with signature [{n}]",
                addr.ip(),
                addr.port()
            );
            p.ident = Ident::Identified;
            identified.push(addr);
        }
        None => {
            log!(
                Netcode,
                "[StreamIdentify] Unable to identify stream from [{}:{}], no match found",
                addr.ip(),
                addr.port()
            );
            // ReleaseFromUse: nobody owns the stream now; it idles out
            p.ident = Ident::Released;
        }
    }
}

enum Match {
    Yes,
    No,
    NotReady,
}

/// EQStream::CheckSignature on the first queued packet (the second when the first is the ignored
/// opcode). The opcode is the first two bytes, little endian.
fn signature(c: &Connection, ignore: u16, first: u16, len: usize) -> Match {
    let head = |p: &Vec<u8>| -> (u16, usize) {
        let op = if p.len() >= 2 {
            u16::from_le_bytes([p[0], p[1]])
        } else {
            0
        };
        (op, p.len().saturating_sub(2))
    };
    let Some(p) = c.incoming.front() else {
        return Match::NotReady;
    };
    let (mut op, mut l) = head(p);
    if ignore != 0 && op == ignore {
        match c.incoming.get(1) {
            Some(q) => (op, l) = head(q),
            None => return Match::NotReady,
        }
    }
    if op == first && (l == len || l == 0) {
        Match::Yes
    } else {
        Match::No
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At `MAX_SESSIONS` open sessions a session request opens no further one, and the packets of
    /// the sessions that are open are still taken.
    #[tokio::test]
    async fn the_open_sessions_are_capped() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut net = Net::new(
            sock,
            Opts::default(),
            OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf")),
        );
        let mut request = [0u8; 14];
        request[1] = eq_stream::OP_SESSION_REQUEST;
        request[10..14].copy_from_slice(&512u32.to_be_bytes());
        let addr = |n: usize| SocketAddr::from(([127, 0, (n >> 8) as u8, n as u8], 9000));
        for n in 0..MAX_SESSIONS + 50 {
            net.on_udp(addr(n), &request);
        }
        assert_eq!(net.peers.len(), MAX_SESSIONS);
        assert!(net.peers.contains_key(&addr(MAX_SESSIONS - 1)));
        assert!(!net.peers.contains_key(&addr(MAX_SESSIONS)));
        // an open session is served on
        let before = net.peers[&addr(0)].conn.stats().recv_bytes;
        net.on_udp(addr(0), &[0, eq_stream::OP_KEEPALIVE]);
        assert!(net.peers[&addr(0)].conn.stats().recv_bytes > before);
    }

    /// What three clients of one scripted zone receive, byte for byte: the digests were taken
    /// before the send path was made to reuse its buffers.
    #[tokio::test]
    async fn the_datagrams_of_a_scripted_zone_do_not_change() {
        use eq_rof2::structs::emu;
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // the first try_send_to of a socket not yet known to be writable sends nothing
        sock.writable().await.unwrap();
        let server = sock.local_addr().unwrap();
        let opts = Opts {
            encode_passes: [eq_stream::ENCODE_COMPRESSION, eq_stream::ENCODE_NONE],
            ..Opts::default()
        };
        let ops_map = OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf"));
        let mut net = Net::new(sock, opts, ops_map);
        let mut request = [0u8; 14];
        request[1] = eq_stream::OP_SESSION_REQUEST;
        request[10..14].copy_from_slice(&512u32.to_be_bytes());
        let clients: Vec<_> = (0..3)
            .map(|_| {
                let c = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
                c.connect(server).unwrap();
                c.set_nonblocking(true).unwrap();
                let addr = c.local_addr().unwrap();
                net.on_udp(addr, &request);
                let conn = &mut net.peers.get_mut(&addr).unwrap().conn;
                conn.outgoing.clear();
                conn.encode_key = 0xdead_beef;
                (c, addr)
            })
            .collect();
        let mut got: [(Vec<u8>, usize); 3] = Default::default();
        let mut x = 0x9e37_79b9u32;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    x as u8
                })
                .collect()
        };
        for round in 0..100usize {
            let moved = noise(24);
            let swung = noise(size_of::<emu::Animation_Struct>());
            for (_, a) in &clients {
                net.send(a, ops::OP_ClientUpdate, &moved, None, &[]);
                net.send(a, ops::OP_Animation, &swung, None, &[]);
            }
            let one = &clients[round % 3].1;
            if round % 3 == 0 {
                let mut said = vec![1, 2, 3];
                said.extend_from_slice(&[0; 8]);
                said.extend_from_slice(b"Guard\0");
                said.extend_from_slice(&[7; 12]);
                said.extend_from_slice(&b"Halt! ".repeat(round));
                said.push(0);
                net.send(one, ops::OP_SpecialMesg, &said, None, &[]);
            }
            if round % 7 == 0 {
                let big = noise(400 + round * 20);
                net.send(one, ops::OP_ClientUpdate, &big, None, &[]);
                net.send(one, ops::OP_ClientUpdate, &vec![0; 3000], None, &[]);
                let odd = wire_packet(0x0042, ops::OP_ClientUpdate, &noise(round));
                net.send(one, OP_WIRE, &odd, None, &[]);
            }
            for (i, (c, a)) in clients.iter().enumerate() {
                net.send_now(a, round % 4 == 0 || round == 99);
                let mut d = [0u8; 2048];
                while let Ok(n) = c.recv(&mut d) {
                    got[i].0.extend_from_slice(&(n as u32).to_le_bytes());
                    got[i].0.extend_from_slice(&d[..n]);
                    got[i].1 += 1;
                }
            }
        }
        let digests = got.map(|(all, n)| (eq_stream::crc32_keyed(&all, 0), n));
        assert_eq!(
            digests,
            [(4092512734, 114), (1489736335, 77), (1701907110, 79)]
        );
    }
}
