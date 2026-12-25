//! Respawn timers: the delay between a kill and the next spawn (fixed and with variance), the `respawn_times` rows, and
//! a timer that outlives a zone restart.

use super::stats::*;
use super::*;

/// (name, respawn seconds, variance seconds, kills): the ones with a variance get enough kills for a test of the mean
pub const POINTS: &[(&str, u32, u32, usize)] = &[
    ("Wrfixeda", 14, 0, 5),
    ("Wrfixedb", 20, 0, 5),
    ("Wrvarya", 8, 6, 36),
    ("Wrvaryb", 10, 16, 36),
    // respawn 0: a Timer::Start(0) keeps the old duration (100 s), the row is deleted
    ("Wrzeroa", 0, 0, 2),
];

pub fn prep(arena: &Arena) -> Vec<String> {
    let mut q = arena_head(&arena.short);
    for (i, (name, r, v, _)) in POINTS.iter().enumerate() {
        q.extend(npc_rows(
            i,
            name,
            5,
            (arena.x + 12.0 * i as f32, arena.y + 30.0, arena.z),
            (*r, *v),
            0,
        ));
    }
    q
}

/// One kill: how long after the death the NPC stood there again (None: not within the wait).
#[derive(Clone, Debug)]
pub struct Kill {
    pub point: usize,
    pub gap: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Run {
    pub kills: Vec<Kill>,
    /// (spawn2 id, duration) of the respawn_times rows at the end
    pub rows: Vec<(u32, i64)>,
    pub err: Option<String>,
}

fn zone_entry_id(b: &[u8], name: &str) -> Option<u16> {
    if !b.starts_with(name.as_bytes()) {
        return None;
    }
    let z = b.iter().position(|&x| x == 0)?;
    let i = b.get(z + 1..z + 3)?;
    // the number at the end of the name is the entity id's: "Wrfixeda00" is not "Wrfixeda"
    let _ = i;
    Some(u16::from_le_bytes([b[z + 1], b[z + 2]]))
}

/// A GM bot kills each NPC as it appears, `n` times, and times the respawn.
pub async fn kills(side: Side, scale: usize, secs: u64) -> Run {
    let mut run = Run::default();
    let r: Result<(), String> = async {
        let gm = move |p: &str, name: &str| {
            let _ = name;
            vec![
                gm_sql(p, 0),
                format!(
                    "UPDATE {p}character_data SET level = 70, cur_hp = 999999 WHERE name = '{}'",
                    bot_names(0).1
                ),
            ]
        };
        let (bot, cap) = enter(&side, 0, 1, &gm).await?;
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        let end = eq_clock::Instant::now() + Duration::from_secs(secs);
        // per point: the entity id now standing, and when its death was seen
        let mut id: Vec<Option<u16>> = POINTS
            .iter()
            .map(|(nm, _, _, _)| bot.with_model(|m| m.spawn_by_name(nm).map(|s| s.info.id as u16)))
            .collect();
        let mut dead_at: Vec<Option<Instant>> = vec![None; POINTS.len()];
        let mut done = vec![0usize; POINTS.len()];
        let mut seen = cap_len(&cap);
        let want = |p: usize| POINTS[p].3 * scale / 100;
        while eq_clock::Instant::now() < end && (0..POINTS.len()).any(|p| done[p] < want(p)) {
            // read what came: deaths and spawns
            let fresh: Vec<Captured> = cap.lock().unwrap()[seen..].to_vec();
            seen += fresh.len();
            for c in fresh.iter().filter(|c| !c.sent) {
                match op_name(c).as_str() {
                    "OP_Death" if c.body.len() >= 2 => {
                        let v = u16::from_le_bytes([c.body[0], c.body[1]]);
                        if let Some(p) = id.iter().position(|i| *i == Some(v)) {
                            dead_at[p] = Some(c.at);
                            id[p] = None;
                        }
                    }
                    "OP_ZoneEntry" => {
                        for (p, (nm, _, _, _)) in POINTS.iter().enumerate() {
                            if let Some(v) = zone_entry_id(&c.body, nm) {
                                if let Some(t) = dead_at[p].take() {
                                    run.kills.push(Kill {
                                        point: p,
                                        gap: Some(c.at.duration_since(t).as_secs_f64()),
                                    });
                                    done[p] += 1;
                                }
                                id[p] = Some(v);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // kill whatever stands and has not been killed enough
            for p in 0..POINTS.len() {
                if let (Some(v), true) = (id[p], done[p] < want(p)) {
                    bot.target_id(v);
                    eq_bot::time::sleep(Duration::from_millis(250)).await;
                    bot.say("#kill");
                    eq_bot::time::sleep(Duration::from_millis(700)).await;
                }
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        drop(bot);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
        run.rows = c
            .query(format!(
                "SELECT id, duration FROM {}respawn_times ORDER BY id",
                side.db.1
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    .await;
    run.err = r.err();
    run
}

pub fn compare(cpp: &Run, rust: &Run) -> Vec<String> {
    let mut bad = vec![];
    for (side, r) in [("C++", cpp), ("Rust", rust)] {
        if let Some(e) = &r.err {
            bad.push(format!("{side}: {e}"));
        }
    }
    for (i, (name, resp, var, _)) in POINTS.iter().enumerate() {
        let gaps = |r: &Run| {
            r.kills
                .iter()
                .filter(|k| k.point == i)
                .filter_map(|k| k.gap)
                .collect::<Vec<_>>()
        };
        let (a, b) = (gaps(cpp), gaps(rust));
        let (ma, mb) = (moments(&a), moments(&b));
        let (t, p) = welch(ma, mb);
        let hist = |v: &[f64]| {
            let mut s = v.to_vec();
            s.sort_by(f64::total_cmp);
            (
                s.first().copied().unwrap_or(0.0),
                s.last().copied().unwrap_or(0.0),
            )
        };
        let (ha, hb) = (hist(&a), hist(&b));
        eprintln!(
            "RESPAWN {name} (respawn {resp} s, variance {var} s): kills {} | {}, gap mean {:.2} | {:.2} s (t {t:.2}, p {p:.4}), min/max C++ {:.1}/{:.1}, Rust {:.1}/{:.1}",
            a.len(),
            b.len(),
            ma.mean,
            mb.mean,
            ha.0,
            ha.1,
            hb.0,
            hb.1
        );
        if a.len() >= 5 && b.len() >= 5 && p < ALPHA {
            bad.push(format!(
                "{name}: respawn gap {:.2} s on C++, {:.2} s on Rust",
                ma.mean, mb.mean
            ));
        }
        // a stack that never respawned, or at another time than the other can
        if (a.is_empty()) != (b.is_empty()) {
            bad.push(format!(
                "{name}: {} kills respawned on C++, {} on Rust",
                a.len(),
                b.len()
            ));
        }
        // the range: each stack inside what the formula allows, with a second and a half for the one second tick
        if *resp > 0 {
            let (lo, hi) = (
                f64::from(*resp) - f64::from(*var) / 2.0,
                f64::from(*resp) + f64::from(*var) / 2.0 + 1.5,
            );
            for (side, v) in [("C++", &a), ("Rust", &b)] {
                if let Some(x) = v.iter().find(|x| **x < lo - 0.5 || **x > hi) {
                    bad.push(format!("{name}: a respawn after {x:.1} s on {side}, the formula says {lo:.1} to {hi:.1}"));
                }
            }
        }
    }
    eprintln!(
        "RESPAWN respawn_times rows at the end: C++ {:?}, Rust {:?}",
        cpp.rows, rust.rows
    );
    // the rows: the same spawn points, each duration inside its range (a zero respawn: no row)
    let ids = |r: &Run| r.rows.iter().map(|x| x.0).collect::<Vec<_>>();
    for (side, r) in [("C++", cpp), ("Rust", rust)] {
        for (i, dur) in &r.rows {
            let p = (*i - 99_990_001) as usize;
            let (_, resp, var, _) = POINTS[p];
            let (lo, hi) = (
                i64::from(resp) - i64::from(var) / 2,
                i64::from(resp) + i64::from(var) / 2,
            );
            if *dur < lo || *dur > hi.max(1) {
                bad.push(format!("respawn_times of spawn point {p} on {side}: {dur} s, the formula says {lo} to {hi}"));
            }
        }
    }
    if ids(cpp) != ids(rust) {
        bad.push(format!(
            "respawn_times rows: spawn2 ids {:?} on C++, {:?} on Rust",
            ids(cpp),
            ids(rust)
        ));
    }
    bad
}

/// A kill, a camp, the zone shuts down and comes back: how long after the death the NPC stands again.
#[derive(Clone, Debug, Default)]
pub struct Restart {
    /// seen at zone-in after the restart
    pub at_entry: bool,
    /// seconds after the kill when the NPC stood again
    pub back_after: Option<f64>,
    pub row: Option<(i64, i64)>,
    pub err: Option<String>,
}

pub async fn restart(side: Side, wait: u64) -> Restart {
    let mut out = Restart::default();
    let r: Result<(), String> = async {
        let gm = move |p: &str, name: &str| {
            let _ = name;
            vec![
                gm_sql(p, 0),
                format!(
                    "UPDATE {p}character_data SET level = 70, cur_hp = 999999 WHERE name = '{}'",
                    bot_names(0).1
                ),
            ]
        };
        let (bot, cap) = enter(&side, 0, 1, &gm).await?;
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        // the point with the 20 s timer
        let nm = "Wrfixedb";
        let id = bot
            .with_model(|m| m.spawn_by_name(nm).map(|s| s.info.id as u16))
            .ok_or("no NPC")?;
        bot.target_id(id);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        let from = cap_len(&cap);
        bot.say("#kill");
        eq_bot::time::sleep(Duration::from_millis(1000)).await;
        let killed = eq_clock::Instant::now();
        let _ = from;
        // the zone shuts down after the camp (2 s linkdead, 2 s delay), then comes back with the timer's time left
        drop(bot);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        let (bot, cap) = enter(&side, 0, 1, &gm).await?;
        let entry = bot.with_model(|m| m.spawn_by_name(nm).is_some());
        out.at_entry = entry;
        let t0 = cap_len(&cap);
        let mut back = None;
        while killed.elapsed() < Duration::from_secs(wait) {
            eq_bot::time::sleep(Duration::from_millis(300)).await;
            let seen = cap.lock().unwrap()[t0..]
                .iter()
                .find(|c| {
                    !c.sent && op_name(c) == "OP_ZoneEntry" && c.body.starts_with(nm.as_bytes())
                })
                .map(|c| c.at);
            if let Some(t) = seen {
                back = Some(t.duration_since(killed).as_secs_f64());
                break;
            }
        }
        out.back_after = if entry { Some(0.0) } else { back };
        drop(bot);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
        out.row = c
            .query_first(format!(
                "SELECT start, duration FROM {}respawn_times LIMIT 1",
                side.db.1
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    .await;
    out.err = r.err();
    out
}

pub fn compare_restart(cpp: &Restart, rust: &Restart) -> Vec<String> {
    eprintln!("RESTART C++ {cpp:?}");
    eprintln!("RESTART Rust {rust:?}");
    let mut bad = vec![];
    for (side, r) in [("C++", cpp), ("Rust", rust)] {
        if let Some(e) = &r.err {
            bad.push(format!("{side}: {e}"));
        }
    }
    if cpp.at_entry != rust.at_entry {
        bad.push(format!(
            "NPC with 20 s timer present at re-entry: C++ {}, Rust {}",
            cpp.at_entry, rust.at_entry
        ));
    }
    if let (Some(a), Some(b)) = (cpp.back_after, rust.back_after) {
        if (a - b).abs() > 3.0 {
            bad.push(format!(
                "the NPC came back {a:.1} s after the kill on C++, {b:.1} s on Rust"
            ));
        }
    } else if cpp.back_after.is_some() != rust.back_after.is_some() {
        bad.push(format!(
            "came back: C++ {:?}, Rust {:?}",
            cpp.back_after, rust.back_after
        ));
    }
    bad
}
