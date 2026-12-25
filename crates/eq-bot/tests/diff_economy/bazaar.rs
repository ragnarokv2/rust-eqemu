//! Bazaar trader mode (`ebazaar`) and buyer (barter) mode (`ebuyer`): the trader prices the items of a Trader's
//! Satchel and goes trader, the other player searches the bazaar window, clicks, buys part of a stack, the rest and the
//! last item; a buyer sets a buy line and a seller sells to it.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Window, give, mark, nap, rows, second_character, see, since};

/// The Trader's Satchel (`bagtype` 51) in general slot 23 holds a tradeable item (4010) and a stack of 20 (4011).
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 3, 0, 0, 0 FROM {p}character_data WHERE name = '{name}'"
        ),
        give(p, name, 23, 1, "id = 17899"),
    ];
    if kind == "ebazaar" {
        v.push(give(p, name, 4010, 1, "itemclass = 0 AND nodrop = 1 AND stackable = 0 AND size <= 1 AND weight <= 1 AND id > 1000"));
        v.push(give(
            p,
            name,
            4011,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ));
    } else {
        // the buyer's seller: a tradeable stack to sell
        v.push(give(
            p,
            name,
            30,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ));
    }
    v
}

/// `ebuyer`: a buyer stall (a door that opens as `BuyerStall`, type 155) around the start point.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    kind: &str,
    short: &str,
    at: (f32, f32, f32),
) -> Result<(), String> {
    let mut qs = vec![];
    if kind == "ebuyer" {
        qs.push(format!(
            "CREATE TEMPORARY TABLE t_door SELECT * FROM doors WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ));
        qs.push(format!(
            "UPDATE t_door SET id = 99990001, doorid = 250, opentype = 155, size = 1000, pos_x = {}, pos_y = {}, pos_z = {}",
            at.0, at.1, at.2
        ));
        qs.push("INSERT INTO doors SELECT * FROM t_door".to_string());
    }
    if std::env::var("EQBOT_ECON_LOG").is_ok() {
        // the C++ zone's own account of a refused purchase (the logs of EQBOT_KEEP=1)
        qs.push("UPDATE logsys_categories SET log_to_file = 3, log_to_console = 0 WHERE log_category_description IN ('Trading', 'Error')".to_string());
    }
    for q in qs {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

fn text(b: &mut [u8], at: usize, s: &str) {
    b[at..at + s.len()].copy_from_slice(s.as_bytes());
}

/// OP_Trader, the 4404 byte list: action 1, 200 serials of 17 characters (18 apart) from 4, 200 prices from 3604.
fn begin(serials: &[u64], prices: &[u32]) -> Vec<u8> {
    let mut b = vec![0u8; 4404];
    b[..4].copy_from_slice(&1u32.to_le_bytes());
    for (i, s) in serials.iter().take(200).enumerate() {
        text(&mut b, 4 + 18 * i, &format!("{s:016}"));
    }
    for (i, p) in prices.iter().enumerate() {
        b[3604 + 4 * i..3608 + 4 * i].copy_from_slice(&p.to_le_bytes());
    }
    b
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// OP_TraderShop, search (132 bytes): the name, platinum bounds, level 1..100, up to 50 results.
fn search(name: &str, min_cost: u32) -> Vec<u8> {
    let mut b = vec![0u8; 132];
    let w = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    w(&mut b, 0, 7);
    for at in [20, 24, 28, 32, 36] {
        w(&mut b, at, u32::MAX);
    }
    text(&mut b, 40, name);
    w(&mut b, 104, min_cost);
    w(&mut b, 112, 1);
    w(&mut b, 116, 100);
    w(&mut b, 120, 50);
    b
}

/// OP_TraderShop, buy (284 bytes).
fn buy(
    trader: u32,
    seller: &str,
    buyer: &str,
    serial: &str,
    item: u32,
    price: u32,
    qty: u32,
) -> Vec<u8> {
    let mut b = vec![0u8; 284];
    let w = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    w(&mut b, 0, 10);
    w(&mut b, 16, trader);
    text(&mut b, 20, buyer);
    text(&mut b, 84, seller);
    text(&mut b, 244, serial);
    w(&mut b, 264, item);
    w(&mut b, 268, price);
    w(&mut b, 280, qty);
    b
}

/// The serial of an item in a search result: a row is the serial (17 bytes), the unit cost, the quantity, a zero (the
/// item id is not sent to RoF2), the icon and the item's name.
fn serial_in(results: &[super::diff::Entry], name: &str) -> Option<String> {
    for e in results.iter().filter(|e| e.op == "OP_BazaarSearch") {
        let b = &e.body;
        let n = name.as_bytes();
        for p in 33..b.len().saturating_sub(n.len()) {
            if &b[p..p + n.len()] == n && b[p + n.len()] == 0 {
                let s = &b[p - 33..p - 16];
                if s[..16].iter().all(u8::is_ascii_digit) && s[16] == 0 {
                    return Some(String::from_utf8_lossy(&s[..16]).to_string());
                }
            }
        }
    }
    None
}

/// The serials of what is in the Trader's Satchel in slot 23, in bag order, as the zone's `OP_CharInventory` told the
/// client (a header is the serial, the stack size and a word, the slot type, then the slot, the bag slot and the aug slot):
/// the server prices item `i` of its own list with the client's serial `i`, so the client's list starts with them.
fn satchel_serials(cap: &Capture) -> Vec<u64> {
    let mut found = vec![];
    for e in super::diff::trace(&cap.lock().unwrap())
        .iter()
        .filter(|e| e.op == "OP_CharInventory" && !e.sent)
    {
        let b = &e.body;
        for i in 0..b.len().saturating_sub(31) {
            if b[i..i + 16].iter().all(u8::is_ascii_digit) && b[i + 16] == 0 && b[i + 25] == 0 {
                let main = u16::from_le_bytes([b[i + 26], b[i + 27]]);
                let sub = i16::from_le_bytes([b[i + 28], b[i + 29]]);
                if main == 23 && (0..10).contains(&sub) {
                    let n: u64 = String::from_utf8_lossy(&b[i..i + 16]).parse().unwrap_or(0);
                    found.push((sub, n));
                }
            }
        }
    }
    found.sort();
    found.into_iter().map(|(_, n)| n).collect()
}

async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT c.name, t.slot_id, t.item_id, t.item_charges, t.item_cost, t.char_zone_id, t.active_transaction \
         FROM {p}trader t JOIN {p}character_data c ON c.id = t.char_id ORDER BY c.name, t.slot_id",
    )
    .await;
    v.extend(
        rows(
            "SELECT c.name, i.slot_id, i.item_id, i.charges FROM {p}inventory i \
             JOIN {p}character_data c ON c.id = i.character_id ORDER BY c.name, i.slot_id",
        )
        .await,
    );
    v.extend(
        rows(
            "SELECT c.name, u.platinum, u.gold, u.silver, u.copper FROM {p}character_currency u \
             JOIN {p}character_data c ON c.id = u.id ORDER BY c.name",
        )
        .await,
    );
    v.extend(rows("SELECT b.char_name, b.char_zone_id FROM {p}buyer b ORDER BY b.char_name").await);
    v.extend(
        rows(
            "SELECT l.buy_slot_id, l.item_id, l.item_qty, l.item_price FROM {p}buyer_buy_lines l ORDER BY l.buy_slot_id",
        )
        .await,
    );
    v
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    let mut seed = vec![
        "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
         SELECT id, 30, 0, 0, 0 FROM {p}character_data WHERE name = '{name}'"
            .to_string(),
    ];
    if kind == "ebuyer" {
        // the seller: a tradeable stack to sell to the buyer's line
        seed.push(give(
            "{p}",
            "{name}",
            30,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ));
    }
    let (mut b, name_b, cap_b) = match second_character(cfg_b, spec, &seed).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = if kind == "ebazaar" {
        trader(bot, cap, &mut b, &cap_b, &name_b, &mut w).await
    } else {
        buyer(bot, cap, &mut b, &cap_b, &name_b, &mut w).await
    };
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

macro_rules! window {
    ($w:ident, $name:expr, $cap:expr, $cap_b:expr, $body:block) => {{
        let (fa, fb) = (mark($cap), mark($cap_b));
        $body
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        $w.push(Window {
            name: $name.into(),
            notes: notes().await,
            bots: vec![since($cap, fa), since($cap_b, fb)],
        });
    }};
}

async fn trader(
    a: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = a.with_model(|m| m.me.name.clone());
    let _ = see(a, name_b).await?;
    let _ = see(b, &name_a).await?;
    let (ea, eb) = (
        u32::from(a.with_model(|m| m.me.id)),
        u32::from(b.with_model(|m| m.me.id)),
    );
    let serials = satchel_serials(cap);
    if serials.len() < 2 {
        return Err(format!("the satchel's serials: {serials:?}"));
    }
    // the items inside the satchel, in slot order: the sword (20 platinum), the stack (1 silver each)
    let ids: Vec<u32> =
        rows("SELECT item_id FROM {p}inventory WHERE slot_id IN (4010, 4011) ORDER BY slot_id")
            .await
            .iter()
            .filter_map(|r| r.parse().ok())
            .collect();
    let names = rows("SELECT it.name FROM {p}inventory i JOIN {p}items it ON it.id = i.item_id WHERE i.slot_id IN (4010, 4011) ORDER BY i.slot_id").await;
    let (sword_name, arrows_name) = (names[0].clone(), names[1].clone());
    let [sword, arrows] = ids[..] else {
        return Err(format!("the satchel holds {ids:?}"));
    };
    window!(
        w,
        "A goes trader: a sword for 20 platinum, a stack at 1 silver each",
        cap,
        cap_b,
        {
            a.send_raw(ops::OP_Trader, begin(&serials, &[20000, 100]));
        }
    );
    window!(
        w,
        "B opens the bazaar window and searches (any name)",
        cap,
        cap_b,
        {
            b.send_raw(ops::OP_TraderShop, words(&[26, 0, 0]));
            nap().await;
            b.send_raw(ops::OP_TraderShop, search("", 0));
        }
    );
    let found = since(cap_b, 0);
    let sn_sword = serial_in(&found, &sword_name).ok_or("no serial of the sword in the search")?;
    let sn_arrows =
        serial_in(&found, &arrows_name).ok_or("no serial of the stack in the search")?;
    window!(w, "B searches for 10 platinum and up", cap, cap_b, {
        b.send_raw(ops::OP_TraderShop, search("", 10));
    });
    window!(w, "B searches for a name nobody sells", cap, cap_b, {
        b.send_raw(ops::OP_TraderShop, search("Nothing Like This", 0));
    });
    window!(w, "B clicks the trader", cap, cap_b, {
        b.send_raw(ops::OP_TraderShop, words(&[28, ea, 0]));
    });
    window!(w, "B buys 5 of the stack", cap, cap_b, {
        b.send_raw(
            ops::OP_TraderShop,
            buy(ea, &name_a, name_b, &sn_arrows, arrows, 100, 5),
        );
    });
    window!(w, "B buys an item that is not for sale", cap, cap_b, {
        b.send_raw(
            ops::OP_TraderShop,
            buy(ea, &name_a, name_b, "0000000000000001", sword, 20000, 1),
        );
    });
    window!(
        w,
        "A raises the price of the stack while B is in the window",
        cap,
        cap_b,
        {
            let mut p = vec![0u8; 32];
            p[..4].copy_from_slice(&3u32.to_le_bytes());
            text(&mut p, 4, &sn_arrows);
            p[28..32].copy_from_slice(&200u32.to_le_bytes());
            a.send_raw(ops::OP_Trader, p);
        }
    );
    window!(w, "B buys the other 15", cap, cap_b, {
        b.send_raw(
            ops::OP_TraderShop,
            buy(ea, &name_a, name_b, &sn_arrows, arrows, 200, 15),
        );
    });
    window!(
        w,
        "B buys the sword: the last item, the trader goes off",
        cap,
        cap_b,
        {
            b.send_raw(
                ops::OP_TraderShop,
                buy(ea, &name_a, name_b, &sn_sword, sword, 20000, 1),
            );
        }
    );
    let _ = eb;
    window!(w, "A stops trading (not a trader any more)", cap, cap_b, {
        a.send_raw(ops::OP_Trader, words(&[2, ea, 0]));
    });
    Ok(())
}

/// A cstring.
fn cstr(b: &mut Vec<u8>, s: &str) {
    b.extend(s.as_bytes());
    b.push(0);
}

/// One buy line as the RoF2 client writes it (create and sell): slot, enabled, item, name, icon, quantity, toggle,
/// unit cost in copper, no trade items.
fn line(b: &mut Vec<u8>, slot: u32, item: u32, name: &str, icon: u32, qty: u32, cost: u32) {
    b.extend(slot.to_le_bytes());
    b.push(1);
    b.extend(item.to_le_bytes());
    cstr(b, name);
    b.extend(icon.to_le_bytes());
    b.extend(qty.to_le_bytes());
    b.push(0);
    b.extend(cost.to_le_bytes());
    b.extend(0u32.to_le_bytes());
}

async fn buyer(
    a: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = a.with_model(|m| m.me.name.clone());
    let _ = see(a, name_b).await?;
    let _ = see(b, &name_a).await?;
    let (ea, _) = (
        u32::from(a.with_model(|m| m.me.id)),
        u32::from(b.with_model(|m| m.me.id)),
    );
    let item = rows("SELECT i.item_id, it.name, it.icon FROM {p}inventory i JOIN {p}items it ON it.id = i.item_id WHERE i.slot_id = 30")
        .await
        .first()
        .cloned()
        .ok_or("the seller has no stack")?;
    let f: Vec<&str> = item.split(',').collect();
    let (item_id, item_name, icon): (u32, String, u32) = (
        f[0].parse().unwrap(),
        f[1].to_string(),
        f[2].parse().unwrap(),
    );
    let char_a: u32 = rows("SELECT id FROM {p}character_data ORDER BY id")
        .await
        .first()
        .and_then(|r| r.parse().ok())
        .ok_or("no character id")?;
    window!(w, "A goes buyer", cap, cap_b, {
        a.send_raw(ops::OP_Barter, words(&[2]));
    });
    window!(
        w,
        "A sets a buy line: 10 of the item at 1 silver",
        cap,
        cap_b,
        {
            let mut p = 6u32.to_le_bytes().to_vec();
            p.extend(1u16.to_le_bytes());
            line(&mut p, 0, item_id, &item_name, icon, 10, 100);
            p.extend([0u8; 13]);
            a.send_raw(ops::OP_BuyerItems, p);
        }
    );
    window!(w, "B searches the buy lines of this zone", cap, cap_b, {
        let mut p = vec![0u8; 83];
        p[..4].copy_from_slice(&1u32.to_le_bytes());
        p[80] = 1;
        b.send_raw(ops::OP_Barter, p);
    });
    let slot: u32 = rows("SELECT buy_slot_id FROM {p}buyer_buy_lines ORDER BY buy_slot_id")
        .await
        .first()
        .and_then(|r| r.parse().ok())
        .unwrap_or(0);
    window!(w, "B sells an item it does not have", cap, cap_b, {
        let mut p = 9u32.to_le_bytes().to_vec();
        p.extend(1u32.to_le_bytes());
        p.extend([0u8; 4]);
        p.extend(ea.to_le_bytes());
        p.extend(char_a.to_le_bytes());
        p.extend([0u8; 11]);
        line(&mut p, slot, 1001, "Nothing", 1, 10, 100);
        p.extend(ea.to_le_bytes());
        p.extend(char_a.to_le_bytes());
        p.extend(a.with_model(|m| m.me.zone_id as u32).to_le_bytes());
        cstr(&mut p, &name_a);
        p.extend(1u32.to_le_bytes());
        p.extend([0u8; 4]);
        b.send_raw(ops::OP_BuyerItems, p);
    });
    window!(w, "B sells 4 to the buy line", cap, cap_b, {
        let mut p = 9u32.to_le_bytes().to_vec();
        p.extend(1u32.to_le_bytes());
        p.extend([0u8; 4]);
        p.extend(ea.to_le_bytes());
        p.extend(char_a.to_le_bytes());
        p.extend([0u8; 11]);
        line(&mut p, slot, item_id, &item_name, icon, 10, 100);
        p.extend(ea.to_le_bytes());
        p.extend(char_a.to_le_bytes());
        p.extend(a.with_model(|m| m.me.zone_id as u32).to_le_bytes());
        cstr(&mut p, &name_a);
        p.extend(4u32.to_le_bytes());
        p.extend([0u8; 4]);
        b.send_raw(ops::OP_BuyerItems, p);
    });
    window!(
        w,
        "B sells the other 6 and then asks for more than the line holds",
        cap,
        cap_b,
        {
            let mut p = 9u32.to_le_bytes().to_vec();
            p.extend(1u32.to_le_bytes());
            p.extend([0u8; 4]);
            p.extend(ea.to_le_bytes());
            p.extend(char_a.to_le_bytes());
            p.extend([0u8; 11]);
            line(&mut p, slot, item_id, &item_name, icon, 6, 100);
            p.extend(ea.to_le_bytes());
            p.extend(char_a.to_le_bytes());
            p.extend(a.with_model(|m| m.me.zone_id as u32).to_le_bytes());
            cstr(&mut p, &name_a);
            p.extend(6u32.to_le_bytes());
            p.extend([0u8; 4]);
            b.send_raw(ops::OP_BuyerItems, p);
        }
    );
    window!(w, "A turns buyer mode off", cap, cap_b, {
        a.send_raw(ops::OP_Barter, words(&[3]));
    });
    Ok(())
}
