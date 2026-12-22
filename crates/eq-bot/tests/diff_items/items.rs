//! The `items` and `augment` scenarios: the scripts and the character's rows.
//!
//! Server slot numbers (RoF2, `emu_constants.h`; a bag has `invbag::SLOT_COUNT` = 200 slots in the numbering, 10 of them
//! used): worn 0-22, general 23-32, cursor 33, bank 2000-2023, shared bank 2500-2501, world container 4000-4009, bag
//! contents of general slot S at 4010 + (S - 23) * 200 + i, of the cursor 6010 + i, of bank slot 2000 + k at
//! 6210 + k * 200 + i, of shared bank slot 2500 + k at 11010 + k * 200 + i.

use super::*;

const CURSOR: u32 = 33;

pub fn bag(general: u32, i: u32) -> u32 {
    4010 + (general - 23) * 200 + i
}
pub fn bank_bag(k: u32, i: u32) -> u32 {
    6210 + k * 200 + i
}
pub fn shared_bag(k: u32, i: u32) -> u32 {
    11010 + k * 200 + i
}

fn me(p: &str, name: &str) -> String {
    format!("(SELECT id FROM {p}character_data WHERE name = '{name}')")
}

/// A row of the character's `inventory` (an item that is in the `items` table; none otherwise).
pub fn give(p: &str, name: &str, slot: u32, item: u32, charges: u32) -> String {
    format!(
        "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges, ornament_icon, ornament_idfile, ornament_hero_model) \
         SELECT c.id, {slot}, i.id, {charges}, 0, 0, 0 FROM {p}character_data c JOIN {p}items i ON i.id = {item} WHERE c.name = '{name}'"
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

/// The seed of the section `kind` (itgen, itbag, itbank, itcoin): the character's slots, coin and shared bank.
pub fn seed(kind: &str, p: &str, name: &str) -> Vec<String> {
    let mut v = clear(p, name);
    let g = |slot, item, charges| give(p, name, slot, item, charges);
    match kind {
        // general slots, worn slots, stacks, delete: a cap, three stacks of Shade Silk (20, 5 and 99 of 100), a veil, a
        // pair of gloves only some classes wear (no drop), 50 arrows, a no drop item
        "itgen" => v.extend([
            g(23, 1001, 1),
            g(24, 2790, 20),
            g(25, 2790, 5),
            g(26, 2790, 99),
            g(29, 1002, 1),
            g(30, 1153, 1),
            g(31, 8005, 50),
            g(32, 1068, 1),
        ]),
        // bags: a backpack (8 slots) holding a shirt and some teeth, a purse (small), a quiver, a small bag, arrows
        "itbag" => v.extend([
            g(23, 1001, 1),
            g(24, 2790, 20),
            g(25, 17005, 1),
            g(bag(25, 0), 1004, 1),
            g(bag(25, 1), 9124, 4),
            g(26, 17009, 1),
            g(27, 17008, 1),
            g(28, 8005, 50),
            g(30, 17003, 1),
            g(31, 1002, 1),
            g(32, 1068, 1),
        ]),
        // bank and shared bank: items and bags on both sides, a banker next to the start
        "itbank" => v.extend([
            g(23, 1001, 1),
            g(24, 17005, 1),
            g(bag(24, 0), 1004, 1),
            g(25, 2790, 20),
            g(26, 8005, 50),
            g(27, 1068, 1),
            g(28, 1115, 1),
            g(2000, 1002, 1),
            g(2001, 17003, 1),
            g(bank_bag(1, 0), 8005, 30),
            g(2003, 1153, 1),
            g(2004, 1061, 1),
            g(2005, 2790, 40),
            format!(
                "REPLACE INTO {p}sharedbank (account_id, slot_id, item_id, charges, ornament_icon, ornament_idfile, ornament_hero_model) \
                 SELECT c.account_id, 2500, i.id, 1, 0, 0, 0 FROM {p}character_data c JOIN {p}items i ON i.id = 1115 WHERE c.name = '{name}'"
            ),
        ]),
        _ => v.push(g(23, 1001, 1)),
    }
    v.extend([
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
        expect: "",
    }
}

fn mv(label: &str, from: u32, to: u32, count: u32) -> Op {
    op(label, Act::Move(from, to, count))
}

/// General slots, the cursor, worn slots, stacks and delete.
fn script_general() -> Vec<Op> {
    let mut s = vec![];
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
    s.push(mv("a move from a slot with no item", 28, 27, 0));
    s.push(mv("a move from an empty slot onto an item", 27, 24, 0));
    s.push(mv("a move onto itself", 24, 24, 0));
    s.push(mv("a move from a bank bag slot with no bag", 9999, 24, 0));
    // ---- worn slots
    s.push(mv("cap to the cursor again", 23, CURSOR, 0));
    s.push(mv("equip the cap in the head slot", CURSOR, 2, 0));
    s.push(mv("cap from the head slot to the cursor", 2, CURSOR, 0));
    s.push(mv("cap onto the chest slot (wrong slot)", CURSOR, 17, 0));
    s.push(mv("cap onto a general slot", CURSOR, 23, 0));
    s.push(mv("an arrow stack to the ammo slot", 31, 22, 0));
    s.push(mv("the ammo stack back", 22, 31, 0));
    s.push(mv("a veil to the face slot (direct)", 29, 3, 0));
    s.push(mv("the veil to an ear slot (wrong slot)", 3, 1, 0));
    s.push(mv("class restricted item onto the hands", 30, 12, 0));
    s.push(mv("class restricted item to the cursor", 30, CURSOR, 0));
    s.push(mv(
        "class restricted item onto the hands from the cursor",
        CURSOR,
        12,
        0,
    ));
    s.push(mv("an item onto the charm slot", 32, 0, 0));
    s.push(mv("an item onto the power source slot", 32, 21, 0));
    s.push(mv("a stack onto a worn slot", 24, 13, 0));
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
    s.push(mv("stack merge, count given", 26, 25, 5));
    s.push(mv("stack merge onto a full stack", 25, 26, 5));
    s.push(mv("split of 0", 25, 27, 0));
    // ---- delete
    s.push(mv("an item to the cursor to destroy", 23, CURSOR, 0));
    s.push(op("destroy the cursor", Act::Destroy(CURSOR)));
    s.push(mv("a stack to the cursor to destroy", 25, CURSOR, 4));
    s.push(op("destroy the cursor stack", Act::Destroy(CURSOR)));
    s.push(op(
        "OP_DeleteItem of an item in a general slot",
        Act::Delete(24),
    ));
    s.push(op("OP_DeleteItem of the cursor", Act::Delete(CURSOR)));
    s.push(op(
        "destroy an item in a general slot (to no slot)",
        Act::Destroy(24),
    ));
    s.push(op("destroy from an empty slot", Act::Destroy(22)));
    s.push(op("destroy an empty cursor", Act::Destroy(CURSOR)));
    // upstream destroys an item put into a bag slot with no bag (9999: bank slot 2018 holds none), the Rust zone
    // refuses; last, because the two differ after it
    s.push(mv("a move to a bank bag slot with no bag", 31, 9999, 0));
    s
}

/// Bags.
fn script_bags() -> Vec<Op> {
    let mut s = vec![];
    s.push(mv("an item into a bag slot", 23, bag(25, 4), 0));
    s.push(mv("a bag into a bag", 26, bag(25, 5), 0));
    s.push(mv("a bag to the cursor", bag(25, 5), CURSOR, 0));
    s.push(mv(
        "a bag from the cursor into a bag",
        CURSOR,
        bag(25, 5),
        0,
    ));
    s.push(mv("the bag back to a general slot", bag(25, 5), 26, 0));
    s.push(mv(
        "a medium item into a small bag",
        bag(25, 0),
        bag(26, 0),
        0,
    ));
    s.push(mv(
        "a non arrow item into the quiver",
        bag(25, 0),
        bag(27, 0),
        0,
    ));
    s.push(mv("arrows into the quiver", 28, bag(27, 0), 0));
    s.push(mv("arrows out of the quiver", bag(27, 0), 28, 0));
    s.push(mv(
        "an item out of a bag to a general slot",
        bag(25, 1),
        29,
        0,
    ));
    s.push(mv(
        "an item out of a bag to the cursor",
        bag(25, 4),
        CURSOR,
        0,
    ));
    s.push(mv(
        "cursor to a bag slot of another bag",
        CURSOR,
        bag(30, 1),
        0,
    ));
    s.push(mv(
        "an item out of a bag onto an item in another bag (swap)",
        bag(30, 1),
        bag(25, 0),
        0,
    ));
    s.push(mv("a stack into a bag slot", 24, bag(25, 2), 0));
    s.push(mv(
        "a split of a stack straight into a bag slot",
        bag(25, 2),
        bag(25, 3),
        5,
    ));
    s.push(mv(
        "a bag slot stack onto a general stack",
        bag(25, 3),
        24,
        0,
    ));
    s.push(mv("a whole bag with its items to another slot", 25, 29, 0));
    s.push(mv("a bag onto an occupied slot (swap)", 29, 30, 0));
    s.push(mv("and back", 30, 29, 0));
    s.push(mv(
        "an item into a bag slot beyond the bag's size",
        23,
        bag(26, 9),
        0,
    ));
    s.push(mv(
        "an item into a bag slot of a slot with no bag",
        23,
        bag(31, 0),
        0,
    ));
    // the cursor's own bag (a bag held on the cursor takes items)
    s.push(mv("the bag to the cursor", 29, CURSOR, 0));
    s.push(mv("an item into the cursor bag's slot", 23, 6010, 0));
    s.push(mv("an item out of the cursor bag's slot", 6010, 23, 0));
    s.push(mv("the cursor bag back", CURSOR, 29, 0));
    // a bag into its own slots: upstream aliases the bag (the bag and what it holds are gone from the database), the
    // Rust zone refuses (`InventoryProfile::swap_item`, "fixed: a container and one of its own slots would alias one
    // item"); last, because the two stacks differ after them
    s.push(mv("the bag to the cursor again", 29, CURSOR, 0));
    s.push(mv(
        "the cursor bag into the cursor bag's slot",
        CURSOR,
        6010,
        0,
    ));
    s.push(mv("a bag into its own slot", 30, bag(30, 0), 0));
    s
}

/// The bank and the shared bank.
fn script_bank() -> Vec<Op> {
    let mut s = vec![];
    s.push(mv("bank item to the cursor", 2000, CURSOR, 0));
    s.push(mv("cursor to a general slot", CURSOR, 29, 0));
    s.push(mv("general to bank, direct", 29, 2006, 0));
    s.push(mv("a no drop item to the bank", 27, 2007, 0));
    s.push(mv("bank to bank, direct", 2007, 2008, 0));
    s.push(mv("bank to bank onto an item (swap)", 2008, 2000, 0));
    s.push(mv("a bag with contents into the bank", 24, 2009, 0));
    s.push(mv(
        "a bank bag with contents to a general slot",
        2009,
        24,
        0,
    ));
    s.push(mv("an item into the bank bag", 26, bank_bag(1, 3), 0));
    s.push(mv("an item out of the bank bag", bank_bag(1, 0), CURSOR, 0));
    s.push(mv("cursor to a bank bag slot", CURSOR, bank_bag(1, 1), 0));
    s.push(mv(
        "a bank bag with its contents to another bank slot",
        2001,
        2010,
        0,
    ));
    s.push(mv("a bank bag to the cursor", 2010, CURSOR, 0));
    s.push(mv("cursor bag to a general slot", CURSOR, 30, 0));
    s.push(mv("a stack into the bank, split", 25, 2011, 7));
    s.push(mv("a bank stack onto a general stack", 2011, 25, 0));
    s.push(mv("a bank stack onto a bank stack", 2005, 2011, 0));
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
        "the lore item from the cursor to a general slot",
        CURSOR,
        31,
        0,
    ));
    s.push(mv(
        "a lore item held onto the bank slot of its twin",
        28,
        2004,
        0,
    ));
    // ---- shared bank
    s.push(mv("shared bank item to the cursor", 2500, CURSOR, 0));
    s.push(mv("cursor to a general slot", CURSOR, 32, 0));
    s.push(mv("a tradeable item to the shared bank", 32, 2501, 0));
    s.push(mv("shared bank to the cursor", 2501, CURSOR, 0));
    s.push(mv("cursor to the shared bank", CURSOR, 2501, 0));
    s.push(mv(
        "the shared bank item back to a general slot",
        2501,
        32,
        0,
    ));
    s.push(mv("a bag with contents into the shared bank", 24, 2501, 0));
    s.push(mv("an item into a shared bag", 23, shared_bag(1, 0), 0));
    s.push(mv(
        "a shared bank bag item to the cursor",
        shared_bag(1, 0),
        CURSOR,
        0,
    ));
    s.push(mv("cursor to a general slot", CURSOR, 23, 0));
    s.push(mv("the shared bank bag to the cursor", 2501, CURSOR, 0));
    s.push(mv(
        "cursor to a general slot (a bag with contents)",
        CURSOR,
        29,
        0,
    ));
    s
}

/// Coin: slot 0 cursor, 1 inventory, 2 bank, 4 shared bank; type 0 copper .. 3 platinum.
fn script_coin() -> Vec<Op> {
    let mut s = vec![];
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
    s.push(op("coin: destroy", Act::Coin(1, -1, 3, 3, 1)));
    s.push(op("coin: from the void", Act::Coin(-1, 1, 3, 3, 1)));
    s.push(op("coin: a negative amount", Act::Coin(1, 0, 3, 3, -5)));
    s.push(op("coin: an invalid coin type", Act::Coin(1, 0, 7, 3, 5)));
    s.push(op(
        "coin: out of the trade window",
        Act::Coin(3, 1, 3, 3, 5),
    ));
    s.push(op("coin: the bank to the cursor", Act::Coin(2, 0, 3, 3, 4)));
    s.push(op("coin: the cursor to the bank", Act::Coin(0, 2, 3, 3, 4)));
    s.push(op(
        "coin: copper to platinum (rounds down to nothing)",
        Act::Coin(1, 0, 0, 3, 7),
    ));
    s.push(op(
        "coin: into the trade window (no trader: a parcel)",
        Act::Coin(1, 3, 3, 3, 1),
    ));
    // upstream takes the coin and stores it nowhere, the Rust zone refuses; last, because the two differ after it
    s.push(op(
        "coin: gold to the shared bank (no such coin)",
        Act::Coin(1, 4, 2, 2, 5),
    ));
    s
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let script = match kind {
        "itgen" => script_general(),
        "itbag" => script_bags(),
        "itbank" => script_bank(),
        _ => script_coin(),
    };
    run_script(kind, bot, cap, rust, db, script, NoCustom).await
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
