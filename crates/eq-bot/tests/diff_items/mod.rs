//! Inventory, tradeskill and door differential scenarios (DIFF_ITEMS.md): kinds `itgen`, `itbag`, `itbank`, `itcoin` (item
//! moves, bags, the bank, money, delete), `augment` (insert, swap, remove with a distiller, destroy), `tskill` (tradeskill
//! combines), `tsrate`, `tslow` and `tsup` (their rates), `doors`, `doorsc` and `objs` (click pickups).
//!
//! Each scenario is a script of operations. After each one the bot waits, and what the zone sent in that time (the
//! packets the bot received, per op) and the character's `inventory`, `sharedbank` and `character_currency` rows are
//! kept as one window per operation. The same script runs against the C++ zone and the Rust zone; `asserts` then
//! compares the windows one by one (the packets with the masks of `diff_cpp.rs`, the rows as text) and names the
//! operation that differs. The rest of the run (zone-in, camp) is not compared: it is the other scenarios' business.
// the scripts are long lists of `push`es, one operation per call, with labels worth a line each
#![allow(clippy::vec_init_then_push)]

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

mod doors;
mod items;
mod tradeskill;
mod tsrate;

pub const KINDS: &[&str] = &[
    "itgen", "itbag", "itbank", "itcoin", "augment", "tskill", "tsauto", "tsrate", "tslow", "tsup",
    "doors", "doorsc", "objs",
];

pub fn is_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

pub use tsrate::combines as rate_combines;

/// One scripted operation: a label for the report and what the bot does.
pub struct Op {
    pub label: String,
    pub act: Act,
    /// how long to listen after it, milliseconds
    pub wait: u64,
    /// a packet the C++ zone must send in this window (an op name): a scenario whose first click finds no door fails
    /// here instead of comparing two zones that both did nothing
    pub expect: &'static str,
}

impl Op {
    /// The C++ zone must send this packet in the window (see `expect`).
    pub fn expecting(mut self, op: &'static str) -> Op {
        self.expect = op;
        self
    }
}

pub enum Act {
    /// OP_MoveItem between two server slots (the cursor is 33), `count` the stack count of the move
    Move(u32, u32, u32),
    /// OP_MoveCoin (from, to, coin type of the source, coin type of the destination, amount)
    Coin(i32, i32, i32, i32, i32),
    /// OP_MoveItem to no slot: the client's destroy of the item in this slot (the cursor)
    Destroy(u32),
    /// OP_DeleteItem for this slot (the client sends it for an item it used up: a drink)
    Delete(u32),
    /// OP_AugmentItem: the item's slot, the augment index, the distiller's slot (-1: none), the action
    Augment(u32, u32, i64, i32),
    /// a raw packet
    Raw(eq_rof2::EmuOp, Vec<u8>),
    /// anything the scenario module does itself (door clicks, combines): an index into its own table
    Custom(usize),
}

/// What one operation left: the packets the bot got, and the rows.
#[derive(Clone, Default)]
pub struct Window {
    pub label: String,
    pub expect: &'static str,
    pub packets: Vec<diff::Entry>,
    pub rows: Vec<String>,
}

static WINDOWS: Mutex<BTreeMap<(String, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

/// Packets that are no part of an inventory operation (movement, tics, the Dummy's world).
const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_SpawnAppearance",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_ZoneEntry",
    "OP_MobHealth",
    "OP_Animation",
    "OP_Stamina",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
    "OP_MobManaUpdate",
    "OP_MobEnduranceUpdate",
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
    "OP_HPUpdate",
    "OP_MobRename",
    "OP_Damage",
    "OP_Death",
    "OP_DeleteSpawn",
    "OP_RestState",
    // a skill-up is a random roll (tsrate and tsup count them)
    "OP_SkillUpdate",
];

/// The packets of a window the zone sent (not the bot's own).
pub fn zone_rx(t: &[diff::Entry]) -> Vec<diff::Entry> {
    t.iter()
        .filter(|e| e.link == "zone" && !e.sent && !NOISE.contains(&e.op.as_str()))
        // the zone's own doors (NPCs open them as they walk): the scenarios' doors have ids from 200
        .filter(|e| !(e.op == "OP_MoveDoor" && e.body.first().is_some_and(|d| *d < 200)))
        // the regen tic of mana ("keepcasting 1, no spell")
        .filter(|e| {
            !(e.op == "OP_ManaChange"
                && e.body.len() >= 13
                && e.body[8..12] == [0; 4]
                && e.body[12] == 1)
        })
        .cloned()
        .collect()
}

/// The scenario's own database changes, after the NPC and the zone content are set up and before the Rust tables
/// are copied (so both stacks see them).
pub async fn prepare(kind: &str, conn: &mut mysql_async::Conn, short: &str, spec: &CharSpec) {
    // a banker next to the start point: every bank move and every bank coin move asks for one (SwapItem, OPMoveCoin)
    if matches!(
        kind,
        "itbank" | "itcoin" | "tskill" | "tsauto" | "tsrate" | "tslow" | "tsup"
    ) {
        super::make_npc(conn, short, spec, "Banker", false).await;
        conn.query_drop(
            "UPDATE npc_types SET class = 40, special_abilities = '' WHERE id = 99990001",
        )
        .await
        .unwrap();
    }
    // EQBOT_ITEMS_LOG=1: the C++ zone's Inventory, Tradeskills and Doors categories go to its log file (in the
    // scenario's temp folder, `logs/`), for reading why the C++ did what it did
    if std::env::var("EQBOT_ITEMS_LOG").is_ok() {
        conn.query_drop(
            "UPDATE logsys_categories SET log_to_file = 3, log_to_console = 0 \
             WHERE log_category_description IN ('Inventory', 'Tradeskills', 'Doors', 'MySQL Error', 'Error', 'Skills')",
        )
        .await
        .unwrap();
    }
    match kind {
        "doors" | "doorsc" => doors::prepare(kind, conn, short, spec).await,
        "tskill" | "tsauto" | "tsrate" | "tslow" | "tsup" | "objs" => {
            tradeskill::prepare(kind, conn, short, spec).await
        }
        _ => {}
    }
}

pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    match kind {
        "itgen" | "itbag" | "itbank" | "itcoin" => items::seed(kind, p, name),
        "augment" => items::seed_augment(p, name),
        "tskill" => tradeskill::seed(p, name),
        "tsauto" => tradeskill::seed_auto(p, name),
        "tsrate" | "tslow" | "tsup" => tsrate::seed(kind, p, name),
        "doors" | "doorsc" => doors::seed(p, name),
        "objs" => tradeskill::seed_objects(p, name),
        _ => vec![],
    }
}

/// `inventory`, `sharedbank` and `character_currency` of the character, one text line per row.
pub async fn snapshot(db: &(mysql_async::Pool, String), name: &str) -> Vec<String> {
    let p = &db.1;
    let Ok(mut c) = db.0.get_conn().await else {
        return vec!["no connection".into()];
    };
    let mut out = vec![];
    let q = [
        format!(
            "SELECT CONCAT('inv ', i.slot_id, ' item ', i.item_id, ' ch ', IFNULL(i.charges, 0), ' aug ', \
             i.augment_one, '/', i.augment_two, '/', i.augment_three, '/', i.augment_four, '/', i.augment_five, '/', i.augment_six) \
             FROM {p}inventory i JOIN {p}character_data c ON c.id = i.character_id WHERE c.name = '{name}' ORDER BY i.slot_id"
        ),
        format!(
            "SELECT CONCAT('shared ', s.slot_id, ' item ', s.item_id, ' ch ', IFNULL(s.charges, 0), ' aug ', \
             s.augment_one, '/', s.augment_two, '/', s.augment_three, '/', s.augment_four, '/', s.augment_five, '/', s.augment_six) \
             FROM {p}sharedbank s JOIN {p}character_data c ON c.account_id = s.account_id WHERE c.name = '{name}' ORDER BY s.slot_id"
        ),
        format!(
            "SELECT CONCAT('coin ', cc.platinum, '/', cc.gold, '/', cc.silver, '/', cc.copper, ' bank ', cc.platinum_bank, '/', \
             cc.gold_bank, '/', cc.silver_bank, '/', cc.copper_bank, ' cursor ', cc.platinum_cursor, '/', cc.gold_cursor, '/', \
             cc.silver_cursor, '/', cc.copper_cursor) FROM {p}character_currency cc JOIN {p}character_data c ON c.id = cc.id WHERE c.name = '{name}'"
        ),
        format!(
            "SELECT CONCAT('keyring ', k.item_id) FROM {p}keyring k JOIN {p}character_data c ON c.id = k.char_id WHERE c.name = '{name}' ORDER BY k.item_id"
        ),
        format!(
            "SELECT CONCAT('recipe ', r.recipe_id, ' made ', r.madecount) FROM {p}char_recipe_list r JOIN {p}character_data c ON c.id = r.char_id WHERE c.name = '{name}' ORDER BY r.recipe_id"
        ),
        format!(
            "SELECT CONCAT('account shared plat ', a.sharedplat) FROM {p}account a JOIN {p}character_data c ON c.account_id = a.id WHERE c.name = '{name}'"
        ),
    ];
    for q in q {
        match c.query::<String, _>(q).await {
            Ok(rows) => out.extend(rows),
            Err(e) => out.push(format!("query failed: {e}")),
        }
    }
    out
}

/// The slot struct of RoF2 (`InventorySlot_Struct`, 12 bytes) for a server slot; -1 is "none".
pub fn slot_bytes(server_slot: i64) -> Vec<u8> {
    let mut b = Vec::with_capacity(12);
    let vals: [i16; 6] = if server_slot < 0 {
        [-1, 0, -1, -1, -1, 0]
    } else {
        let s = eq_rof2::slots::server_to_rof2_slot(server_slot as u32);
        [
            s.Type,
            s.Unknown02,
            s.Slot,
            s.SubIndex,
            s.AugIndex,
            s.Unknown01,
        ]
    };
    for v in vals {
        b.extend(v.to_le_bytes());
    }
    b
}

/// OP_AugmentItem (RoF2 `AugmentItem_Struct`, 40 bytes).
pub fn augment_bytes(item_slot: u32, index: u32, distiller: i64, action: i32) -> Vec<u8> {
    let mut b = 0u32.to_le_bytes().to_vec(); // dest_inst_id
    b.extend(0u32.to_le_bytes()); // container_index
    b.extend(slot_bytes(item_slot as i64));
    b.extend(index.to_le_bytes());
    b.extend(slot_bytes(distiller));
    b.extend(action.to_le_bytes());
    b
}

/// OP_MoveCoin (`MoveCoin_Struct`: from slot, to slot, the two coin types, the amount).
pub fn coin_bytes(from: i32, to: i32, t1: i32, t2: i32, amount: i32) -> Vec<u8> {
    let mut v = vec![];
    for x in [from, to, t1, t2, amount] {
        v.extend(x.to_le_bytes());
    }
    v
}

/// OP_DeleteItem (RoF2 `DeleteItem_Struct`: from slot, to slot (none), count).
pub fn delete_bytes(from: u32) -> Vec<u8> {
    let mut b = slot_bytes(from as i64);
    b.extend(slot_bytes(-1));
    b.extend(1u32.to_le_bytes());
    b
}

/// OP_MoveItem (RoF2 `MoveItem_Struct`) from a slot to no slot at all: the client's way to destroy the cursor.
pub fn destroy_bytes(from: u32) -> Vec<u8> {
    let mut b = slot_bytes(from as i64);
    b.extend(slot_bytes(-1));
    b.extend(0u32.to_le_bytes());
    b
}

/// Run a script: each operation, then its window (the zone's packets and the rows).
#[allow(clippy::too_many_arguments)]
pub async fn run_script(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
    script: Vec<Op>,
    mut custom: impl AsyncCustom,
) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let mut windows = vec![];
    // the state before the first operation, so the report shows what the rows looked like
    windows.push(Window {
        label: "start".into(),
        expect: "",
        packets: vec![],
        rows: snapshot(db, &name).await,
    });
    for op in script {
        let start = cap.lock().unwrap().len();
        match &op.act {
            Act::Move(f, t, n) => bot.send_raw(
                eq_rof2::ops::OP_MoveItem,
                eq_bot::wire::move_item_slot(*f, *t, *n),
            ),
            Act::Coin(f, t, t1, t2, n) => {
                bot.send_raw(eq_rof2::ops::OP_MoveCoin, coin_bytes(*f, *t, *t1, *t2, *n))
            }
            Act::Destroy(slot) => bot.send_raw(eq_rof2::ops::OP_MoveItem, destroy_bytes(*slot)),
            Act::Delete(slot) => bot.send_raw(eq_rof2::ops::OP_DeleteItem, delete_bytes(*slot)),
            Act::Augment(slot, idx, dist, action) => bot.send_raw(
                eq_rof2::ops::OP_AugmentItem,
                augment_bytes(*slot, *idx, *dist, *action),
            ),
            Act::Raw(op, body) => bot.send_raw(*op, body.clone()),
            Act::Custom(i) => custom.call(*i, bot).await?,
        }
        eq_bot::time::sleep(Duration::from_millis(op.wait)).await;
        let end = cap.lock().unwrap().len();
        let packets = zone_rx(&diff::trace(&cap.lock().unwrap()[start..end]));
        let rows = snapshot(db, &name).await;
        windows.push(Window {
            label: op.label,
            expect: op.expect,
            packets,
            rows,
        });
    }
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((kind.to_string(), rust), windows);
    Ok(())
}

/// What a scenario module does for `Act::Custom`.
pub trait AsyncCustom {
    fn call<'a>(
        &'a mut self,
        i: usize,
        bot: &'a mut Bot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;
}

/// No custom operations.
pub struct NoCustom;
impl AsyncCustom for NoCustom {
    fn call<'a>(
        &'a mut self,
        _: usize,
        _: &'a mut Bot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async { Err("no custom operation".to_string()) })
    }
}

/// The step of the scenario kinds (called from `scenario_steps`).
pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    match kind {
        "itgen" | "itbag" | "itbank" | "itcoin" => items::step(kind, bot, cap, rust, db).await,
        "augment" => items::step_augment(bot, cap, rust, db).await,
        "tskill" => tradeskill::step(bot, cap, rust, db).await,
        "tsauto" => tradeskill::step_auto(bot, cap, rust, db).await,
        "tsrate" | "tslow" | "tsup" => tsrate::step(kind, bot, cap, rust, db).await,
        "doors" | "doorsc" => doors::step(kind, bot, cap, rust, db).await,
        "objs" => tradeskill::step_objects(bot, cap, rust, db).await,
        _ => Err(format!("no scenario {kind}")),
    }
}

/// Ops whose bodies hold a roll or the clock: only counted.
const COUNT_ONLY: &[&str] = &["OP_ExpUpdate", "OP_SpecialMesg"];

/// Compare two windows: the ops that differ, one line each (empty = agree).
fn compare(a: &[diff::Entry], b: &[diff::Entry]) -> Vec<String> {
    let (mut ta, mut tb) = (a.to_vec(), b.to_vec());
    for t in [&mut ta, &mut tb] {
        for e in t.iter_mut() {
            if COUNT_ONLY.contains(&e.op.as_str()) {
                e.body.clear();
            }
        }
    }
    let rep = diff::compare(&ta, &tb, &super::masks(), &[]);
    let mut out = vec![];
    for (k, d) in &rep.ops {
        if d.count_a != d.count_b {
            out.push(format!("{k}: C++ {} Rust {}", d.count_a, d.count_b));
        }
        for (n, off, la, lb, ha, hb) in d.unexplained.iter().take(2) {
            out.push(format!(
                "{k} #{n} at {off:?} len {la}/{lb} C++ {ha} Rust {hb}"
            ));
        }
    }
    out
}

fn sketch(t: &[diff::Entry]) -> String {
    let mut c: BTreeMap<&str, usize> = BTreeMap::new();
    for e in t {
        *c.entry(e.op.as_str()).or_default() += 1;
    }
    c.iter()
        .map(|(k, n)| {
            if *n > 1 {
                format!("{k}x{n}")
            } else {
                (*k).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Differences that are understood: (kind, operation label, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "objs",
        "click the lore item the character holds, the cursor is busy",
        // upstream deletes the wrong item (the cursor's, with the duplicate lore item queued behind it)
        "guard",
    ),
    (
        "objs",
        "a stale click on the cap picked up",
        // item duplication guard
        "guard",
    ),
    (
        "itbag",
        "a bag into its own slot",
        // memory safety guard (the C++ puts the bag inside itself)
        "guard",
    ),
    (
        "itbag",
        "the cursor bag into the cursor bag's slot",
        "guard",
    ),
    (
        "itcoin",
        "coin: into the trade window (no trader: a parcel)",
        // the Rust zone takes coin into the parcel window only while one is open (parcels.rs `parcel_move_coin`, a
        // documented shortcut that keeps a character from losing coin to a counter nothing ever pays out); the C++
        // takes it from the purse and keeps it in `m_parcel_platinum` with no window open
        "data-loss guard",
    ),
    (
        "itcoin",
        "coin: gold to the shared bank (no such coin)",
        "data-loss guard",
    ),
    (
        "itgen",
        "a move to a bank bag slot with no bag",
        // `handle_move_item` refuses what `_PutItem` would destroy
        "data-loss guard",
    ),
];

/// The per-operation table (`ITEMRESULT` lines) and the failure when an operation differs.
pub fn asserts(
    kind: &str,
    cpp: (&Option<String>, &[(&'static str, Option<String>)]),
    rust: (&Option<String>, &[(&'static str, Option<String>)]),
) {
    for (side, (err, steps)) in [("C++", cpp), ("Rust", rust)] {
        assert!(err.is_none(), "{kind}: {side} scenario failed: {err:?}");
        let bad: Vec<_> = steps.iter().filter(|s| s.1.is_some()).collect();
        assert!(bad.is_empty(), "{kind}: {side} steps failed: {bad:?}");
    }
    if matches!(kind, "tsrate" | "tslow" | "tsup") {
        return tsrate::asserts(kind);
    }
    let w = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cpp = w
        .get(&(kind.to_string(), false))
        .cloned()
        .unwrap_or_default();
    let rust = w
        .get(&(kind.to_string(), true))
        .cloned()
        .unwrap_or_default();
    assert!(!cpp.is_empty(), "{kind}: the C++ run recorded nothing");
    assert_eq!(
        cpp.len(),
        rust.len(),
        "{kind}: the runs recorded different counts"
    );
    let mut failed = vec![];
    for (a, b) in cpp.iter().zip(rust.iter()) {
        let mut d = compare(&a.packets, &b.packets);
        let rows_a: std::collections::BTreeSet<_> = a.rows.iter().collect();
        let rows_b: std::collections::BTreeSet<_> = b.rows.iter().collect();
        for r in rows_a.difference(&rows_b) {
            d.push(format!("row only in C++: {r}"));
        }
        for r in rows_b.difference(&rows_a) {
            d.push(format!("row only in Rust: {r}"));
        }
        if !a.expect.is_empty() && !a.packets.iter().any(|e| e.op == a.expect) {
            failed.push(format!(
                "{:?}: the C++ zone sent no {} (the scenario does not do what it says)",
                a.label, a.expect
            ));
        }
        let verdict = if d.is_empty() { "SAME" } else { "DIFF" };
        if a.label == "start" {
            eprintln!(
                "ITEMSTART {kind} C++ {} ;; Rust {}",
                a.rows.join(" ; "),
                b.rows.join(" ; ")
            );
        }
        eprintln!(
            "ITEMRESULT {kind} {:?} {verdict} C++ [{}] Rust [{}] {}",
            a.label,
            sketch(&a.packets),
            sketch(&b.packets),
            d.join(" | ")
        );
        if !d.is_empty() {
            for (side, rows) in [("C++", &a.rows), ("Rust", &b.rows)] {
                eprintln!("ITEMROWS {kind} {:?} {side} {}", a.label, rows.join(" ; "));
            }
            for (side, t) in [("C++", &a.packets), ("Rust", &b.packets)] {
                for e in t.iter() {
                    let hex: String = e.body.iter().take(96).map(|x| format!("{x:02x}")).collect();
                    eprintln!("ITEMDETAIL {kind} {:?} {side} {} {hex}", a.label, e.op);
                }
            }
            if !KNOWN.iter().any(|(k, l, _)| *k == kind && *l == a.label) {
                failed.push(format!("{:?}: {}", a.label, d.join(" | ")));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{kind}: operations that differ:\n{}",
        failed.join("\n")
    );
}
