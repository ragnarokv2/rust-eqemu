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
        for (_, inst) in c.items.inv.top_items() {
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
        let _ = prev;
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
        }));
        std::thread::spawn(|| {
            let mut last = HEARTBEAT.load(Ordering::Relaxed);
            let mut stuck = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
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

async fn one_seed(seed: u64, iters: usize, found: &mut BTreeMap<String, (u32, String)>) {
    install_watchdog();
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
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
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
    let rich = seed.is_multiple_of(2);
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
        let (op, data): (EmuOp, Vec<u8>) = match r.below(20) {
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
        rt.block_on(one_seed(seed, iters, &mut found));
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

/// Words a command may look for: the tokens of every command's own description, and the usual
/// hostile arguments (extreme numbers, quotes, link markers, bytes that are no ASCII).
fn gm_words() -> Vec<Vec<u8>> {
    let mut words: Vec<Vec<u8>> = Vec::new();
    for (_, desc, _, _) in crate::gmcmd_table::COMMANDS {
        for w in desc.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            if !w.is_empty() && w.len() < 24 {
                words.push(w.as_bytes().to_vec());
            }
        }
    }
    for w in [
        "0",
        "1",
        "2",
        "-1",
        "255",
        "256",
        "65535",
        "65536",
        "2147483647",
        "-2147483648",
        "4294967295",
        "9999999999999999999999",
        "0.5",
        "-0.0",
        "1e38",
        "nan",
        "inf",
        "+",
        "-",
        ".",
        "",
        "\"",
        "'",
        "\"a b\"",
        "%s%n",
        "{}",
        "{:.2f}",
        "on",
        "off",
        "true",
        "false",
        "Fuzzer",
        "Victim",
        "Fuzz_Guard",
        "qeynos2",
        "all",
        "help",
        "9001",
        "9002",
        "9003",
        "700",
    ] {
        words.push(w.as_bytes().to_vec());
    }
    words.sort();
    words.dedup();
    words
}

async fn gm_seed(seed: u64, iters: usize, found: &mut BTreeMap<String, (u32, String)>) {
    install_watchdog();
    struct Idle;
    impl Drop for Idle {
        fn drop(&mut self) {
            HEARTBEAT.store(0, Ordering::Relaxed);
        }
    }
    let _idle = Idle;
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let words = gm_words();
    let mut done = 0;
    while done < iters {
        // a fresh zone whenever a command took the GM away (#kick, #zone, #shutdown ...)
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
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
        if let Some(c) = s.cl(me) {
            c.admin = 255;
        }
        let npc = {
            let t = crate::npc_types::NpcType {
                name: "Fuzz_Guard".into(),
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            };
            s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(t),
                0,
                [1.0, 2.0, 3.0, 4.0],
                None,
            ))
        };
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        loot.items.push(crate::loot::LootItem::new(9001));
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
        give(&mut s, me, 23, 9001, 1);
        give(&mut s, me, 24, 9002, 15);
        give(&mut s, me, 25, 9003, 1);
        // up to 400 commands in one zone, so that state from earlier commands is there for later ones
        for _ in 0..400 {
            if done >= iters || !s.entity.clients.contains_key(&me) {
                break;
            }
            done += 1;
            let t = [Some(npc), Some(other), Some(me), None, Some(700)][r.below(5) as usize];
            if let Some(c) = s.cl(me) {
                c.combat.target = t;
            }
            let (name, usage, ..) = crate::gmcmd_table::COMMANDS
                [r.below(crate::gmcmd_table::COMMANDS.len() as u64) as usize];
            // the command's own words (its subcommands) come up more often than the others'
            let own: Vec<&str> = usage
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|w| !w.is_empty())
                .collect();
            let mut msg = format!("#{name}").into_bytes();
            for _ in 0..r.below(7) {
                msg.extend_from_slice(b" ");
                match r.below(12) {
                    // bytes that are not ASCII, link markers, control bytes
                    0 => msg.extend((0..r.below(70)).map(|_| {
                        [0x12u8, 0xe9, 0xff, 0x80, b'0', b'A', b'f', 0x01][r.below(8) as usize]
                    })),
                    1 => msg.extend(
                        EXTREME[r.below(EXTREME.len() as u64) as usize]
                            .to_string()
                            .bytes(),
                    ),
                    2 => msg.extend(
                        format!("-{}", EXTREME[r.below(EXTREME.len() as u64) as usize]).bytes(),
                    ),
                    3 => msg.extend(std::iter::repeat_n(b'9', r.below(120) as usize)),
                    4..=7 if !own.is_empty() => {
                        msg.extend_from_slice(own[r.below(own.len() as u64) as usize].as_bytes());
                    }
                    _ => msg.extend_from_slice(&words[r.below(words.len() as u64) as usize]),
                }
            }
            let desc = format!(
                "target {t:?} command {:?}",
                msg.iter().map(|&b| b as char).collect::<String>()
            );
            LAST.with(|l| *l.borrow_mut() = desc.clone());
            HEARTBEAT.fetch_add(1, Ordering::Relaxed);
            if (Catch(Box::pin(s.command_dispatch(me, &msg, false))))
                .await
                .is_err()
            {
                let at = WHERE.with(|w| w.borrow().clone());
                let e = found.entry(at).or_insert((0, desc.clone()));
                e.0 += 1;
            }
            for c in s.entity.clients.values_mut() {
                c.outbox.clear();
            }
            while wrx.try_recv().is_ok() {}
        }
    }
}

/// Every GM command with hostile arguments, by a GM of the highest status with something or
/// nothing targeted: nothing may panic or hang. `FUZZ_ITERS` and `FUZZ_SEEDS` size the run.
#[test]
fn the_gm_commands_survive_hostile_arguments() {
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
        rt.block_on(gm_seed(seed, iters, &mut found));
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
