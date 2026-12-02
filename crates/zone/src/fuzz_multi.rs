//! A fuzz of several clients acting on each other at once (test only): three clients in one zone buy and
//! sell through barter (buy lines, sales at any price, quantity, slot and buyer), invite, follow, disband and
//! raid each other, move items and coin between every kind of slot, and are disconnected in the middle of it.
//!
//! The invariant: the coin and every item id summed over the clients that are still there and the ones that
//! left (counted as they were at the moment they left) never change: a barter sale moves value from one to
//! the other, nothing may create it, destroy it or leave it in a half finished state. `MULTI_FUZZ_ITERS`
//! (default 4000) and `MULTI_FUZZ_SEEDS` (default 8) size the run.

use std::collections::BTreeMap;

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

const EXTREME: [u32; 16] = [
    0,
    1,
    2,
    3,
    0xFF,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    999,
    1000,
    1001,
    100_000,
    2_000_000_000,
    23,
    33,
];

const ITEMS: [(u32, &str, i16, u8); 4] = [
    (9101, "Multi Sword", 1, 1),
    (9102, "Multi Ore", 20, 1),
    (9103, "Multi Gem", 1, 1),
    (9104, "Multi Cursed", 1, 0),
];

fn item(id: u32, name: &str, stack: i16, nodrop: u8) -> ItemData {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    d.NoDrop = nodrop;
    d.Icon = 100 + id;
    d.Size = 1;
    d.StackSize = stack;
    d.Stackable = u8::from(stack > 1);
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
    c.pp.platinum = 60;
    c.pp.gold = 9;
    c.pp.silver = 4;
    c.pp.copper = 3;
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

type Totals = (i128, BTreeMap<u32, i128>);

fn totals_of(c: &Client) -> Totals {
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
    let v = |a: i32| i128::from(a);
    coin += v(c.pp.platinum) * 1000 + v(c.pp.gold) * 100 + v(c.pp.silver) * 10 + v(c.pp.copper);
    coin += v(c.pp.platinum_bank) * 1000
        + v(c.pp.gold_bank) * 100
        + v(c.pp.silver_bank) * 10
        + v(c.pp.copper_bank);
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
    (coin, items)
}

fn add_totals(a: &mut Totals, b: &Totals) {
    a.0 += b.0;
    for (k, v) in &b.1 {
        *a.1.entry(*k).or_default() += v;
    }
}

fn cstr_into(o: &mut Vec<u8>, s: &str) {
    o.extend(s.as_bytes());
    o.push(0);
}

/// RoF2 OP_BuyerItems "buy line" (action 6)
fn rof2_buy_line(slot: u32, item: u32, name: &str, quantity: u32, cost: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(6u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(slot.to_le_bytes());
    b.push(1);
    b.extend(item.to_le_bytes());
    cstr_into(&mut b, name);
    b.extend(0u32.to_le_bytes());
    b.extend(quantity.to_le_bytes());
    b.push(1);
    b.extend(cost.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([0u8; 13]);
    b
}

/// RoF2 OP_BuyerItems "sell item" (action 9)
fn rof2_sell(
    buyer_entity: u32,
    slot: u32,
    item: u32,
    name: &str,
    quantity: u32,
    price: u32,
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(9u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(buyer_entity.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([0u8; 11]);
    b.extend(slot.to_le_bytes());
    b.push(1);
    b.extend(item.to_le_bytes());
    cstr_into(&mut b, name);
    b.extend(0u32.to_le_bytes());
    b.extend(quantity.to_le_bytes());
    b.push(1);
    b.extend(price.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([0u8; 13]);
    b.extend(quantity.to_le_bytes());
    b
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn inv_dump(s: &Server, id: u16) -> String {
    let Some(c) = s.entity.clients.get(&id) else {
        return String::new();
    };
    let mut v: Vec<String> = c
        .items
        .inv
        .top_items()
        .map(|(slot, i)| format!("{slot}:{}x{}", { i.item.ID }, i.charges))
        .collect();
    v.extend(
        c.items
            .inv
            .cursor
            .iter()
            .map(|i| format!("cursor:{}x{}", { i.item.ID }, i.charges)),
    );
    v.join(" ")
}

fn name64(n: &str) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[..n.len()].copy_from_slice(n.as_bytes());
    b
}

async fn one_seed(seed: u64, iters: usize) {
    crate::fuzz::quiet_console();
    let mut r = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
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
    for (id, name, stack, nodrop) in ITEMS {
        src.insert(item(id, name, stack, nodrop));
    }
    s.items.source = Box::new(src);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let names = ["Alpha", "Bravo", "Charlie"];
    let ids: Vec<u16> = names
        .iter()
        .enumerate()
        .map(|(i, n)| add_client(&mut s, n, i as u32 + 1))
        .collect();
    for &id in &ids {
        give(&mut s, id, 23, 9101, 1);
        give(&mut s, id, 24, 9102, 15);
        give(&mut s, id, 25, 9103, 1);
        give(&mut s, id, 26, 9104, 1);
        if let Some(c) = s.cl(id) {
            c.buyer.active = r.below(2) == 0 || id == ids[0];
            c.buyer.barter_time = unix_now() + 5;
        }
    }
    let mut initial: Totals = (0, BTreeMap::new());
    for &id in &ids {
        add_totals(&mut initial, &totals_of(&s.entity.clients[&id]));
    }
    // a sale that must go through (so that the random ones can be told from a dead harness)
    {
        let (a, b) = (ids[0], ids[1]);
        let (_, w) = (0, rof2_buy_line(0, 9102, "Multi Ore", 3, 500));
        let (op, d) = decode_emu(ops::OP_BuyerItems, &w).unwrap();
        s.handle_packet(a, op, &d).await;
        let w = rof2_sell(u32::from(a), 0, 9102, "Multi Ore", 2, 1);
        let (op, d) = decode_emu(ops::OP_BuyerItems, &w).unwrap();
        s.handle_packet(b, op, &d).await;
        let ca = totals_of(&s.entity.clients[&a]);
        let cb = totals_of(&s.entity.clients[&b]);
        assert_eq!(ca.1[&9102], 17, "the buyer has the ore");
        assert_eq!(cb.1[&9102], 13, "the seller gave the ore");
        assert_eq!(
            ca.0 + cb.0,
            2 * (60 * 1000 + 900 + 40 + 3),
            "the coin is the same in all"
        );
        assert_eq!(cb.0 - (60 * 1000 + 900 + 40 + 3), 1000, "paid 2 x 500");
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
    }
    let mut gone: Totals = (0, BTreeMap::new());
    let mut alive: Vec<u16> = ids.clone();
    let mut last: String;
    let mut history: Vec<String> = vec![];
    // the buy lines the clients have listed, so that most sales hit one
    let mut lines: Vec<(u16, u32, usize)> = vec![];
    let mut coin_moves = 0u32;
    let mut last_coin: Vec<i128> = vec![];
    for i in 0..iters {
        if alive.len() < 2 {
            break;
        }
        let who = alive[r.below(alive.len() as u64) as usize];
        let target = ids[r.below(3) as usize];
        let nm = |id: u16| names[ids.iter().position(|x| *x == id).unwrap_or(0)];
        let pick = |r: &mut Rng| EXTREME[r.below(EXTREME.len() as u64) as usize];
        // a seller's search is fresh for every sale this round
        if let Some(c) = s.cl(who) {
            c.buyer.barter_time = unix_now() + 5;
        }
        // the stalls stay open (a stall check is not what is fuzzed here): a random OP_Barter may have closed one
        for &id in &alive {
            if let Some(c) = s.cl(id)
                && id != ids[2]
            {
                c.buyer.active = true;
            }
        }
        let (op, data, wire): (EmuOp, Vec<u8>, bool) = match if seed % 2 == 1 && r.below(10) < 7 {
            r.below(6)
        } else {
            r.below(14)
        } {
            0 | 1 => {
                let k = r.below(4) as usize;
                let (id, name, ..) = ITEMS[k];
                let slot = r.below(4) as u32;
                lines.push((who, slot, k));
                if lines.len() > 12 {
                    lines.remove(0);
                }
                let qty = if r.below(3) == 0 {
                    pick(&mut r)
                } else {
                    1 + r.below(6) as u32
                };
                let cost = if r.below(3) == 0 {
                    pick(&mut r)
                } else {
                    1 + r.below(2000) as u32
                };
                (
                    ops::OP_BuyerItems,
                    rof2_buy_line(slot, id, name, qty, cost),
                    true,
                )
            }
            2..=5 => {
                // a sale to somebody who listed a line, most of the time
                let (buyer, slot, k) = if !lines.is_empty() && r.below(10) < 8 {
                    lines[r.below(lines.len() as u64) as usize]
                } else {
                    (target, r.below(4) as u32, r.below(4) as usize)
                };
                let (id, name, ..) = ITEMS[k];
                let qty = if r.below(8) == 0 {
                    pick(&mut r)
                } else {
                    1 + r.below(4) as u32
                };
                (
                    ops::OP_BuyerItems,
                    rof2_sell(u32::from(buyer), slot, id, name, qty, pick(&mut r)),
                    true,
                )
            }
            6 => {
                // group invite / follow / cancel
                let mut d = name64(nm(target));
                d.extend(name64(nm(who)));
                let op = [
                    ops::OP_GroupInvite,
                    ops::OP_GroupInvite2,
                    ops::OP_GroupFollow,
                    ops::OP_GroupFollow2,
                    ops::OP_GroupCancelInvite,
                ][r.below(5) as usize];
                (op, d, false)
            }
            7 => {
                let mut d = name64(nm(target));
                d.extend(name64(nm(who)));
                (ops::OP_GroupDisband, d, false)
            }
            8 => {
                // raid commands: action, names, then extreme fields
                let mut d = vec![0u8; 144];
                d[..4].copy_from_slice(&(r.below(40) as u32).to_le_bytes());
                d[4..4 + nm(target).len()].copy_from_slice(nm(target).as_bytes());
                d[68..68 + nm(who).len()].copy_from_slice(nm(who).as_bytes());
                for k in 0..4 {
                    d[132 + k * 3..132 + k * 3 + 3]
                        .copy_from_slice(&pick(&mut r).to_le_bytes()[..3]);
                }
                (ops::OP_RaidInvite, d, false)
            }
            9..=11 => {
                // move an item between any two slots (general, bags, cursor, bank, trade, worn)
                // (not slot -1: as upstream, a move to or from it destroys the item, the client's own business)
                let slots: [u32; 13] = [0, 1, 22, 23, 24, 25, 26, 33, 251, 262, 2000, 2001, 3000];
                let a = slots[r.below(13) as usize];
                let b = slots[r.below(13) as usize];
                let mut d = a.to_le_bytes().to_vec();
                d.extend(b.to_le_bytes());
                d.extend(
                    (if r.below(3) == 0 {
                        pick(&mut r)
                    } else {
                        r.below(25) as u32
                    })
                    .to_le_bytes(),
                );
                (ops::OP_MoveItem, d, false)
            }
            12 => {
                // coin between the inventory, the bank and the trade window
                let mut d = vec![];
                for v in [
                    1 + r.below(3) as u32,
                    1 + r.below(3) as u32,
                    r.below(4) as u32,
                    r.below(4) as u32,
                    pick(&mut r),
                ] {
                    d.extend(v.to_le_bytes());
                }
                (ops::OP_MoveCoin, d, false)
            }
            _ => {
                // the buyer mode switches (OP_Barter actions), a stranger's window
                let mut d = vec![];
                for v in [r.below(30) as u32, u32::from(target), pick(&mut r)] {
                    d.extend(v.to_le_bytes());
                }
                (ops::OP_Barter, d, true)
            }
        };
        let (op, data) = if wire {
            match decode_emu(op, &data) {
                Ok(x) => x,
                Err(_) => (op, data),
            }
        } else {
            (op, data)
        };
        last = format!(
            "{} sends op {} ({}) len {}: {:02x?}",
            nm(who),
            ops::NAMES.get(op.0 as usize).copied().unwrap_or("?"),
            op.0,
            data.len(),
            &data[..data.len().min(80)]
        );
        history.push(last.clone());
        let pre = inv_dump(&s, who);
        s.handle_packet(who, op, &data).await;
        // in the middle of it somebody goes
        if r.below(400) == 0 && alive.len() > 2 {
            let gone_id = alive.remove(r.below(alive.len() as u64) as usize);
            add_totals(&mut gone, &totals_of(&s.entity.clients[&gone_id]));
            s.client_destroy(gone_id).await;
            last = format!("{} was disconnected", nm(gone_id));
        }
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
        while wrx.try_recv().is_ok() {}
        if i % 64 == 0 {
            crate::fuzz::drop_console_lines();
        }
        let coins: Vec<i128> = alive
            .iter()
            .map(|id| totals_of(&s.entity.clients[id]).0)
            .collect();
        if coins != last_coin {
            coin_moves += 1;
            last_coin = coins;
        }
        let mut now: Totals = gone.clone();
        for &id in &alive {
            add_totals(&mut now, &totals_of(&s.entity.clients[&id]));
        }
        if now != initial {
            eprintln!("  before the last packet: {pre}");
            eprintln!("  after it:              {}", inv_dump(&s, who));
            for h in history.iter().rev().take(14).rev() {
                eprintln!("  history: {h}");
            }
        }
        assert!(
            now == initial,
            "seed {seed} iteration {i}: coin and items changed.\n  before: {initial:?}\n  after:  {now:?}\n  last:   {last}"
        );
    }
    eprintln!(
        "seed {seed}: the coin moved between the clients {coin_moves} times; buy lines held: {:?}",
        s.entity
            .clients
            .values()
            .map(|c| (c.buyer.active, c.buyer.lines.len()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn clients_acting_on_each_other_conserve_coin_and_items() {
    let iters: usize = std::env::var("MULTI_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4000);
    let seeds: u64 = std::env::var("MULTI_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for seed in 1..=seeds {
        rt.block_on(one_seed(seed, iters));
    }
}
