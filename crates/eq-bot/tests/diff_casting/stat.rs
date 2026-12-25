//! The statistical scenarios: `cfizzle` (how often a song is missed), `cskill` (how often a cast raises the casting skill)
//! and `cchannel` (how often a hit interrupts a cast). Several bots cast for a while on each stack and the counts are
//! compared with a two-proportion test (`DIFF_COMBAT.md` has the method): a roll is never compared packet by packet.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};

use super::{Act, Window, act, u32_at};

/// The skill value the scenario seeds in every casting skill (200: a spell never fizzles for want of skill).
pub fn skill_of(kind: &str) -> u32 {
    match kind {
        "cfizzle" | "cskill" => 10,
        "cchannel" => 60,
        _ => 200,
    }
}

/// Seconds the bots cast for (`EQBOT_CASTING_SECS`).
fn secs() -> u64 {
    std::env::var("EQBOT_CASTING_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(240)
}

/// Bots per stack (`EQBOT_CASTING_BOTS`; the first is the scenario's own character).
fn bots() -> u32 {
    std::env::var("EQBOT_CASTING_BOTS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4)
}

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    casts: u64,
    fizzles: u64,
    skillups: u64,
    interrupts: u64,
    done: u64,
    hits: u64,
    swings: u64,
}

fn count(cap: &Capture, from: usize, me: u32) -> Counts {
    let t = eq_bot::diff::trace(&cap.lock().unwrap()[from..]);
    let mut c = Counts::default();
    for e in t.iter().filter(|e| e.link == "zone" && !e.sent) {
        match e.op.as_str() {
            // our own begin of a cast (the others' casts reach us too)
            "OP_BeginCast"
                if e.body.len() >= 6
                    && u32::from(u16::from_le_bytes([e.body[4], e.body[5]])) == me =>
            {
                c.casts += 1
            }
            "OP_SimpleMessage" if matches!(u32_at(&e.body, 0), 173 | 180) => c.fizzles += 1,
            "OP_SkillUpdate" => c.skillups += 1,
            "OP_Damage"
                if e.body.len() >= 11
                    && u32::from(u16::from_le_bytes([e.body[2], e.body[3]])) == me
                    && u32_at(&e.body, 5) == 0 =>
            {
                c.swings += 1
            }
            // a hit on us that is no spell's: CombatDamage_Struct target at 0, spell id at 5
            "OP_Damage"
                if e.body.len() >= 11
                    && u32::from(u16::from_le_bytes([e.body[0], e.body[1]])) == me
                    && u32_at(&e.body, 7) == 0 =>
            {
                c.hits += 1
            }
            // our own interrupt (InterruptCast_Struct of 8 bytes: spawn id, message), not the line the others get with the name
            "OP_InterruptCast" if e.body.len() == 8 && u32_at(&e.body, 0) == me => {
                c.interrupts += 1
            }
            // the spell landed: OP_Action with the effect flag of the success (4)
            "OP_Action"
                if e.body.get(38) == Some(&4)
                    && u16::from_le_bytes([e.body[2], e.body[3]]) as u32 == me =>
            {
                c.done += 1
            }
            _ => {}
        }
    }
    c
}

pub async fn script(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    cfg_b: Config,
    spec: &CharSpec,
    d: u32,
) -> Result<(), String> {
    let mut extra = vec![];
    for i in 1..bots() {
        let sql = super::seed_sql(kind, "{p}", "{name}");
        extra.push(super::second_character(cfg_b.clone(), spec, i, &sql).await?);
    }
    let mut all: Vec<(Bot, Capture)> = vec![];
    let main_cap = cap.clone();
    for (b, _name, c) in extra {
        all.push((b, c));
    }
    let end = eq_clock::Instant::now() + Duration::from_secs(secs());
    let marks: Vec<usize> = std::iter::once(super::mark(&main_cap))
        .chain(all.iter().map(|(_, c)| super::mark(c)))
        .collect();
    let ids: Vec<u32> = std::iter::once(u32::from(bot.with_model(|m| m.me.id)))
        .chain(
            all.iter()
                .map(|(b, _)| u32::from(b.with_model(|m| m.me.id))),
        )
        .collect();
    // every bot casts in turn; the loops run one after the other in slices (a bot is not Send across tasks here)
    let (s1, s2) = if kind == "cchannel" {
        (0, 0)
    } else {
        (super::pick("song1"), super::pick("song2"))
    };
    let cheap = if kind == "cchannel" {
        super::pick("cheap")
    } else {
        0
    };
    let mut n = 0u32;
    while eq_clock::Instant::now() < end {
        n += 1;
        for (i, b) in std::iter::once(&mut *bot)
            .chain(all.iter_mut().map(|(b, _)| b))
            .enumerate()
        {
            let me = ids[i];
            if kind == "cchannel" {
                act(b, Act::Cast(cheap, d, 0)).await;
            } else {
                // twist: the two songs in turn
                act(
                    b,
                    Act::Cast(
                        if n.is_multiple_of(2) { s1 } else { s2 },
                        me,
                        if n.is_multiple_of(2) { 0 } else { 1 },
                    ),
                )
                .await;
            }
        }
        // a song takes 3 s and a short spell about 2 s, the global recast 1.5 s on top
        eq_bot::time::sleep(Duration::from_millis(if kind == "cchannel" {
            3600
        } else {
            3800
        }))
        .await;
    }
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    let mut tot = Counts::default();
    for (i, mk) in marks.iter().enumerate() {
        let c = if i == 0 { &main_cap } else { &all[i - 1].1 };
        let k = count(c, *mk, ids[i]);
        tot.casts += k.casts;
        tot.fizzles += k.fizzles;
        tot.skillups += k.skillups;
        tot.interrupts += k.interrupts;
        tot.done += k.done;
        tot.hits += k.hits;
        tot.swings += k.swings;
    }
    for (b, _) in &all {
        b.logout();
    }
    w.push(Window {
        name: format!("{kind}: {n} rounds of {} bots", ids.len()),
        notes: vec![format!(
            "casts={} fizzles={} skillups={} interrupts={} done={} finished={} hits={} swings={}",
            tot.casts,
            tot.fizzles,
            tot.skillups,
            tot.interrupts,
            tot.done,
            tot.casts.saturating_sub(tot.fizzles + tot.interrupts),
            tot.hits,
            tot.swings
        )],
        bots: vec![vec![]],
    });
    Ok(())
}

/// `key=value` pairs of a statistics window.
fn parse(w: &Window) -> std::collections::BTreeMap<String, u64> {
    w.notes
        .first()
        .map(|s| {
            s.split(' ')
                .filter_map(|p| p.split_once('='))
                .filter_map(|(k, v)| Some((k.to_string(), v.parse().ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// The two-sided p of a pooled two-proportion z-test.
pub fn two_prop(k1: u64, n1: u64, k2: u64, n2: u64) -> f64 {
    if n1 == 0 || n2 == 0 {
        return 1.0;
    }
    let (a, b) = (n1 as f64, n2 as f64);
    let p = (k1 + k2) as f64 / (a + b);
    let se = (p * (1.0 - p) * (1.0 / a + 1.0 / b)).sqrt();
    if se == 0.0 {
        return 1.0;
    }
    let z = (k1 as f64 / a - k2 as f64 / b) / se;
    erfc(z.abs() / std::f64::consts::SQRT_2)
}

/// erfc by the Abramowitz-Stegun 7.1.26 approximation (error under 1.5e-7).
fn erfc(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let y = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    y * (-x * x).exp()
}

/// The rates of one statistics window on the two stacks: (what, C++ k/n, Rust k/n, p) lines, and the failures
/// (p < 0.001, the level of `DIFF_COMBAT.md`).
pub fn judge(kind: &str, a: &Window, b: &Window) -> (Vec<String>, Vec<String>) {
    let (x, y) = (parse(a), parse(b));
    let g = |m: &std::collections::BTreeMap<String, u64>, k: &str| m.get(k).copied().unwrap_or(0);
    let rows: Vec<(&str, &str, &str)> = match kind {
        "cfizzle" => vec![("fizzled", "fizzles", "casts")],
        "cskill" => vec![("skill-up per cast that finished", "skillups", "finished")],
        _ => vec![
            ("interrupted", "interrupts", "casts"),
            ("landed", "done", "casts"),
        ],
    };
    let (mut lines, mut bad) = (vec![], vec![]);
    for (what, k, n) in rows {
        let (k1, n1, k2, n2) = (g(&x, k), g(&x, n), g(&y, k), g(&y, n));
        let p = two_prop(k1, n1, k2, n2);
        let line = format!(
            "STAT {kind} {what}: C++ {k1}/{n1} = {:.1} % | Rust {k2}/{n2} = {:.1} % | p = {p:.4}",
            100.0 * k1 as f64 / n1.max(1) as f64,
            100.0 * k2 as f64 / n2.max(1) as f64
        );
        if n1 < 100 || n2 < 100 {
            lines.push(format!("{line} (too few casts to judge)"));
        } else {
            if p < 0.001 {
                bad.push(line.clone());
            }
            lines.push(line);
        }
    }
    (lines, bad)
}
