//! Parcels (`eparcel`): a parcel merchant (an NPC row with `is_parcel_merchant`), A sends an item, a part of a stack and
//! money to B, the throttle, a no-drop item and an unknown name are refused, B opens the merchant and retrieves.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;

use super::{Window, give, mark, nap, rows, second_character, see, since};

/// `Class::Merchant`.
pub const MERCHANT_CLASS: u32 = 41;

/// A: coin, a tradeable item (30), a no-drop item (31), a stack of 20 (29).
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    vec![
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 100, 50, 20, 10 FROM {p}character_data WHERE name = '{name}'"
        ),
        give(
            p,
            name,
            30,
            1,
            "itemclass = 0 AND nodrop = 1 AND stackable = 0 AND size <= 2 AND weight <= 10 AND (slots & 8192) <> 0",
        ),
        give(
            p,
            name,
            31,
            1,
            "itemclass = 0 AND nodrop = 0 AND stackable = 0 AND size <= 2 AND weight <= 10 AND (slots & 8192) <> 0",
        ),
        give(
            p,
            name,
            29,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ),
    ]
}

/// The merchant row and the rules: a short delivery delay so that the script can send more than one parcel.
pub async fn prepare(c: &mut mysql_async::Conn) -> Result<(), String> {
    use mysql_async::prelude::Queryable;
    for q in [
        "UPDATE npc_types SET is_parcel_merchant = 1, merchant_id = 99990002 WHERE id = 99990002",
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Parcel:ParcelDeliveryDelay', '6000')",
    ] {
        c.query_drop(q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

fn name64(s: &str) -> Vec<u8> {
    let mut v = vec![0u8; 64];
    v[..s.len().min(63)].copy_from_slice(&s.as_bytes()[..s.len().min(63)]);
    v
}

/// `Parcel_Struct` of RoF2 (224 bytes): the merchant, the slot (slot, sub index, aug index, 0), the quantity, 0 = item
/// or 1 = money, the recipient, the note, three unknowns.
fn send(npc: u32, slot: i16, qty: u32, money: bool, to: &str, note: &str) -> Vec<u8> {
    let mut b = npc.to_le_bytes().to_vec();
    for s in [slot, -1, -1, 0] {
        b.extend(s.to_le_bytes());
    }
    b.extend(qty.to_le_bytes());
    b.extend(u32::from(money).to_le_bytes());
    b.extend(name64(to));
    let mut n = vec![0u8; 128];
    n[..note.len()].copy_from_slice(note.as_bytes());
    b.extend(n);
    b.extend([0u8; 12]);
    assert_eq!(b.len(), 224);
    b
}

fn open(npc: u32, me: u32) -> Vec<u8> {
    let mut b = vec![];
    for v in [npc, me, 1] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1.0f32.to_le_bytes());
    b.extend((-1i32).to_le_bytes());
    b.extend((-1i32).to_le_bytes());
    b
}

fn retrieve(npc: u32, me: u32, slot: u32, item: u32) -> Vec<u8> {
    let mut b = vec![];
    for v in [npc, me, slot, item] {
        b.extend(v.to_le_bytes());
    }
    b
}

async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT c.name, p.slot_id, p.item_id, p.quantity, p.from_name, p.note FROM {p}character_parcels p \
         JOIN {p}character_data c ON c.id = p.char_id ORDER BY c.name, p.slot_id",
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
    v
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    let seed = vec!["REPLACE INTO {p}character_currency (id, platinum) SELECT id, 1 FROM {p}character_data WHERE name = '{name}'".to_string()];
    let (mut b, name_b, cap_b) = match second_character(cfg_b, spec, &seed).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &mut b, &cap_b, &name_b, &mut w).await;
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
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        $w.push(Window {
            name: $name.into(),
            notes: notes().await,
            bots: vec![since($cap, fa), since($cap_b, fb)],
        });
    }};
}

async fn run(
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
    let npc = a
        .wait_until(
            |m| m.spawn_by_name("Eparcel").is_some(),
            Duration::from_secs(10),
        )
        .await
        .map_err(|e| format!("no parcel merchant: {e}"))
        .map(|_| a.with_model(|m| m.spawn_by_name("Eparcel").map(|s| s.info.id)))?
        .ok_or("no merchant spawn")?;
    // the delivery timer starts when the client is made (parcels.cpp:330: the first Check() is true only once the delay has
    // passed since then): both stacks are given the time, or the first send's timing depends on how fast the zone-in was
    eq_bot::time::sleep(Duration::from_secs(8)).await;
    let (ia, ib) = (
        u32::from(a.with_model(|m| m.me.id)),
        u32::from(b.with_model(|m| m.me.id)),
    );
    window!(w, "A opens the parcel merchant", cap, cap_b, {
        a.send_raw(ops::OP_ShopRequest, open(npc, ia));
    });
    window!(w, "A sends an item to B", cap, cap_b, {
        a.send_raw(
            ops::OP_ShopSendParcel,
            send(npc, 30, 1, false, name_b, "an item"),
        );
    });
    window!(
        w,
        "A sends a second parcel at once (the delay)",
        cap,
        cap_b,
        {
            a.send_raw(
                ops::OP_ShopSendParcel,
                send(npc, 29, 5, false, name_b, "five of the stack"),
            );
        }
    );
    eq_bot::time::sleep(Duration::from_secs(7)).await;
    window!(w, "A sends part of a stack", cap, cap_b, {
        a.send_raw(
            ops::OP_ShopSendParcel,
            send(npc, 29, 5, false, name_b, "five of the stack"),
        );
    });
    eq_bot::time::sleep(Duration::from_secs(7)).await;
    window!(w, "A sends a no-drop item", cap, cap_b, {
        a.send_raw(
            ops::OP_ShopSendParcel,
            send(npc, 31, 1, false, name_b, "no drop"),
        );
    });
    window!(w, "A sends to a name that does not exist", cap, cap_b, {
        a.send_raw(
            ops::OP_ShopSendParcel,
            send(npc, 29, 1, false, "Nobodyhere", "who"),
        );
    });
    eq_bot::time::sleep(Duration::from_secs(7)).await;
    window!(w, "A sends money", cap, cap_b, {
        a.move_coin(1, 3, 3, 2);
        nap().await;
        a.move_coin(1, 3, 2, 3);
        nap().await;
        // the money's quantity is in copper: 2 platinum and 3 gold
        a.send_raw(
            ops::OP_ShopSendParcel,
            send(npc, -1, 2300, true, name_b, "coin"),
        );
    });
    window!(w, "A closes the merchant", cap, cap_b, {
        a.close_shop();
    });
    window!(w, "B opens the merchant: the list", cap, cap_b, {
        b.send_raw(ops::OP_ShopRequest, open(npc, ib));
    });
    // the first parcel's slot is 1 (the item), the second 2 (the stack), the third 3 (the money)
    let item = rows("SELECT item_id FROM {p}character_parcels ORDER BY slot_id").await;
    let ids: Vec<u32> = item.iter().filter_map(|r| r.parse().ok()).collect();
    for (i, id) in ids.iter().enumerate() {
        let slot = i as u32 + 1;
        window!(w, format!("B retrieves parcel {slot}"), cap, cap_b, {
            b.send_raw(ops::OP_ShopRetrieveParcel, retrieve(npc, ib, slot, *id));
        });
    }
    window!(w, "B retrieves a parcel that is not there", cap, cap_b, {
        b.send_raw(ops::OP_ShopRetrieveParcel, retrieve(npc, ib, 9, 1001));
    });
    window!(w, "B closes the merchant", cap, cap_b, {
        b.close_shop();
    });
    Ok(())
}
