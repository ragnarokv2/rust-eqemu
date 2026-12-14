//! The statistical tradeskill scenarios: `tsrate` (skill 300, so no skill-up is possible: the success rate of a
//! recipe whose chance is (300 - 0.75 * 400) + 51.5 = 51.5 %) and `tsup` (skill 100 against trivial 150: the success
//! rate at 39 % and how often a combine raises the skill). `EQBOT_TSRATE=<combines>` runs them (default off: minutes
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
    if kind == "tsrate" {
        (super::tradeskill::A, super::tradeskill::B)
    } else {
        (super::tradeskill::C, super::tradeskill::D)
    }
}

pub fn seed(kind: &str, p: &str, name: &str) -> Vec<String> {
    let n = combines().unwrap_or(1);
    let (a, b) = comps(kind);
    let stack = if kind == "tsrate" { 100 } else { 50 };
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
    let skill = if kind == "tsrate" { 300 } else { 100 };
    v.push(format!(
        "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 60, {skill} FROM {p}character_data WHERE name = '{name}'"
    ));
    v
}

/// What one stack did: combines, successes, failures, skill-ups, the skill at the end.
#[derive(Clone, Copy, Default, Debug)]
struct Tally {
    n: u64,
    ok: u64,
    fail: u64,
    ups: u64,
}

static TALLIES: Mutex<Vec<(String, bool, Tally)>> = Mutex::new(Vec::new());

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    _db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let n = combines().ok_or("EQBOT_TSRATE not set")?;
    let stack = if kind == "tsrate" { 100 } else { 50 };
    let start = cap.lock().unwrap().len();
    for i in 0..n {
        let k = (i / stack) as u32;
        let pace = || tokio::time::sleep(Duration::from_millis(25));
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
        tokio::time::sleep(Duration::from_millis(80)).await;
        // the result (a tooth or a claw) is on the cursor
        bot.send_raw(eq_rof2::ops::OP_MoveItem, destroy_bytes(33));
        pace().await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t = zone_rx_all(&diff::trace(&cap.lock().unwrap()[start..]));
    let mut tally = Tally {
        n: n as u64,
        ..Default::default()
    };
    for e in &t {
        let b = &e.body;
        match e.op.as_str() {
            // TRADESKILL_SUCCEED 339, TRADESKILL_FAILED 336
            "OP_FormattedMessage" if b.len() >= 8 => {
                match u32::from_le_bytes([b[4], b[5], b[6], b[7]]) {
                    339 => tally.ok += 1,
                    336 => tally.fail += 1,
                    _ => {}
                }
            }
            "OP_SkillUpdate"
                if b.len() >= 8 && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 60 =>
            {
                tally.ups += 1
            }
            _ => {}
        }
    }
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
            .map(|x| x.2)
            .unwrap_or_default()
    };
    let (c, r) = (get(false), get(true));
    eprintln!("TSRATE {kind}: C++ {c:?} Rust {r:?}");
    assert!(c.n > 0 && r.n > 0, "{kind}: a stack did not run");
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
    assert!(bad.is_empty(), "{kind}: rates that differ: {bad:?}");
}
