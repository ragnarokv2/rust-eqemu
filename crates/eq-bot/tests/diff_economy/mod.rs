//! Player economy and instances, C++ against Rust (`DIFF_ECONOMY.md`): the player trade window, bazaar trader mode and
//! buyer (barter) mode, parcels, expeditions, dynamic zones and instances.
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`): a script of named windows. Each window is the zone
//! packets the bots received while one thing happened, taken on the C++ stack and on the Rust stack by the same
//! script; `asserts` compares them window by window (`WINRESULT` lines) together with the rows of the database the
//! zone had written when the window closed (`notes`, `DBDIFF` lines at the end).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

mod bazaar;
mod dz;
mod parcel;
mod trade;
mod who;

/// The scenarios (`diff_cpp.rs` has one test each).
pub const KINDS: &[&str] = &["etrade", "ebazaar", "ebuyer", "eparcel", "edz", "ewho"];

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The name a scenario's step has in the harness's step list.
pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("e?")
}

/// Tables the Rust copy of the scratch database needs besides the harness's own list (created empty by the harness
/// for the C++ side: `EMPTY_PREFIX`).
pub const TABLES: &[&str] = &[
    "character_parcels",
    "character_parcels_containers",
    "dynamic_zone_members",
    "dynamic_zone_templates",
    "dynamic_zone_lockouts",
    "expedition_lockouts",
    "expedition_state",
    "instance_list",
    "instance_list_player",
    "buyer",
    "buyer_buy_lines",
    "buyer_trade_items",
    "trader",
    "trader_audit",
    "character_instance_safereturns",
    "character_expedition_lockouts",
    "character_dynamic_zones",
    "zone_flags",
];

/// The scratch database and the table prefix of the stack that is running ("" for C++): the second character is
/// made inside a step, after the first one entered, so the step needs to write its rows.
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap() = Some(db.clone());
}

pub fn db() -> (mysql_async::Pool, String) {
    DB.lock().unwrap().clone().expect("diff_economy::set_db")
}

/// What one window of the script left on the wire of one stack.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub name: String,
    /// what the database said when the window closed (`notes`): rows that must be equal on both stacks
    pub notes: Vec<String>,
    /// one entry per bot that listened (the first is the main character)
    pub bots: Vec<Vec<diff::Entry>>,
}

static WINDOWS: Mutex<BTreeMap<(String, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

pub fn keep(kind: &str, rust: bool, w: Vec<Window>) {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((kind.into(), rust), w);
}

/// The item the characters trade with: the first tradeable one of the given kind (the same on both stacks).
pub fn give(p: &str, name: &str, slot: i32, charges: u32, pick: &str) -> String {
    format!(
        "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
         SELECT c.id, {slot}, i.id, {charges} FROM {p}character_data c \
         JOIN (SELECT MIN(id) AS id FROM {p}items WHERE {pick}) i ON i.id IS NOT NULL WHERE c.name = '{name}'"
    )
}

/// The rows the character is seeded with before it enters the world (the `seed_sql` of the harness).
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    match kind {
        "etrade" => trade::seed_sql(p, name),
        "ebazaar" | "ebuyer" => bazaar::seed_sql(kind, p, name),
        "eparcel" => parcel::seed_sql(p, name),
        "edz" => dz::seed_sql(p, name),
        _ => vec![],
    }
}

/// The scenario's rows in the scratch database both stacks start from: a quiet zone (one harmless NPC, which the
/// harness waits for) and what the scenario's own NPCs and rules need.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    kind: &str,
) -> Result<(), String> {
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
    for q in [
        format!(
            "CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        format!("DELETE FROM spawn2 WHERE zone = '{short}'"),
    ] {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    // the NPCs of the scenario: a plain level 1 NPC that never moves, aggroes or fights, and (parcels) a parcel merchant
    let mut npcs: Vec<(u32, &str, u32, f32, u32)> = vec![(99_990_001, "Edummy", 1, 15.0, 100)];
    if kind == "eparcel" {
        npcs.push((99_990_002, "Eparcel", parcel::MERCHANT_CLASS, 25.0, 100));
    }
    if kind == "edz" {
        // dies to one blow: its script sets the lockout
        npcs.push((99_990_003, "Ekill", 1, 4.0, 3));
    }
    for (id, name, class, dy, hp) in npcs {
        let qs = [
            format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, MR, CR, DR, FR, PR) \
                 VALUES ({id}, '{name}', 1, 1, 1, {class}, {hp}, 0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, '', 0, 0, 0, 0, 0)"
            ),
            format!("UPDATE t_sg SET id = {id}, name = 'economy{id}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
            ),
            format!(
                "UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {x}, y = {}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0",
                y + dy
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    match kind {
        "edz" => dz::prepare(c, short).await?,
        "ebazaar" | "ebuyer" => bazaar::prepare(c, kind, short, (x, y, z)).await?,
        "eparcel" => parcel::prepare(c).await?,
        _ => {}
    }
    Ok(())
}

pub fn write_quests(kind: &str, dir: &std::path::Path, short: &str) {
    if kind == "edz" {
        dz::write_quests(dir, short);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bots do
// ---------------------------------------------------------------------------------------------------------------------

/// The packets a window keeps: what the zone sent to the bot, without the ones whose timing is the point.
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
    "OP_XTargetResponse",
    // the cast-stopped mana report that item moves, merchant windows and parcel sends cause: its timing, not its content
    "OP_ManaChange",
    "OP_HPUpdate",
    "OP_TargetHoTT",
    // the swings of a kill, and the state of the fight: rolls and timing
    "OP_Damage",
    "OP_PlayerStateAdd",
    "OP_PlayerStateRemove",
    "OP_RestState",
    "OP_SkillUpdate",
];

pub fn zone_rx(t: &[diff::Entry]) -> Vec<diff::Entry> {
    t.iter()
        .filter(|e| e.link == "zone" && !e.sent && !NOISE.contains(&e.op.as_str()))
        .cloned()
        .collect()
}

/// The rows a query gives, one string per row (the database as the scenario sees it so far).
pub async fn rows(sql: &str) -> Vec<String> {
    let (pool, p) = db();
    let mut c = pool.get_conn().await.expect("diff_economy: a connection");
    let q = sql.replace("{p}", &p);
    let rows: Vec<mysql_async::Row> = c.query(&q).await.unwrap_or_else(|e| panic!("{q}: {e}"));
    rows.iter()
        .map(|r| {
            (0..r.len())
                .map(|i| match r.as_ref(i) {
                    Some(mysql_async::Value::NULL) | None => "NULL".to_string(),
                    Some(v) => v.as_sql(true).trim_matches('\'').to_string(),
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect()
}

pub fn mark(cap: &Capture) -> usize {
    cap.lock().unwrap().len()
}

pub fn since(cap: &Capture, from: usize) -> Vec<diff::Entry> {
    let to = mark(cap);
    zone_rx(&diff::trace(&cap.lock().unwrap()[from..to]))
}

/// A second character on its own account (`Eqbotdiffb`), seeded with `sql` (`{p}` = the stack's table prefix, `{name}`
/// = its name) before it enters the world; what it receives is kept in the returned capture.
pub async fn second_character(
    cfg: Config,
    spec: &CharSpec,
    sql: &[String],
) -> Result<(Bot, String, Capture), String> {
    let cap = Capture::default();
    let mut cfg = cfg;
    cfg.capture = Some(cap.clone());
    let mut spec = spec.clone();
    spec.name = format!("{}b", spec.name);
    let mut b = Bot::connect(cfg)
        .await
        .map_err(|e| format!("b connect: {e}"))?;
    b.login("botuser2", "botpass")
        .await
        .map_err(|e| format!("b login: {e}"))?;
    b.create_character(&spec)
        .await
        .map_err(|e| format!("b create: {e}"))?;
    let (pool, p) = db();
    let mut c = pool.get_conn().await.map_err(|e| format!("db: {e}"))?;
    for q in sql {
        let q = q.replace("{p}", &p).replace("{name}", &spec.name);
        c.query_drop(&q)
            .await
            .map_err(|e| format!("seed {q}: {e}"))?;
    }
    b.enter_world(&spec.name)
        .await
        .map_err(|e| format!("b enter: {e}"))?;
    b.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("b npcs: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    Ok((b, spec.name, cap))
}

/// Both players in sight of each other: the entity id of the other one.
pub async fn see(bot: &Bot, other: &str) -> Result<u32, String> {
    bot.wait_until(
        |m| m.spawn_by_name(other).is_some(),
        Duration::from_secs(10),
    )
    .await
    .map_err(|e| format!("{other} is not in sight: {e}"))?;
    bot.with_model(|m| m.spawn_by_name(other).map(|s| s.info.id))
        .ok_or_else(|| "no spawn".to_string())
}

pub async fn nap() {
    eq_bot::time::sleep(Duration::from_millis(700)).await;
}

/// The result a step ends with: the windows so far and the failure, if any.
type StepResult = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let r: StepResult = match kind {
        "etrade" => trade::step(bot, cap, cfg_b, spec).await,
        "ebazaar" | "ebuyer" => bazaar::step(kind, bot, cap, cfg_b, spec).await,
        "eparcel" => parcel::step(bot, cap, cfg_b, spec).await,
        "edz" => dz::step(bot, cap, cfg_b, spec).await,
        "ewho" => who::step(bot, cap, cfg_b, spec).await,
        _ => Err((vec![], format!("no scenario {kind}"))),
    };
    match r {
        Ok(w) => {
            keep(kind, rust, w);
            Ok(())
        }
        Err((w, e)) => {
            keep(kind, rust, w);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------------------------------------------------

fn hex(b: &[u8]) -> String {
    b.iter().take(64).map(|x| format!("{x:02x}")).collect()
}

/// One line a person can read per packet: its size and the printable text it carries.
fn describe(e: &diff::Entry) -> String {
    let text: String = e
        .body
        .iter()
        .map(|&c| {
            if (32..127).contains(&c) {
                c as char
            } else {
                '|'
            }
        })
        .collect();
    let text = text
        .split('|')
        .filter(|p| p.len() > 2)
        .collect::<Vec<_>>()
        .join("|");
    format!("{}({} bytes {text})", e.op, e.body.len())
}

fn show(t: &[diff::Entry]) -> String {
    t.iter().map(describe).collect::<Vec<_>>().join(" ; ")
}

/// The ops that differ between two windows, one line each (empty: they agree).
pub fn compare(a: &[diff::Entry], b: &[diff::Entry], masks: &[diff::Mask]) -> Vec<String> {
    // a formatted message's arguments end with a NUL; the C++ packet sometimes carries four bytes of heap garbage
    // after it (seen in the invite accepted line once in a few runs): what follows the last run of printable bytes is cut
    let trim = |t: &[diff::Entry]| -> Vec<diff::Entry> {
        t.iter()
            .cloned()
            .map(|mut e| {
                if e.op == "OP_FormattedMessage" {
                    // the end of the last run of two or more printable bytes after the 12 byte header
                    let mut end = 0;
                    let mut run = 0;
                    for (i, c) in e.body.iter().enumerate().skip(12) {
                        run = if (32..127).contains(c) { run + 1 } else { 0 };
                        if run >= 2 {
                            end = i + 1;
                        }
                    }
                    if end > 0 {
                        e.body.truncate(end);
                    }
                }
                e
            })
            .collect()
    };
    let (a, b) = (trim(a), trim(b));
    let rep = diff::compare(&a, &b, masks, &[]);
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

/// The masks of this module: the harness's, plus what a window of the economy scenarios holds that is no behaviour.
pub fn masks() -> Vec<diff::Mask> {
    let mut v = super::masks();
    for op in [
        "OP_BazaarSearch",
        "OP_TraderShop",
        "OP_Trader",
        "OP_TraderDelItem",
        "OP_ShopSendParcel",
        "OP_ItemPacket",
    ] {
        v.push(diff::Mask {
            op,
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_digit_runs),
            why: "item serial numbers come from a global counter of the process (a few apart between the stacks)",
        });
    }
    v.push(diff::Mask {
        op: "OP_ItemPacket",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_parcel_time),
        why: "the time a parcel was sent",
    });
    v.push(diff::Mask {
        op: "OP_DzExpeditionLockoutTimers",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_lockout_seconds),
        why: "seconds left on a lockout: the clock's second the packet was made in",
    });
    v.push(diff::Mask {
        op: "OP_Death",
        from: 20,
        len: 8,
        after_name: false,
        custom: None,
        why: "the bind zone of the character and the damage of the killing blow (a roll)",
    });
    v
}

/// The seconds of every entry of a lockout list (client id, count, then expedition name, seconds, type, event name).
fn blank_lockout_seconds(b: &mut [u8]) {
    let cstr = |b: &[u8], at: usize| b[at..].iter().position(|&c| c == 0).map(|n| at + n + 1);
    let count = b
        .get(4..8)
        .map_or(0, |c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    let mut at = 8;
    for _ in 0..count {
        let Some(secs) = cstr(b, at) else { return };
        if secs + 8 > b.len() {
            return;
        }
        b[secs..secs + 4].fill(0);
        let Some(next) = cstr(b, secs + 8) else {
            return;
        };
        at = next;
    }
}

/// The `sent_time` of a parcel's item packet (`OP_ItemPacket` type 0x73: the item, the time, the sender's name and the
/// note), found in front of the sender's name, which is the first length-prefixed string of the tail.
fn blank_parcel_time(b: &mut [u8]) {
    if b.len() < 24 || b[..4] != 0x73u32.to_le_bytes() {
        return;
    }
    let needle = [
        9u8, 0, 0, 0, b'E', b'q', b'b', b'o', b't', b'd', b'i', b'f', b'f',
    ];
    if let Some(p) = b
        .windows(needle.len())
        .rposition(|w| w == needle)
        .filter(|p| *p >= 4)
    {
        b[p - 4..p].fill(0);
    }
}

/// A run of exactly 16 digits (a serial number) is blanked.
fn blank_digit_runs(b: &mut [u8]) {
    let mut i = 0;
    while i < b.len() {
        let run = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if run == 16 {
            // a merchant window's item (slot type 9) also carries the serial as its slot
            if i + 28 <= b.len() && b[i + 16] == 0 && b[i + 25] == 9 {
                b[i + 26..i + 28].fill(0);
            }
            b[i..i + 16].fill(b'0');
        }
        i += run.max(1);
    }
}

pub type Steps<'a> = &'a [(&'static str, Option<String>)];

/// Windows whose differences are understood and left open: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "ewho",
        "/who all, one in this zone",
        "not a behaviour: the zone's own list (`EntityList::ZoneWho`) is in the order of the clients' entity ids, which a zone \
         hands out from its own counter (the harness masks entity ids everywhere); the two stacks gave the two players \
         their ids in another order. The names, levels, classes and counts of the list agree",
    ),
    (
        "edz",
        "A kills the NPC whose script sets a lockout",
        "open: the lockout list of the timer window is in the order the client received the lockouts in C++ (one list kept \
         in memory, new ones last); the Rust zone reads them from the database, which lists them by event name",
    ),
    (
        "ebuyer",
        "B sells an item it does not have",
        "guard kept: the C++ trusts the item id of the sell packet (trading.cpp:3817 asks only whether the seller holds that item, \
     and sends the failure with error 6 first), the Rust zone also checks that the buyer's line is for that item and \
     refuses at once with the generic failure; a seller could otherwise sell any junk item into a line",
    ),
];

/// The table of `WINRESULT` lines and the failure when a window or a database row differs.
pub fn asserts(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (Steps, Steps),
) {
    asserts_known(kind, cpp_err, rust_err, rows, steps, KNOWN, &masks());
}

/// `asserts` with the module's own list of windows known to differ and its own masks (`diff_trade`).
pub fn asserts_known(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (Steps, Steps),
    known: &[(&str, &str, &str)],
    masks: &[diff::Mask],
) {
    for (side, s) in [("C++", steps.0), ("Rust", steps.1)] {
        let failed: Vec<_> = s.iter().filter(|(_, e)| e.is_some()).collect();
        if !failed.is_empty() {
            eprintln!("STEPFAIL {kind} {side}: {failed:?}");
        }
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
    assert!(!cpp.is_empty(), "{kind}: the C++ run left no windows");
    if cpp.len() != rust.len() {
        eprintln!(
            "WINCOUNT {kind}: C++ {} windows, Rust {}",
            cpp.len(),
            rust.len()
        );
    }
    let mut failed = vec![];
    let (mut same, mut diffs) = (0, 0);
    for (a, b) in cpp.iter().zip(&rust) {
        let mut d = vec![];
        for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
            d.extend(
                compare(ta, tb, masks)
                    .into_iter()
                    .map(|x| format!("bot {n}: {x}")),
            );
        }
        if a.notes != b.notes {
            // only the rows one side has
            let only = |x: &[String], y: &[String]| -> Vec<String> {
                x.iter().filter(|r| !y.contains(r)).cloned().collect()
            };
            d.push(format!(
                "database notes: only C++ {:?} only Rust {:?}",
                only(&a.notes, &b.notes),
                only(&b.notes, &a.notes)
            ));
        }
        eprintln!(
            "WINRESULT {kind} {:?} {} C++ {} | Rust {} | {}",
            a.name,
            if d.is_empty() { "SAME" } else { "DIFF" },
            a.bots
                .iter()
                .map(|t| show(t))
                .collect::<Vec<_>>()
                .join(" || "),
            b.bots
                .iter()
                .map(|t| show(t))
                .collect::<Vec<_>>()
                .join(" || "),
            d.join(" | ")
        );
        if !d.is_empty() {
            // the packets of the ops that differ, both sides, as hex: the reading aid of a DIFF line
            let ops: std::collections::BTreeSet<&str> = d
                .iter()
                .filter_map(|x| x.split(' ').find(|p| p.starts_with("OP_")))
                .map(|o| o.trim_end_matches(':'))
                .collect();
            for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
                for (side, t) in [("C++", ta), ("Rust", tb)] {
                    for e in t.iter().filter(|e| ops.contains(e.op.as_str())) {
                        eprintln!(
                            "WINHEX {kind} {:?} bot {n} {side} {} {}",
                            a.name,
                            e.op,
                            hex(&e.body)
                        );
                    }
                }
            }
        }
        if d.is_empty() {
            same += 1;
        } else {
            diffs += 1;
            if !known.iter().any(|(k, n, _)| *k == kind && *n == a.name) {
                failed.push(format!("{}: {}", a.name, d.join(" | ")));
            }
        }
    }
    eprintln!("WINSUM {kind}: {same} SAME, {diffs} DIFF");
    // the rows the scenario wrote at the end: the harness's list of timing columns is left out
    let db: Vec<&String> = rows
        .iter()
        .filter(|r| {
            // a skill that went up by a roll
            !(r.starts_with("character_skills[") && r.contains("].value:"))
        })
        .filter(|r| {
            !super::KNOWN_DB_DIFFS
                .iter()
                .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        .collect();
    for r in rows {
        eprintln!("DBDIFF {kind}: {r}");
    }
    assert!(
        cpp_err.is_none(),
        "{kind}: the C++ scenario failed: {cpp_err:?}"
    );
    assert!(
        rust_err.is_none(),
        "{kind}: the Rust scenario failed: {rust_err:?}"
    );
    assert!(
        failed.is_empty(),
        "{kind}: windows that differ:\n{}",
        failed.join("\n")
    );
    assert!(db.is_empty(), "{kind}: database differences: {db:?}");
}
