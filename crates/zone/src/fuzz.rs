//! A hostile-input fuzz of the zone's client opcode dispatcher (test only).
//!
//! Two fake clients and an NPC in an in-process zone receive every client opcode with (a) random bytes of
//! random lengths, (b) the recorded RoF2 client packets of `eq-rof2/tests/vectors` truncated, extended and
//! with fields set to extreme values and run through the RoF2 decoder, and (c) structs of the usual sizes
//! filled with extreme 32 bit values (slots -1 / 0xFFFF, counts 0 / negative / u32::MAX, the entity ids of the
//! other client, the NPC and the sender, huge money), in random order with camping, zoning and death between.
//!
//! After every packet: nothing may panic or hang, and the carried and banked coin and every item id may not
//! have grown (a packet that creates coin or items out of nothing is a bug; a packet may destroy them, e.g. a
//! delete). `FUZZ_ITERS` (default 3000) and `FUZZ_SEEDS` (default 8) size the run.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use eq_rof2::{EmuOp, decode_emu, ops};

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::item_data::{DbItems, ItemData};
use crate::item_instance::ItemInstance;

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

/// 32 bit values that break arithmetic and indexing
const EXTREME: [u32; 24] = [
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
    23,
    33,
    251,
    2000,
    9999,
    1_000_000,
    0x0FFF_FFFF,
    999_999_999,
    1001,
];

const ITEMS: [(u32, &str, i16, u8, u8); 5] = [
    // id, name, stack size, bag slots, nodrop
    (9001, "Fuzz Sword", 1, 0, 1),
    (9002, "Fuzz Ore", 20, 0, 1),
    (9003, "Fuzz Bag", 1, 8, 1),
    (9004, "Fuzz Cursed", 1, 0, 0),
    (9005, "Fuzz Gem", 1, 0, 1),
];

fn item(id: u32, name: &str, stack: i16, bag_slots: u8, nodrop: u8) -> ItemData {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    d.NoDrop = nodrop;
    d.Icon = 100 + id;
    d.Size = 1;
    d.StackSize = stack;
    d.Stackable = u8::from(stack > 1);
    d.Price = 100;
    if bag_slots > 0 {
        d.ItemClass = 1;
        d.BagSlots = bag_slots;
        d.BagSize = 3;
        d.Size = 4;
    }
    crate::pod::strn0cpy(&mut d.Name, name.as_bytes());
    d
}

fn add_client(s: &mut Server, name: &str, cid: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    c.character_id = cid;
    c.account_id = cid;
    c.name = name.as_bytes().to_vec();
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.items.loaded = true;
    c.level = 30;
    c.class_ = 1;
    c.race = 1;
    c.max_hp = 500;
    c.pp.platinum = 100;
    c.pp.gold = 20;
    c.pp.silver = 5;
    c.pp.copper = 7;
    s.entity.add_client(c)
}

fn give(s: &mut Server, id: u16, slot: i16, item_id: u32, n: i16) {
    if let Some(it) = s.get_item(item_id) {
        let inst = ItemInstance::new(it, n, &mut s.items.serials);
        if let Some(c) = s.cl(id) {
            c.items.inv.put_item(slot, inst);
        }
    }
}

/// carried and banked coin in copper, and the quantity of every item id held anywhere
fn totals(s: &Server) -> (i128, BTreeMap<u32, i128>) {
    let mut coin = 0i128;
    let mut items: BTreeMap<u32, i128> = BTreeMap::new();
    let count = |inst: &ItemInstance, items: &mut BTreeMap<u32, i128>| {
        let n = if inst.is_stackable() {
            i128::from(inst.charges.max(0))
        } else {
            1
        };
        *items.entry(inst.item.ID).or_default() += n;
    };
    for c in s.entity.clients.values() {
        let (p, g, sv, cp) = (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper);
        let (bp, bg, bs, bc) = (
            c.pp.platinum_bank,
            c.pp.gold_bank,
            c.pp.silver_bank,
            c.pp.copper_bank,
        );
        for v in [p, g, sv, cp, bp, bg, bs, bc] {
            assert!(v >= 0, "a coin denomination went negative: {v}");
        }
        coin += i128::from(p) * 1000 + i128::from(g) * 100 + i128::from(sv) * 10 + i128::from(cp);
        coin += i128::from(bp) * 1000 + i128::from(bg) * 100 + i128::from(bs) * 10 + i128::from(bc);
        // (the cursor is slot 33 and the queue behind it: counted once, from the queue)
        for (_, inst) in c.items.inv.top_items().filter(|(slot, _)| *slot != 33) {
            count(inst, &mut items);
            for sub in inst.contents.values() {
                count(sub, &mut items);
            }
        }
        for inst in &c.items.inv.cursor {
            count(inst, &mut items);
            for sub in inst.contents.values() {
                count(sub, &mut items);
            }
        }
    }
    (coin, items)
}

static HEARTBEAT: AtomicU64 = AtomicU64::new(0);

/// the zone logs an error for every malformed packet: the fuzz tests send millions, and printing them through
/// the test harness's captured stdout (at the same time in several tests) can abort the process on Windows, so
/// the console lines are collected here and thrown away
static QUIET: std::sync::LazyLock<std::sync::Arc<std::sync::Mutex<Vec<String>>>> =
    std::sync::LazyLock::new(Default::default);

pub(crate) fn quiet_console() {
    eq_log::instance().capture_console(Some(QUIET.clone()));
}

pub(crate) fn drop_console_lines() {
    if let Ok(mut q) = QUIET.lock() {
        q.clear();
    }
}

thread_local! {
    static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// where the last panic happened and its message
    static WHERE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// a future that turns a panic while it runs into an `Err`
struct Catch<F>(std::pin::Pin<Box<F>>);

impl<F: std::future::Future> std::future::Future for Catch<F> {
    type Output = Result<F::Output, ()>;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.as_mut().poll(cx))) {
            Ok(std::task::Poll::Ready(v)) => std::task::Poll::Ready(Ok(v)),
            Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
            Err(_) => std::task::Poll::Ready(Err(())),
        }
    }
}

fn describe(who: u16, op: EmuOp, d: &[u8]) -> String {
    let hex: String = d.iter().take(160).map(|b| format!("{b:02x}")).collect();
    format!(
        "client {who} op {} ({}) len {} data {hex}{}",
        ops::NAMES.get(op.0 as usize).copied().unwrap_or("?"),
        op.0,
        d.len(),
        if d.len() > 160 { "..." } else { "" }
    )
}

fn install_watchdog() {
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

/// the recorded client packets (decoder inputs) of the RoF2 vectors
fn vectors() -> Vec<(EmuOp, Vec<u8>)> {
    include_str!("../../eq-rof2/tests/vectors/rof2.txt")
        .lines()
        .filter(|l| l.starts_with("D "))
        .filter_map(|l| {
            let mut f = l.split(' ').skip(1);
            let op = EmuOp::from_name(f.next()?)?;
            let h = f.next()?;
            let b = if h == "-" {
                vec![]
            } else {
                (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0))
                    .collect()
            };
            Some((op, b))
        })
        .collect()
}

fn extreme_fill(r: &mut Rng, d: &mut [u8], me: u16, other: u16, npc: u16) {
    let ids = [me, other, npc];
    let mut at = 0;
    while at + 4 <= d.len() {
        if r.below(3) == 0 {
            let v = match r.below(6) {
                0 => u32::from(ids[r.below(3) as usize]),
                _ => EXTREME[r.below(EXTREME.len() as u64) as usize],
            };
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        at += if r.below(4) == 0 { 2 } else { 4 };
    }
}

/// the opcodes the zone's sources name: the dispatcher's (in client_packet.rs and the files it hands on to)
/// and the ones the zone sends
fn handled_ops() -> Vec<EmuOp> {
    let text: String = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect();
    let mut v: Vec<u16> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.starts_with("OP_"))
        .filter_map(|w| EmuOp::from_name(w).map(|op| op.0))
        .collect();
    v.sort_unstable();
    v.dedup();
    v.into_iter().map(EmuOp).collect()
}

async fn one_seed(
    seed: u64,
    iters: usize,
    db: crate::db::Db,
    found: &mut BTreeMap<String, (u32, String)>,
) {
    install_watchdog();
    quiet_console();
    // with a database behind the zone, rows legitimately create items and coin
    let has_db = db.pool.is_some();
    // the watchdog only watches while a seed runs: the rest of a long test run is not a hang
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(0, db, vec![crate::itest::test_zone_row()]);
    let (tx, mut wrx) = tokio::sync::mpsc::unbounded_channel();
    s.world
        .on_event(&crate::servertalk::LinkEvent::Connected(tx));
    let mut src = DbItems::default();
    for (id, name, stack, bag, nodrop) in ITEMS {
        src.insert(item(id, name, stack, bag, nodrop));
    }
    s.items.source = Box::new(src);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let me = add_client(&mut s, "Fuzzer", 1);
    let other = add_client(&mut s, "Victim", 2);
    // every other seed is a character a GM gave a class, a race or a level no player has (`#set
    // class_permanent` and the others take any number): no table may be read with it unchecked
    if seed.is_multiple_of(2) {
        const CLASSES: [u8; 8] = [0, 17, 32, 33, 41, 100, 200, 255];
        const RACES: [u16; 6] = [0, 13, 127, 733, 2_000, u16::MAX];
        const LEVELS: [u8; 4] = [0, 1, 127, 255];
        let n = (seed / 2) as usize;
        if let Some(c) = s.cl(me) {
            match n % 3 {
                0 => c.class_ = CLASSES[n / 3 % CLASSES.len()],
                1 => c.race = RACES[n / 3 % RACES.len()],
                _ => c.level = LEVELS[n / 3 % LEVELS.len()],
            }
            c.pp.class_ = u32::from(c.class_);
            c.pp.race = u32::from(c.race);
            c.pp.level = u32::from(c.level);
        }
    }
    // a client that has not finished zoning in: the connecting opcodes get hostile input too
    let newbie = add_client(&mut s, "Newbie", 3);
    if let Some(c) = s.cl(newbie) {
        c.client_state = ClientState::Connecting;
        c.conn_state = ConnState::NoPacketsReceived;
    }
    let npc = {
        let t = crate::npc_types::NpcType {
            name: "Fuzz_Guard".into(),
            ..Default::default()
        };
        s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [1.0, 2.0, 3.0, 4.0],
            None,
        ))
    };
    // even seeds: a merchant that sells every test item and a corpse with loot and the right to take it.
    // Coin and items then legitimately move in and out, so only panics and hangs are looked for there.
    let rich = seed.is_multiple_of(2) || has_db;
    if rich {
        let m = crate::npc_types::NpcType {
            name: "Fuzz_Merchant".into(),
            class_: 41,
            merchanttype: 77,
            level: 30,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(m),
            0,
            [2.0, 2.0, 3.0, 0.0],
            None,
        ));
        s.merchants.permanent.insert(
            77,
            ITEMS
                .iter()
                .enumerate()
                .map(|(i, it)| crate::merchant::MerchantEntry {
                    merchant_id: 77,
                    slot: i as u32 + 1,
                    item: it.0,
                    ..Default::default()
                })
                .collect(),
        );
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        loot.allow_player_loot(0, 1);
        for it in ITEMS.iter() {
            loot.items.push(crate::loot::LootItem::new(it.0));
        }
        s.entity.corpses.insert(
            700,
            crate::death::Corpse {
                position: [1.0, 2.0, 3.0, 0.0],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(600_000),
                loot,
                player: None,
            },
        );
    }
    for (id, base) in [(me, 0), (other, 100)] {
        give(&mut s, id, 23, 9001, 1);
        give(&mut s, id, 24, 9002, 15);
        give(&mut s, id, 25, 9003, 1);
        give(&mut s, id, 26, 9004, 1);
        give(&mut s, id, 33, 9005, 1);
        let _ = base;
    }
    if seed.is_multiple_of(4)
        && let Some(c) = s.cl(me)
    {
        c.admin = 255;
    }
    let handled_ops = handled_ops();
    let sizes = struct_sizes();
    let vecs = vectors();
    // the same packets as the emu structs the handlers get: right sizes, realistic content
    let emus: Vec<(EmuOp, Vec<u8>)> = vecs
        .iter()
        .filter_map(|(op, w)| decode_emu(*op, w).ok())
        .collect();
    let (coin0, items0) = totals(&s);
    let ops_n = ops::MAX_EMU_OPCODE;
    let (mut sent, mut handled, mut produced) = (0u32, 0u32, 0usize);
    for i in 0..iters {
        let who = match r.below(8) {
            0 | 1 => other,
            2 => newbie,
            _ => me,
        };
        if !s.entity.clients.contains_key(&who) {
            // camped or zoned away: bring a fresh client back so the run goes on
            break;
        }
        // the sender looks at somebody (or nobody) and stands next to the others
        if r.below(3) == 0 {
            let t = [Some(npc), Some(other), Some(me), None, Some(700)][r.below(5) as usize];
            if let Some(c) = s.cl(who) {
                c.combat.target = t;
                c.position = [1.0, 2.0, 3.0, 0.0];
            }
        }
        // state changes between packets
        match r.below(40) {
            0 => {
                if let Some(c) = s.cl(who) {
                    c.combat.dead = !c.combat.dead;
                }
            }
            1 => {
                let d = describe(who, ops::OP_Camp, &[]);
                LAST.with(|l| *l.borrow_mut() = d);
                s.handle_packet(who, ops::OP_Camp, &[]).await;
            }
            _ => {}
        }
        let (op, data): (EmuOp, Vec<u8>) = match r.below(32) {
            // (a) random bytes
            0..=5 => {
                let n = if r.below(8) == 0 {
                    r.below(4000)
                } else {
                    r.below(300)
                } as usize;
                let mut d: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
                if d.len() >= 4 && r.below(2) == 0 {
                    d[..4].copy_from_slice(&((r.below(60)) as u32).to_le_bytes());
                }
                (EmuOp(r.below(u64::from(ops_n)) as u16), d)
            }
            // (b) a recorded client packet, mutated, through the RoF2 decoder
            6..=10 if !vecs.is_empty() => {
                let (op, wire) = &vecs[r.below(vecs.len() as u64) as usize];
                let mut w = wire.clone();
                match r.below(4) {
                    0 => w.truncate(r.below(w.len() as u64 + 1) as usize),
                    1 => w.extend((0..r.below(64)).map(|_| r.next() as u8)),
                    _ => extreme_fill(&mut r, &mut w, me, other, npc),
                }
                match decode_emu(*op, &w) {
                    Ok((op2, emu)) => (op2, emu),
                    Err(_) => continue,
                }
            }
            // (b2) the decoded struct of a recorded packet with fields set to extreme values, or cut
            11..=17 if !emus.is_empty() => {
                let (op, emu) = &emus[r.below(emus.len() as u64) as usize];
                let mut d = emu.clone();
                extreme_fill(&mut r, &mut d, me, other, npc);
                match r.below(8) {
                    0 => d.truncate(r.below(d.len() as u64 + 1) as usize),
                    1 => d.extend((0..r.below(32)).map(|_| r.next() as u8)),
                    _ => {}
                }
                (*op, d)
            }
            // (d) an opcode with a handler and a body of the size of a wire struct
            20..=31 => {
                let base = sizes[r.below(sizes.len() as u64) as usize];
                let n = match r.below(8) {
                    0 => base.saturating_sub(1),
                    1 => base + 1,
                    2 => r.below(16) as usize,
                    _ => base,
                };
                let mut d = vec![0u8; n];
                if r.below(4) != 0 {
                    extreme_fill(&mut r, &mut d, me, other, npc);
                }
                // small numbers: the valid ids, slots, types and actions
                for _ in 0..r.below(4) {
                    if n >= 4 {
                        let at = r.below(n as u64 / 4) as usize * 4;
                        d[at..at + 4].copy_from_slice(&(r.below(24) as u32).to_le_bytes());
                    }
                }
                const NAMES: [&[u8]; 4] = [b"Fuzzer", b"Victim", b"Newbie", b"Fuzz_Guard000"];
                for _ in 0..r.below(3) {
                    let name = NAMES[r.below(NAMES.len() as u64) as usize];
                    let at = [0, 4, 8, 64, 68, 72, 128, 132][r.below(8) as usize];
                    if at + name.len() < n {
                        d[at..at + name.len()].copy_from_slice(name);
                    }
                }
                (handled_ops[r.below(handled_ops.len() as u64) as usize], d)
            }
            // (c) a struct of a usual size full of extreme values
            _ => {
                const SIZES: [usize; 24] = [
                    1, 2, 4, 6, 8, 12, 16, 20, 24, 28, 32, 40, 52, 64, 68, 72, 76, 100, 136, 156,
                    200, 256, 456, 600,
                ];
                let n = SIZES[r.below(SIZES.len() as u64) as usize];
                let mut d = vec![0u8; n];
                extreme_fill(&mut r, &mut d, me, other, npc);
                (EmuOp(r.below(u64::from(ops_n)) as u16), d)
            }
        };
        // the opcodes that end the session or need the world are part of the mix, but not the
        // fake world's own camp timer
        let desc = describe(who, op, &data);
        LAST.with(|l| *l.borrow_mut() = desc.clone());
        HEARTBEAT.fetch_add(1, Ordering::Relaxed);
        sent += 1;
        match (Catch(Box::pin(s.handle_packet(who, op, &data)))).await {
            Ok(true) => handled += 1,
            Ok(false) => {}
            Err(()) => {
                let at = WHERE.with(|w| w.borrow().clone());
                let e = found.entry(at).or_insert((0, desc.clone()));
                e.0 += 1;
            }
        }
        // the clients keep a bounded outbox; the world channel is drained
        for c in s.entity.clients.values_mut() {
            produced += c.outbox.len();
            c.outbox.clear();
        }
        while wrx.try_recv().is_ok() {}
        if i % 64 == 0 {
            drop_console_lines();
        }
        if rich {
            continue;
        }
        let (coin, items) = totals(&s);
        assert!(
            coin <= coin0,
            "seed {seed} iteration {i}: coin appeared ({coin0} -> {coin}) after {desc}"
        );
        for (id, n) in &items {
            assert!(
                *n <= items0.get(id).copied().unwrap_or(0),
                "seed {seed} iteration {i}: item {id} grew ({} -> {n}) after {desc}",
                items0.get(id).copied().unwrap_or(0)
            );
        }
        // a camped or removed client ends this run's use of it
        if !s.entity.clients.contains_key(&me) {
            eprintln!("seed {seed}: the fuzzing client was removed after {sent} packets");
            break;
        }
    }
    eprintln!(
        "seed {seed}: {sent} packets sent, {handled} taken by a handler, {produced} packets back"
    );
}

#[test]
fn the_client_opcodes_survive_hostile_input() {
    let iters: usize = std::env::var("FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let seeds: u64 = std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for seed in 1..=seeds {
        rt.block_on(one_seed(seed, iters, crate::itest::dead_db(), &mut found));
    }
    for (at, (n, desc)) in &found {
        eprintln!(
            "FUZZ PANIC x{n} at {at}
    first input: {desc}"
        );
    }
    assert!(
        found.is_empty(),
        "{} distinct panics (see FUZZ PANIC lines)",
        found.len()
    );
}

/// every `OP_*: u16` of servertalk.rs and the numbers worldserver.rs matches on
fn world_ops() -> Vec<u16> {
    let mut v: Vec<u16> = include_str!("servertalk.rs")
        .lines()
        .chain(include_str!("worldserver.rs").lines())
        .filter_map(|l| {
            let t = l
                .split("= 0x")
                .nth(1)
                .or_else(|| l.trim().strip_prefix("0x"))?;
            let hex: String = t.chars().take_while(char::is_ascii_hexdigit).collect();
            u16::from_str_radix(&hex, 16).ok()
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// the sizes of the wire structs (`size_of::<X>() == N` asserts)
fn struct_sizes() -> Vec<usize> {
    let mut v: Vec<usize> = include_str!("structs.rs")
        .lines()
        .chain(include_str!("../../eq-rof2/src/structs.rs").lines())
        .chain(include_str!("../../eq-rof2/src/structs_extra.rs").lines())
        .filter_map(|l| {
            let (_, n) = l.split_once("size_of::<")?.1.split_once(">() == ")?;
            n.trim_end_matches([';', ')']).trim().parse().ok()
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The zone's side of the servertalk link: a fake world sends every opcode the zone handles (and random
/// ones) with random, struct-sized and extreme payloads, then the deferred work runs. Nothing may
/// panic or hang.
async fn one_world_seed(
    seed: u64,
    iters: usize,
    db: crate::db::Db,
    found: &mut BTreeMap<String, (u32, String)>,
) {
    install_watchdog();
    quiet_console();
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
    let (wtx, mut wrx) = tokio::sync::mpsc::unbounded_channel();
    s.world
        .on_event(&crate::servertalk::LinkEvent::Connected(wtx.clone()));
    let mut src = DbItems::default();
    for (id, name, stack, bag, nodrop) in ITEMS {
        src.insert(item(id, name, stack, bag, nodrop));
    }
    s.items.source = Box::new(src);
    let boot = |s: &mut Server| {
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.running = true;
    };
    // every fourth seed: a zone process that sleeps (no zone, nobody in it), which gets the messages
    // world sends to every zone server
    let asleep = seed.is_multiple_of(4);
    let (me, other, npc) = if asleep {
        s.running = true;
        (1, 2, 3)
    } else {
        boot(&mut s);
        let me = add_client(&mut s, "Fuzzer", 1);
        let other = add_client(&mut s, "Victim", 2);
        let npc = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                name: "Fuzz_Guard".into(),
                ..Default::default()
            }),
            0,
            [1.0, 2.0, 3.0, 4.0],
            None,
        ));
        (me, other, npc)
    };
    let ops = world_ops();
    let sizes = struct_sizes();
    let mut sent = 0u64;
    for _ in 0..iters {
        let op = if r.below(6) == 0 {
            r.below(0x6000) as u16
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
            1 => r.below(300) as usize,
            _ => r.below(3000) as usize,
        };
        let mut d: Vec<u8> = if r.below(3) == 0 {
            (0..n).map(|_| r.next() as u8).collect()
        } else {
            vec![0; n]
        };
        extreme_fill(&mut r, &mut d, me, other, npc);
        let desc = format!(
            "world op {op:#06x} len {} data {}",
            d.len(),
            d.iter()
                .take(96)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        HEARTBEAT.fetch_add(1, Ordering::Relaxed);
        sent += 1;
        let res = Catch(Box::pin(async {
            s.world_handle_message(op, &d);
            s.run_deferred().await;
        }))
        .await;
        if res.is_err() {
            let at = WHERE.with(|w| w.borrow().clone());
            found.entry(at).or_insert((0, desc.clone())).0 += 1;
        }
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
        while wrx.try_recv().is_ok() {}
        if asleep {
            // a boot request woke it: a new sleeping process takes its place
            if s.zone.is_some() || !s.running {
                (s, _) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
                s.world
                    .on_event(&crate::servertalk::LinkEvent::Connected(wtx.clone()));
                s.running = true;
            }
            continue;
        }
        // a shutdown or zone boot request ends the zone: the next message finds a fresh one
        if s.zone.is_none() || !s.running {
            boot(&mut s);
        }
        if !s.entity.clients.contains_key(&me) {
            let _ = add_client(&mut s, "Fuzzer", 1);
        }
    }
    eprintln!("seed {seed}: {sent} world messages sent");
}

#[test]
fn the_world_link_survives_hostile_input() {
    let iters: usize = std::env::var("FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let seeds: u64 = std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for seed in 1..=seeds {
        rt.block_on(one_world_seed(
            seed,
            iters,
            crate::itest::dead_db(),
            &mut found,
        ));
    }
    for (at, (n, desc)) in &found {
        eprintln!(
            "FUZZ PANIC x{n} at {at}
    first input: {desc}"
        );
    }
    assert!(
        found.is_empty(),
        "{} distinct panics (see FUZZ PANIC lines)",
        found.len()
    );
}

/// The lower case words in the string literals of the GM command sources: their sub commands and keywords.
fn gm_keywords() -> Vec<String> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().starts_with("gmcmd") {
            continue;
        }
        let text = std::fs::read(e.path()).unwrap_or_default();
        for (i, part) in text.split(|&b| b == b'"').enumerate() {
            let word = (1..=20).contains(&part.len())
                && part
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_');
            if i % 2 == 1 && word {
                v.push(String::from_utf8_lossy(part).into_owned());
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Every GM command as the text after `#`, with the words of its usage line: the commands of the table and
/// the sub commands of `#set`, `#show` and `#find`.
fn gm_commands() -> Vec<(String, Vec<String>)> {
    fn words(usage: &str) -> Vec<String> {
        usage
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    }
    let mut v: Vec<(String, Vec<String>)> = crate::gmcmd_table::COMMANDS
        .iter()
        .map(|(name, usage, _, _)| ((*name).to_string(), words(usage)))
        .collect();
    for (parent, table) in [
        ("set", crate::gmcmd_table::SET_COMMANDS),
        ("show", crate::gmcmd_table::SHOW_COMMANDS),
        ("find", crate::gmcmd_table::FIND_COMMANDS),
    ] {
        for (sub, usage, _, _) in table {
            v.push((format!("{parent} {sub}"), words(usage)));
        }
    }
    v
}

/// One hostile argument of a GM command.
fn gm_word(r: &mut Rng, keys: &[String], usage: &[String], ids: [u16; 3]) -> Vec<u8> {
    const NUMS: [&str; 36] = [
        "0",
        "1",
        "-1",
        "2",
        "10",
        "100",
        "255",
        "256",
        "1000",
        "32767",
        "32768",
        "65535",
        "65536",
        "-32769",
        "2147483647",
        "2147483648",
        "-2147483648",
        "-2147483649",
        "4294967295",
        "4294967296",
        "18446744073709551615",
        "99999999999999999999999",
        "-0",
        "+5",
        "0.5",
        "-0.5",
        "1e9",
        "1e39",
        "1e309",
        "nan",
        "inf",
        "-inf",
        "0x10",
        "1.",
        ".",
        "-",
    ];
    const NAMES: [&str; 26] = [
        "Fuzzer",
        "Victim",
        "Newbie",
        "Fuzz_Guard",
        "Fuzz_Guard000",
        "qeynos2",
        "qeynos",
        "all",
        "help",
        "on",
        "off",
        "true",
        "false",
        "me",
        "target",
        "?",
        "*",
        "%",
        "'",
        "\\",
        "%s%n",
        "{}",
        "\u{e9}",
        "\u{65e5}\u{672c}\u{8a9e}",
        "\u{1f642}",
        "\"a b",
    ];
    let pick = |r: &mut Rng, n: usize| r.below(n as u64) as usize;
    match r.below(16) {
        0..=3 if !usage.is_empty() => usage[pick(r, usage.len())].clone().into_bytes(),
        0..=6 if !keys.is_empty() => keys[pick(r, keys.len())].clone().into_bytes(),
        0..=10 => NUMS[pick(r, NUMS.len())].as_bytes().to_vec(),
        11 => match r.below(3) {
            0 => ids[pick(r, 3)].to_string().into_bytes(),
            1 => ITEMS[pick(r, ITEMS.len())].0.to_string().into_bytes(),
            _ => EXTREME[pick(r, EXTREME.len())].to_string().into_bytes(),
        },
        12 => NAMES[pick(r, NAMES.len())].as_bytes().to_vec(),
        // bytes of any value but the separator and the terminator
        13 => (0..=r.below(12))
            .map(|_| match r.next() as u8 {
                0 | b' ' => 0xff,
                b => b,
            })
            .collect(),
        // a say link: the marker, a body of the RoF2 length or of another, a name, the marker
        14 => {
            let n = if r.below(2) == 0 { 56 } else { pick(r, 80) };
            let mut w = vec![0x12];
            w.extend((0..n).map(|_| match r.below(4) {
                0 => 0x80 | r.next() as u8,
                1 => b"0123456789ABCDEFabcdef"[pick(r, 22)],
                2 => b'0',
                _ => match r.next() as u8 {
                    0 | b' ' => b'0',
                    b => b,
                },
            }));
            w.extend(b"Fuzz");
            if r.below(4) != 0 {
                w.push(0x12);
            }
            w
        }
        _ => {
            let c = [b'A', b'9', b'%', 0xe9, b'"', b'-'][pick(r, 6)];
            vec![c; 1 + pick(r, 4000)]
        }
    }
}

/// A zone with a GM, a player, an NPC and the test items.
fn gm_world(db: crate::db::Db) -> (Server, u16, u16, u16) {
    let (mut s, _) = crate::itest::server(0, db, vec![crate::itest::test_zone_row()]);
    let mut src = DbItems::default();
    for (id, name, stack, bag, nodrop) in ITEMS {
        src.insert(item(id, name, stack, bag, nodrop));
    }
    s.items.source = Box::new(src);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let gm = add_client(&mut s, "Fuzzer", 1);
    if let Some(c) = s.cl(gm) {
        c.admin = 255;
    }
    let other = add_client(&mut s, "Victim", 2);
    give(&mut s, gm, 23, 9002, 20);
    give(&mut s, other, 24, 9001, 1);
    let t = crate::npc_types::NpcType {
        name: "Fuzz_Guard".into(),
        level: 30,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    let npc = s.add_npc(crate::npc::Npc::new(
        std::sync::Arc::new(t),
        0,
        [1.0, 2.0, 3.0, 4.0],
        None,
    ));
    (s, gm, other, npc)
}

async fn one_gm_seed(
    seed: u64,
    rounds: usize,
    db: crate::db::Db,
    found: &mut BTreeMap<String, (u32, String)>,
) -> u64 {
    install_watchdog();
    quiet_console();
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    crate::timer::set_for_test(10_000);
    let keys = gm_keywords();
    let commands = gm_commands();
    let mut sent = 0u64;
    for _ in 0..rounds {
        let (mut s, mut gm, mut other, mut npc) = gm_world(db.clone());
        let (tx, mut wrx) = tokio::sync::mpsc::unbounded_channel();
        s.world
            .on_event(&crate::servertalk::LinkEvent::Connected(tx));
        let start = r.below(commands.len() as u64) as usize;
        for k in 0..commands.len() {
            let (name, usage) = &commands[(start + k) % commands.len()];
            // a command may have removed its sender (a kick, a zone change, a shutdown): a new zone then
            if !s.entity.clients.contains_key(&gm) || !s.entity.clients.contains_key(&other) {
                (s, gm, other, npc) = gm_world(db.clone());
            }
            let ids = [gm, other, npc];
            // one command in eight comes from the player without status
            let who = if r.below(8) == 0 { other } else { gm };
            let target = match r.below(6) {
                0 => None,
                1 => Some(who),
                2 => Some(if who == gm { other } else { gm }),
                3 | 4 => Some(npc),
                _ => Some(r.next() as u16),
            };
            if let Some(c) = s.cl(who) {
                c.combat.target = target;
            }
            let mut msg = format!("#{name}").into_bytes();
            for _ in 0..r.below(7) {
                msg.push(b' ');
                msg.extend(gm_word(&mut r, &keys, usage, ids));
            }
            let shown: String = msg.escape_ascii().to_string().chars().take(400).collect();
            let desc = format!("client {who} (gm {gm}) target {target:?}: {shown}");
            LAST.with(|l| *l.borrow_mut() = desc.clone());
            HEARTBEAT.fetch_add(1, Ordering::Relaxed);
            sent += 1;
            if (Catch(Box::pin(s.command_dispatch(who, &msg, false))))
                .await
                .is_err()
            {
                let at = WHERE.with(|w| w.borrow().clone());
                found.entry(at).or_insert((0, desc)).0 += 1;
            }
            for c in s.entity.clients.values_mut() {
                c.outbox.clear();
            }
            while wrx.try_recv().is_ok() {}
            if k % 64 == 0 {
                drop_console_lines();
            }
        }
    }
    sent
}

/// Every GM command and every `#set` / `#show` / `#find` sub command with hostile arguments (extreme and
/// malformed numbers, bytes over 0x7f, say links, very long words, the names and ids of the zone's mobs,
/// the keywords of the command sources), from a GM and from a player, with and without a target: nothing
/// may panic or hang. `FUZZ_GM_ROUNDS` (default 2) and `FUZZ_GM_SEEDS` (default 2) size the run.
#[test]
fn the_gm_commands_survive_hostile_arguments() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (rounds, seeds) = (env("FUZZ_GM_ROUNDS", 2) as usize, env("FUZZ_GM_SEEDS", 2));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let mut sent = 0;
    for seed in 1..=seeds {
        sent += rt.block_on(one_gm_seed(
            seed,
            rounds,
            crate::itest::dead_db(),
            &mut found,
        ));
    }
    eprintln!("{sent} GM commands sent");
    for (at, (n, desc)) in &found {
        eprintln!(
            "FUZZ PANIC x{n} at {at}
    first input: {desc}"
        );
    }
    assert!(
        found.is_empty(),
        "{} distinct panics (see FUZZ PANIC lines)",
        found.len()
    );
}

/// The commands the GM fuzz broke, each an arithmetic overflow on a number at the end of its type:
/// `#aggrozone` (hate plus the first-hit bonus), `#worldshutdown` (seconds to milliseconds) and `#damage`
/// on a player (the PvP share of the hit).
#[tokio::test(flavor = "current_thread")]
async fn the_commands_the_gm_fuzz_broke_run() {
    let (mut s, gm, other, _) = gm_world(crate::itest::dead_db());
    for (target, cmd) in [
        (gm, "#aggrozone 99999999999999999999999 4294967296"),
        (gm, "#worldshutdown 99999999999999999999999 2"),
        (gm, "#worldshutdown 2 18446744073709551615"),
        (other, "#damage 99999999999999999999999"),
    ] {
        if let Some(c) = s.cl(gm) {
            c.combat.target = Some(target);
        }
        assert!(
            s.command_dispatch(gm, cmd.as_bytes(), false).await >= 0,
            "{cmd}"
        );
    }
}

mod db_fuzz;
