//! Which NPCs a zone has right after it boots, on both stacks, over several boots (spawn group choice is random).

use super::stats::*;
use super::*;
use std::collections::BTreeMap;

/// One NPC the bot saw at zone-in: the name without its number, level, position.
#[derive(Clone, Debug)]
pub struct Seen {
    pub name: String,
    pub x: f32,
    pub y: f32,
}

/// What a character entering `zone` sees after the zone booted: the zone's NPCs. The zone state a zone saves when it
/// shuts down is cleared first, so every boot rolls the spawn groups again.
pub async fn boot_once(side: &Side, zone: &str, i: usize) -> Result<Vec<Seen>, String> {
    boot(side, zone, i, true).await
}

/// `clear` false keeps the state the last shutdown saved: the zone brings the same NPCs back.
pub async fn boot(side: &Side, zone: &str, i: usize, clear: bool) -> Result<Vec<Seen>, String> {
    let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
    if clear {
        c.query_drop(format!("DELETE FROM {}zone_state_spawns", side.db.1))
            .await
            .map_err(|e| e.to_string())?;
    }
    let z = zone.to_string();
    let (zid, sx, sy, sz): (u32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT zoneidnumber, safe_x, safe_y, safe_z FROM zone WHERE short_name = '{zone}' AND version = 0"
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("zone row")?;
    let (bot, _cap) = enter(side, i, 1, &move |p, name| {
        vec![format!(
            "UPDATE {p}character_data SET level = 70, cur_hp = 999999, zone_id = {zid}, zone_instance = 0, \
             x = {sx}, y = {sy}, z = {sz} WHERE name = '{name}'"
        )]
    })
    .await
    .map_err(|e| format!("{z}: {e}"))?;
    // the zone sends every spawn at zone-in: a few seconds for the stragglers (an NPC the zone makes in its first tick)
    eq_bot::time::sleep(Duration::from_secs(5)).await;
    let me = bot.with_model(|m| m.me.id);
    let seen = bot.with_model(|m| {
        m.spawns
            .iter()
            .filter(|(id, s)| **id != me && s.info.is_npc)
            .map(|(_, s)| Seen {
                name: s
                    .info
                    .name
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .to_string(),
                x: s.info.x,
                y: s.info.y,
            })
            .collect::<Vec<_>>()
    });
    drop(bot);
    // linkdead (2 s), shutdown delay (2 s) and the save of the zone
    eq_bot::time::sleep(Duration::from_secs(7)).await;
    Ok(seen)
}

/// A spawn point of the database: where, and its spawn group's NPCs with their chances.
#[derive(Clone, Debug)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub cands: Vec<(String, u32)>,
}

/// Per zone: the spawn points of the database and what each boot showed.
pub type Boots = BTreeMap<String, (Vec<Point>, Vec<Vec<Seen>>)>;

pub async fn drive(side: Side, zones: Vec<String>, boots: usize) -> Boots {
    let mut out = Boots::new();
    for (i, zone) in zones.iter().enumerate() {
        let mut c = side.db.0.get_conn().await.unwrap();
        let rows: Vec<(u32, f32, f32, String, u32)> = c
            .query(format!(
                "SELECT s.id, s.x, s.y, n.name, e.chance FROM spawn2 s JOIN spawnentry e ON e.spawngroupID = s.spawngroupID \
                 JOIN npc_types n ON n.id = e.npcID WHERE s.zone = '{zone}' AND s.version = 0 ORDER BY s.id"
            ))
            .await
            .unwrap();
        let mut pts: Vec<(u32, Point)> = vec![];
        for (id, x, y, name, chance) in rows {
            if pts.last().is_none_or(|(i, _)| *i != id) {
                pts.push((
                    id,
                    Point {
                        x,
                        y,
                        cands: vec![],
                    },
                ));
            }
            pts.last_mut()
                .unwrap()
                .1
                .cands
                .push((name.replace(' ', "_"), chance));
        }
        let pts: Vec<Point> = pts.into_iter().map(|(_, p)| p).collect();
        drop(c);
        let mut v = vec![];
        for k in 0..boots {
            match boot_once(&side, zone, i).await {
                Ok(s) => v.push(s),
                Err(e) => eprintln!("diff_world spawns {} {zone} boot {k}: {e}", side.name()),
            }
        }
        out.insert(zone.clone(), (pts, v));
    }
    out
}

/// Compare the boots of the two stacks. Per zone: the number of NPCs per boot, every NPC name in how many boots, and
/// the spawn points: an NPC that is no candidate of any spawn point near it is a difference of its own, and for the
/// points with several candidates the share of boots where the likeliest one was picked must agree.
pub fn compare(cpp: &Boots, rust: &Boots) -> Vec<String> {
    let mut bad = vec![];
    for (zone, (pts, cb)) in cpp {
        let rb = &rust[zone].1;
        let counts = |b: &Vec<Vec<Seen>>| b.iter().map(|s| s.len() as f64).collect::<Vec<_>>();
        let (mc, mr) = (moments(&counts(cb)), moments(&counts(rb)));
        let (t, p) = welch(mc, mr);
        eprintln!(
            "SPAWNS {zone}: boots {}/{}, NPCs per boot mean {:.1}/{:.1} (t {t:.2}, p {p:.4})",
            cb.len(),
            rb.len(),
            mc.mean,
            mr.mean
        );
        // (a mean off by more than half an NPC and than 1 % of the count: with the three boots of the CI run the half NPC alone is
        // a coin toss, 175.7 against 174.7 is p-value territory)
        if p < ALPHA || (mc.mean - mr.mean).abs() > 0.5_f64.max(0.01 * mc.mean) {
            bad.push(format!(
                "{zone}: NPCs per boot {:.1} vs {:.1}",
                mc.mean, mr.mean
            ));
        }
        // the candidates of the points around an NPC: its name must be one of them
        let near = |n: &Seen| {
            pts.iter()
                .filter(|p| (p.x - n.x).hypot(p.y - n.y) <= 60.0)
                .collect::<Vec<_>>()
        };
        let mut outside = |side: &str, b: &Vec<Vec<Seen>>| {
            let mut seen = std::collections::BTreeSet::new();
            for boot in b {
                for n in boot {
                    // the controller is no spawn point, and a pet an NPC summons stands where its owner does
                    if n.name == "zone_controller"
                        || n.name.contains("_pet")
                        || n.name.contains("`s_pet")
                    {
                        continue;
                    }
                    if !near(n)
                        .iter()
                        .any(|p| p.cands.iter().any(|(c, _)| *c == n.name))
                        && seen.insert(n.name.clone())
                    {
                        bad.push(format!("{zone}: {} ({:.0}, {:.0}) on {side} is no candidate of a spawn point near it", n.name, n.x, n.y));
                    }
                }
            }
        };
        outside("C++", cb);
        outside("Rust", rb);
        // multi-candidate points: was the first candidate (the likeliest, the first of the rows) the one that stood
        // there; every boot at every such point is one sample
        let first = |b: &Vec<Vec<Seen>>| {
            let (mut k, mut n, mut e) = (0u64, 0u64, 0f64);
            for p in pts.iter().filter(|p| p.cands.len() > 1) {
                let total: u32 = p.cands.iter().map(|c| c.1).sum();
                let lead = p.cands.iter().max_by_key(|c| c.1).unwrap();
                for boot in b {
                    // the NPC of this point: the nearest one within 10 units that is one of its candidates
                    let here = boot
                        .iter()
                        .filter(|s| {
                            (p.x - s.x).hypot(p.y - s.y) <= 10.0
                                && p.cands.iter().any(|c| c.0 == s.name)
                        })
                        .min_by(|a, b| {
                            (p.x - a.x)
                                .hypot(p.y - a.y)
                                .total_cmp(&(p.x - b.x).hypot(p.y - b.y))
                        });
                    if let Some(s) = here {
                        n += 1;
                        e += f64::from(lead.1) / f64::from(total.max(1));
                        if s.name == lead.0 {
                            k += 1;
                        }
                    }
                }
            }
            (k, n, e)
        };
        let (fc, fr) = (first(cb), first(rb));
        let (z, pz) = two_prop(fc.0, fc.1, fr.0, fr.1);
        eprintln!(
            "SPAWNS {zone}: the likeliest candidate stood at a multi-candidate point {}/{} times on C++, {}/{} on Rust (expected {:.1} / {:.1}), z {z:.2} p {pz:.4}",
            fc.0, fc.1, fr.0, fr.1, fc.2, fr.2
        );
        if pz < ALPHA {
            bad.push(format!(
                "{zone}: the likeliest spawn group candidate stands {}/{} on C++, {}/{} on Rust",
                fc.0, fc.1, fr.0, fr.1
            ));
        }
        let tally = |b: &Vec<Vec<Seen>>| {
            let mut m = BTreeMap::<String, u64>::new();
            for s in b {
                for n in s {
                    *m.entry(n.name.clone()).or_default() += 1;
                }
            }
            m
        };
        let (tc, tr) = (tally(cb), tally(rb));
        let names: std::collections::BTreeSet<_> = tc.keys().chain(tr.keys()).cloned().collect();
        let alpha = ALPHA / names.len().max(1) as f64;
        let (mut same, mut differ) = (0, 0);
        for n in names {
            let (a, b) = (
                tc.get(&n).copied().unwrap_or(0),
                tr.get(&n).copied().unwrap_or(0),
            );
            let p = binom_half_p(a, a + b);
            if a == b || p >= alpha {
                same += 1;
            } else {
                differ += 1;
                eprintln!("SPAWNS {zone}: {n}: {a} on C++, {b} on Rust (p {p:.2e})");
                bad.push(format!("{zone}: {n} {a} vs {b}"));
            }
        }
        eprintln!("SPAWNS {zone}: {same} names agree, {differ} differ");
    }
    bad
}

/// Two sided exact binomial test of k out of n against 1/2 (the same exposure on both stacks).
pub fn binom_half_p(k: u64, n: u64) -> f64 {
    if n == 0 {
        return 1.0;
    }
    let k = k.min(n - k);
    // sum of C(n, i) / 2^n for i <= k, in log space
    let lg = |x: u64| (1..=x).map(|v| (v as f64).ln()).sum::<f64>();
    let ln_n = lg(n);
    let mut tail = 0.0;
    for i in 0..=k {
        tail += (ln_n - lg(i) - lg(n - i) - n as f64 * std::f64::consts::LN_2).exp();
    }
    (2.0 * tail).min(1.0)
}

/// A zone booted fresh and then again from the state its shutdown saved (`Zone:StateSavingOnShutdown`): per zone the NPCs of
/// the two boots.
pub type Restored = BTreeMap<String, (Vec<Seen>, Vec<Seen>, i64)>;

pub async fn restore(side: Side, zones: Vec<String>) -> Result<Restored, String> {
    let mut out = Restored::new();
    for (i, zone) in zones.iter().enumerate() {
        let a = boot(&side, zone, i, true).await?;
        // the rows the shutdown saved
        let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
        let rows: i64 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {}zone_state_spawns",
                side.db.1
            ))
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or(0);
        drop(c);
        let b = boot(&side, zone, i, false).await?;
        out.insert(zone.clone(), (a, b, rows));
    }
    Ok(out)
}

pub fn compare_restore(
    cpp: &Result<Restored, String>,
    rust: &Result<Restored, String>,
) -> Vec<String> {
    let (Ok(a), Ok(b)) = (cpp, rust) else {
        return vec![format!(
            "run: C++ {:?}, Rust {:?}",
            cpp.as_ref().err(),
            rust.as_ref().err()
        )];
    };
    let mut bad = vec![];
    let names = |v: &Vec<Seen>| {
        let mut m = BTreeMap::<String, usize>::new();
        for n in v.iter().filter(|n| !n.name.contains("_pet")) {
            *m.entry(n.name.clone()).or_default() += 1;
        }
        m
    };
    // how many NPC names differ between the first boot and the one from the saved state
    let gone = |first: &Vec<Seen>, second: &Vec<Seen>| {
        let (x, y) = (names(first), names(second));
        x.keys()
            .chain(y.keys())
            .filter(|k| x.get(*k) != y.get(*k))
            .count()
    };
    for (zone, (f1, s1, rows1)) in a {
        let (f2, s2, rows2) = &b[zone];
        let (d1, d2) = (gone(f1, s1), gone(f2, s2));
        eprintln!(
            "RESTORE {zone}: zone_state_spawns rows after the shutdown {rows1} on C++, {rows2} on Rust; NPC names that differ after the restart {d1} on C++, {d2} on Rust (of {} / {} NPCs)",
            f1.len(),
            f2.len()
        );
        // both save the state or neither; both bring the NPCs back or neither (the same order of magnitude when not)
        if (*rows1 > 0) != (*rows2 > 0) {
            bad.push(format!(
                "{zone}: {rows1} zone_state_spawns rows on C++, {rows2} on Rust"
            ));
        }
        if (d1 == 0) != (d2 == 0) || d1.max(d2) > 3 * d1.min(d2).max(5) {
            bad.push(format!("{zone}: {d1} NPC names differ after a restart from the saved state on C++, {d2} on Rust"));
        }
    }
    bad
}
