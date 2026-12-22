//! A hostile-input fuzz of the loginserver (test only).
//!
//! Clients in every login state and three world connections (one that has not identified, one that has,
//! one that is registered) get: application packets of every opcode name with random and extreme bodies,
//! raw datagrams (session requests, protocol opcodes, garbage) from known and new addresses, world messages
//! of every handled opcode with bodies of the usual sizes cut short or extended, and raw bytes on the
//! world link. Nothing may panic. `LFUZZ_ITERS` (default 20000) and `LFUZZ_SEEDS` (default 4) size the run.

use std::collections::BTreeMap;

use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const EXTREME: [u32; 14] = [
    0,
    1,
    2,
    0xFF,
    0x7FFF,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0xFFFF_FFFE,
    5,
    7,
    64,
    1_000_000,
];

thread_local! {
    static WHERE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn hook() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let loc = info
                .location()
                .map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_default();
            WHERE.with(|w| *w.borrow_mut() = format!("{loc}: {msg}"));
            prev(info);
        }));
    });
}

const STATES: [CStatus; 6] = [
    CStatus::NotSentSessionReady,
    CStatus::WaitingForLogin,
    CStatus::Checking,
    CStatus::CreatingAccount,
    CStatus::FailedToLogin,
    CStatus::LoggedIn,
];

fn addr_of(slot: usize) -> SocketAddr {
    ([192, 168, 1, 50], 4000 + slot as u16).into()
}

fn add_client(s: &mut Server, slot: usize) {
    let req = proto::session_request(1, 512);
    let conn = Connection::new_server(&req, 9, Instant::now(), proto::Opts::default()).unwrap();
    let status = STATES[slot % STATES.len()];
    let logged_in = status == CStatus::LoggedIn;
    s.clients.insert(
        (0, addr_of(slot)),
        Client {
            conn,
            serial: slot as u64,
            port: 0,
            status,
            base: [0; 10],
            account_id: if logged_in { 7 } else { 0 },
            account_name: if logged_in {
                "bob".into()
            } else {
                String::new()
            },
            loginserver: "local".into(),
            key: "ABCDEFGHIJ".into(),
            play_seq: 0,
            play_server: 0,
            gone: None,
        },
    );
}

type WorldRx = mpsc::UnboundedReceiver<Vec<u8>>;
/// one fuzz input: a call into the server
type Input = Box<dyn FnOnce(&mut Server)>;

/// world 1 has not identified, world 2 has, world 3 is registered as server id 2
fn add_world(s: &mut Server, id: u64) -> WorldRx {
    let (tx, rx) = mpsc::unbounded_channel();
    s.worlds.insert(
        id,
        WorldConn {
            tx: Some(tx),
            peer_ip: "10.0.0.9".into(),
            identified: id >= 2,
            logged_in: id == 3,
            long_name: "W".into(),
            short_name: "w".into(),
            reg: WorldReg {
                authorized: id == 3,
                id: if id == 3 { 2 } else { 0 },
                long_name: "W".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    rx
}

fn body(r: &mut Rng, sizes: &[usize]) -> Vec<u8> {
    let n = match r.below(5) {
        0 => r.below(40) as usize,
        1 => r.below(700) as usize,
        _ => {
            let base = sizes[r.below(sizes.len() as u64) as usize];
            match r.below(6) {
                0 => base.saturating_sub(1 + r.below(4) as usize),
                1 => base + 1 + r.below(8) as usize,
                _ => base,
            }
        }
    };
    let mut d: Vec<u8> = if r.below(3) == 0 {
        (0..n).map(|_| r.next() as u8).collect()
    } else {
        vec![0; n]
    };
    let mut at = 0;
    while at + 4 <= d.len() {
        if r.below(3) == 0 {
            let v = EXTREME[r.below(EXTREME.len() as u64) as usize];
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        at += if r.below(4) == 0 { 2 } else { 4 };
    }
    d
}

async fn one_seed(seed: u64, iters: usize, found: &mut BTreeMap<String, (u32, String)>) {
    hook();
    // a line for every malformed input: not printed
    eq_log::instance().discard_console(true);
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let (ev, mut ev_rx) = mpsc::unbounded_channel();
    let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let conf = include_str!("../tests/sod_opcodes.conf");
    let names: Vec<String> = conf
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(n, _)| n.trim().to_string())
        .filter(|n| n.starts_with("OP_"))
        .collect();
    let mut s = Server {
        ports: vec![Port {
            sock,
            version: Version::Sod,
            ops: Opcodes::parse(conf),
        }],
        clients: HashMap::new(),
        worlds: BTreeMap::new(),
        // nothing listens there: every query fails at once
        db: db::Db::connect("127.0.0.1", 1, "x", "x", "x", db::Tables::real()),
        opts: Opts {
            mode: 14,
            auto_create: seed.is_multiple_of(2),
            unregistered_allowed: true,
            dev_test_bottom: false,
            special_bottom: false,
            lspx: None,
        },
        show_player_count: seed.is_multiple_of(3),
        display_expansions: true,
        max_expansions: 0,
        allow_token_login: seed.is_multiple_of(2),
        reject_duplicates: seed.is_multiple_of(4),
        next_serial: 1000,
        checking: Default::default(),
        per_address: Default::default(),
        sessions_per_address: MAX_SESSIONS,
        ev,
    };
    let mut world_rx: Vec<WorldRx> = (1..=3).map(|id| add_world(&mut s, id)).collect();
    for slot in 0..STATES.len() {
        add_client(&mut s, slot);
    }
    const WORLD_OPS: [u16; 7] = [
        world::OP_NEW_LS_INFO,
        world::OP_LS_STATUS,
        world::OP_USER_TO_WORLD_RESP,
        world::OP_USER_TO_WORLD_RESP_LEG,
        world::OP_LS_ACCOUNT_UPDATE,
        world::OP_LS_CLIENT_AUTH,
        world::OP_USER_TO_WORLD_REQ,
    ];
    for i in 0..iters {
        let slot = r.below(STATES.len() as u64) as usize;
        let key = (0usize, addr_of(slot));
        let wid = 1 + r.below(3);
        let (desc, run): (String, Input) = match r.below(10) {
            // an application packet
            0..=3 => {
                let name = if r.below(8) == 0 {
                    String::new()
                } else {
                    names[r.below(names.len() as u64) as usize].clone()
                };
                let d = body(&mut r, &[2, 10, 12, 14, 16, 20, 40, 80, 160]);
                (
                    format!(
                        "client {slot} {name} len {} {:02x?}",
                        d.len(),
                        &d[..d.len().min(64)]
                    ),
                    Box::new(move |s| s.on_app(key, &name, &d)),
                )
            }
            // a datagram, from a client or from a new address
            4 | 5 => {
                let mut d = body(&mut r, &[2, 4, 8, 14, 20, 64, 512]);
                if d.len() >= 2 && r.below(3) != 0 {
                    d[0] = 0;
                    d[1] = r.below(0x20) as u8;
                }
                let from = if r.below(4) == 0 {
                    ([10, 1, r.below(4) as u8, r.below(250) as u8], 5000).into()
                } else {
                    key.1
                };
                (
                    format!(
                        "datagram from {from} len {} {:02x?}",
                        d.len(),
                        &d[..d.len().min(64)]
                    ),
                    Box::new(move |s| s.on_udp(0, from, &d)),
                )
            }
            // a world message
            6 | 7 => {
                let op = if r.below(6) == 0 {
                    r.next() as u16
                } else {
                    WORLD_OPS[r.below(WORLD_OPS.len() as u64) as usize]
                };
                let d = body(&mut r, &[4, 16, 20, 144, 180, 196, 600, 800, 1100]);
                (
                    format!(
                        "world {wid} op {op:#06x} len {} {:02x?}",
                        d.len(),
                        &d[..d.len().min(64)]
                    ),
                    Box::new(move |s| s.on_world_message(wid, op, &d)),
                )
            }
            // bytes on the world link: a frame with a header, or anything
            8 => {
                let mut d = body(&mut r, &[5, 11, 64, 300]);
                if d.len() >= 5 && r.below(2) == 0 {
                    let len = (d.len() - 5) as u32;
                    d[0..4].copy_from_slice(&len.to_le_bytes());
                    d[4] = r.below(12) as u8;
                }
                (
                    format!(
                        "world {wid} bytes len {} {:02x?}",
                        d.len(),
                        &d[..d.len().min(64)]
                    ),
                    Box::new(move |s| s.on_tcp(wid, &d)),
                )
            }
            _ => ("tick".into(), Box::new(|s| s.tick())),
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut s)));
        if res.is_err() {
            let at = WHERE.with(|w| w.borrow().clone());
            found.entry(at).or_insert((0, desc)).0 += 1;
        }
        // what the handlers started (a login or registration task) answers through the event queue
        if i % 16 == 0 {
            tokio::task::yield_now().await;
        }
        while let Ok(e) = ev_rx.try_recv() {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.on_event(e)));
            if res.is_err() {
                let at = WHERE.with(|w| w.borrow().clone());
                found
                    .entry(at)
                    .or_insert((0, "an answer of a task".into()))
                    .0 += 1;
            }
        }
        for rx in &mut world_rx {
            while rx.try_recv().is_ok() {}
        }
        // a client or a world that was dropped comes back in its state
        for (slot, state) in STATES.iter().enumerate() {
            match s.clients.get_mut(&(0, addr_of(slot))) {
                Some(c) => c.status = *state,
                None => add_client(&mut s, slot),
            }
        }
        for id in 1..=3u64 {
            if s.worlds.get(&id).is_none_or(|w| w.tx.is_none()) {
                world_rx[id as usize - 1] = add_world(&mut s, id);
            }
        }
        // the sessions of the new addresses do not pile up
        if s.clients.len() > 64 {
            s.clients.retain(|k, _| k.1.port() != 5000);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_loginserver_survives_hostile_input() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (iters, seeds) = (env("LFUZZ_ITERS", 20000) as usize, env("LFUZZ_SEEDS", 4));
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for seed in 1..=seeds {
        one_seed(seed, iters, &mut found).await;
    }
    for (at, (n, desc)) in &found {
        eprintln!("FUZZ PANIC x{n} at {at}\n    first input: {desc}");
    }
    assert!(
        found.is_empty(),
        "{} distinct panics (see FUZZ PANIC lines)",
        found.len()
    );
}
