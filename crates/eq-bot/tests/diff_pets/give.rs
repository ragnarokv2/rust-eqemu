//! Items given to a pet: the trade window of a pet (`Client::FinishTrade`, trading.cpp:540-600: `NPC::CanPetTakeItem`,
//! `AddLootDrop(..., equip)`) and what the pet then wears.

use std::collections::BTreeMap;

use eq_bot::Bot;
use eq_bot::net::Capture;
use mysql_async::prelude::Queryable;

use super::{Ids, pet_of, pick};
use crate::diff_casting::{Act, Window, win};

/// Where the seeded items sit (general slots after the reagents).
const SLOTS: [(&str, u32); 5] = [
    ("sword", 27),
    ("chest", 28),
    ("nodrop", 29),
    ("food", 30),
    ("bag", 31),
];

pub fn seed_sql(kind: &str, p: &str, me: &str) -> Vec<String> {
    if kind != "pgive" {
        return vec![];
    }
    SLOTS
        .iter()
        .map(|(k, slot)| {
            format!(
                "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {me}, {slot}, {}, 1",
                pick(k)
            )
        })
        .collect()
}

pub async fn pick_items(
    c: &mut mysql_async::Conn,
    kind: &str,
    picks: &mut BTreeMap<String, u32>,
) -> Result<(), String> {
    if kind != "pgive" {
        return Ok(());
    }
    for (k, w) in [
        // a one hand slashing weapon for the primary slot (bit 13), plain
        (
            "sword",
            "itemtype = 0 AND (slots & 8192) != 0 AND nodrop = 1 AND norent = 1 AND loregroup = 0 AND attuneable = 0 AND questitemflag = 0 AND stackable = 0 AND reqlevel = 0",
        ),
        // chest armour (bit 17)
        (
            "chest",
            "itemtype = 10 AND (slots & 131072) != 0 AND nodrop = 1 AND norent = 1 AND loregroup = 0 AND attuneable = 0 AND questitemflag = 0 AND stackable = 0 AND reqlevel = 0",
        ),
        // no drop (the pet refuses it)
        (
            "nodrop",
            "itemtype = 0 AND (slots & 8192) != 0 AND nodrop = 0 AND norent = 1 AND loregroup = 0 AND questitemflag = 0",
        ),
        // not wearable (food)
        (
            "food",
            "itemtype = 14 AND slots = 0 AND nodrop = 1 AND stackable = 0 AND loregroup = 0",
        ),
        // a bag
        (
            "bag",
            "itemclass = 1 AND bagslots = 4 AND nodrop = 1 AND norent = 1 AND loregroup = 0 AND bagtype = 0",
        ),
    ] {
        let q = format!("SELECT MIN(id) FROM items WHERE {w}");
        let id: Option<u32> = c
            .query_first(&q)
            .await
            .map_err(|e| format!("{q}: {e}"))?
            .flatten();
        picks.insert(k.into(), id.ok_or(format!("no item for {q}"))?);
    }
    Ok(())
}

fn ask(b: &Bot) {
    if let Some(p) = pet_of(b) {
        b.trade_request(u32::from(p));
    }
}

fn accept(b: &Bot) {
    if let Some(p) = pet_of(b) {
        b.trade_accept(u32::from(p));
    }
}

fn cancel(b: &Bot) {
    if let Some(p) = pet_of(b) {
        b.trade_cancel(u32::from(p));
    }
}

/// The acts of giving the item of general slot `slot` to the pet: target it, open the window, the item to the cursor and
/// into the window, accept.
fn give(slot: u32) -> Vec<Act> {
    vec![
        Act::TargetPet,
        Act::Wait(300),
        Act::Fn(ask),
        Act::Wait(500),
        Act::Move(slot, 33),
        Act::Wait(300),
        Act::Move(33, 3000),
        Act::Wait(300),
        Act::Fn(accept),
        Act::Wait(1500),
    ]
}

pub async fn script(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    let earth = pick("Elemental: Earth");
    let _ = ids;
    win(
        bot,
        cap,
        w,
        "summon",
        "",
        &[Act::Cast(earth, ids.me, 0), Act::Wait(11_000)],
    )
    .await;
    for (name, acts) in [
        ("give a sword", give(SLOTS[0].1)),
        ("give chest armour", give(SLOTS[1].1)),
        ("give a no drop weapon", give(SLOTS[2].1)),
        ("give food", give(SLOTS[3].1)),
        ("give a bag", give(SLOTS[4].1)),
        (
            "cancel the window of a pet",
            vec![
                Act::TargetPet,
                Act::Wait(300),
                Act::Fn(ask),
                Act::Wait(500),
                Act::Fn(cancel),
                Act::Wait(1000),
            ],
        ),
        ("pet report", vec![Act::Pet(0, 0), Act::Wait(1000)]),
        // the pet attacks with what it wears
        (
            "attack with the sword",
            vec![
                Act::Pet(2, ids.dummy),
                Act::Wait(5000),
                Act::Pet(28, 0),
                Act::Wait(1000),
            ],
        ),
        ("pet leaves", vec![Act::Pet(29, 0), Act::Wait(2500)]),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}
