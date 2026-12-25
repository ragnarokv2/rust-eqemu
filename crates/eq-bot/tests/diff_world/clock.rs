//! The zone clock, the weather and the day and night spawns (spawn conditions and events).

use super::*;
use std::collections::BTreeMap;

/// The world clock the stacks start from: `eqtime` set to this EQ time as of the moment each stack starts.
pub fn pre_clock(hour: u32, minute: u32) -> Vec<String> {
    // one row: both worlds read the first row of the table (`LIMIT 1`)
    vec![
        "DELETE FROM eqtime".into(),
        format!(
            "INSERT INTO eqtime (minute, hour, day, month, year, realtime) VALUES ({minute}, {hour}, 11, 3, 4010, UNIX_TIMESTAMP())"
        ),
    ]
}

/// Rain at every roll for a minute of real time (duration 1: three minutes), no snow.
pub fn prep_weather(arena: &Arena) -> Vec<String> {
    let mut sets = vec![];
    for i in 1..=4 {
        sets.push(format!(
            "rain_chance{i} = 100, rain_duration{i} = 1, snow_chance{i} = 0, snow_duration{i} = 0"
        ));
    }
    vec![format!(
        "UPDATE zone SET {} WHERE short_name = '{}' AND version = 0",
        sets.join(", "),
        arena.short
    )]
}

/// One OP_TimeOfDay or OP_Weather the zone sent: seconds after zone-in and the body.
#[derive(Clone, Debug)]
pub struct Packet {
    pub at: f64,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Clock {
    pub time: Vec<Packet>,
    pub weather: Vec<Packet>,
    /// the real time (unix seconds) of the first OP_TimeOfDay
    pub unix_first: i64,
    pub err: Option<String>,
}

pub async fn time_and_weather(side: Side, secs: u64) -> Clock {
    let mut out = Clock::default();
    let r: Result<(), String> = async {
        let a = side.arena.clone();
        let (bot, cap) = enter(&side, 0, 1, &move |p, name| {
            vec![format!(
                "UPDATE {p}character_data SET level = 70, cur_hp = 999999, zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {} WHERE name = '{name}'",
                a.zone_id, a.x, a.y, a.z
            )]
        })
        .await?;
        let t0 = eq_clock::Instant::now();
        eq_bot::time::sleep(Duration::from_secs(secs)).await;
        drop(bot);
        let first = cap.lock().unwrap().iter().find(|c| !c.sent && op_name(c) == "OP_TimeOfDay").map(|c| c.at);
        let unix_now = eq_clock::system_now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        if let Some(f) = first {
            out.unix_first = unix_now - t0.elapsed().as_secs() as i64 + f.saturating_duration_since(t0).as_secs() as i64;
        }
        for c in cap.lock().unwrap().iter().filter(|c| !c.sent) {
            let at = c.at.saturating_duration_since(t0).as_secs_f64();
            let p = Packet { at, body: c.body.clone() };
            match op_name(c).as_str() {
                "OP_TimeOfDay" => out.time.push(p),
                "OP_Weather" => out.weather.push(p),
                _ => {}
            }
        }
        Ok(())
    }
    .await;
    out.err = r.err();
    out
}

/// minutes from 3100-01-01 00:00 of a TimeOfDay_Struct {hour (1-24), minute, day, month, year u32}
fn eq_minutes(b: &[u8]) -> Option<i64> {
    if b.len() < 8 {
        return None;
    }
    let (h, m, d, mo) = (
        i64::from(b[0]),
        i64::from(b[1]),
        i64::from(b[2]),
        i64::from(b[3]),
    );
    let y = i64::from(u32::from_le_bytes(b[4..8].try_into().ok()?));
    Some((((y * 12 + (mo - 1)) * 28 + (d - 1)) * 24 + (h - 1)) * 60 + m)
}

pub fn compare(cpp: &Clock, rust: &Clock, hour: u32, minute: u32) -> Vec<String> {
    let mut bad = vec![];
    for (s, c) in [("C++", cpp), ("Rust", rust)] {
        if let Some(e) = &c.err {
            bad.push(format!("{s}: {e}"));
        }
        eprintln!(
            "CLOCK {s}: time {:?}",
            c.time
                .iter()
                .map(|p| (p.at as i64, p.body.clone()))
                .collect::<Vec<_>>()
        );
        eprintln!(
            "CLOCK {s}: weather {:?}",
            c.weather
                .iter()
                .map(|p| (p.at as i64, p.body.clone()))
                .collect::<Vec<_>>()
        );
    }
    // the first OP_TimeOfDay against the table's time plus what the real time added since the stack started: the clock
    // of each stack was set to `hour:minute` when it started, so the difference between the stacks' own
    // clocks and the real seconds is what is compared (3 real seconds per EQ minute)
    let start =
        ((((4010i64 * 12 + 2) * 28 + 10) * 24 + (i64::from(hour) - 1)) * 60) + i64::from(minute);
    for (s, c) in [("C++", cpp), ("Rust", rust)] {
        if let Some(m) = c.time.first().and_then(|p| eq_minutes(&p.body)) {
            eprintln!(
                "CLOCK {s}: zone-in clock is {} EQ minutes after the table's time",
                m - start
            );
        } else {
            bad.push(format!("{s}: no OP_TimeOfDay"));
        }
    }
    let (a, b) = (
        cpp.time.first().and_then(|p| eq_minutes(&p.body)),
        rust.time.first().and_then(|p| eq_minutes(&p.body)),
    );
    if let (Some(a), Some(b)) = (a, b) {
        // each stack starts its own clock at the table: a zone-in 10 to 90 s later is 3 to 30 EQ minutes on
        if !(0..=40).contains(&(a - start)) || !(0..=40).contains(&(b - start)) {
            bad.push(format!(
                "zone-in clock {} / {} EQ minutes after the table's time (C++/Rust)",
                a - start,
                b - start
            ));
        }
    }
    // the weather: the packets of zone-in and then the zone's own change (rain after the 60 s timer)
    let shape = |c: &Clock| {
        c.weather
            .iter()
            .map(|p| {
                (
                    p.body.len(),
                    p.body.iter().take(1).copied().collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    if cpp.weather.len() != rust.weather.len() {
        bad.push(format!(
            "{} OP_Weather packets on C++, {} on Rust",
            cpp.weather.len(),
            rust.weather.len()
        ));
    } else {
        for (i, (p, q)) in cpp.weather.iter().zip(&rust.weather).enumerate() {
            // intensity is a roll (byte 4 of the 8 byte form); the rest and the timing (8 s) must agree
            let (mut x, mut y) = (p.body.clone(), q.body.clone());
            if x.len() == 8 && y.len() == 8 {
                x[4] = 0;
                y[4] = 0;
            }
            if x != y {
                bad.push(format!(
                    "OP_Weather #{i}: {:?} on C++, {:?} on Rust",
                    p.body, q.body
                ));
            }
            if (p.at - q.at).abs() > 8.0 && i > 1 {
                bad.push(format!(
                    "OP_Weather #{i} came {:.0} s after zone-in on C++, {:.0} s on Rust",
                    p.at, q.at
                ));
            }
        }
    }
    let _ = shape;
    bad
}

// ---------------------------------------------------------------------------------------------------------------
// day and night spawns

/// southkarana's spawn events pulled into the next minutes of the EQ day: the night and the day sentry swap at 21:00 and
/// the druid conditions at 21:06; the conditions start as the day has them.
pub fn pre_conditions() -> Vec<String> {
    let mut q = pre_clock(20, 50);
    // (event id, hour, minute, day)
    for (id, h, m, d) in [
        (44, 21, 0, 11),
        (45, 21, 0, 11),
        (43, 7, 0, 12),
        (46, 7, 0, 12),
        (69, 21, 6, 11),
        (70, 21, 6, 11),
        (68, 1, 0, 12),
        (71, 1, 0, 12),
    ] {
        q.push(format!(
            "UPDATE spawn_events SET next_minute = {m}, next_hour = {h}, next_day = {d}, next_month = 3, next_year = 4010 WHERE id = {id}"
        ));
    }
    q.push("DELETE FROM spawn_condition_values WHERE zone = 'southkarana'".into());
    // a day: sentries (2) and the druids' day (4) on, the werewolves (1) and the druids' night (3) off
    for (id, v) in [(1, 0), (2, 1), (3, 0), (4, 1)] {
        q.push(format!(
            "INSERT INTO spawn_condition_values (id, value, zone, instance_id) VALUES ({id}, {v}, 'southkarana', 0)"
        ));
    }
    q
}

/// (seconds after zone-in, the NPC names with how many of each) every time the set of NPCs changed.
pub type Sets = Vec<(f64, BTreeMap<String, usize>)>;

pub async fn conditions(side: Side, secs: u64) -> Result<Sets, String> {
    let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
    let (zid, sx, sy, sz): (u32, f32, f32, f32) = c
        .query_first("SELECT zoneidnumber, safe_x, safe_y, safe_z FROM zone WHERE short_name = 'southkarana' AND version = 0")
        .await
        .map_err(|e| e.to_string())?
        .ok_or("zone row")?;
    drop(c);
    let (bot, _cap) = enter(&side, 0, 1, &move |p, name| {
        vec![format!(
            "UPDATE {p}character_data SET level = 70, cur_hp = 999999, zone_id = {zid}, zone_instance = 0, x = {sx}, y = {sy}, z = {sz} WHERE name = '{name}'"
        )]
    })
    .await?;
    let t0 = eq_clock::Instant::now();
    let me = bot.with_model(|m| m.me.id);
    let mut out: Sets = vec![];
    let mut last = BTreeMap::new();
    while t0.elapsed() < Duration::from_secs(secs) {
        let now: BTreeMap<String, usize> = bot.with_model(|m| {
            let mut v = BTreeMap::new();
            for (id, s) in &m.spawns {
                if *id != me && s.info.is_npc && !m.dead.contains_key(id) {
                    *v.entry(
                        s.info
                            .name
                            .trim_end_matches(|c: char| c.is_ascii_digit())
                            .to_string(),
                    )
                    .or_default() += 1;
                }
            }
            v
        });
        if now != last {
            out.push((t0.elapsed().as_secs_f64(), now.clone()));
            last = now;
        }
        eq_bot::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(out)
}

pub fn compare_conditions(cpp: &Result<Sets, String>, rust: &Result<Sets, String>) -> Vec<String> {
    let (Ok(a), Ok(b)) = (cpp, rust) else {
        return vec![format!(
            "run: C++ {:?}, Rust {:?}",
            cpp.as_ref().err(),
            rust.as_ref().err()
        )];
    };
    let mut bad = vec![];
    let diff = |x: &BTreeMap<String, usize>, y: &BTreeMap<String, usize>| {
        let mut d = vec![];
        for k in x.keys().chain(y.keys()) {
            let (p, q) = (
                x.get(k).copied().unwrap_or(0),
                y.get(k).copied().unwrap_or(0),
            );
            if p != q && !d.iter().any(|(n, _, _): &(String, usize, usize)| n == k) {
                d.push((k.clone(), p, q));
            }
        }
        d
    };
    for (s, v) in [("C++", a), ("Rust", b)] {
        eprintln!(
            "COND {s}: {} changes; at {:?}",
            v.len(),
            v.iter()
                .map(|(t, m)| (*t as i64, m.values().sum::<usize>()))
                .collect::<Vec<_>>()
        );
    }
    // what changed between consecutive snapshots, as names with the change in count
    let steps = |v: &Sets| {
        let mut out = vec![];
        for w in v.windows(2) {
            let mut d = diff(&w[0].1, &w[1].1);
            d.sort();
            out.push((
                w[1].0,
                d.into_iter()
                    .map(|(n, p, q)| (n, q as i64 - p as i64))
                    .collect::<Vec<_>>(),
            ));
        }
        out
    };
    let (sa, sb) = (steps(a), steps(b));
    for (s, st) in [("C++", &sa), ("Rust", &sb)] {
        for (t, d) in st {
            eprintln!("COND {s}: at {t:.0} s: {d:?}");
        }
    }
    // What is compared: the NPCs that come and go because of the clock, without the pets NPCs summon on their own (their
    // time and which NPC summons are random) and without which of a spawn group's NPCs stood there (a roll): per change
    // within three seconds, how many NPCs left and how many arrived, and the names where a whole group arrives
    let merged = |st: &Vec<(f64, Vec<(String, i64)>)>| {
        let mut out: Vec<(f64, i64, i64, Vec<String>)> = vec![];
        for (t, d) in st {
            let d: Vec<&(String, i64)> = d.iter().filter(|(n, _)| !n.contains("_pet")).collect();
            if d.is_empty() {
                continue;
            }
            let (plus, minus) = (
                d.iter().filter(|x| x.1 > 0).map(|x| x.1).sum::<i64>(),
                d.iter().filter(|x| x.1 < 0).map(|x| -x.1).sum::<i64>(),
            );
            match out.last_mut() {
                Some(l) if t - l.0 <= 3.0 => {
                    l.1 += plus;
                    l.2 += minus;
                    l.3.extend(d.iter().filter(|x| x.1 > 0).map(|x| x.0.clone()));
                }
                _ => out.push((
                    *t,
                    plus,
                    minus,
                    d.iter().filter(|x| x.1 > 0).map(|x| x.0.clone()).collect(),
                )),
            }
        }
        out
    };
    let (ma, mb) = (merged(&sa), merged(&sb));
    for (s, m) in [("C++", &ma), ("Rust", &mb)] {
        eprintln!(
            "COND {s}: changes without pets {:?}",
            m.iter().map(|c| (c.0 as i64, c.1, c.2)).collect::<Vec<_>>()
        );
    }
    if ma.len() != mb.len() {
        bad.push(format!(
            "{} changes of the NPCs on C++, {} on Rust",
            ma.len(),
            mb.len()
        ));
    }
    // The clock of each stack was set (`pre_clock`: the EQ time at the second the rows were written) before it booted; how long
    // that took to the bot's zone-in differs by stack, so the first change comes at its own second after zone-in. The
    // changes are compared by the time since the first one (the clock itself is the business of diff_world_zone_time_and_weather).
    let (t0a, t0b) = (
        ma.first().map_or(0.0, |x| x.0),
        mb.first().map_or(0.0, |y| y.0),
    );
    for (x, y) in ma.iter().zip(&mb) {
        if (x.1, x.2) != (y.1, y.2) {
            bad.push(format!(
                "at {:.0} s on C++ {} NPCs came and {} left, at {:.0} s on Rust {} and {}",
                x.0, x.1, x.2, y.0, y.1, y.2
            ));
        }
        if ((x.0 - t0a) - (y.0 - t0b)).abs() > 8.0 {
            bad.push(format!(
                "a change came at {:.0} s after the first on C++ and {:.0} s on Rust",
                x.0 - t0a,
                y.0 - t0b
            ));
        }
        // a group that arrives together (the druids) is the same NPCs
        if x.3.len() >= 3 {
            let (mut p, mut q) = (x.3.clone(), y.3.clone());
            p.sort();
            q.sort();
            if p != q {
                bad.push(format!(
                    "the group that came at {:.0} s: {p:?} on C++, {q:?} on Rust",
                    x.0
                ));
            }
        }
    }
    bad
}
