//! The `items` and `augment` scenarios: the scripts and the character's rows.
//!
//! Server slot numbers (RoF2, `emu_constants.h`): worn 0-22, general 23-32, cursor 33, bank 2000-2023, shared bank
//! 2500-2501, world container 4000-4009, bag contents of general slot S at 4010 + (S - 23) * 10 + i, of the cursor
//! 4110 + i, of bank slot 2000 + k at 4120 + k * 10 + i, of shared bank slot 2500 + k at 4360 + k * 10 + i.

use super::*;

const CURSOR: u32 = 33;

pub fn bag(general: u32, i: u32) -> u32 {
    4010 + (general - 23) * 10 + i
}
pub fn bank_bag(k: u32, i: u32) -> u32 {
    4120 + k * 10 + i
}
pub fn shared_bag(k: u32, i: u32) -> u32 {
    4360 + k * 10 + i
}

fn me(p: &str, name: &str) -> String {
    format!("(SELECT id FROM {p}character_data WHERE name = '{name}')")
}

/// A row of the character's `inventory` (an item that is in the `items` table; none otherwise).
pub fn give(p: &str, name: &str, slot: u32, item: u32, charges: u32) -> String {
    format!(
        "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
         SELECT c.id, {slot}, i.id, {charges} FROM {p}character_data c JOIN {p}items i ON i.id = {item} WHERE c.name = '{name}'"
    )
}

/// The character starts with nothing but what the scenario gives (no starting items, no coin).
fn clear(p: &str, name: &str) -> Vec<String> {
    vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = {}",
            me(p, name)
        ),
        format!(
            "DELETE FROM {p}sharedbank WHERE account_id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ),
    ]
}

pub fn seed(p: &str, name: &str) -> Vec<String> {
    let mut v = clear(p, name);
    let g = |slot, item, charges| give(p, name, slot, item, charges);
    v.extend([
        // general: a cap, three stacks of Shade Silk (20, 5 and 99 of 100), a backpack with a shirt and some teeth in it,
        // an empty slot, a purse (small), a quiver, 50 arrows, a no drop item
        g(23, 1001, 1),
        g(24, 2790, 20),
        g(25, 2790, 5),
        g(26, 2790, 99),
        g(27, 17005, 1),
        g(bag(27, 0), 1004, 1),
        g(bag(27, 1), 9124, 4),
        g(29, 17009, 1),
        g(30, 17008, 1),
        g(31, 8005, 50),
        g(32, 1068, 1),
        // bank: a veil, a small bag holding arrows, a no drop pair of gloves only some classes wear, a lore necklace
        g(2000, 1002, 1),
        g(2001, 17003, 1),
        g(bank_bag(1, 0), 8005, 30),
        g(2003, 1153, 1),
        g(2004, 1061, 1),
        // shared bank: a lore item
        format!(
            "REPLACE INTO {p}sharedbank (account_id, slot_id, item_id, charges) \
             SELECT c.account_id, 2500, i.id, 1 FROM {p}character_data c JOIN {p}items i ON i.id = 1115 WHERE c.name = '{name}'"
        ),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank) \
             SELECT id, 50, 40, 30, 20, 10, 5, 5, 5 FROM {p}character_data WHERE name = '{name}'"
        ),
        format!(
            "UPDATE {p}account SET sharedplat = 7 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ),
    ]);
    v
}

fn op(label: &str, act: Act) -> Op {
    Op {
        label: label.into(),
        act,
        wait: 600,
    }
}

fn mv(label: &str, from: u32, to: u32, count: u32) -> Op {
    op(label, Act::Move(from, to, count))
}

pub fn script() -> Vec<Op> {
    let mut s = vec![];
    // ---- general slots and the cursor
    s.push(mv("cap to the cursor", 23, CURSOR, 0));
    s.push(mv("cursor to an empty general slot", CURSOR, 28, 0));
    s.push(mv(
        "general to general, direct, onto an item (swap)",
        28,
        32,
        0,
    ));
    s.push(mv(
        "general to general, direct, to an empty slot",
        32,
        23,
        0,
    ));
    s.push(mv(
        "item to the cursor while the cursor holds one (swap)",
        32,
        CURSOR,
        0,
    ));
    s.push(mv("cursor back to general", CURSOR, 32, 0));
    s.push(mv("a move from a slot with no item", 28, 23, 0));
    s.push(mv("a move from an empty slot onto an item", 22, 24, 0));
    s.push(mv("a move onto itself", 24, 24, 0));
    s.push(mv("a move to an invalid slot", 24, 9999, 0));
    // ---- worn slots
    s.push(mv("cap to the cursor again", 23, CURSOR, 0));
    s.push(mv("equip the cap in the head slot", CURSOR, 2, 0));
    s.push(mv("equip a cap in the ear slot (wrong slot)", 2, CURSOR, 0));
    s.push(mv("cap onto the chest slot (wrong slot)", CURSOR, 17, 0));
    s.push(mv("cap onto a free general slot", CURSOR, 23, 0));
    s.push(mv("an arrow stack to the ammo slot", 31, 22, 0));
    s.push(mv("the ammo stack back", 22, 31, 0));
    // ---- stacks
    s.push(mv("whole stack to the cursor", 24, CURSOR, 0));
    s.push(mv(
        "cursor stack onto a smaller stack (merge)",
        CURSOR,
        25,
        0,
    ));
    s.push(mv("split 10 off a stack onto the cursor", 25, CURSOR, 10));
    s.push(mv("split stack to an empty slot", CURSOR, 24, 0));
    s.push(mv("split 10 off again", 24, CURSOR, 10));
    s.push(mv(
        "cursor stack onto a nearly full stack (overflow stays)",
        CURSOR,
        26,
        0,
    ));
    s.push(mv(
        "the rest of the cursor stack onto a stack",
        CURSOR,
        25,
        0,
    ));
    s.push(mv("split more than the stack holds", 25, CURSOR, 500));
    s.push(mv("split of an item that is not a stack", 23, CURSOR, 1));
    s.push(mv("split onto an item of another kind", 25, 23, 3));
    s.push(mv("split straight into a general slot", 25, 28, 3));
    s.push(mv("split straight into the bag", 26, bag(27, 2), 4));
    s.push(mv("the rest of a stack into the bag", 28, bag(27, 3), 0));
    s.push(mv("stack merge, count given", 26, 25, 5));
    // ---- bags
    s.push(mv("an item into a bag slot", 23, bag(27, 4), 0));
    s.push(mv("a bag into a bag", 29, bag(27, 5), 0));
    s.push(mv("a bag to the cursor", 29, CURSOR, 0));
    s.push(mv(
        "a bag from the cursor into a bag",
        CURSOR,
        bag(27, 5),
        0,
    ));
    s.push(mv("the bag back to a general slot", CURSOR, 29, 0));
    s.push(mv(
        "a medium item into a small bag",
        bag(27, 0),
        bag(29, 0),
        0,
    ));
    s.push(mv(
        "a non arrow item into the quiver",
        bag(27, 0),
        bag(30, 0),
        0,
    ));
    s.push(mv("arrows into the quiver", 31, bag(30, 0), 0));
    s.push(mv("arrows out of the quiver", bag(30, 0), 31, 0));
    s.push(mv(
        "an item out of a bag to a general slot",
        bag(27, 1),
        23,
        0,
    ));
    s.push(mv(
        "an item out of a bag to the cursor",
        bag(27, 4),
        CURSOR,
        0,
    ));
    s.push(mv(
        "cursor to a bag slot of another bag",
        CURSOR,
        bag(29, 1),
        0,
    ));
    s.push(mv(
        "an item out of a bag onto an item in another bag (swap)",
        bag(29, 1),
        bag(27, 0),
        0,
    ));
    s.push(mv("a whole bag with its items to another slot", 27, 28, 0));
    s.push(mv("a bag onto an occupied slot (swap)", 28, 29, 0));
    s.push(mv("and back", 29, 28, 0));
    s.push(mv(
        "an item into a bag slot beyond the bag's size",
        31,
        bag(29, 9),
        0,
    ));
    s.push(mv(
        "an item into a slot of an empty general slot (no bag)",
        31,
        bag(27, 0),
        0,
    ));
    // ---- bank (a banker stands next to the start)
    s.push(mv("bank item to the cursor", 2000, CURSOR, 0));
    s.push(mv("cursor to a general slot", CURSOR, 27, 0));
    s.push(mv("general to bank, direct", 27, 2005, 0));
    s.push(mv("a no drop item to the bank", 32, 2006, 0));
    s.push(mv("bank to bank, direct", 2006, 2007, 0));
    s.push(mv("bank to bank onto an item (swap)", 2007, 2000, 0));
    s.push(mv("a bag into the bank", 28, CURSOR, 0));
    s.push(mv("cursor bag to a bank slot", CURSOR, 2008, 0));
    s.push(mv("an item into the bank bag", 31, bank_bag(8, 0), 0));
    s.push(mv("an item out of the bank bag", bank_bag(1, 0), CURSOR, 0));
    s.push(mv("cursor to a bank bag slot", CURSOR, bank_bag(1, 3), 0));
    s.push(mv(
        "a bank bag with its contents to another bank slot",
        2001,
        2009,
        0,
    ));
    s.push(mv(
        "a bank bag to the cursor, then to a general slot",
        2009,
        CURSOR,
        0,
    ));
    s.push(mv(
        "cursor to a general slot (a bag with contents)",
        CURSOR,
        28,
        0,
    ));
    s.push(mv("stack into the bank, split", 26, 2010, 7));
    s.push(mv("bank stack onto a general stack", 2010, 25, 0));
    s.push(mv(
        "class restricted item from the bank onto the hands",
        2003,
        12,
        0,
    ));
    s.push(mv(
        "the lore item in the bank to the cursor",
        2004,
        CURSOR,
        0,
    ));
    s.push(mv(
        "the lore item from the cursor to the general slot",
        CURSOR,
        24,
        0,
    ));
    // ---- shared bank
    s.push(mv("shared bank item to the cursor", 2500, CURSOR, 0));
    s.push(mv("cursor to a general slot", CURSOR, 27, 0));
    s.push(mv("a tradeable item to the shared bank", 27, 2501, 0));
    s.push(mv("shared bank to the cursor and back", 2501, CURSOR, 0));
    s.push(mv("cursor to the shared bank", CURSOR, 2501, 0));
    s.push(mv("a bag into the shared bank", 29, CURSOR, 0));
    s.push(mv(
        "cursor to shared bank slot 2 (is a bag)",
        CURSOR,
        2500,
        0,
    ));
    s.push(mv(
        "an item into a shared bank bag",
        31,
        shared_bag(0, 0),
        0,
    ));
    s.push(mv(
        "shared bank bag item to the cursor",
        shared_bag(0, 0),
        CURSOR,
        0,
    ));
    s.push(mv("cursor to a general slot", CURSOR, 31, 0));
    // ---- delete
    s.push(mv("an item to the cursor to destroy", 23, CURSOR, 0));
    s.push(op("destroy the cursor", Act::Destroy(CURSOR)));
    s.push(mv("a stack to the cursor to destroy", 25, CURSOR, 4));
    s.push(op("destroy the cursor stack", Act::Destroy(CURSOR)));
    s.push(op("delete an item in a general slot", Act::Destroy(24)));
    s.push(op("delete in an empty slot", Act::Destroy(23)));
    s.push(op("destroy an empty cursor", Act::Destroy(CURSOR)));
    // ---- money: slot 0 cursor, 1 inventory, 2 bank, 4 shared bank; type 0 copper .. 3 platinum
    s.push(op(
        "coin: inventory platinum to the cursor",
        Act::Coin(1, 0, 3, 3, 10),
    ));
    s.push(op("coin: cursor platinum back", Act::Coin(0, 1, 3, 3, 10)));
    s.push(op("coin: more than there is", Act::Coin(1, 0, 3, 3, 500)));
    s.push(op("coin: the cursor back", Act::Coin(0, 1, 3, 3, 500)));
    s.push(op(
        "coin: gold into platinum in the bank (conversion)",
        Act::Coin(1, 2, 2, 3, 15),
    ));
    s.push(op(
        "coin: platinum from the bank into gold (conversion)",
        Act::Coin(2, 1, 3, 2, 2),
    ));
    s.push(op("coin: silver into copper", Act::Coin(1, 0, 1, 0, 5)));
    s.push(op(
        "coin: copper into silver (a remainder)",
        Act::Coin(0, 1, 0, 1, 25),
    ));
    s.push(op(
        "coin: inventory to the shared bank",
        Act::Coin(1, 4, 3, 3, 5),
    ));
    s.push(op(
        "coin: shared bank to inventory",
        Act::Coin(4, 1, 3, 3, 3),
    ));
    s.push(op(
        "coin: gold to the shared bank (no such coin)",
        Act::Coin(1, 4, 2, 2, 5),
    ));
    s.push(op("coin: destroy", Act::Coin(1, -1, 3, 3, 1)));
    s.push(op("coin: from the void", Act::Coin(-1, 1, 3, 3, 1)));
    s.push(op("coin: a negative amount", Act::Coin(1, 0, 3, 3, -5)));
    s.push(op("coin: an invalid coin type", Act::Coin(1, 0, 7, 3, 5)));
    s.push(op(
        "coin: out of the trade window",
        Act::Coin(3, 1, 3, 3, 5),
    ));
    s.push(op(
        "coin: into the trade window (no trader: a parcel)",
        Act::Coin(1, 3, 3, 3, 1),
    ));
    s
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    run_script("items", bot, cap, rust, db, script(), NoCustom).await
}

pub fn seed_augment(p: &str, name: &str) -> Vec<String> {
    let mut v = clear(p, name);
    let g = |slot, item, charges| give(p, name, slot, item, charges);
    v.extend([
        // a cap and a veil with one socket of type 7, two stones of power for it (distillers 47005 and 47006), the
        // distillers, a stone of another type, an augmentation solvent
        g(23, 1001, 1),
        g(24, 32940, 1),
        g(25, 32941, 1),
        g(26, 47005, 3),
        g(27, 47006, 1),
        g(28, 1002, 1),
        g(29, 35413, 1),
        g(30, 40408, 2),
        g(31, 1004, 1),
        g(32, 32940, 1),
        g(2000, 1001, 1),
    ]);
    v
}

pub fn augment_script() -> Vec<Op> {
    const NO: i64 = -1;
    let mut s = vec![];
    // actions: 0 insert, 1 remove with a distiller, 2 swap, 3 destroy
    s.push(op(
        "insert without an augment on the cursor",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(mv("a stone to the cursor", 24, CURSOR, 0));
    s.push(op(
        "insert the stone in the cap",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(op(
        "insert a second time (the socket is full)",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(mv("a second stone to the cursor", 25, CURSOR, 0));
    s.push(op("insert on a full socket", Act::Augment(23, 0, NO, 0)));
    s.push(op("swap the stones", Act::Augment(23, 0, NO, 2)));
    s.push(mv(
        "the old stone from the cursor to a free slot",
        CURSOR,
        24,
        0,
    ));
    s.push(op("remove without a distiller", Act::Augment(23, 0, NO, 1)));
    s.push(op(
        "remove with the wrong distiller",
        Act::Augment(23, 0, 27, 1),
    ));
    s.push(op(
        "remove with the right distiller",
        Act::Augment(23, 0, 26, 1),
    ));
    s.push(mv("the removed stone to a free slot", CURSOR, 25, 0));
    s.push(op(
        "remove from an empty socket",
        Act::Augment(23, 0, 26, 1),
    ));
    s.push(mv("a stone to the cursor again", 25, CURSOR, 0));
    s.push(op("insert in the veil", Act::Augment(28, 0, NO, 0)));
    s.push(op("destroy the augment", Act::Augment(28, 0, NO, 3)));
    s.push(op(
        "destroy from an empty socket",
        Act::Augment(28, 0, NO, 3),
    ));
    s.push(mv("the second stone to the cursor", 32, CURSOR, 0));
    s.push(op(
        "insert into a socket that does not exist",
        Act::Augment(23, 3, NO, 0),
    ));
    s.push(op(
        "insert into an item that is not there",
        Act::Augment(22, 0, NO, 0),
    ));
    s.push(op(
        "insert into the shirt (no socket)",
        Act::Augment(31, 0, NO, 0),
    ));
    s.push(op(
        "insert from the bank slot",
        Act::Augment(2000, 0, NO, 0),
    ));
    s.push(op("an unknown action", Act::Augment(23, 0, NO, 9)));
    s.push(mv("the stone back", CURSOR, 32, 0));
    s.push(mv("a stone of the wrong type to the cursor", 29, CURSOR, 0));
    s.push(op(
        "insert a stone of the wrong type",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(mv("the symbol back", CURSOR, 29, 0));
    s.push(mv("the solvent to the cursor", 30, CURSOR, 0));
    s.push(op(
        "insert a solvent as an augment",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(mv("the solvent back", CURSOR, 30, 0));
    // an augmented item worn, and the stone moved with it
    s.push(mv("a stone to the cursor for the worn cap", 32, CURSOR, 0));
    s.push(op(
        "insert into a cap in the general slot",
        Act::Augment(23, 0, NO, 0),
    ));
    s.push(mv("the cap to the cursor", 23, CURSOR, 0));
    s.push(mv("the augmented cap onto the head", CURSOR, 2, 0));
    s.push(mv("a stone to the cursor for the worn cap", 24, CURSOR, 0));
    s.push(op(
        "insert into the worn cap (a swap with the stone in it)",
        Act::Augment(2, 0, NO, 2),
    ));
    s.push(op(
        "remove from the worn cap with a distiller",
        Act::Augment(2, 0, 26, 1),
    ));
    s.push(op(
        "destroy the augment in the worn cap",
        Act::Augment(2, 0, NO, 3),
    ));
    s
}

pub async fn step_augment(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    run_script("augment", bot, cap, rust, db, augment_script(), NoCustom).await
}
