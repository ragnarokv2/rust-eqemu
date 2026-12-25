//! Merchants and tradeskills, C++ against Rust (`DIFF_TRADE.md`): the merchant window (price list, buying, selling, the
//! temp list of sold items), alternate currency merchants, and the recipe window and world container of tradeskills.
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`) and uses the windows of `diff_economy`: a script of
//! named windows, each the zone packets the bots received while one thing happened plus the database rows read when
//! it closed. `EQBOT_TRADE=1` turns the tests on.

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

use crate::diff_economy;

mod merchant;
mod recipe;

pub const KINDS: &[&str] = &["tmerch", "tmerchx", "tmerchc", "tmerchm", "trecipe"];

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind)
}

pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("t?")
}

/// Tables the Rust copy of the scratch database needs besides the harness's own list.
pub const TABLES: &[&str] = &["alternate_currency", "character_alt_currency"];

pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    match kind {
        "tmerch" | "tmerchx" | "tmerchc" | "tmerchm" => merchant::seed_sql(kind, p, name),
        "trecipe" => recipe::seed_sql(p, name),
        _ => vec![],
    }
}

/// A merchant NPC of the scenario: id, name, class, distance north of the start point, merchant list, faction,
/// keeps what is sold to it, alternate currency.
pub struct Npc {
    pub id: u32,
    pub name: &'static str,
    pub class: u32,
    pub dy: f32,
    pub merchant: u32,
    pub faction: u32,
    pub keeps: u32,
    pub alt: u32,
}

/// The scenario's rows in the scratch database both stacks start from: the quiet zone of the economy scenarios (one
/// dummy NPC) and the scenario's own merchants, recipes and containers.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    kind: &str,
) -> Result<(), String> {
    diff_economy::prepare(c, short, spec, "etrade").await?;
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
    let npcs = match kind {
        "tmerch" | "tmerchx" | "tmerchc" | "tmerchm" => merchant::npcs(kind),
        _ => vec![],
    };
    for n in &npcs {
        let qs = [
            format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, MR, CR, DR, FR, PR, merchant_id, keeps_sold_items, alt_currency_id) \
                 VALUES ({}, '{}', 1, 1, 1, {}, 100, 0, 1, 0, 1, 1, 0, 0, {}, 0, 0, 0, 0, '', 0, 0, 0, 0, 0, {}, {}, {})",
                n.id, n.name, n.class, n.faction, n.merchant, n.keeps, n.alt
            ),
            format!("UPDATE t_sg SET id = {}, name = 'trade{}'", n.id, n.id),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({0}, {0}, 100)",
                n.id
            ),
            format!(
                "UPDATE t_sp SET id = {0}, spawngroupID = {0}, x = {x}, y = {1}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0",
                n.id,
                y + n.dy
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    match kind {
        "tmerch" | "tmerchx" | "tmerchc" | "tmerchm" => merchant::prepare(c, kind, spec).await,
        "trecipe" => recipe::prepare(c, spec).await,
        _ => Ok(()),
    }
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let r = match kind {
        "tmerch" | "tmerchx" | "tmerchc" | "tmerchm" => {
            merchant::step(kind, bot, cap, cfg_b, spec).await
        }
        "trecipe" => recipe::step(bot, cap).await,
        _ => Err((vec![], format!("no scenario {kind}"))),
    };
    match r {
        Ok(w) => {
            diff_economy::keep(kind, rust, w);
            Ok(())
        }
        Err((w, e)) => {
            diff_economy::keep(kind, rust, w);
            Err(e)
        }
    }
}

/// Windows whose differences are understood and left open: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[];

pub fn asserts(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (diff_economy::Steps, diff_economy::Steps),
) {
    diff_economy::asserts_known(
        kind,
        cpp_err,
        rust_err,
        rows,
        steps,
        KNOWN,
        &diff_economy::masks(),
    );
}

/// The merchant's greeting (`GENERIC_STRINGID_SAY` 554 with a random greeting and a random item of the list) is drawn
/// from the zone's random numbers and whether it comes at all is a roll: it is taken out of both traces.
pub fn without_greeting(t: Vec<eq_bot::diff::Entry>) -> Vec<eq_bot::diff::Entry> {
    t.into_iter()
        .filter(|e| {
            !(e.op == "OP_FormattedMessage" && e.body.get(4..8) == Some(&554u32.to_le_bytes()[..]))
        })
        .collect()
}

/// A window: the script runs, the zone is given a moment, and the packets of every bot that listens are kept.
macro_rules! window {
    ($w:ident, $name:expr, [$($cap:expr),+], $notes:expr, $body:block) => {{
        let marks = [$(crate::diff_economy::mark($cap)),+];
        $body
        eq_bot::time::sleep(Duration::from_millis(1200)).await;
        let mut i = 0;
        let bots = vec![$({
            i += 1;
            crate::diff_trade::without_greeting(crate::diff_economy::since($cap, marks[i - 1]))
        }),+];
        let notes = $notes;
        eprintln!("WINNOTES {:?} {:?}", $name, notes);
        $w.push(Window {
            name: $name.into(),
            notes,
            bots,
        });
    }};
}
pub(crate) use window;
