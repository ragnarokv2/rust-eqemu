//! A hostile-input fuzz of world's servertalk dispatch (test only).
//!
//! A fake zone (three of them: one booted, one booting, one in an instance), a fake launcher, a fake
//! queryserv and a fake ucs are connected to an in-process world with an offline database, and every
//! `ServerOP_*` opcode (the table in `ops.rs` plus random numbers) is sent with (a) random bytes of random
//! length, (b) zeroed structs of the usual sizes with extreme 32 bit values and the ids of the fake zones.
//! The loginserver link gets the same. Nothing may panic or hang and the zone list must stay consistent with
//! the connection table. `WFUZZ_ITERS` (default 6000) and `WFUZZ_SEEDS` (default 6) size the run.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::config::Config;
use crate::db::Db;
use crate::rules::Rules;
use crate::world::{Ev, World};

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

const EXTREME: [u32; 20] = [
    0,
    1,
    2,
    3,
    0xFF,
    0x100,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x1_0000,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFE,
    0xFFFF_FFFF,
    0xFFFF_FFFC,
    64,
    200,
    2000,
    1_000_000,
    0x0FFF_FFFF,
];

static HEARTBEAT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static WHERE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static CAUGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Catch<F>(std::pin::Pin<Box<F>>);

impl<F: std::future::Future> std::future::Future for Catch<F> {
    type Output = Result<F::Output, ()>;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        CAUGHT.with(|c| c.set(true));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.as_mut().poll(cx)));
        CAUGHT.with(|c| c.set(false));
        match r {
            Ok(std::task::Poll::Ready(v)) => std::task::Poll::Ready(Ok(v)),
            Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
            Err(_) => std::task::Poll::Ready(Err(())),
        }
    }
}

fn install_watchdog() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // world logs a line for most malformed inputs: not printed
        eq_log::instance().discard_console(true);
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
            if !CAUGHT.with(|c| c.get()) {
                eprintln!("PANIC outside the fuzzed call at {loc}: {msg}");
            }
            WHERE.with(|w| *w.borrow_mut() = format!("{loc}: {msg}"));
        }));
        std::thread::spawn(|| {
            let mut last = HEARTBEAT.load(Ordering::Relaxed);
            let mut stuck = 0;
            loop {
                eq_clock::real::thread_sleep(std::time::Duration::from_secs(5));
                let now = HEARTBEAT.load(Ordering::Relaxed);
                if now == last && now != 0 {
                    stuck += 1;
                    if stuck >= 6 {
                        eprintln!("FUZZ HANG: no progress for 30 s");
                        std::process::exit(86);
                    }
                } else {
                    stuck = 0;
                }
                last = now;
            }
        });
    });
}

/// every opcode number in ops.rs
fn all_ops() -> Vec<u16> {
    include_str!("ops.rs")
        .lines()
        .filter_map(|l| {
            let v = l.split("= 0x").nth(1)?.trim_end_matches(';');
            u16::from_str_radix(v, 16).ok()
        })
        .collect()
}

/// the sizes of the wire structs (`size_of::<X>() == N` asserts), so a payload gets past a size check
fn struct_sizes() -> Vec<usize> {
    let mut v: Vec<usize> = [include_str!("structs.rs"), include_str!("structs_zone.rs")]
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| {
            let (_, n) = l.split_once("size_of::<")?.1.split_once(">() == ")?;
            n.trim_end_matches([';', ')']).trim().parse().ok()
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn world(db: Db) -> World {
    let cfg = Config::parse(
        r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
        "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
        "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
    )
    .unwrap();
    let (tx, _rx) = unbounded_channel();
    World::new(cfg, Rules::default(), db, tx)
}

type Rx = UnboundedReceiver<Vec<u8>>;

async fn connect(w: &mut World, id: u64, ident: &[u8]) -> Rx {
    let (tx, rx) = unbounded_channel();
    let (kill, _k) = tokio::sync::oneshot::channel();
    w.on_event(Ev::TcpOpen {
        id,
        peer: "127.0.0.1:9".parse().unwrap(),
        tx,
        kill,
    })
    .await;
    w.on_event(Ev::TcpIdent {
        id,
        ident: ident.to_vec(),
    })
    .await;
    rx
}

fn extreme_fill(r: &mut Rng, d: &mut [u8], ids: &[u32]) {
    let mut at = 0;
    while at + 4 <= d.len() {
        if r.below(3) == 0 {
            let v = if r.below(5) == 0 {
                ids[r.below(ids.len() as u64) as usize]
            } else {
                EXTREME[r.below(EXTREME.len() as u64) as usize]
            };
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        at += if r.below(4) == 0 { 2 } else { 4 };
    }
}

async fn one_seed(seed: u64, iters: usize, db: Db, found: &mut BTreeMap<String, (u32, String)>) {
    install_watchdog();
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut w = world(db);
    let mut rxs = vec![];
    // conn ids 1-3 zones, 4 launcher, 5 queryserv, 6 ucs
    for (id, ident) in [
        (1u64, &b"Zone"[..]),
        (2, b"Zone"),
        (3, b"Zone"),
        (4, b"Launcher"),
        (5, b"QueryServ"),
        (6, b"UCS"),
    ] {
        rxs.push(connect(&mut w, id, ident).await);
    }
    if w.zs.len() >= 3 {
        w.zs[0].zone_id = 2;
        w.zs[1].zone_id = 1;
        w.zs[1].is_booting_up = true;
        w.zs[2].zone_id = 3;
        w.zs[2].instance_id = 5;
    }
    // players online in the zones, so the routing to a player finds one
    for (i, (name, zone, zs)) in [("Fuzza", 2u32, 0usize), ("Fuzzb", 1, 1), ("Fuzzc", 3, 2)]
        .into_iter()
        .enumerate()
    {
        let mut c = crate::cle::Cle::blank(i as u32 + 1);
        c.name = name.as_bytes().to_vec();
        c.char_id = 1000 + i as u32;
        c.account_id = 500 + i as u32;
        c.zone = zone;
        c.level = 30;
        c.online = crate::cle::Status::InZone;
        c.server = w.zs.get(zs).map(|z| z.id);
        w.cles.push(c);
    }
    let zs_ids: Vec<u32> =
        w.zs.iter()
            .map(|z| z.id)
            .chain([500, 501, 502, 1000, 1001, 1002])
            .collect();
    let sizes = struct_sizes();
    let ops = all_ops();
    let (mut sent, mut panics) = (0u64, 0u64);
    for i in 0..iters {
        let from = 1 + r.below(6);
        let op = if r.below(6) == 0 {
            r.below(0x10000) as u16
        } else {
            ops[r.below(ops.len() as u64) as usize]
        };
        let n = match r.below(5) {
            4 => {
                let base = sizes[r.below(sizes.len() as u64) as usize];
                match r.below(6) {
                    0 => base.saturating_sub(1 + r.below(4) as usize),
                    1 => base + 1 + r.below(8) as usize,
                    _ => base,
                }
            }
            0 => r.below(40) as usize,
            1 => [4, 8, 12, 16, 24, 32, 64, 128, 200, 256, 512, 1024][r.below(12) as usize],
            2 => r.below(300) as usize,
            _ => r.below(4000) as usize,
        };
        let mut d: Vec<u8> = if r.below(3) == 0 {
            (0..n).map(|_| r.next() as u8).collect()
        } else {
            vec![0; n]
        };
        extreme_fill(&mut r, &mut d, &zs_ids);
        let desc = format!(
            "conn {from} op {op:#06x} len {} data {}",
            d.len(),
            d.iter()
                .take(96)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        HEARTBEAT.fetch_add(1, Ordering::Relaxed);
        sent += 1;
        let ev = if r.below(15) == 0 {
            Ev::LsMsg {
                idx: 0,
                op,
                data: d,
            }
        } else {
            Ev::TcpMsg {
                id: from,
                op,
                data: d,
            }
        };
        if Catch(Box::pin(w.on_event(ev))).await.is_err() {
            panics += 1;
            let at = WHERE.with(|x| x.borrow().clone());
            found.entry(at).or_insert((0, desc.clone())).0 += 1;
        }
        // the zone list and the connection table agree; the channels are drained
        for z in &w.zs {
            assert!(
                w.conns.contains_key(&z.conn),
                "seed {seed} iteration {i}: zone {} lost its connection after {desc}",
                z.id
            );
        }
        for rx in &mut rxs {
            while rx.try_recv().is_ok() {}
        }
    }
    eprintln!("seed {seed}: {sent} messages sent, {panics} panics");
}

#[test]
fn world_servertalk_survives_hostile_input() {
    let iters: usize = std::env::var("WFUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6000);
    let seeds: u64 = std::env::var("WFUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    crate::run_big_stack(async move {
        let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
        for seed in 1..=seeds {
            one_seed(seed, iters, Db::offline(), &mut found).await;
        }
        for (at, (n, desc)) in &found {
            eprintln!("FUZZ PANIC x{n} at {at}\n    first input: {desc}");
        }
        assert!(
            found.is_empty(),
            "{} distinct panics (see FUZZ PANIC lines)",
            found.len()
        );
    });
}

/// the client opcodes world handles
const CLIENT_OPS: [eq_rof2::EmuOp; 15] = {
    use eq_rof2::ops::*;
    [
        OP_SendLoginInfo,
        OP_ApproveName,
        OP_RandomNameGenerator,
        OP_CharacterCreateRequest,
        OP_CharacterCreate,
        OP_EnterWorld,
        OP_DeleteCharacter,
        OP_WorldComplete,
        OP_WorldLogout,
        OP_ZoneChange,
        OP_World_Client_CRC1,
        OP_World_Client_CRC2,
        OP_World_Client_CRC3,
        OP_WorldClientReady,
        OP_AckPacket,
    ]
};

/// Text a client can put where world expects a name: valid names, the names of the fake players, names
/// that are too long or empty, bytes over 0x7f, quotes and SQL wildcards.
fn hostile_name(r: &mut Rng) -> Vec<u8> {
    const NAMES: [&[u8]; 14] = [
        b"Fuzza",
        b"Fuzzb",
        b"Newname",
        b"",
        b"A",
        b"Abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz",
        b"fuzz7",
        b"7",
        b"4294967295",
        b"Bad Name",
        b"O'Brien",
        b"%_\\\"",
        b"\xff\xfe\xe9",
        b"Xx\xc3\xa9xx",
    ];
    NAMES[r.below(NAMES.len() as u64) as usize].to_vec()
}

async fn one_client_seed(
    seed: u64,
    iters: usize,
    db: Db,
    found: &mut BTreeMap<String, (u32, String)>,
) {
    install_watchdog();
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut w = world(db);
    let sock = std::sync::Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
    w.attach_client_socket(sock);
    // a booted zone, a zone that boots and a sleeping one, so entering the world finds each case
    let mut rxs = vec![];
    for id in 1..=3u64 {
        rxs.push(connect(&mut w, id, b"Zone").await);
    }
    if w.zs.len() >= 3 {
        w.zs[0].zone_id = 2;
        w.zs[1].zone_id = 1;
        w.zs[1].is_booting_up = true;
    }
    // slot 0 has not logged in; the others have, as accounts 1 to 3 (the ids the scratch rows use)
    let accounts = [0u32, 1, 2, 3];
    let mut ids: Vec<u64> = accounts
        .iter()
        .enumerate()
        .map(|(n, a)| w.add_test_client(n as u16, *a))
        .collect();
    let ops_n = eq_rof2::ops::NAMES.len() as u64;
    let (mut sent, mut dropped) = (0u64, 0u64);
    for _ in 0..iters {
        let slot = r.below(ids.len() as u64) as usize;
        let op = if r.below(5) == 0 {
            eq_rof2::EmuOp(r.below(ops_n) as u16)
        } else {
            CLIENT_OPS[r.below(CLIENT_OPS.len() as u64) as usize]
        };
        let n = match r.below(6) {
            0 => r.below(40) as usize,
            // LoginInfo, NameApproval, CharCreate, EnterWorld, ZoneChange and the sizes near them
            1..=3 => {
                let base = [464usize, 72, 76, 80, 92, 96, 64, 88, 4, 8, 2056][r.below(11) as usize];
                match r.below(6) {
                    0 => base.saturating_sub(1 + r.below(4) as usize),
                    1 => base + 1 + r.below(8) as usize,
                    _ => base,
                }
            }
            4 => r.below(600) as usize,
            _ => r.below(3000) as usize,
        };
        let mut d: Vec<u8> = if r.below(3) == 0 {
            (0..n).map(|_| r.next() as u8).collect()
        } else {
            vec![0; n]
        };
        extreme_fill(&mut r, &mut d, &[1, 2, 3, 1000, 1001]);
        // a name at the start, and for the login info "account id\0key\0"
        match r.below(4) {
            0 => {}
            1 => {
                let mut t = accounts[r.below(4) as usize].to_string().into_bytes();
                t.push(0);
                t.extend(hostile_name(&mut r));
                t.push(0);
                let k = t.len().min(d.len());
                d[..k].copy_from_slice(&t[..k]);
            }
            _ => {
                let t = hostile_name(&mut r);
                let k = t.len().min(d.len());
                d[..k].copy_from_slice(&t[..k]);
                if r.below(2) == 0 && k < d.len() {
                    d[k] = 0;
                }
            }
        }
        let desc = format!(
            "client slot {slot} op {} len {} data {}",
            eq_rof2::ops::NAMES
                .get(op.0 as usize)
                .copied()
                .unwrap_or("?"),
            d.len(),
            d.iter()
                .take(96)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        HEARTBEAT.fetch_add(1, Ordering::Relaxed);
        sent += 1;
        let id = ids[slot];
        let keep = match Catch(Box::pin(w.client_handle_packet(id, op, d))).await {
            Ok(keep) => keep,
            Err(()) => {
                let at = WHERE.with(|x| x.borrow().clone());
                found.entry(at).or_insert((0, desc.clone())).0 += 1;
                false
            }
        };
        // a handler that answers false drops the client, as Client::Process does; another takes its slot
        let closed = w.client(id).is_none_or(|c| c.close);
        if !keep || closed {
            dropped += 1;
            if Catch(Box::pin(w.client_remove(id))).await.is_err() {
                let at = WHERE.with(|x| x.borrow().clone());
                found
                    .entry(at)
                    .or_insert((0, format!("removal after {desc}")))
                    .0 += 1;
            }
            w.clients.retain(|c| c.id != id);
            ids[slot] = w.add_test_client(slot as u16, accounts[slot]);
        }
        for c in &mut w.clients {
            c.outbox.clear();
        }
        for rx in &mut rxs {
            while rx.try_recv().is_ok() {}
        }
    }
    eprintln!("seed {seed}: {sent} client packets sent, {dropped} clients dropped");
}

/// World's client opcodes (login info, name approval, character creation and deletion, entering the
/// world) with hostile input, from a client that has not logged in and from three that have: nothing may
/// panic or hang. `WFUZZ_ITERS` (default 6000) and `WFUZZ_SEEDS` (default 6) size the run.
#[test]
fn world_client_opcodes_survive_hostile_input() {
    let iters: usize = std::env::var("WFUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6000);
    let seeds: u64 = std::env::var("WFUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    crate::run_big_stack(async move {
        let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
        for seed in 1..=seeds {
            one_client_seed(seed, iters, Db::offline(), &mut found).await;
        }
        for (at, (n, desc)) in &found {
            eprintln!("FUZZ PANIC x{n} at {at}\n    first input: {desc}");
        }
        assert!(
            found.is_empty(),
            "{} distinct panics (see FUZZ PANIC lines)",
            found.len()
        );
    });
}

mod db_fuzz;
