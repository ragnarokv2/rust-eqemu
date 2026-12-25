//! EQ reliable-UDP session layer, a port of common/net/reliable_stream_connection.cpp.
//! Pure state machine: feed datagrams in, read `outgoing` datagrams and `incoming` app packets out.
//! The loginserver and UCS both run with no encode passes (EQStreamManagerInterfaceOptions(port, false, false));
//! zone sets `Opts::encode_passes` to compression (EQStreamManagerInterfaceOptions(port, false, true)).
//! 2 CRC bytes and a 512 byte max packet, so XOR/compression passes are not implemented.
//! `Opts::default()` is the loginserver's behaviour (C++ manager defaults, 1 MiB fragment cap);
//! ucs passes its rule-driven resend/stale values and a 64 KiB fragment cap.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)

mod quick;

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

pub const OP_PADDING: u8 = 0x00;
pub const OP_SESSION_REQUEST: u8 = 0x01;
pub const OP_SESSION_RESPONSE: u8 = 0x02;
pub const OP_COMBINED: u8 = 0x03;
pub const OP_SESSION_DISCONNECT: u8 = 0x05;
pub const OP_KEEPALIVE: u8 = 0x06;
pub const OP_SESSION_STAT_REQUEST: u8 = 0x07;
pub const OP_SESSION_STAT_RESPONSE: u8 = 0x08;
pub const OP_PACKET: u8 = 0x09;
pub const OP_FRAGMENT: u8 = 0x0d;
pub const OP_OUT_OF_ORDER_ACK: u8 = 0x11;
pub const OP_ACK: u8 = 0x15;
pub const OP_APP_COMBINED: u8 = 0x19;
pub const OP_OUTBOUND_PING: u8 = 0x1c;
pub const OP_OUT_OF_SESSION: u8 = 0x1d;

// ReliableStreamConnectionManagerOptions defaults
const KEEPALIVE_MS: u64 = 9000;
const CONNECT_DELAY_MS: u64 = 500;
const CONNECT_STALE_MS: u64 = 5000;

/// ReliableStreamConnectionManagerOptions the callers set. The defaults are the C++ defaults (the
/// loginserver changes none); ucs's Clientlist::Clientlist overrides the resend delays from Network:*
/// rules and sets stale 600000.
#[derive(Clone, Copy, Debug)]
pub struct Opts {
    pub resend_delay_ms: f64,
    pub resend_delay_factor: f64,
    pub resend_delay_min: u64,
    pub resend_delay_max: u64,
    pub stale_connection_ms: u64,
    /// shortcut: C++ trusts the fragment total_size; we cap it so a peer cannot make us reserve GBs.
    /// Login packets are < 1 KB (1 MiB cap); ucs uses 64 KiB so a huge list cannot feed ParseRecipients'
    /// quadratic rescan (chat and mail packets are a few KB; raise if mail bodies grow).
    pub max_fragment_total: u32,
    /// ReliableStreamConnectionManagerOptions::encode_passes ([ENCODE_NONE; 2] for login/ucs). Zone uses
    /// [ENCODE_COMPRESSION, ENCODE_NONE]; [ENCODE_XOR, ENCODE_NONE] is the `encoded` option.
    pub encode_passes: [u8; 2],
    /// outgoing_data_rate (KB/s): 0 (the C++ default) sends without a budget. world sets it from
    /// Network:ClientDataRate; each tick adds 16 ms worth of budget (capped at the rate) and a
    /// datagram that would take the budget to 0 or below is dropped (ReliableStreamConnection::InternalSend).
    pub outgoing_data_rate: f64,
}

/// ReliableStreamEncodeType
pub const ENCODE_NONE: u8 = 0;
pub const ENCODE_COMPRESSION: u8 = 1;
pub const ENCODE_XOR: u8 = 4;

impl Default for Opts {
    fn default() -> Self {
        Opts {
            resend_delay_ms: 30.0,
            resend_delay_factor: 1.25,
            resend_delay_min: 150,
            resend_delay_max: 5000,
            stale_connection_ms: 60000,
            max_fragment_total: 1 << 20,
            encode_passes: [ENCODE_NONE; 2],
            outgoing_data_rate: 0.0,
        }
    }
}
const CRC_BYTES: usize = 2;
/// The deepest protocol packet nesting decoded (Combined > Packet > AppCombined).
const MAX_NESTING: u8 = 3;
pub const MAX_PACKET_SIZE: u32 = 512;
const HOLD_SIZE: usize = 512;
const RESEND_TIMEOUT_MS: u64 = 30000;
const CONNECTION_CLOSE_MS: u64 = 2000;
const MAX_RESEND_PACKETS: usize = 300;
const MAX_RESEND_BYTES: usize = 140 * 1024;
// shortcut: C++ accepts any client max_packet_size and its unsigned math wraps below ~12; we floor it.
const MIN_PACKET_SIZE: u32 = 64;
/// Fixed vs C++ (which keeps every packet that arrives ahead of its turn, of any size): the packets
/// a stream holds until the gap before them is filled, and the longest one it holds. A peer could
/// otherwise park some 55,000 datagrams of up to 64 KB each on every stream of a session it opened
/// without logging in. A packet over the limits is dropped without the out-of-order ack, so its
/// sender sends it again; a client's own packets are at most `MAX_PACKET_SIZE` long.
const MAX_HELD_PACKETS: usize = 512;
const MAX_HELD_LEN: usize = 2 * MAX_PACKET_SIZE as usize;

/// EQ::Crc32(data, size, key): standard CRC-32 seeded with the 4 key bytes (little endian) first.
pub fn crc32_keyed(data: &[u8], key: u32) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(&key.to_le_bytes());
    h.update(data);
    h.finalize()
}

fn be16(p: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([p[at], p[at + 1]])
}
fn be64(p: &[u8], at: usize) -> u64 {
    p.get(at..at + 8)
        .map_or(0, |b| u64::from_be_bytes(b.try_into().unwrap_or([0; 8])))
}

fn be32(p: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Disconnecting,
    Disconnected,
}

#[derive(Debug, PartialEq, Eq)]
enum Order {
    Current,
    Future,
    Past,
}

fn compare_sequence(expected: u16, actual: u16) -> Order {
    let diff = actual as i32 - expected as i32;
    match diff {
        0 => Order::Current,
        d if d > 10000 => Order::Past,
        d if d > 0 => Order::Future,
        d if d < -10000 => Order::Future,
        _ => Order::Past,
    }
}

struct Sent {
    packet: Vec<u8>,
    last_sent: Instant,
    first_sent: Instant,
    resend_delay: u64,
}

#[derive(Default)]
struct Stream {
    seq_in: u16,
    seq_out: u16,
    queue: BTreeMap<u16, Vec<u8>>,
    frag: Vec<u8>,
    frag_total: u32,
    sent: BTreeMap<u16, Sent>,
}

/// ReliableStreamConnectionStats (what `#show network_stats` prints)
#[derive(Clone, Debug)]
pub struct Stats {
    pub created: Instant,
    pub sent_bytes: u64,
    pub recv_bytes: u64,
    pub bytes_before_encode: u64,
    pub bytes_after_decode: u64,
    pub min_ping: u64,
    pub max_ping: u64,
    pub last_ping: u64,
    pub avg_ping: u64,
    pub sent_packets: u64,
    pub recv_packets: u64,
    pub sync_sent_packets: u64,
    pub sync_recv_packets: u64,
    pub sync_remote_sent_packets: u64,
    pub sync_remote_recv_packets: u64,
    pub resent_packets: u64,
    pub resent_fragments: u64,
    pub resent_full: u64,
    pub dropped_datarate_packets: u64,
    pub datarate_remaining: f64,
}

pub struct Connection {
    stats: Stats,
    opts: Opts,
    pub connect_code: u32,
    pub encode_key: u32,
    max_packet_size: u32,
    crc_bytes: usize,
    encode_passes: [u8; 2],
    pub status: Status,
    last_send: Instant,
    last_recv: Instant,
    close_deadline: Option<Instant>,
    /// The OP_Combined datagram being built: its header, then each held packet behind its length.
    buffered: Vec<u8>,
    held: usize,
    streams: [Stream; 4],
    rolling_ping: u64,
    outgoing_budget: f64,
    acked_since_last_resend: bool,
    sent_packets: u64,
    recv_packets: u64,
    /// Datagrams ready to put on the wire.
    pub outgoing: Vec<Vec<u8>>,
    /// Application packets (opcode + payload) received in order.
    pub incoming: VecDeque<Vec<u8>>,
}

impl Stats {
    fn new(now: Instant) -> Self {
        Stats {
            created: now,
            sent_bytes: 0,
            recv_bytes: 0,
            bytes_before_encode: 0,
            bytes_after_decode: 0,
            min_ping: u64::MAX,
            max_ping: 0,
            last_ping: 0,
            avg_ping: 0,
            sent_packets: 0,
            recv_packets: 0,
            sync_sent_packets: 0,
            sync_recv_packets: 0,
            sync_remote_sent_packets: 0,
            sync_remote_recv_packets: 0,
            resent_packets: 0,
            resent_fragments: 0,
            resent_full: 0,
            dropped_datarate_packets: 0,
            datarate_remaining: 0.0,
        }
    }

    fn ping(&mut self, rt: u64) {
        self.min_ping = self.min_ping.min(rt);
        self.max_ping = self.max_ping.max(rt);
        self.last_ping = rt;
    }
}

impl Connection {
    /// Connection::GetStats: the counters, the packet counts and the rolling ping as of now
    pub fn stats(&self) -> Stats {
        let mut s = self.stats.clone();
        s.sent_packets = self.sent_packets;
        s.recv_packets = self.recv_packets;
        s.avg_ping = self.rolling_ping;
        s.datarate_remaining = self.outgoing_budget;
        if s.min_ping == u64::MAX {
            s.min_ping = 0;
        }
        s
    }

    /// Packets not yet done with: sent and unacknowledged, buffered for the next datagram, and
    /// received but not read by the application (for load measurements).
    pub fn backlog(&self) -> usize {
        self.streams.iter().map(|s| s.sent.len()).sum::<usize>() + self.held + self.incoming.len()
    }

    fn blank(now: Instant, opts: Opts) -> Self {
        Connection {
            opts,
            connect_code: 0,
            encode_key: 0,
            max_packet_size: MAX_PACKET_SIZE,
            crc_bytes: 0,
            encode_passes: opts.encode_passes,
            status: Status::Connecting,
            last_send: now,
            last_recv: now,
            close_deadline: None,
            buffered: vec![0, OP_COMBINED],
            held: 0,
            streams: Default::default(),
            rolling_ping: 500,
            outgoing_budget: opts.outgoing_data_rate,
            acked_since_last_resend: false,
            sent_packets: 0,
            stats: Stats::new(now),
            recv_packets: 0,
            outgoing: Vec::new(),
            incoming: VecDeque::new(),
        }
    }

    /// Server side: a new session from an OP_SessionRequest. None if the request is malformed.
    pub fn new_server(req: &[u8], encode_key: u32, now: Instant, opts: Opts) -> Option<Self> {
        if req.len() < 14 || req[0] != 0 || req[1] != OP_SESSION_REQUEST {
            return None;
        }
        let mut c = Self::blank(now, opts);
        c.status = Status::Connected;
        c.connect_code = be32(req, 6);
        c.encode_key = encode_key;
        c.max_packet_size = MAX_PACKET_SIZE.min(be32(req, 10)).max(MIN_PACKET_SIZE);
        c.crc_bytes = CRC_BYTES;
        Some(c)
    }

    /// Client side (the loginserver's web API healthcheck, as AccountManagement::HealthCheckUserLogin,
    /// and the ucs integration test's fake EQ client).
    pub fn new_client(connect_code: u32, now: Instant) -> Self {
        let mut c = Self::blank(now, Opts::default());
        c.connect_code = connect_code;
        c.send_connect(now);
        c
    }

    pub fn process_packet(&mut self, p: &[u8], now: Instant) {
        self.last_recv = now;
        self.recv_packets += 1;
        self.stats.recv_bytes += p.len() as u64;
        if p.len() < 2 {
            return;
        }
        // bytes_after_decode counts each datagram once, at its decoded size
        if p[0] == 0 && (p[1] == OP_KEEPALIVE || p[1] == OP_OUTBOUND_PING) {
            self.stats.bytes_after_decode += p.len() as u64;
            return;
        }
        if can_be_encoded(p) {
            if !self.validate_crc(p) {
                eq_log::warn!("[net] tossed packet that failed CRC of type {:#x}", p[1]);
                self.stats.bytes_after_decode += p.len() as u64;
                return;
            }
            let mut body = p[..p.len() - self.crc_bytes].to_vec();
            if body.is_empty() {
                // nothing but a CRC: the C++ GetInt8(0) throws here; drop it
                return;
            }
            // passes are undone last first; each looks at byte 0 again for the header size
            for i in (0..2).rev() {
                let off = if body[0] == 0 { 2 } else { 1 };
                match self.encode_passes[i] {
                    ENCODE_COMPRESSION => decompress(&mut body, off),
                    ENCODE_XOR => xor_decode(&mut body, off, self.encode_key),
                    _ => {}
                }
            }
            self.stats.bytes_after_decode += body.len() as u64;
            self.decoded(&body, now, 1);
        } else {
            self.stats.bytes_after_decode += p.len() as u64;
            self.decoded(p, now, 1);
        }
    }

    /// DaybreakConnection::ProcessDecodedPacket. `depth` counts the protocol packets this one is
    /// nested in, itself included.
    fn decoded(&mut self, p: &[u8], now: Instant, depth: u8) {
        if p.is_empty() {
            return;
        }
        if p[0] != 0 {
            self.incoming.push_back(p.to_vec());
            return;
        }
        if p.len() < 2 {
            return;
        }
        let op = p[1];
        // Fixed vs C++ (unbounded recursion: a nested payload could overflow the stack before
        // login). Clients nest at most Combined > Packet or Fragment > AppCombined. Padding only
        // unwraps one app packet and never recurses, so it is allowed below the limit.
        if depth > MAX_NESTING && op != OP_PADDING {
            eq_log::warn!("[net] dropped a packet nested deeper than {MAX_NESTING}");
            return;
        }
        match op {
            OP_COMBINED => {
                if self.status == Status::Disconnecting {
                    self.send_disconnect(now);
                    return;
                }
                let mut i = 2;
                while i < p.len() {
                    let n = p[i] as usize;
                    i += 1;
                    if i + n > p.len() {
                        return;
                    }
                    self.decoded(&p[i..i + n], now, depth + 1);
                    i += n;
                }
            }
            OP_APP_COMBINED => {
                if self.status == Status::Disconnecting {
                    self.send_disconnect(now);
                    return;
                }
                let mut i = 2;
                while i < p.len() {
                    let n;
                    if p[i] == 0xFF {
                        if i + 3 > p.len() {
                            return;
                        }
                        if p[i + 1] == 0xFF && p[i + 2] == 0xFF {
                            if i + 7 > p.len() {
                                return;
                            }
                            n = be32(p, i + 3) as usize;
                            i += 7;
                        } else {
                            n = be16(p, i + 1) as usize;
                            i += 3;
                        }
                    } else {
                        n = p[i] as usize;
                        i += 1;
                    }
                    // C++ does not bounds check here (reads past the buffer); we stop.
                    if i + n > p.len() {
                        return;
                    }
                    let sub = &p[i..i + n];
                    // a sub packet with a protocol opcode is handled like one; else it is app data
                    self.decoded(sub, now, depth + 1);
                    i += n;
                }
            }
            OP_SESSION_REQUEST => {
                if self.status == Status::Connected
                    && p.len() >= 14
                    && be32(p, 6) == self.connect_code
                {
                    let mut r = vec![0, OP_SESSION_RESPONSE];
                    r.extend(self.connect_code.to_be_bytes());
                    r.extend(self.encode_key.to_be_bytes());
                    r.push(self.crc_bytes as u8);
                    r.push(self.encode_passes[0]);
                    r.push(self.encode_passes[1]);
                    r.extend(self.max_packet_size.to_be_bytes());
                    self.internal_send(&r, now);
                    eq_log::log!(
                        General,
                        Netcode,
                        "[net] session {} started with encode key {}",
                        self.connect_code,
                        self.encode_key
                    );
                }
            }
            OP_SESSION_RESPONSE => {
                // C++ compares the raw (byte swapped) code here, so its client mode never connects.
                // We compare in host order; see README.
                // a CRC longer than 4 bytes does not exist (and would leave no room for a packet)
                if self.status == Status::Connecting
                    && p.len() >= 17
                    && be32(p, 2) == self.connect_code
                    && p[10] <= 4
                {
                    self.encode_key = be32(p, 6);
                    self.crc_bytes = p[10] as usize;
                    self.encode_passes = [p[11], p[12]];
                    self.max_packet_size = be32(p, 13).clamp(MIN_PACKET_SIZE, MAX_PACKET_SIZE);
                    self.status = Status::Connected;
                }
            }
            OP_PACKET..=0x0c | OP_FRAGMENT..=0x10 => {
                let is_fragment = op >= OP_FRAGMENT;
                if !is_fragment && self.status == Status::Disconnecting {
                    self.send_disconnect(now);
                    return;
                }
                if p.len() < 4 {
                    return;
                }
                let seq = be16(p, 2);
                let sid = (op - if is_fragment { OP_FRAGMENT } else { OP_PACKET }) as usize;
                let seq_in = self.streams[sid].seq_in;
                match compare_sequence(seq_in, seq) {
                    Order::Future => {
                        let held = &mut self.streams[sid].queue;
                        if !held.contains_key(&seq) {
                            if held.len() >= MAX_HELD_PACKETS || p.len() > MAX_HELD_LEN {
                                return;
                            }
                            held.insert(seq, p.to_vec());
                        }
                        self.send_seq(OP_OUT_OF_ORDER_ACK, sid, seq, now);
                    }
                    Order::Past => self.send_seq(OP_ACK, sid, seq_in.wrapping_sub(1), now),
                    Order::Current => {
                        self.streams[sid].queue.remove(&seq);
                        self.send_seq(OP_ACK, sid, seq_in, now);
                        self.streams[sid].seq_in = seq_in.wrapping_add(1);
                        if !is_fragment {
                            self.decoded(&p[4..], now, depth + 1);
                            return;
                        }
                        let s = &mut self.streams[sid];
                        if s.frag_total == 0 {
                            if p.len() < 8 {
                                return;
                            }
                            let total = be32(p, 4);
                            if total > self.opts.max_fragment_total {
                                eq_log::warn!("[net] fragment total {total} too large, closing");
                                self.close(now);
                                return;
                            }
                            s.frag_total = total;
                            s.frag.clear();
                            s.frag.extend_from_slice(&p[8..]);
                        } else {
                            s.frag.extend_from_slice(&p[4..]);
                            if s.frag.len() >= s.frag_total as usize {
                                let whole = std::mem::take(&mut s.frag);
                                s.frag_total = 0;
                                self.decoded(&whole, now, depth + 1);
                            }
                        }
                    }
                }
            }
            OP_ACK..=0x18 => {
                if p.len() >= 4 {
                    self.ack((op - OP_ACK) as usize, be16(p, 2), now);
                }
            }
            OP_OUT_OF_ORDER_ACK..=0x14 => {
                if p.len() >= 4 {
                    self.out_of_order_ack((op - OP_OUT_OF_ORDER_ACK) as usize, be16(p, 2), now);
                }
            }
            OP_SESSION_DISCONNECT => {
                if matches!(self.status, Status::Connected | Status::Disconnecting) {
                    self.flush(now);
                    self.send_disconnect(now);
                }
                eq_log::log!(
                    General,
                    Netcode,
                    "[net] session {} disconnected by peer",
                    self.connect_code
                );
                self.status = Status::Disconnecting;
                // C++ never sets m_close_time on this path, so the session is reaped on the next tick
                self.close_deadline = Some(now);
            }
            OP_PADDING => self.incoming.push_back(p[1..].to_vec()),
            OP_SESSION_STAT_REQUEST => {
                if p.len() < 40 {
                    return;
                }
                self.stats.sync_remote_sent_packets = be64(p, 24);
                self.stats.sync_remote_recv_packets = be64(p, 32);
                self.stats.sync_sent_packets = self.sent_packets;
                self.stats.sync_recv_packets = self.recv_packets;
                let ms = eq_clock::real::system_now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u32)
                    .unwrap_or(0);
                let mut r = vec![0, OP_SESSION_STAT_RESPONSE, p[2], p[3]];
                r.extend(ms.to_be_bytes());
                r.extend_from_slice(&p[24..40]); // client sent/recv echoed as received
                r.extend(self.sent_packets.to_be_bytes());
                r.extend(self.recv_packets.to_be_bytes());
                self.internal_send(&r, now);
            }
            OP_SESSION_STAT_RESPONSE => {
                if p.len() >= 40 {
                    self.stats.sync_remote_sent_packets = be64(p, 24);
                    self.stats.sync_remote_recv_packets = be64(p, 32);
                    self.stats.sync_sent_packets = self.sent_packets;
                    self.stats.sync_recv_packets = self.recv_packets;
                }
            }
            other => eq_log::log!(
                General,
                Netcode,
                "[net] unhandled protocol opcode {other:#x}"
            ),
        }
    }

    fn validate_crc(&self, p: &[u8]) -> bool {
        match self.crc_bytes {
            0 => true,
            2 if p.len() >= 2 => {
                let n = p.len() - 2;
                be16(p, n) == crc32_keyed(&p[..n], self.encode_key) as u16
            }
            4 if p.len() >= 4 => {
                let n = p.len() - 4;
                be32(p, n) == crc32_keyed(&p[..n], self.encode_key)
            }
            _ => false,
        }
    }

    fn internal_send(&mut self, p: &[u8], now: Instant) {
        if self.opts.outgoing_data_rate > 0.0 {
            let budget = self.outgoing_budget - p.len() as f64 / 1024.0;
            if budget <= 0.0 {
                self.stats.dropped_datarate_packets += 1;
                return;
            }
            self.outgoing_budget = budget;
        }
        self.last_send = now;
        let mut out;
        if can_be_encoded(p) {
            let mut passes = &self.encode_passes[..];
            // compression, the first pass of a zone, writes the datagram from `p` at once
            if passes[0] == ENCODE_COMPRESSION && p.len() > 1 {
                out = compressed(p, if p[0] == 0 { 2 } else { 1 });
                passes = &passes[1..];
            } else {
                out = p.to_vec();
            }
            for &pass in passes {
                let off = if out[0] == 0 { 2 } else { 1 };
                match pass {
                    ENCODE_COMPRESSION => compress(&mut out, off),
                    ENCODE_XOR => xor_encode(&mut out, off, self.encode_key),
                    _ => {}
                }
            }
            let crc = crc32_keyed(&out, self.encode_key);
            match self.crc_bytes {
                2 => out.extend((crc as u16).to_be_bytes()),
                4 => out.extend(crc.to_be_bytes()),
                _ => {}
            }
        } else {
            out = p.to_vec();
        }
        self.sent_packets += 1;
        self.stats.sent_bytes += p.len() as u64;
        if can_be_encoded(p) {
            self.stats.bytes_before_encode += p.len() as u64;
        }
        self.outgoing.push(out);
    }

    fn buffered_send(&mut self, p: &[u8], now: Instant) {
        if p.len() > 0xFF {
            self.flush(now);
            self.internal_send(p, now);
            return;
        }
        let raw = self.crc_bytes + self.buffered.len() + 1 + p.len();
        if raw > self.max_packet_size as usize {
            self.flush(now);
        }
        self.held += 1;
        self.buffered.push(p.len() as u8);
        self.buffered.extend_from_slice(p);
        if self.buffered.len() - 2 > HOLD_SIZE {
            self.flush(now);
        }
    }

    /// What `tick` does with the packets held for combining, now: for an answer that must not wait for it.
    pub fn flush_held(&mut self, now: Instant) {
        if self.status == Status::Connected {
            self.flush(now);
        }
    }

    fn flush(&mut self, now: Instant) {
        if self.held == 0 {
            return;
        }
        let mut buf = std::mem::take(&mut self.buffered);
        // a packet alone leaves as it is, without the header and its length
        self.internal_send(&buf[if self.held == 1 { 3 } else { 0 }..], now);
        buf.truncate(2);
        self.buffered = buf;
        self.held = 0;
    }

    fn send_seq(&mut self, op: u8, sid: usize, seq: u16, now: Instant) {
        let [a, b] = seq.to_be_bytes();
        self.buffered_send(&[0, op + sid as u8, a, b], now);
    }

    fn send_disconnect(&mut self, now: Instant) {
        // ReliableStreamDisconnect claims size 8 but cereal writes its 6 bytes of fields
        let mut p = vec![0, OP_SESSION_DISCONNECT];
        p.extend(self.connect_code.to_be_bytes());
        self.internal_send(&p, now);
    }

    fn send_connect(&mut self, now: Instant) {
        let mut p = vec![0, OP_SESSION_REQUEST];
        p.extend(3u32.to_be_bytes());
        p.extend(self.connect_code.to_be_bytes());
        p.extend(MAX_PACKET_SIZE.to_be_bytes());
        self.internal_send(&p, now);
    }

    fn resend_delay(&self) -> u64 {
        let o = &self.opts;
        ((self.rolling_ping as f64 * o.resend_delay_factor + o.resend_delay_ms) as u64).clamp(
            o.resend_delay_min,
            o.resend_delay_max.max(o.resend_delay_min),
        )
    }

    fn track(&mut self, sid: usize, packet: Vec<u8>, now: Instant) {
        let resend_delay = self.resend_delay();
        self.buffered_send(&packet, now);
        let s = &mut self.streams[sid];
        s.sent.insert(
            s.seq_out,
            Sent {
                packet,
                last_sent: now,
                first_sent: now,
                resend_delay,
            },
        );
        s.seq_out = s.seq_out.wrapping_add(1);
    }

    /// Queue a reliable application packet (opcode + payload) on stream 0.
    pub fn queue_packet(&mut self, app: &[u8], now: Instant) {
        if app.is_empty() {
            return;
        }
        let owned;
        let p = if app[0] == 0 {
            owned = [&[0u8][..], app].concat();
            &owned[..]
        } else {
            app
        };
        let sid = 0;
        let max_raw = self.max_packet_size as usize - self.crc_bytes - 4 - 1;
        if p.len() > max_raw {
            let sublen = self.max_packet_size as usize - self.crc_bytes - 8 - 1;
            let mut first = Vec::with_capacity(8 + sublen);
            first.extend([0, OP_FRAGMENT + sid as u8]);
            first.extend(self.streams[sid].seq_out.to_be_bytes());
            first.extend((p.len() as u32).to_be_bytes());
            first.extend_from_slice(&p[..sublen]);
            self.track(sid, first, now);
            let mut used = sublen;
            while used < p.len() {
                let n = (p.len() - used).min(max_raw);
                let mut f = Vec::with_capacity(4 + n);
                f.extend([0, OP_FRAGMENT + sid as u8]);
                f.extend(self.streams[sid].seq_out.to_be_bytes());
                f.extend_from_slice(&p[used..used + n]);
                used += n;
                self.track(sid, f, now);
            }
        } else {
            let mut pk = Vec::with_capacity(4 + p.len());
            pk.extend([0, OP_PACKET + sid as u8]);
            pk.extend(self.streams[sid].seq_out.to_be_bytes());
            pk.extend_from_slice(p);
            self.track(sid, pk, now);
        }
    }

    fn ack(&mut self, sid: usize, seq: u16, now: Instant) {
        let mut rp = self.rolling_ping;
        let mut rts = vec![];
        self.streams[sid].sent.retain(|&k, sp| {
            if compare_sequence(seq, k) == Order::Future {
                return true;
            }
            let rt = now.saturating_duration_since(sp.last_sent).as_millis() as u64;
            rp = (rp * 2 + rt) / 3;
            rts.push(rt);
            false
        });
        for rt in rts {
            self.stats.ping(rt);
        }
        self.rolling_ping = rp;
        self.acked_since_last_resend = true;
    }

    fn out_of_order_ack(&mut self, sid: usize, seq: u16, now: Instant) {
        if let Some(sp) = self.streams[sid].sent.remove(&seq) {
            let rt = now.saturating_duration_since(sp.last_sent).as_millis() as u64;
            self.stats.ping(rt);
            self.rolling_ping = (self.rolling_ping * 2 + rt) / 3;
        }
        self.acked_since_last_resend = true;
    }

    pub fn close(&mut self, now: Instant) {
        if !matches!(self.status, Status::Disconnected | Status::Disconnecting) {
            self.flush(now);
            self.send_disconnect(now);
        }
        if self.status != Status::Disconnecting {
            self.close_deadline = Some(now + Duration::from_millis(CONNECTION_CLOSE_MS));
        }
        self.status = Status::Disconnecting;
    }

    #[cfg(test)]
    pub fn unacked(&self) -> usize {
        self.streams.iter().map(|s| s.sent.len()).sum()
    }

    /// One manager tick (Process + ProcessResend). Returns false when the session should be dropped.
    pub fn tick(&mut self, now: Instant) -> bool {
        // ReliableStreamConnectionManager::UpdateDataBudget, before Process (update_rate 16 ms at 60 Hz)
        let rate = self.opts.outgoing_data_rate;
        if rate > 0.0 {
            self.outgoing_budget = (self.outgoing_budget + 16.0 * rate / 1000.0).min(rate);
        }
        let since = |t: Instant| now.saturating_duration_since(t).as_millis() as u64;
        match self.status {
            Status::Disconnecting => {
                if self.close_deadline.is_none_or(|d| now >= d) {
                    self.flush(now);
                    self.send_disconnect(now);
                    self.status = Status::Disconnected;
                    return false;
                }
            }
            Status::Connecting => {
                if since(self.last_recv) > CONNECT_STALE_MS {
                    self.status = Status::Disconnecting;
                    return false;
                }
                if since(self.last_send) > CONNECT_DELAY_MS {
                    self.send_connect(now);
                }
                return true;
            }
            Status::Connected => {
                if since(self.last_recv) > self.opts.stale_connection_ms {
                    self.status = Status::Disconnecting;
                    return false;
                }
                if since(self.last_send) > KEEPALIVE_MS {
                    self.internal_send(&[0, OP_KEEPALIVE], now);
                }
            }
            Status::Disconnected => return false,
        }
        // C++ never refreshes m_hold_time, so the hold buffer is flushed on every tick.
        self.flush(now);
        for sid in 0..4 {
            while let Some(p) = {
                let s = &mut self.streams[sid];
                s.queue.remove(&s.seq_in)
            } {
                self.decoded(&p, now, 1);
            }
        }
        self.resend(now);
        true
    }

    fn resend(&mut self, now: Instant) {
        for sid in 0..4 {
            if self.status == Status::Disconnected {
                return;
            }
            let s = &mut self.streams[sid];
            let Some(first) = s.sent.values().next() else {
                continue;
            };
            let since_first = now.saturating_duration_since(first.first_sent).as_millis() as u64;
            if since_first >= RESEND_TIMEOUT_MS {
                eq_log::log!(
                    General,
                    Netcode,
                    "[net] session {} resend timeout, closing",
                    self.connect_code
                );
                self.close(now);
                return;
            }
            if since_first <= first.resend_delay && !self.acked_since_last_resend {
                continue;
            }
            let (mut n, mut bytes) = (0, 0);
            let mut again = Vec::new();
            for sp in s.sent.values_mut() {
                if n >= MAX_RESEND_PACKETS || bytes >= MAX_RESEND_BYTES {
                    break;
                }
                again.push(sp.packet.clone());
                let p = &sp.packet;
                if p.len() >= 2 && p[0] == 0 && (OP_FRAGMENT..=OP_FRAGMENT + 3).contains(&p[1]) {
                    self.stats.resent_fragments += 1;
                } else {
                    self.stats.resent_full += 1;
                }
                self.stats.resent_packets += 1;
                n += 1;
                bytes += sp.packet.len();
                sp.last_sent = now;
                sp.resend_delay = (sp.resend_delay * 2).clamp(
                    self.opts.resend_delay_min,
                    self.opts.resend_delay_max.max(self.opts.resend_delay_min),
                );
            }
            for p in again {
                self.buffered_send(&p, now);
            }
            self.acked_since_last_resend = false;
        }
    }
}

/// ReliableStreamConnection::Decompress: 0x5a = zlib data, 0xa5 = stored as is, anything else is left
/// alone. The C++ inflates into a 4096 byte buffer; a failed or larger inflate leaves only the
/// header (new_length 0).
pub fn decompress(p: &mut Vec<u8>, offset: usize) {
    if p.len() < offset + 2 {
        return;
    }
    let out = match p[offset] {
        0x5a => inflate(&p[offset + 1..]),
        0xa5 => p[offset + 1..].to_vec(),
        _ => return,
    };
    p.truncate(offset);
    p.extend_from_slice(&out);
}

/// ReliableStreamConnection::Compress: deflate (zlib, level Z_BEST_SPEED) bodies over 30 bytes, unless
/// that is not smaller; else the 0xa5 "uncompressed" flag.
/// shortcut: the deflate bytes are zlib-rs's (see [`quick`]), not C zlib's: the stream differs from
/// the C++'s (any inflater reads both), and the "is it smaller" choice can differ by a byte or two.
pub fn compress(p: &mut Vec<u8>, offset: usize) {
    if p.len() >= offset {
        *p = compressed(p, offset);
    }
}

/// [`compress`] into a new buffer; `p` is at least `offset` long.
fn compressed(p: &[u8], offset: usize) -> Vec<u8> {
    let (head, body) = p.split_at(offset);
    // room for the worst case of the static tree and for the CRC: one allocation a datagram
    let mut out = Vec::with_capacity(p.len() + p.len() / 8 + 32);
    out.extend_from_slice(head);
    let mut send_uncompressed = true;
    if body.len() > 30 {
        out.push(0x5a);
        let start = out.len();
        deflate(body, 2048, &mut out);
        // Deflate returns 0 when the 2048 byte buffer is too small; new_length is then 1
        send_uncompressed = out.len() - start + 1 > body.len();
    }
    if send_uncompressed {
        out.truncate(offset);
        out.push(0xa5);
        out.extend_from_slice(body);
    }
    out
}

/// The C++ inflate buffer: a longer stream reads as empty.
const INFLATE_CAP: usize = 4096;

/// zlib inflate with Z_FINISH; empty on any error (the C++ returns 0).
fn inflate(input: &[u8]) -> Vec<u8> {
    // One decompressor and buffer per thread: setting up both for each packet was about 6% of a
    // crowded zone's CPU samples.
    thread_local! {
        static D: std::cell::RefCell<(flate2::Decompress, Vec<u8>)> = std::cell::RefCell::new((
            flate2::Decompress::new(true),
            Vec::with_capacity(INFLATE_CAP),
        ));
    }
    D.with(|d| {
        let (d, buf) = &mut *d.borrow_mut();
        d.reset(true);
        inflate_with(d, input, buf).to_vec()
    })
}

/// `buf`'s capacity bounds the output.
fn inflate_with<'a>(d: &mut flate2::Decompress, input: &[u8], buf: &'a mut Vec<u8>) -> &'a [u8] {
    buf.clear();
    match d.decompress_vec(input, buf, flate2::FlushDecompress::Finish) {
        Ok(flate2::Status::StreamEnd) => buf,
        _ => &[],
    }
}

/// zlib deflate (level 1) with Z_FINISH into `cap` bytes, appended to `out`; nothing is appended
/// when it does not fit.
fn deflate(input: &[u8], cap: usize, out: &mut Vec<u8>) {
    if input.len() > quick::MAX_INPUT {
        out.extend_from_slice(&deflate_zlib(input, cap));
        return;
    }
    let start = out.len();
    quick::deflate(input, out);
    if out.len() - start > cap {
        out.truncate(start);
    }
}

/// [`deflate`] by zlib-rs: for inputs no datagram reaches, and what `quick` is tested against.
fn deflate_zlib(input: &[u8], cap: usize) -> Vec<u8> {
    let mut c = flate2::Compress::new(flate2::Compression::new(1), true);
    let mut out = Vec::with_capacity(cap);
    match c.compress_vec(input, &mut out, flate2::FlushCompress::Finish) {
        Ok(flate2::Status::StreamEnd) => out,
        _ => vec![],
    }
}

/// ReliableStreamConnection::Encode: XOR with a running key (the previous output word), then the
/// trailing bytes with the low key byte.
pub fn xor_encode(p: &mut [u8], offset: usize, encode_key: u32) {
    let Some(b) = p.get_mut(offset..) else { return };
    let mut key = encode_key;
    let mut i = 0;
    while i + 4 <= b.len() {
        let pt = u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) ^ key;
        key = pt;
        b[i..i + 4].copy_from_slice(&pt.to_le_bytes());
        i += 4;
    }
    let kc = key as u8;
    for x in &mut b[i..] {
        *x ^= kc;
    }
}

/// ReliableStreamConnection::Decode: the inverse (the running key is the previous input word).
pub fn xor_decode(p: &mut [u8], offset: usize, encode_key: u32) {
    let Some(b) = p.get_mut(offset..) else { return };
    let mut key = encode_key;
    let mut i = 0;
    while i + 4 <= b.len() {
        let w = u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let pt = w ^ key;
        key = w;
        b[i..i + 4].copy_from_slice(&pt.to_le_bytes());
        i += 4;
    }
    let kc = key as u8;
    for x in &mut b[i..] {
        *x ^= kc;
    }
}

fn can_be_encoded(p: &[u8]) -> bool {
    if p.len() < 2 {
        return false;
    }
    p[0] != 0
        || !matches!(
            p[1],
            OP_SESSION_REQUEST | OP_SESSION_RESPONSE | OP_OUT_OF_SESSION
        )
}

/// What the manager sends to an unknown endpoint that is not starting a session.
pub fn out_of_session() -> Vec<u8> {
    vec![0, OP_OUT_OF_SESSION, 0, 0, 0, 0]
}

/// An OP_SessionRequest (protocol 3) as a client sends it; the callers' tests build sessions with it.
pub fn session_request(code: u32, max: u32) -> Vec<u8> {
    let mut p = vec![0, OP_SESSION_REQUEST];
    p.extend(3u32.to_be_bytes());
    p.extend(code.to_be_bytes());
    p.extend(max.to_be_bytes());
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deflated(v: &[u8], cap: usize) -> Vec<u8> {
        let mut out = Vec::new();
        deflate(v, cap, &mut out);
        out
    }

    fn quick_bytes(v: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        quick::deflate(v, &mut out);
        out
    }
    use rand::Rng;

    pub fn with_crc(mut p: Vec<u8>, key: u32) -> Vec<u8> {
        let c = crc32_keyed(&p, key) as u16;
        p.extend(c.to_be_bytes());
        p
    }

    fn server(now: Instant) -> Connection {
        let mut c = Connection::new_server(
            &session_request(0x01020304, 512),
            0xdeadbeef,
            now,
            Opts::default(),
        )
        .unwrap();
        c.process_packet(&session_request(0x01020304, 512), now);
        c
    }

    /// Strip and check CRC, expand combined packets; returns protocol packets.
    fn unwrap_out(c: &mut Connection) -> Vec<Vec<u8>> {
        let mut res = vec![];
        for d in c.outgoing.drain(..) {
            let body = if can_be_encoded(&d) {
                let n = d.len() - 2;
                assert_eq!(
                    be16(&d, n),
                    crc32_keyed(&d[..n], 0xdeadbeef) as u16,
                    "bad crc"
                );
                d[..n].to_vec()
            } else {
                d
            };
            if body[0] == 0 && body[1] == OP_COMBINED {
                let mut i = 2;
                while i < body.len() {
                    let n = body[i] as usize;
                    res.push(body[i + 1..i + 1 + n].to_vec());
                    i += 1 + n;
                }
            } else {
                res.push(body);
            }
        }
        res
    }

    fn pkt(seq: u16, app: &[u8]) -> Vec<u8> {
        let mut p = vec![0, OP_PACKET];
        p.extend(seq.to_be_bytes());
        p.extend_from_slice(app);
        with_crc(p, 0xdeadbeef)
    }

    /// Pseudo packets of every kind a datagram carries: zero-heavy structs, repeats, text, noise.
    fn sample(rng: &mut impl rand::Rng, n: usize) -> Vec<u8> {
        let kind = rng.random_range(0..6);
        let mut v = Vec::with_capacity(n);
        while v.len() < n {
            match kind {
                0 => v.push(rng.random()),
                1 => v.push(if rng.random_range(0..8) == 0 {
                    rng.random()
                } else {
                    0
                }),
                2 => v.push(rng.random_range(b'a'..b'e')),
                3 => v.extend(b"Soandso says, 'hail' "),
                // position updates: the same frame, a few bytes of it different
                4 => {
                    v.extend([0, 9, 0, rng.random(), 0x8f, 0x12, rng.random(), 0]);
                    v.extend([0, 0, 0x80, 0x3f, 0, 0, rng.random(), rng.random(), 0, 0]);
                }
                _ => {
                    let back = rng.random_range(1..=v.len().max(1)).min(v.len());
                    let len = rng.random_range(1..300);
                    for i in 0..len {
                        let b = if back == 0 { 7 } else { v[v.len() - back] };
                        v.push(if i == len - 1 { rng.random() } else { b });
                    }
                }
            }
        }
        v.truncate(n);
        v
    }

    #[test]
    fn quick_deflate_writes_what_zlib_writes() {
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1);
        for n in (0..=600).cycle().take(40_000) {
            let v = sample(&mut rng, n);
            assert_eq!(quick_bytes(&v), deflate_zlib(&v, 8192), "{v:?}");
        }
        for n in (601..=quick::MAX_INPUT).step_by(7) {
            let v = sample(&mut rng, n);
            assert_eq!(deflated(&v, 2048), deflate_zlib(&v, 2048), "{n} bytes");
        }
        // up to the longest input it takes, and the first that zlib still gets
        for n in quick::MAX_INPUT - 1..=quick::MAX_INPUT + 1 {
            for v in [sample(&mut rng, n), vec![0; n], vec![0xff; n]] {
                assert_eq!(deflated(&v, 8192), deflate_zlib(&v, 8192), "{n} bytes");
            }
        }
    }

    /// The datagrams of a mix of queued packets are the ones zlib alone would have made: undo each
    /// one and encode it again the old way.
    #[test]
    fn datagrams_are_those_of_zlib() {
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(2);
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.encode_passes = [ENCODE_COMPRESSION, ENCODE_XOR];
        c.outgoing.clear();
        let mut compressed = 0;
        for i in 0..3000 {
            let n = if i % 50 == 0 {
                rng.random_range(400..3000)
            } else {
                rng.random_range(2..80)
            };
            c.queue_packet(&sample(&mut rng, n), now);
            if i % 7 == 0 {
                c.flush(now);
            }
            for wire in c.outgoing.drain(..) {
                let off = if wire[0] == 0 { 2 } else { 1 };
                let mut plain = wire[..wire.len() - 2].to_vec();
                xor_decode(&mut plain, off, 0xdeadbeef);
                let flag = plain[off];
                compressed += usize::from(flag == 0x5a);
                decompress(&mut plain, off);
                let body = &plain[off..];
                let mut old = plain[..off].to_vec();
                let z = if body.len() > 30 {
                    deflate_zlib(body, 2048)
                } else {
                    vec![]
                };
                if body.len() > 30 && z.len() < body.len() {
                    old.push(0x5a);
                    old.extend(z);
                } else {
                    old.push(0xa5);
                    old.extend_from_slice(body);
                }
                xor_encode(&mut old, off, 0xdeadbeef);
                old.extend((crc32_keyed(&old, 0xdeadbeef) as u16).to_be_bytes());
                assert_eq!(wire, old);
            }
        }
        assert!(compressed > 100, "{compressed} datagrams compressed");
    }

    /// The reused decompressor keeps nothing of the stream before: whole, cut and damaged streams
    /// read as a new one reads them.
    #[test]
    fn reused_inflate_reads_like_a_new_one() {
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(3);
        let mut read = 0;
        for i in 0..20_000 {
            // some longer than the buffer, which must read as empty
            let n = rng.random_range(0..if i % 9 == 0 { 6000 } else { 600 });
            let mut z = deflate_zlib(&sample(&mut rng, n), 8192);
            match i % 4 {
                1 => z.truncate(rng.random_range(0..z.len())),
                2 => {
                    let at = rng.random_range(0..z.len());
                    z[at] ^= 1 << rng.random_range(0..8);
                }
                // no header and no start: a distance can reach back into the stream before
                3 => z.drain(2..rng.random_range(2..z.len())).for_each(drop),
                _ => {}
            }
            let mut buf = Vec::with_capacity(INFLATE_CAP);
            let new = inflate_with(&mut flate2::Decompress::new(true), &z, &mut buf);
            read += usize::from(!new.is_empty());
            assert_eq!(inflate(&z), new, "{z:?}");
        }
        assert!(read > 4000, "{read} streams read");
    }

    #[test]
    fn crc_matches_cpp_harness() {
        // values printed by a g++ build of EQEmu's common/net/crc32.cpp (see README)
        assert_eq!(crc32fast::hash(b"123456789"), 0xcbf43926);
        assert_eq!(crc32_keyed(b"123456789", 0x12345678), 0xaad05244);
        let pkt = [
            0x00, 0x09, 0x00, 0x00, 0x01, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(crc32_keyed(&pkt, 0xdeadbeef), 0x540e0dd5);
        assert_eq!(crc32_keyed(&[], 0), 0x2144df1c);
    }

    #[test]
    fn session_request_response() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        assert_eq!(c.outgoing.len(), 1);
        let r = &c.outgoing[0];
        assert_eq!(r.len(), 17);
        assert_eq!(&r[..2], &[0, OP_SESSION_RESPONSE]);
        assert_eq!(be32(r, 2), 0x01020304);
        assert_eq!(be32(r, 6), 0xdeadbeef);
        assert_eq!(&r[10..13], &[2, 0, 0]);
        assert_eq!(be32(r, 13), 512);
        // a request with a different code is ignored
        c.outgoing.clear();
        c.process_packet(&session_request(9, 512), now);
        assert!(c.outgoing.is_empty());
        assert!(Connection::new_server(&[0, 1, 0], 1, now, Opts::default()).is_none());
        // client max packet size is honored (min with ours)
        let c2 = Connection::new_server(&session_request(1, 300), 1, now, Opts::default()).unwrap();
        assert_eq!(c2.max_packet_size, 300);
    }
    #[test]
    fn stats_count_bytes_packets_and_pings() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        let before = c.stats();
        let p = pkt(0, &[0x01, 0x00, 9, 9]);
        c.process_packet(&p, now);
        c.tick(now);
        let s = c.stats();
        assert_eq!(s.recv_bytes - before.recv_bytes, p.len() as u64);
        assert_eq!(s.recv_packets - before.recv_packets, 1);
        assert!(s.sent_bytes > before.sent_bytes, "the ack went out");
        assert_eq!((s.min_ping, s.resent_packets), (0, 0));
    }

    #[test]
    fn packet_in_order_acks_and_delivers() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.process_packet(&pkt(0, &[0x01, 0x00, 9, 9]), now);
        assert_eq!(c.incoming.pop_front().unwrap(), vec![0x01, 0x00, 9, 9]);
        c.tick(now);
        assert_eq!(unwrap_out(&mut c), vec![vec![0, OP_ACK, 0, 0]]);
        // a past packet re-acks the last one
        c.process_packet(&pkt(0, &[1, 0]), now);
        c.tick(now);
        assert_eq!(unwrap_out(&mut c), vec![vec![0, OP_ACK, 0, 0]]);
        assert!(c.incoming.is_empty());
        // bad crc is dropped
        let mut bad = pkt(1, &[1, 0]);
        let n = bad.len();
        bad[n - 1] ^= 0xff;
        c.process_packet(&bad, now);
        assert!(c.incoming.is_empty());
    }

    #[test]
    fn out_of_order_is_queued_then_delivered() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.process_packet(&pkt(1, &[2, 0]), now);
        assert!(c.incoming.is_empty());
        c.tick(now);
        assert_eq!(unwrap_out(&mut c), vec![vec![0, OP_OUT_OF_ORDER_ACK, 0, 1]]);
        c.process_packet(&pkt(0, &[1, 0]), now);
        c.tick(now); // flushes ack 0, then drains the queue (ack 1 is held, as in C++ Process)
        c.tick(now);
        let got: Vec<_> = c.incoming.drain(..).collect();
        assert_eq!(got, vec![vec![1, 0], vec![2, 0]]);
        assert_eq!(
            unwrap_out(&mut c),
            vec![vec![0, OP_ACK, 0, 0], vec![0, OP_ACK, 0, 1]]
        );
    }

    /// A peer that sends every sequence but the next one, and oversized packets, has at most
    /// `MAX_HELD_PACKETS` packets of at most `MAX_HELD_LEN` bytes held; what is dropped gets no ack (it
    /// is sent again), and the held packets are delivered once the gap is filled.
    #[test]
    fn the_out_of_order_queue_is_bounded() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        // too long to hold
        c.process_packet(&pkt(5, &vec![7u8; MAX_HELD_LEN + 1]), now);
        assert!(c.streams[0].queue.is_empty());
        c.tick(now);
        assert!(unwrap_out(&mut c).is_empty(), "no ack for a dropped packet");
        for seq in 1..=9000u16 {
            c.process_packet(&pkt(seq, &[2, 0]), now);
        }
        assert_eq!(c.streams[0].queue.len(), MAX_HELD_PACKETS);
        assert!(c.streams[0].queue.contains_key(&(MAX_HELD_PACKETS as u16)));
        assert!(
            !c.streams[0]
                .queue
                .contains_key(&(MAX_HELD_PACKETS as u16 + 1))
        );
        // a packet that is held already is acked again
        c.tick(now);
        c.outgoing.clear();
        c.process_packet(&pkt(3, &[2, 0]), now);
        c.tick(now);
        assert_eq!(unwrap_out(&mut c), vec![vec![0, OP_OUT_OF_ORDER_ACK, 0, 3]]);
        // the gap is filled: everything held is delivered, in order
        c.process_packet(&pkt(0, &[1, 0]), now);
        for _ in 0..MAX_HELD_PACKETS + 2 {
            c.tick(now);
        }
        assert_eq!(c.incoming.len(), MAX_HELD_PACKETS + 1);
        assert!(c.streams[0].queue.is_empty());
        assert_eq!(c.streams[0].seq_in, MAX_HELD_PACKETS as u16 + 1);
    }

    /// CompareSequence's window: up to 10000 ahead is future, further is past; mirrored behind.
    #[test]
    fn sequence_window_edges() {
        assert_eq!(compare_sequence(0, 10000), Order::Future);
        assert_eq!(compare_sequence(0, 10001), Order::Past);
        assert_eq!(compare_sequence(10000, 0), Order::Past);
        assert_eq!(compare_sequence(10001, 0), Order::Future);
    }

    #[test]
    fn stat_request_and_response_record_the_peer_counts() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        for (op, at, sent, recv) in [
            (OP_SESSION_STAT_REQUEST, 24, 1u64 << 40 | 5, 6),
            (OP_SESSION_STAT_RESPONSE, 24, 7, 8),
        ] {
            let mut p = vec![0, op];
            p.resize(at, 0);
            p.extend(sent.to_be_bytes());
            p.extend(u64::to_be_bytes(recv));
            c.process_packet(&with_crc(p, 0xdeadbeef), now);
            let s = c.stats();
            assert_eq!(s.sync_remote_sent_packets, sent);
            assert_eq!(s.sync_remote_recv_packets, recv);
        }
    }

    #[test]
    fn backlog_counts_sent_held_and_unread() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.tick(now);
        assert_eq!(c.backlog(), 0);
        c.queue_packet(&[1, 1], now); // waits in the datagram buffer and for its ack
        c.queue_packet(&[1, 2], now);
        let buffered = c.held;
        assert_eq!(c.streams[0].sent.len(), 2);
        c.process_packet(&pkt(0, &[1, 3]), now); // unread; its ack joins the buffer
        assert_eq!(c.backlog(), 2 + c.held + 1);
        assert!(c.held > buffered);
    }

    #[test]
    fn only_a_session_request_opens_a_session() {
        let now = eq_clock::real::now();
        for i in [0, 1] {
            let mut r = session_request(1, 512);
            r[i] = 9;
            assert!(Connection::new_server(&r, 1, now, Opts::default()).is_none());
        }
    }

    #[test]
    fn short_and_look_alike_packets() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        // app data whose second byte is the keepalive opcode is still app data
        c.process_packet(&with_crc(vec![1, OP_KEEPALIVE], 0xdeadbeef), now);
        assert_eq!(c.incoming.pop_front().unwrap(), vec![1, OP_KEEPALIVE]);
        // a reliable packet with no payload is acked and takes its sequence number
        c.process_packet(&pkt(0, &[]), now);
        assert_eq!(c.streams[0].seq_in, 1);
        // a two byte protocol packet is handled
        c.process_packet(&with_crc(vec![0, OP_SESSION_DISCONNECT], 0xdeadbeef), now);
        assert_eq!(c.status, Status::Disconnecting);
        // while disconnecting a fragment is still taken (the C++ only turns away whole packets)
        let mut f = vec![0, OP_FRAGMENT, 0, 1];
        f.extend(100u32.to_be_bytes());
        c.process_packet(&with_crc(f, 0xdeadbeef), now);
        assert_eq!(c.streams[0].seq_in, 2);
    }

    #[test]
    fn crc_sizes() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.crc_bytes = 0;
        c.process_packet(&[1, 2], now);
        assert_eq!(c.incoming.pop_front().unwrap(), vec![1, 2]);
        c.crc_bytes = 4;
        c.process_packet(&[1, 2, 3], now); // shorter than the CRC
        assert!(c.incoming.is_empty());
        let mut p = vec![1, 2, 3];
        p.extend(crc32_keyed(&p, 0xdeadbeef).to_be_bytes());
        c.process_packet(&p, now);
        assert_eq!(c.incoming.pop_front().unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn app_combined_two_byte_length_with_one_ff() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        let mut p = vec![0, OP_APP_COMBINED, 2, 1, 1, 0xFF, 0x00, 0xFF];
        p.extend([1u8; 255]);
        c.process_packet(&with_crc(p, 0xdeadbeef), now);
        assert_eq!(c.incoming.len(), 2);
        assert_eq!(c.incoming[1].len(), 255);
    }

    /// `[0, OP_COMBINED]` around one protocol packet.
    fn combined(inner: Vec<u8>) -> Vec<u8> {
        let mut p = vec![0, OP_COMBINED, inner.len() as u8];
        p.extend(inner);
        p
    }

    #[test]
    fn nesting_limit_holds_inside_a_fragment() {
        let now = eq_clock::real::now();
        let app = vec![0, OP_APP_COMBINED, 2, 1, 1];
        // as a datagram: the third level is taken
        let mut c = server(now);
        c.process_packet(&with_crc(combined(combined(app.clone())), 0xdeadbeef), now);
        assert_eq!(c.incoming.len(), 1);
        // the same inside a fragment is one level deeper and dropped
        c.incoming.clear();
        let whole = combined(combined(app));
        let mut first = vec![0, OP_FRAGMENT, 0, 0];
        first.extend((whole.len() as u32).to_be_bytes());
        let mut rest = vec![0, OP_FRAGMENT, 0, 1];
        rest.extend(&whole);
        for f in [first, rest] {
            c.process_packet(&with_crc(f, 0xdeadbeef), now);
        }
        assert_eq!(c.streams[0].seq_in, 2);
        assert!(c.incoming.is_empty());
    }

    #[test]
    fn limits_are_inclusive() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        // the longest packet held out of order
        c.process_packet(&pkt(1, &vec![1; MAX_PACKET_SIZE as usize]), now);
        c.process_packet(&pkt(2, &vec![1; MAX_HELD_LEN - 4]), now);
        c.process_packet(&pkt(3, &vec![1; MAX_HELD_LEN - 3]), now);
        assert_eq!(c.streams[0].queue.len(), 2);
        // a fragment total of exactly the maximum is accepted
        let mut f = vec![0, OP_FRAGMENT, 0, 0];
        f.extend(c.opts.max_fragment_total.to_be_bytes());
        c.process_packet(&with_crc(f, 0xdeadbeef), now);
        assert_eq!(c.status, Status::Connected);
    }

    // The timers of the C++ connection loop: every limit is "longer than"
    #[test]
    fn keepalive_and_stale_timers() {
        let t0 = eq_clock::real::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut c = server(t0);
        c.outgoing.clear();
        assert!(c.tick(at(9000)));
        assert!(c.outgoing.is_empty());
        assert!(c.tick(at(9001)));
        // 2 bytes and the CRC
        assert_eq!(c.outgoing[0].len(), 4);
        assert_eq!(unwrap_out(&mut c), [vec![0, OP_KEEPALIVE]]);
        assert!(c.tick(at(60000)));
        assert!(!c.tick(at(60001)));

        let mut c = Connection::new_client(7, t0);
        c.outgoing.clear();
        assert!(c.tick(at(500)));
        assert!(c.outgoing.is_empty());
        assert!(c.tick(at(501)));
        assert_eq!(c.outgoing.len(), 1);
        assert!(c.tick(at(5000)));
        assert!(!c.tick(at(5001)));
    }

    #[test]
    fn close_says_goodbye_and_lingers() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.outgoing.clear();
        c.close(t0);
        assert_eq!(unwrap_out(&mut c)[0][1], OP_SESSION_DISCONNECT);
        assert!(c.tick(t0 + Duration::from_millis(1999)));
        assert!(!c.tick(t0 + Duration::from_millis(2001)));
    }

    #[test]
    fn data_budget_refills_each_tick_up_to_the_rate() {
        let t0 = eq_clock::real::now();
        let opts = Opts {
            outgoing_data_rate: 2.0,
            ..Opts::default()
        };
        let mut c = Connection::new_server(&session_request(1, 512), 0xdeadbeef, t0, opts).unwrap();
        c.process_packet(&session_request(1, 512), t0);
        c.queue_packet(&[1; 300], t0);
        c.flush(t0);
        let before = c.stats().datarate_remaining;
        c.tick(t0);
        // 16 ms (60 Hz) of 2 KB/s
        let added = c.stats().datarate_remaining - before;
        assert!((added - 0.032).abs() < 1e-9, "{added}");
        for _ in 0..100 {
            c.tick(t0);
        }
        assert_eq!(c.stats().datarate_remaining, 2.0);
        for _ in 0..8 {
            c.queue_packet(&[1; 300], t0);
            c.flush(t0);
        }
        assert_eq!(c.stats().dropped_datarate_packets, 2);
    }

    // InternalBufferedSend flushes only when the datagram would be longer than the maximum; a packet alone goes bare
    #[test]
    fn combined_datagram_may_fill_the_maximum() {
        let t0 = eq_clock::real::now();
        for (len, datagrams) in [(249, vec![512]), (250, vec![255, 256])] {
            let mut c = server(t0);
            c.outgoing.clear();
            c.queue_packet(&[1; 249], t0);
            c.queue_packet(&vec![1; len], t0);
            c.flush(t0);
            let got: Vec<usize> = c.outgoing.iter().map(Vec::len).collect();
            assert_eq!(got, datagrams);
        }
        // a 255 byte packet is still held back to be combined
        let mut c = server(t0);
        c.outgoing.clear();
        c.queue_packet(&[1; 251], t0);
        c.queue_packet(&[1; 10], t0);
        c.flush(t0);
        assert_eq!(c.outgoing.iter().map(Vec::len).collect::<Vec<_>>(), [275]);
    }

    // ProcessPacket: keepalives and bad CRCs count at wire size, the rest after decoding
    #[test]
    fn bytes_after_decode_counts_each_datagram_once() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.encode_passes = [ENCODE_COMPRESSION, 0];
        let mut count = |p: &[u8]| {
            let before = c.stats().bytes_after_decode;
            c.process_packet(p, t0);
            c.stats().bytes_after_decode - before
        };
        assert_eq!(count(&[0, OP_KEEPALIVE]), 2);
        assert_eq!(count(&session_request(1, 512)), 14);
        assert_eq!(count(&[0, OP_PACKET, 9, 9, 9, 9]), 6);
        // a stored (0xa5) body of five bytes: the marker and the CRC do not count
        let mut wire = vec![0, OP_PACKET, 0xa5, 0, 0, 1, 2, 3];
        let crc = crc32_keyed(&wire, 0xdeadbeef) as u16;
        wire.extend(crc.to_be_bytes());
        assert_eq!(count(&wire), 7);
    }

    #[test]
    fn send_encodes_compression_in_either_place_and_four_byte_crc() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.encode_passes = [ENCODE_XOR, ENCODE_COMPRESSION];
        c.crc_bytes = 4;
        c.outgoing.clear();
        let (before, sent) = (c.stats().bytes_before_encode, c.stats().sent_bytes);
        c.queue_packet(&[1; 100], t0);
        c.flush(t0);
        assert_eq!(c.stats().bytes_before_encode, before + 104);
        assert_eq!(c.stats().sent_bytes, sent + 104);
        let wire = c.outgoing.remove(0);
        let (body, crc) = wire.split_at(wire.len() - 4);
        assert_eq!(crc, crc32_keyed(body, 0xdeadbeef).to_be_bytes());
        // compression was last, so it comes off first
        assert_eq!(body[2], 0x5a);
        let mut plain = body.to_vec();
        decompress(&mut plain, 2);
        xor_decode(&mut plain, 2, 0xdeadbeef);
        assert_eq!(&plain[4..], [1; 100]);
    }

    #[test]
    fn stored_body_of_one_byte_decompresses() {
        let mut p = vec![0, OP_PACKET, 0xa5, 7];
        decompress(&mut p, 2);
        assert_eq!(p, [0, OP_PACKET, 7]);
    }

    // ProcessResend: the counters, and MAX_CLIENT_RECV_PACKETS / BYTES_PER_WINDOW
    #[test]
    fn resend_counts_by_kind_and_stops_at_the_window() {
        let t0 = eq_clock::real::now();
        // past the first delay: 500 ms rolling ping * 1.25 + 30
        let later = t0 + Duration::from_millis(656);
        let resent = |packets: &[usize]| {
            let mut c = server(t0);
            for &n in packets {
                c.queue_packet(&vec![1; n], t0);
            }
            c.tick(t0);
            assert_eq!(c.stats().resent_packets, 0);
            c.tick(later);
            let s = c.stats();
            (s.resent_packets, s.resent_full, s.resent_fragments)
        };
        assert_eq!(resent(&[10, 1200]), (4, 1, 3));
        assert_eq!(resent(&[10; 301]), (300, 300, 0));
        // fragments of 509 bytes: 282 of them are the first to reach 140 KB
        assert_eq!(resent(&[200_000]), (282, 0, 282));
    }

    // Ack(stream): the acknowledgement names the stream it is for
    #[test]
    fn acks_carry_the_stream_number() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.outgoing.clear();
        for seq in [0, 5] {
            let p = vec![0, OP_PACKET + 1, 0, seq, 1, 0];
            c.process_packet(&with_crc(p, 0xdeadbeef), t0);
        }
        c.flush(t0);
        let ops: Vec<u8> = unwrap_out(&mut c).iter().map(|p| p[1]).collect();
        assert_eq!(ops, [OP_ACK + 1, OP_OUT_OF_ORDER_ACK + 1]);
    }

    // OutOfOrderAck: rolling ping = (2 * rolling + round trip) / 3, from 500
    #[test]
    fn out_of_order_ack_moves_the_rolling_ping() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.queue_packet(&[1, 0], t0);
        let ack = with_crc(vec![0, OP_OUT_OF_ORDER_ACK, 0, 0], 0xdeadbeef);
        c.process_packet(&ack, t0 + Duration::from_millis(200));
        assert_eq!(c.stats().avg_ping, 400);
        assert_eq!(c.unacked(), 0);
    }

    #[test]
    fn sequence_compare_wraps() {
        assert_eq!(compare_sequence(65535, 0), Order::Future);
        assert_eq!(compare_sequence(0, 65535), Order::Past);
        assert_eq!(compare_sequence(5, 6), Order::Future);
        assert_eq!(compare_sequence(5, 4), Order::Past);
    }

    #[test]
    fn combined_and_app_combined() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        let a = pkt(0, &[1, 0]);
        let a = &a[..a.len() - 2];
        let mut comb = vec![0, OP_COMBINED, a.len() as u8];
        comb.extend_from_slice(a);
        comb.extend([3, 0x05, 0x00, 7]); // app packet without sequence (raw)
        c.process_packet(&with_crc(comb, 0xdeadbeef), now);
        assert_eq!(
            c.incoming.drain(..).collect::<Vec<_>>(),
            vec![vec![1, 0], vec![5, 0, 7]]
        );
        // app combined: 1 byte len, 3 byte len form
        let mut ac = vec![0, OP_APP_COMBINED, 2, 7, 0, 0xFF, 0x00, 0x03, 8, 0, 1];
        c.process_packet(&with_crc(ac.clone(), 0xdeadbeef), now);
        assert_eq!(
            c.incoming.drain(..).collect::<Vec<_>>(),
            vec![vec![7, 0], vec![8, 0, 1]]
        );
        // truncated sub packet: no panic, nothing past the end
        ac.truncate(9);
        c.process_packet(&with_crc(ac, 0xdeadbeef), now);
        assert_eq!(c.incoming.drain(..).collect::<Vec<_>>(), vec![vec![7, 0]]);
    }

    /// AppCombined holding `inner` (4-byte length form).
    fn app_combined(inner: &[u8]) -> Vec<u8> {
        let mut p = vec![0, OP_APP_COMBINED, 0xFF, 0xFF, 0xFF];
        p.extend((inner.len() as u32).to_be_bytes());
        p.extend_from_slice(inner);
        p
    }

    #[test]
    fn nested_reliable_packets_are_bounded() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        // Packet(seq 0) > Packet(seq 1) > app: within the limit
        let mut p = vec![0, OP_PACKET, 0, 0, 0, OP_PACKET, 0, 1];
        p.extend([3, 0]);
        c.process_packet(&with_crc(p, 0xdeadbeef), now);
        assert_eq!(c.incoming.drain(..).collect::<Vec<_>>(), vec![vec![3, 0]]);
        // 200k nested headers, each with the next expected sequence: dropped, no stack overflow
        let mut p = vec![];
        for i in 0..200_000u32 {
            p.extend([0, OP_PACKET]);
            p.extend(((i + 2) as u16).to_be_bytes());
        }
        p.extend([1, 0]);
        c.process_packet(&with_crc(p, 0xdeadbeef), now);
        assert!(c.incoming.is_empty());
    }

    #[test]
    fn nesting_is_bounded() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        // what clients send: Combined > Packet > AppCombined > app packets
        let a = pkt(0, &app_combined(&[7, 0]));
        let a = &a[..a.len() - 2];
        let mut comb = vec![0, OP_COMBINED, a.len() as u8];
        comb.extend_from_slice(a);
        c.process_packet(&with_crc(comb.clone(), 0xdeadbeef), now);
        assert_eq!(c.incoming.drain(..).collect::<Vec<_>>(), vec![vec![7, 0]]);
        // padding as the last level (Combined > Packet > AppCombined > Padding) is delivered;
        // padding delivers everything after its first byte: [0, OP_PADDING, 9] -> app [0, 9]
        let padded = [0, OP_PADDING, 9];
        let mut ac = vec![0, OP_APP_COMBINED, padded.len() as u8];
        ac.extend_from_slice(&padded);
        let b = pkt(1, &ac);
        let b = &b[..b.len() - 2];
        let mut comb_pad = vec![0, OP_COMBINED, b.len() as u8];
        comb_pad.extend_from_slice(b);
        c.process_packet(&with_crc(comb_pad, 0xdeadbeef), now);
        assert_eq!(c.incoming.drain(..).collect::<Vec<_>>(), vec![vec![0, 9]]);
        // one level deeper is dropped. A fresh connection each time, so sequence 0 is the next
        // expected one in both and only the depth decides (a dropped reliable packet still
        // consumes its sequence, so the same connection could not show the difference).
        let mut deeper = vec![0, OP_COMBINED, comb.len() as u8];
        deeper.extend_from_slice(&comb);
        let mut c2 = server(now);
        c2.process_packet(&with_crc(deeper, 0xdeadbeef), now);
        assert!(c2.incoming.is_empty());
        let mut c3 = server(now);
        c3.process_packet(&with_crc(comb.clone(), 0xdeadbeef), now);
        assert_eq!(c3.incoming.drain(..).collect::<Vec<_>>(), vec![vec![7, 0]]);
        // a deep nest in one large payload does not overflow the stack (the C++ recurses)
        const N: u32 = 200_000;
        let mut p = vec![];
        for d in 0..N {
            p.extend([0, OP_APP_COMBINED, 0xFF, 0xFF, 0xFF]);
            p.extend((2 + 9 * (N - 1 - d)).to_be_bytes());
        }
        p.extend([1, 0]);
        c.process_packet(&with_crc(p, 0xdeadbeef), now);
        assert!(c.incoming.is_empty());
    }

    #[test]
    fn keepalive_ignored_stat_request_answered() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.process_packet(&[0, OP_KEEPALIVE], now);
        assert!(c.outgoing.is_empty());
        let mut st = vec![0, OP_SESSION_STAT_REQUEST, 0xAB, 0xCD];
        st.extend([0u8; 20]);
        st.extend(5u64.to_be_bytes());
        st.extend(6u64.to_be_bytes());
        c.process_packet(&with_crc(st, 0xdeadbeef), now);
        let out = unwrap_out(&mut c);
        assert_eq!(out[0].len(), 40);
        assert_eq!(&out[0][..4], &[0, OP_SESSION_STAT_RESPONSE, 0xAB, 0xCD]);
        assert_eq!(&out[0][8..16], &5u64.to_be_bytes());
        assert_eq!(&out[0][16..24], &6u64.to_be_bytes());
    }

    #[test]
    fn disconnect_and_padding() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.process_packet(&with_crc(vec![0, OP_PADDING, 7], 0xdeadbeef), now); // app [0, 7] padded
        assert_eq!(c.incoming.pop_front().unwrap(), vec![0, 7]);
        let mut d = vec![0, OP_SESSION_DISCONNECT];
        d.extend(0x01020304u32.to_be_bytes());
        c.process_packet(&with_crc(d.clone(), 0xdeadbeef), now);
        assert_eq!(c.status, Status::Disconnecting);
        assert_eq!(unwrap_out(&mut c), vec![d.clone()]);
        assert!(!c.tick(now));
        assert_eq!(c.status, Status::Disconnected);
        assert_eq!(out_of_session(), vec![0, 0x1d, 0, 0, 0, 0]);
    }

    #[test]
    fn fragments_round_trip_both_directions() {
        let now = eq_clock::real::now();
        let mut tx = server(now);
        tx.outgoing.clear();
        let big: Vec<u8> = (0..1200u32).map(|i| (i % 251) as u8 + 1).collect();
        tx.queue_packet(&big, now);
        tx.tick(now);
        let frames = std::mem::take(&mut tx.outgoing);
        assert_eq!(frames.len(), 3); // 501 + 505 + 194
        assert!(frames.iter().all(|f| f.len() <= 512));
        assert_eq!(be32(&frames[0], 4), 1200);
        // feed them, out of order, to a second session with the same key
        let mut rx = server(now);
        rx.process_packet(&frames[1], now);
        rx.process_packet(&frames[0], now);
        assert!(rx.incoming.is_empty(), "needs all fragments");
        rx.process_packet(&frames[2], now);
        rx.tick(now);
        assert_eq!(rx.incoming.pop_front().unwrap(), big);
    }

    #[test]
    fn fragment_cap_is_an_option() {
        let now = eq_clock::real::now();
        let first = |total: u32| {
            let mut f = vec![0, OP_FRAGMENT, 0, 0];
            f.extend(total.to_be_bytes());
            f.extend([0u8; 8]);
            with_crc(f, 0xdeadbeef)
        };
        let ucs = Opts {
            max_fragment_total: 64 * 1024,
            ..Opts::default()
        };
        let mut c = Connection::new_server(&session_request(0x01020304, 512), 0xdeadbeef, now, ucs)
            .unwrap();
        c.process_packet(&session_request(0x01020304, 512), now);
        c.process_packet(&first(64 * 1024 + 1), now);
        assert_eq!(c.status, Status::Disconnecting);
        // the loginserver default (1 MiB) takes the same fragment
        let mut c = server(now);
        c.process_packet(&first(64 * 1024 + 1), now);
        assert_eq!(c.status, Status::Connected);
    }

    #[test]
    fn resend_delays_are_options() {
        let t0 = eq_clock::real::now();
        // ucs's ruletypes.h defaults: base 100, factor 1.5, min 300, max 5000
        let ucs = Opts {
            resend_delay_ms: 100.0,
            resend_delay_factor: 1.5,
            resend_delay_min: 300,
            resend_delay_max: 5000,
            ..Opts::default()
        };
        let mut c =
            Connection::new_server(&session_request(0x01020304, 512), 0xdeadbeef, t0, ucs).unwrap();
        c.process_packet(&session_request(0x01020304, 512), t0);
        c.queue_packet(&[1, 0, 1], t0);
        c.tick(t0);
        c.outgoing.clear();
        // clamp(500 * 1.5 + 100) = 850ms, where the default gives 655ms
        c.tick(t0 + Duration::from_millis(800));
        c.tick(t0 + Duration::from_millis(801));
        assert!(c.outgoing.is_empty());
        c.tick(t0 + Duration::from_millis(900));
        c.tick(t0 + Duration::from_millis(901));
        assert_eq!(unwrap_out(&mut c), vec![vec![0, 9, 0, 0, 1, 0, 1]]);
    }

    #[test]
    fn outgoing_data_rate_budget() {
        // world: Network:ClientDataRate KB/s; 0 (every other caller) never drops
        let t0 = eq_clock::real::now();
        let opts = Opts {
            outgoing_data_rate: 1.0,
            ..Opts::default()
        };
        let mut c = Connection::new_server(&session_request(0x01020304, 512), 0xdeadbeef, t0, opts)
            .unwrap();
        c.process_packet(&session_request(0x01020304, 512), t0);
        c.outgoing.clear();
        // budget starts at 1.0 KB: three 304-byte datagrams fit (0.30 KB each), the fourth is dropped
        for _ in 0..4 {
            c.queue_packet(&[1; 300], t0);
            c.flush(t0);
        }
        assert_eq!(c.outgoing.len(), 3);
        c.outgoing.clear();
        // one tick adds 16 ms worth (0.016 KB): not enough for another 300 bytes
        c.tick(t0);
        assert!(c.outgoing.iter().all(|p| p.len() < 300));
        let mut d = server(t0);
        d.outgoing.clear();
        for _ in 0..4 {
            d.queue_packet(&[1; 300], t0);
            d.flush(t0);
        }
        assert_eq!(d.outgoing.len(), 4);
    }

    #[test]
    fn huge_fragment_total_closes() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        let mut f = vec![0, OP_FRAGMENT, 0, 0];
        f.extend(u32::MAX.to_be_bytes());
        c.process_packet(&with_crc(f, 0xdeadbeef), now);
        assert_eq!(c.status, Status::Disconnecting);
    }

    #[test]
    fn flush_held_sends_what_waits_for_the_tick() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.queue_packet(&[1, 0, 2, 3], now);
        assert!(c.outgoing.is_empty(), "held to be combined");
        c.flush_held(now);
        assert_eq!(unwrap_out(&mut c).len(), 1);
    }

    #[test]
    fn small_packets_are_combined_on_flush() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        c.outgoing.clear();
        c.queue_packet(&[1, 0, 1], now);
        c.queue_packet(&[2, 0, 2], now);
        assert!(c.outgoing.is_empty(), "held until the tick");
        c.tick(now);
        assert_eq!(c.outgoing.len(), 1);
        assert_eq!(&c.outgoing[0][..2], &[0, OP_COMBINED]);
        assert_eq!(
            unwrap_out(&mut c),
            vec![vec![0, 9, 0, 0, 1, 0, 1], vec![0, 9, 0, 1, 2, 0, 2]]
        );
    }

    #[test]
    fn resend_until_acked_then_timeout() {
        let t0 = eq_clock::real::now();
        let mut c = server(t0);
        c.queue_packet(&[1, 0, 1], t0);
        c.tick(t0);
        c.outgoing.clear();
        // initial resend delay: clamp(500 * 1.25 + 30) = 655ms
        c.tick(t0 + Duration::from_millis(600));
        assert!(c.outgoing.is_empty());
        c.tick(t0 + Duration::from_millis(700));
        c.tick(t0 + Duration::from_millis(701)); // resends are buffered and flushed on the next tick
        assert_eq!(unwrap_out(&mut c), vec![vec![0, 9, 0, 0, 1, 0, 1]]);
        // ack removes it
        c.process_packet(
            &with_crc(vec![0, OP_ACK, 0, 0], 0xdeadbeef),
            t0 + Duration::from_millis(710),
        );
        assert_eq!(c.unacked(), 0);
        // an unacked packet for 30s closes the session
        c.queue_packet(&[1, 0, 2], t0);
        let late = t0 + Duration::from_millis(30_001);
        c.process_packet(&[0, OP_KEEPALIVE], late); // keep it from going stale
        c.tick(late);
        assert_eq!(c.status, Status::Disconnecting);
    }

    /// Every datagram of a scripted session, byte for byte: the digests were taken from the send
    /// path before it was made to reuse its buffers.
    #[test]
    fn the_datagrams_of_a_scripted_session_do_not_change() {
        let digests: Vec<(u32, usize)> = [ENCODE_NONE, ENCODE_COMPRESSION, ENCODE_XOR]
            .into_iter()
            .map(scripted_session)
            .collect();
        assert_eq!(
            digests,
            [(1194667511, 6588), (923381909, 6588), (1101613517, 6588)]
        );
    }

    /// Sends, ticks, acks and resends at fixed times: (CRC of all that went out and of the
    /// stream's counters, datagrams).
    fn scripted_session(pass: u8) -> (u32, usize) {
        let t0 = eq_clock::real::now();
        let req = session_request(0x01020304, 512);
        let opts = Opts {
            encode_passes: [pass, ENCODE_NONE],
            ..Opts::default()
        };
        let mut c = Connection::new_server(&req, 0xdeadbeef, t0, opts).unwrap();
        c.process_packet(&req, t0);
        let mut seed = 0x9e37_79b9u32;
        let mut next = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let mut all = crc32fast::Hasher::new();
        let mut count = 0;
        let mut now = t0;
        let mut seq = 0u16;
        for round in 0..3000u32 {
            for _ in 0..next(5) {
                let len = match next(20) {
                    0 => 200 + next(120),
                    1 => 495 + next(20),
                    2 => 600 + next(3000),
                    _ => 1 + next(80),
                };
                let noise = next(3) == 0;
                let mut app: Vec<u8> = (0..len)
                    .map(|i| if noise { next(256) } else { i / 7 } as u8)
                    .collect();
                if next(16) == 0 {
                    app[0] = 0;
                } else {
                    app[0] |= 1;
                }
                c.queue_packet(&app, now);
                seq = c.streams[0].seq_out;
            }
            now += Duration::from_millis(u64::from(next(40)));
            // the peer acknowledges some of it, and now and then goes quiet for a resend
            if round % 400 < 300 {
                let ack = seq.wrapping_sub(1 + next(6) as u16);
                let op = if next(8) == 0 {
                    OP_OUT_OF_ORDER_ACK
                } else {
                    OP_ACK
                };
                let mut p = vec![0, op];
                p.extend(ack.to_be_bytes());
                if pass == ENCODE_COMPRESSION {
                    compress(&mut p, 2);
                } else if pass == ENCODE_XOR {
                    xor_encode(&mut p, 2, 0xdeadbeef);
                }
                c.process_packet(&with_crc(p, 0xdeadbeef), now);
            }
            c.tick(now);
            for d in c.outgoing.drain(..) {
                all.update(&(d.len() as u32).to_le_bytes());
                all.update(&d);
                count += 1;
            }
        }
        let s = c.stats();
        for v in [
            s.min_ping,
            s.max_ping,
            s.last_ping,
            s.avg_ping,
            s.sent_bytes,
            s.bytes_before_encode,
            s.resent_packets,
            c.unacked() as u64,
        ] {
            all.update(&v.to_le_bytes());
        }
        assert_eq!(c.status, Status::Connected);
        assert!(s.resent_packets > 0 && count > 2000);
        (all.finalize(), count)
    }

    #[test]
    fn ack_covers_all_older() {
        let now = eq_clock::real::now();
        let mut c = server(now);
        for i in 0..5u8 {
            c.queue_packet(&[1, 0, i], now);
        }
        c.process_packet(
            &with_crc(vec![0, OP_OUT_OF_ORDER_ACK, 0, 4], 0xdeadbeef),
            now,
        );
        assert_eq!(c.unacked(), 4);
        c.process_packet(&with_crc(vec![0, OP_ACK, 0, 2], 0xdeadbeef), now);
        assert_eq!(c.unacked(), 1);
    }

    #[test]
    fn client_mode_connects() {
        let now = eq_clock::real::now();
        let mut cl = Connection::new_client(77, now);
        let req = cl.outgoing.pop().unwrap();
        let mut sv = Connection::new_server(&req, 0x1234, now, Opts::default()).unwrap();
        sv.process_packet(&req, now);
        cl.process_packet(&sv.outgoing.pop().unwrap(), now);
        assert_eq!(cl.status, Status::Connected);
        assert_eq!(cl.encode_key, 0x1234);
        cl.queue_packet(&[1, 0, 2, 0, 0, 0], now);
        cl.tick(now);
        sv.process_packet(&cl.outgoing.pop().unwrap(), now);
        assert_eq!(sv.incoming.pop_front().unwrap(), vec![1, 0, 2, 0, 0, 0]);
    }

    /// The client side of a session (the peer is a server, but a spoofed or corrupt reply must not panic).
    #[test]
    fn hostile_replies_never_panic_a_client_session() {
        use rand::{Rng, SeedableRng};
        let now = eq_clock::real::now();
        let mut rng = rand::rngs::StdRng::seed_from_u64(11);
        for _ in 0..5000 {
            let mut c = Connection::new_client(77, now);
            for _ in 0..20 {
                let n = rng.random_range(0..40);
                let mut d: Vec<u8> = (0..n).map(|_| rng.random()).collect();
                if n >= 2 && rng.random_bool(0.8) {
                    d[0] = 0;
                    d[1] = rng.random_range(0..0x20);
                }
                c.process_packet(&d, now);
                c.process_packet(&with_crc(d, c.encode_key), now);
                c.tick(now);
                c.incoming.clear();
                c.outgoing.clear();
            }
        }
    }

    #[test]
    fn malformed_input_never_panics() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let now = eq_clock::real::now();
        for _ in 0..20000 {
            let mut c = server(now);
            let n = rng.random_range(0..40);
            let mut d: Vec<u8> = (0..n).map(|_| rng.random()).collect();
            if n >= 2 && rng.random_bool(0.7) {
                d[0] = 0;
                d[1] = rng.random_range(0..0x20);
            }
            let d = if rng.random_bool(0.5) {
                with_crc(d, 0xdeadbeef)
            } else {
                d
            };
            c.process_packet(&d, now);
            c.tick(now);
        }
    }

    /// One protocol packet a hostile peer could build, before the encoding and the CRC.
    fn hostile_packet(rng: &mut rand::rngs::StdRng, depth: u8) -> Vec<u8> {
        use rand::Rng;
        let seq = |rng: &mut rand::rngs::StdRng| -> u16 {
            match rng.random_range(0..8) {
                0..=3 => rng.random_range(0..6),
                4 => rng.random_range(0..600),
                5 => 0xFFFF - rng.random_range(0..4),
                6 => 0x8000 + rng.random_range(0..3),
                _ => rng.random(),
            }
        };
        let app = |rng: &mut rand::rngs::StdRng| -> Vec<u8> {
            let n = match rng.random_range(0..6) {
                0 => 0,
                1 => 1,
                2 => rng.random_range(0..600),
                _ => rng.random_range(0..40),
            };
            (0..n).map(|_| rng.random()).collect()
        };
        let stream = |rng: &mut rand::rngs::StdRng| -> u8 { rng.random_range(0..4) };
        match rng.random_range(0..14) {
            0 | 1 => {
                let mut p = vec![0, OP_PACKET + stream(rng)];
                p.extend(seq(rng).to_be_bytes());
                p.extend(app(rng));
                p
            }
            2..=4 => {
                let mut p = vec![0, OP_FRAGMENT + stream(rng)];
                p.extend(seq(rng).to_be_bytes());
                // a first fragment carries the total: honest, tiny, huge or missing
                match rng.random_range(0..6) {
                    0 => p.extend(0u32.to_be_bytes()),
                    1 => p.extend(u32::MAX.to_be_bytes()),
                    2 => p.extend(rng.random_range(0..5000u32).to_be_bytes()),
                    3 => p.extend(rng.random::<u32>().to_be_bytes()),
                    _ => {}
                }
                p.extend(app(rng));
                p
            }
            5 | 6 if depth < 5 => {
                let mut p = vec![0, OP_COMBINED];
                for _ in 0..rng.random_range(0..6) {
                    let sub = hostile_packet(rng, depth + 1);
                    // the length byte tells the truth or lies
                    let n = match rng.random_range(0..6) {
                        0 => rng.random(),
                        _ => sub.len().min(255) as u8,
                    };
                    p.push(n);
                    p.extend(&sub[..sub.len().min(255)]);
                }
                p
            }
            7 | 8 if depth < 5 => {
                let mut p = vec![0, OP_APP_COMBINED];
                for _ in 0..rng.random_range(0..6) {
                    let sub = if rng.random_bool(0.5) {
                        hostile_packet(rng, depth + 1)
                    } else {
                        app(rng)
                    };
                    match rng.random_range(0..6) {
                        0 => {
                            p.push(0xFF);
                            p.extend((sub.len() as u16).to_be_bytes());
                        }
                        1 => {
                            p.extend([0xFF, 0xFF, 0xFF]);
                            p.extend(rng.random::<u32>().to_be_bytes());
                        }
                        2 => {
                            p.extend([0xFF, 0xFF, 0xFF]);
                            p.extend((sub.len() as u32).to_be_bytes());
                        }
                        3 => p.push(rng.random()),
                        _ => p.push(sub.len().min(254) as u8),
                    }
                    p.extend(&sub);
                }
                p
            }
            9 => {
                let mut p = vec![0, OP_ACK + stream(rng)];
                p.extend(seq(rng).to_be_bytes());
                p
            }
            10 => {
                let mut p = vec![0, OP_OUT_OF_ORDER_ACK + stream(rng)];
                p.extend(seq(rng).to_be_bytes());
                p
            }
            11 => {
                let op = [
                    OP_SESSION_REQUEST,
                    OP_SESSION_RESPONSE,
                    OP_SESSION_DISCONNECT,
                    OP_SESSION_STAT_REQUEST,
                    OP_SESSION_STAT_RESPONSE,
                    OP_PADDING,
                    OP_KEEPALIVE,
                    OP_OUTBOUND_PING,
                    OP_OUT_OF_SESSION,
                ][rng.random_range(0..9)];
                let mut p = vec![0, op];
                if rng.random_bool(0.5) {
                    // the connect code of the session, where a request or a response has it
                    p.extend([0, 0, 0, 2]);
                    p.extend(0x0102_0304u32.to_be_bytes());
                    p.extend(0x0102_0304u32.to_be_bytes());
                }
                p.extend(app(rng));
                p
            }
            12 => {
                let mut p = vec![0, rng.random()];
                p.extend(app(rng));
                p
            }
            // an application packet without a protocol header
            _ => {
                let mut p = app(rng);
                if let Some(b) = p.first_mut() {
                    *b |= 1;
                }
                p
            }
        }
    }

    /// A hostile peer in an established session: sequences of well-formed and malformed protocol packets
    /// (reliable packets and fragments on every stream with sequences in order, far ahead and at the
    /// wrap; totals of 0 and 4 GiB; combined packets whose lengths lie; nesting; acks for what was never
    /// sent), with every pair of encoding passes, a right or wrong CRC and the clock running into the
    /// timeouts. Nothing may panic, and what the session holds stays bounded. `SFUZZ_CONNS` (default 400)
    /// sessions of 150 packets.
    #[test]
    fn a_hostile_peer_never_panics_the_stream() {
        use rand::{Rng, SeedableRng};
        let conns: u64 = std::env::var("SFUZZ_CONNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(400);
        let t0 = eq_clock::real::now();
        let (mut worst_in, mut worst_out) = (0usize, 0usize);
        for seed in 0..conns {
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            let mut c = server(t0);
            c.encode_passes = [
                [ENCODE_NONE, ENCODE_COMPRESSION, ENCODE_XOR][rng.random_range(0..3)],
                [ENCODE_NONE, ENCODE_COMPRESSION, ENCODE_XOR][rng.random_range(0..3)],
            ];
            // most sessions are read by the server as it goes; some are never drained
            let drained = rng.random_range(0..4) != 0;
            let mut now = t0;
            for _ in 0..150 {
                now += std::time::Duration::from_millis(match rng.random_range(0..10) {
                    0 => 5000,
                    1 => 600,
                    _ => 10,
                });
                let mut p = hostile_packet(&mut rng, 1);
                if can_be_encoded(&p) {
                    for pass in c.encode_passes {
                        let off = if p[0] == 0 { 2 } else { 1 };
                        match pass {
                            ENCODE_COMPRESSION if rng.random_range(0..8) != 0 => {
                                compress(&mut p, off)
                            }
                            ENCODE_XOR => xor_encode(&mut p, off, c.encode_key),
                            _ => {}
                        }
                    }
                    if rng.random_range(0..10) != 0 {
                        p = with_crc(p, c.encode_key);
                    }
                }
                c.process_packet(&p, now);
                c.tick(now);
                if drained {
                    c.incoming.clear();
                    c.outgoing.clear();
                }
                let held_in: usize = c.incoming.iter().map(Vec::len).sum();
                let held_out: usize = c.outgoing.iter().map(Vec::len).sum();
                worst_in = worst_in.max(held_in);
                worst_out = worst_out.max(held_out);
            }
        }
        eprintln!("most held: {worst_in} bytes in, {worst_out} bytes out");
        // 150 datagrams of at most 4 KiB after inflating
        assert!(worst_in <= 150 * 5000, "{worst_in} bytes of packets held");
        assert!(worst_out <= 150 * 5000, "{worst_out} bytes of answers held");
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn inflate_reads_zlib_streams() {
        // zlib.compress(data, 1): the zlib deflateInit(Z_BEST_SPEED) + deflate(Z_FINISH) the C++
        // Deflate() runs (Python links the same zlib)
        let cases: [(Vec<u8>, &str); 3] = [
            (
                (0..40u8).collect::<Vec<_>>().repeat(3),
                "78016360646266616563e7e0e4e2e6e1e5e317101412161115139790949296919593575054525651555367a0b23a00eb130925",
            ),
            (vec![b'A'; 31], "78017374c40b007e0f07e0"),
            (
                b"hello world, this is a zone packet that is long enough".to_vec(),
                "7801cb48cdc9c95728cf2fca49d15128c9c82c5600a24485aafcbc548582c4e4ecd412a06862094834273f2f5d21352fbf343d030017a01395",
            ),
        ];
        for (plain, z) in cases {
            let mut p = vec![0x00, 0x09, 0x5a];
            p.extend(hex(z));
            decompress(&mut p, 2);
            assert_eq!(&p[..2], &[0x00, 0x09]);
            assert_eq!(&p[2..], &plain[..]);
            // what our deflate makes reads back to the same bytes; the flag follows the C++ rule
            // (compressed only when 1 + deflate size <= body size)
            let body = [&[0u8][..], &plain[..]].concat();
            let mut q = [&[0x41u8][..], &body[..]].concat();
            compress(&mut q, 1);
            let smaller = deflated(&body, 2048).len() < body.len();
            assert_eq!(q[1], if smaller { 0x5a } else { 0xa5 });
            decompress(&mut q, 1);
            assert_eq!(&q[1..], &body[..]);
        }
    }

    #[test]
    fn compress_round_trips_whatever_the_body() {
        // short, compressible (inflate buffer is 2048 bytes), noise (a body over the 2048 byte deflate buffer is not a real packet: the C++ sends its flag alone)
        let noise = |n: usize| -> Vec<u8> {
            (0..n as u32)
                .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                .collect()
        };
        for body in [
            vec![7; 10],
            vec![b'A'; 31],
            (0..400u32).map(|i| ((i * 7) % 23) as u8).collect(),
            noise(300),
            vec![3; 2000],
        ] {
            let mut p = [&[0x00u8, 0x09][..], &body[..]].concat();
            compress(&mut p, 2);
            decompress(&mut p, 2);
            assert_eq!(&p[..2], &[0x00, 0x09]);
            assert_eq!(&p[2..], &body[..]);
        }
    }

    #[test]
    fn compress_framing_matches_the_cpp() {
        // <= 30 bytes: 0xa5 + raw
        let mut p = vec![0, 0x09, 1, 2, 3];
        compress(&mut p, 2);
        assert_eq!(p, vec![0, 0x09, 0xa5, 1, 2, 3]);
        // incompressible (deflate not smaller): 0xa5 + raw
        let noise: Vec<u8> = (0..200u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
            .collect();
        let mut p = [vec![0x55], noise.clone()].concat();
        compress(&mut p, 1);
        assert_eq!(p[1], 0xa5);
        assert_eq!(&p[2..], &noise[..]);
        // decompress: unknown flag and short bodies are left alone; a bad stream keeps the header
        let mut p = vec![0, 0x09, 0x33, 1];
        decompress(&mut p, 2);
        assert_eq!(p, vec![0, 0x09, 0x33, 1]);
        let mut p = vec![0, 0x09, 0x5a];
        decompress(&mut p, 2);
        assert_eq!(p, vec![0, 0x09, 0x5a]);
        let mut p = vec![0, 0x09, 0x5a, 0xde, 0xad];
        decompress(&mut p, 2);
        assert_eq!(p, vec![0, 0x09]);
        let mut p = vec![0x12, 0xa5, 7, 8];
        decompress(&mut p, 1);
        assert_eq!(p, vec![0x12, 7, 8]);
    }

    #[test]
    fn xor_passes_match_the_cpp() {
        // ReliableStreamConnection::Encode on bytes 1..=11 with key 0x12345678 (computed with the C++
        // algorithm: running key = previous output word, tail XORed with the key's low byte)
        let mut b: Vec<u8> = (1..12).collect();
        xor_encode(&mut b, 0, 0x12345678);
        assert_eq!(b, hex("795437167c52301e757677"));
        xor_decode(&mut b, 0, 0x12345678);
        assert_eq!(b, (1..12).collect::<Vec<u8>>());
        xor_encode(&mut b, 20, 1); // offset past the end: nothing
    }

    #[test]
    fn compressed_session_round_trip() {
        let now = eq_clock::real::now();
        let opts = Opts {
            encode_passes: [ENCODE_COMPRESSION, ENCODE_NONE],
            ..Opts::default()
        };
        let mut srv = Connection::new_server(&session_request(7, 512), 0x1234, now, opts).unwrap();
        srv.process_packet(&session_request(7, 512), now);
        let resp = srv.outgoing.remove(0);
        // OP_SessionResponse advertises encode pass 1 = compression
        assert_eq!(&resp[..2], &[0, OP_SESSION_RESPONSE]);
        assert_eq!((resp[11], resp[12]), (ENCODE_COMPRESSION, ENCODE_NONE));
        let mut cli = Connection::new_client(7, now);
        cli.outgoing.clear();
        cli.process_packet(&resp, now);
        assert_eq!(cli.status, Status::Connected);
        // a big compressible app packet (fragmented) and a small one, both ways
        let big: Vec<u8> = [vec![0x41, 0x42], vec![7u8; 3000]].concat();
        srv.queue_packet(&big, now);
        srv.queue_packet(&[0x10, 0x20, 1], now);
        srv.tick(now);
        for d in srv.outgoing.drain(..) {
            if can_be_encoded(&d) && d[0] == 0 && d[1] == OP_PACKET {
                assert!(
                    d[2] == 0x5a || d[2] == 0xa5,
                    "body carries the compression flag"
                );
            }
            cli.process_packet(&d, now);
        }
        assert_eq!(cli.incoming.pop_front(), Some(big));
        assert_eq!(cli.incoming.pop_front(), Some(vec![0x10, 0x20, 1]));
        cli.queue_packet(&[0x33, 0x44, 9, 9, 9], now);
        cli.tick(now);
        for d in cli.outgoing.drain(..) {
            srv.process_packet(&d, now);
        }
        assert_eq!(srv.incoming.pop_front(), Some(vec![0x33, 0x44, 9, 9, 9]));
    }

    #[test]
    fn a_reused_compressor_makes_the_bytes_of_a_new_one() {
        for len in [31usize, 100, 400, 1500] {
            let body: Vec<u8> = (0..len as u32).map(|i| (i * i % 251) as u8).collect();
            let mut fresh = flate2::Compress::new(flate2::Compression::new(1), true);
            let mut want = Vec::with_capacity(4096);
            fresh
                .compress_vec(&body, &mut want, flate2::FlushCompress::Finish)
                .unwrap();
            assert_eq!(deflated(&body, 4096), want, "len {len}");
        }
    }

    /// `cargo test --release -p eq-stream -- --ignored --nocapture compress_cost`
    #[test]
    #[ignore = "timing"]
    fn compress_cost() {
        let body: Vec<u8> = (0..400u32).map(|i| (i % 17) as u8 + b'a').collect();
        let n = 20_000;
        let t = eq_clock::real::now();
        let mut total = 0;
        for _ in 0..n {
            let mut p = vec![0u8, 9];
            p.extend_from_slice(&body);
            compress(&mut p, 2);
            total += p.len();
        }
        let per = t.elapsed().as_nanos() as f64 / f64::from(n);
        let t = eq_clock::real::now();
        for _ in 0..n {
            let mut p = vec![0u8, 9, 0x5a];
            p.extend(deflated(&body, 2048));
            decompress(&mut p, 2);
            total += p.len();
        }
        let per_rt = t.elapsed().as_nanos() as f64 / f64::from(n);
        println!("compress 400 B: {per:.0} ns each; deflate+decompress: {per_rt:.0} ns ({total})");
    }

    /// Datagrams with a good CRC and any content: every protocol opcode, sequences around the expected
    /// one, fragment totals and sub packet lengths that do not match, nested and cut. Nothing may panic,
    /// and what a connection keeps stays within its limits. `SFUZZ_ITERS` (default 20000) and
    /// `SFUZZ_SEEDS` (default 4) size the run.
    #[test]
    fn any_datagram_is_survived_and_held_within_limits() {
        let env = |name: &str, default: u64| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        let (iters, seeds) = (env("SFUZZ_ITERS", 20_000), env("SFUZZ_SEEDS", 4));
        for seed in 1..=seeds {
            let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut r = move |n: u64| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % n.max(1)
            };
            let start = eq_clock::real::now();
            let opts = Opts {
                max_fragment_total: 4096,
                encode_passes: [
                    [ENCODE_NONE, ENCODE_COMPRESSION, ENCODE_XOR][(seed % 3) as usize],
                    ENCODE_NONE,
                ],
                ..Opts::default()
            };
            let mut c =
                Connection::new_server(&session_request(7, 512), 0xdeadbeef, start, opts).unwrap();
            for i in 0..iters {
                let now = start + Duration::from_millis(i);
                // a protocol packet, or `depth` of them inside one another
                let mut p: Vec<u8> = vec![];
                for _ in 0..1 + r(4) {
                    let inner = std::mem::take(&mut p);
                    let op = r(0x20) as u8;
                    p = vec![if r(8) == 0 { r(256) as u8 } else { 0 }, op];
                    let sid = usize::from(op.wrapping_sub(OP_PACKET) % 4);
                    match r(4) {
                        // a sequence near the expected one
                        0 | 1 => {
                            let near = c.streams[sid.min(3)].seq_in;
                            let seq = near.wrapping_add(r(5) as u16).wrapping_sub(r(2) as u16);
                            p.extend(seq.to_be_bytes());
                        }
                        // the length of a sub packet
                        2 => {
                            let n = inner.len() as u32 + r(3) as u32;
                            match r(3) {
                                0 => p.push(n as u8),
                                1 => {
                                    p.push(0xff);
                                    p.extend((n as u16).to_be_bytes());
                                }
                                _ => {
                                    p.extend([0xff; 3]);
                                    let n = [n, 0, u32::MAX, 0x8000_0000][r(4) as usize];
                                    p.extend(n.to_be_bytes());
                                }
                            }
                        }
                        _ => {}
                    }
                    // a fragment total
                    if r(3) == 0 {
                        let total = [0, 1, 100, 4096, 4097, u32::MAX][r(6) as usize];
                        p.extend(total.to_be_bytes());
                    }
                    p.extend(inner);
                    let extra = if r(16) == 0 { r(1100) } else { r(48) };
                    p.extend((0..extra).map(|_| r(256) as u8));
                }
                if r(10) == 0 {
                    p.truncate(r(p.len() as u64 + 1) as usize);
                }
                let d = if r(20) == 0 || (p.len() >= 2 && !can_be_encoded(&p)) {
                    p
                } else {
                    let mut p = p;
                    let off = if p.first() == Some(&0) { 2 } else { 1 };
                    match opts.encode_passes[0] {
                        ENCODE_COMPRESSION if r(4) != 0 => compress(&mut p, off),
                        ENCODE_XOR => xor_encode(&mut p, off, 0xdeadbeef),
                        _ => {}
                    }
                    with_crc(p, 0xdeadbeef)
                };
                c.process_packet(&d, now);
                if r(8) == 0 {
                    c.tick(now);
                }
                if r(64) == 0 {
                    c.queue_packet(&vec![1; r(2000) as usize], now);
                }
                for s in &c.streams {
                    assert!(s.queue.len() <= MAX_HELD_PACKETS);
                    assert!(s.queue.values().all(|q| q.len() <= MAX_HELD_LEN));
                    // the total, and at most the datagram that completes it
                    assert!(
                        s.frag.len() <= 4096 + 8192,
                        "seed {seed} iteration {i}: {}",
                        s.frag.len()
                    );
                }
                c.incoming.clear();
                c.outgoing.clear();
                // a closed session takes no more: the next datagrams go to a new one
                if matches!(c.status, Status::Disconnecting | Status::Disconnected) {
                    c = Connection::new_server(&session_request(7, 512), 0xdeadbeef, now, opts)
                        .unwrap();
                }
            }
        }
    }
}
