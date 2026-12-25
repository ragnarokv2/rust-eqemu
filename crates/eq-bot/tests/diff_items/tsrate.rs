//! The statistical tradeskill scenarios: `tsrate` (skill 300, so no skill-up is possible: the success rate of a
//! recipe whose chance is (300 - 0.75 * 400) + 51.5 = 51.5 %) and `tsup` (skill 60 against trivial 140: the success
//! rate from 6 % upward and how often a combine raises the skill, which stops at the trivial, 80 points up: a run of
//! 300 combines raises it about 35 times, so the ceilings are not met). `EQBOT_TSRATE=<combines>` runs them (default off: minutes
//! per stack); the same number of combines runs on each stack and the counts are compared with a two-proportion
//! z-test at p < 0.001 (the DIFF_COMBAT.md method). Ingredients: one charge of each of two stacks per combine, kept in
//! the bank (a banker stands next to the start).

use std::sync::Mutex;

use super::items::{bag, give};
use super::*;
use crate::combatstats::stats::two_prop;

pub fn combines() -> Option<usize> {
    std::env::var("EQBOT_TSRATE")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n: &usize| (1..=1200).contains(n))
}

const KIT: u32 = 17128;

/// (component 0, component 1) of the kind's recipe.
fn comps(kind: &str) -> (u32, u32) {
    if kind != "tsup" {
        (super::tradeskill::A, super::tradeskill::B)
    } else {
        (super::tradeskill::C, super::tradeskill::D)
    }
}

pub fn seed(kind: &str, p: &str, name: &str) -> Vec<String> {
    let n = combines().unwrap_or(1);
    let (a, b) = comps(kind);
    let stack = 100;
    let stacks = n.div_ceil(stack) as u32;
    let mut v = vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        give(p, name, 23, KIT, 1),
    ];
    for k in 0..stacks.min(12) {
        v.push(give(p, name, 2000 + k, a, stack as u32));
        v.push(give(p, name, 2012 + k, b, stack as u32));
    }
    let skill = if kind == "tsup" { 60 } else { 300 };
    v.push(format!(
        "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 60, {skill} FROM {p}character_data WHERE name = '{name}'"
    ));
    v
}

/// What one stack did: combines, successes, failures, skill-ups, the skill at the end.
#[derive(Clone, Default, Debug)]
struct Tally {
    n: u64,
    ok: u64,
    fail: u64,
    ups: u64,
    /// the result of each combine, in order, and the number of the combine each skill-up came with
    seq: Vec<bool>,
    up_at: Vec<usize>,
    /// the character's rows after the run: what was consumed (a charge of each component per combine)
    rows: Vec<String>,
}

static TALLIES: Mutex<Vec<(String, bool, Tally)>> = Mutex::new(Vec::new());

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let stack = 100;
    // the bank holds twelve stacks of each component
    let n = combines().ok_or("EQBOT_TSRATE not set")?.min(12 * stack);
    let start = cap.lock().unwrap().len();
    for i in 0..n {
        let k = (i / stack) as u32;
        let pace = || eq_bot::time::sleep(Duration::from_millis(25));
        bot.send_raw(
            eq_rof2::ops::OP_MoveItem,
            eq_bot::wire::move_item_slot(2000 + k, bag(23, 0), 1),
        );
        pace().await;
        bot.send_raw(
            eq_rof2::ops::OP_MoveItem,
            eq_bot::wire::move_item_slot(2012 + k, bag(23, 1), 1),
        );
        pace().await;
        bot.send_raw(
            eq_rof2::ops::OP_TradeSkillCombine,
            eq_bot::wire::combine(23),
        );
        eq_bot::time::sleep(Duration::from_millis(80)).await;
        // the result (a tooth or a claw) is on the cursor
        bot.send_raw(eq_rof2::ops::OP_MoveItem, destroy_bytes(33));
        pace().await;
    }
    eq_bot::time::sleep(Duration::from_millis(1500)).await;
    let t = zone_rx_all(&diff::trace(&cap.lock().unwrap()[start..]));
    let mut tally = Tally {
        n: n as u64,
        ..Default::default()
    };
    for e in &t {
        let b = &e.body;
        match e.op.as_str() {
            // TRADESKILL_SUCCEED 339 has the recipe name: a formatted message, the string id second
            "OP_FormattedMessage"
                if b.len() >= 8 && u32::from_le_bytes([b[4], b[5], b[6], b[7]]) == 339 =>
            {
                tally.ok += 1;
                tally.seq.push(true);
            }
            // TRADESKILL_FAILED 336 has no argument: a simple message, the string id first
            "OP_SimpleMessage"
                if b.len() >= 4 && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 336 =>
            {
                tally.fail += 1;
                tally.seq.push(false);
            }
            "OP_SkillUpdate"
                if b.len() >= 8 && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 60 =>
            {
                tally.ups += 1;
                // the skill-up comes before the result message of its combine
                tally.up_at.push(tally.seq.len());
            }
            _ => {}
        }
    }
    let name = bot.with_model(|m| m.me.name.clone());
    // (the made count of the recipe is the number of wins: random)
    tally.rows = snapshot(db, &name)
        .await
        .into_iter()
        .filter(|r| !r.starts_with("recipe "))
        .collect();
    TALLIES
        .lock()
        .unwrap()
        .push((kind.to_string(), rust, tally));
    Ok(())
}

/// Every packet of the zone the bot received (no filter).
fn zone_rx_all(t: &[diff::Entry]) -> Vec<diff::Entry> {
    t.iter()
        .filter(|e| e.link == "zone" && !e.sent)
        .cloned()
        .collect()
}

pub fn asserts(kind: &str) {
    let t = TALLIES.lock().unwrap();
    let get = |rust: bool| {
        t.iter()
            .find(|(k, r, _)| k == kind && *r == rust)
            .map(|x| x.2.clone())
            .unwrap_or_default()
    };
    let (c, r) = (get(false), get(true));
    eprintln!(
        "TSRATE {kind}: C++ {}/{} won, {} skill-ups; Rust {}/{} won, {} skill-ups",
        c.ok, c.n, c.ups, r.ok, r.n, r.ups
    );
    // by blocks of 100 combines: wins and skill-ups (the chance of a recipe above its skill moves with the skill)
    for (side, t) in [("C++", &c), ("Rust", &r)] {
        let blocks: Vec<String> = t
            .seq
            .chunks(100)
            .enumerate()
            .map(|(i, b)| {
                let ups = t.up_at.iter().filter(|&&u| u / 100 == i).count();
                format!("{}w{}u", b.iter().filter(|&&w| w).count(), ups)
            })
            .collect();
        eprintln!("TSRATE {kind} {side} per 100: {}", blocks.join(" "));
    }
    assert!(c.n > 0 && r.n > 0, "{kind}: a stack did not run");
    // the recipe's chance is between 5 and 95 %: a stack that never failed (or never won) did not make this recipe
    assert!(
        c.ok > 0 && c.fail > 0,
        "{kind}: the C++ zone did not both win and lose a combine: {c:?}"
    );
    let mut bad = vec![];
    for (what, kc, kr) in [("success", c.ok, r.ok), ("failure", c.fail, r.fail)] {
        let (z, p) = two_prop(kc, c.n, kr, r.n);
        eprintln!(
            "TSRATE {kind} {what}: C++ {kc}/{} = {:.3}, Rust {kr}/{} = {:.3}, z {z:.2}, p {p:.4}",
            c.n,
            kc as f64 / c.n as f64,
            r.n,
            kr as f64 / r.n as f64
        );
        if p < 0.001 {
            bad.push(format!("{what}: p {p:.5}"));
        }
    }
    if kind == "tsup" {
        let (z, p) = two_prop(c.ups, c.n, r.ups, r.n);
        eprintln!(
            "TSRATE {kind} skill-up: C++ {}/{}, Rust {}/{}, z {z:.2}, p {p:.4}",
            c.ups, c.n, r.ups, r.n
        );
        if p < 0.001 {
            bad.push(format!("skill-up: p {p:.5}"));
        }
    }
    // what the combines consumed: the stacks left in the bank, and the cursor (the results were destroyed)
    if c.rows != r.rows {
        for (side, rows) in [("C++", &c.rows), ("Rust", &r.rows)] {
            eprintln!("TSRATE {kind} {side} rows: {}", rows.join(" ; "));
        }
        bad.push("the rows after the run".to_string());
    }
    assert!(bad.is_empty(), "{kind}: rates that differ: {bad:?}");
}
