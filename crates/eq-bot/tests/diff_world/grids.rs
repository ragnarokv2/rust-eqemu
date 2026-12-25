//! NPC grids: the order of the waypoints a roamer walks for each wander type, the pause at each and how long a lap takes.

use super::stats::*;
use super::*;
use eq_bot::wire;

/// (name, wander type, pause type, pause seconds)
pub const GRIDS: &[(&str, u32, u32, u32)] = &[
    ("Wgcircle", 0, 1, 3),
    ("Wgpatrol", 3, 1, 3),
    ("Wgrand10", 1, 1, 1),
    ("Wgrandom", 2, 1, 1),
    ("Wgcenter", 7, 1, 1),
    ("Wgrndpse", 0, 0, 10),
];

const WPS: usize = 5;

/// The pentagon of the walks that are only the order of the waypoints is small, to get many hops in a few minutes.
fn radius(i: usize) -> f32 {
    if matches!(GRIDS[i].1, 0 | 3) {
        30.0
    } else {
        15.0
    }
}

/// The waypoint `k` of grid `i`: a pentagon of radius 30 around a centre of its own.
pub fn wp(arena: &Arena, i: usize, k: usize) -> (f32, f32) {
    let (cx, cy) = (
        arena.x + 90.0 * (i % 3) as f32,
        arena.y + 90.0 * (i / 3) as f32 + 40.0,
    );
    let a = std::f32::consts::TAU * k as f32 / WPS as f32;
    let r = radius(i);
    (cx + r * a.cos(), cy + r * a.sin())
}

pub fn prep(arena: &Arena) -> Vec<String> {
    let mut q = arena_head(&arena.short);
    for (i, (name, ty, ty2, pause)) in GRIDS.iter().enumerate() {
        let gid = 99_990_001 + i as u32;
        let (x0, y0) = wp(arena, i, 0);
        q.extend(npc_rows(i, name, 5, (x0, y0, arena.z), (640000, 0), 0));
        q.push(format!(
            "UPDATE npc_types SET runspeed = 1.25 WHERE id = {gid}"
        ));
        q.push(format!(
            "UPDATE spawn2 SET pathgrid = {gid} WHERE id = {gid}"
        ));
        q.push(format!(
            "INSERT INTO grid (id, zoneid, type, type2) VALUES ({gid}, {}, {ty}, {ty2})",
            arena.zone_id
        ));
        for k in 0..WPS {
            let (x, y) = wp(arena, i, k);
            // the centre point of the centre-point wander type is the first waypoint
            let cp = u32::from(*ty == 7 && k == 0);
            q.push(format!(
                "INSERT INTO grid_entries (gridid, zoneid, number, x, y, z, heading, pause, centerpoint) VALUES ({gid}, {}, {}, {x}, {y}, {}, 0, {pause}, {cp})",
                arena.zone_id,
                k + 1,
                arena.z
            ));
        }
    }
    q
}

/// A visit: the waypoint (0-based) an NPC's update put it on, seconds since the bot's zone-in.
#[derive(Clone, Debug, Default)]
pub struct Walk {
    /// (first update at the waypoint, the waypoint, last update at it): the second is when the NPC set off
    pub visits: Vec<Vec<(f64, usize, f64)>>,
    /// seconds after zone-in of the first update that moved a roamer (None: never)
    pub first_move: Vec<Option<f64>>,
    pub err: Option<String>,
}

pub async fn watch(side: Side, secs: u64) -> Walk {
    let mut out = Walk {
        visits: vec![vec![]; GRIDS.len()],
        first_move: vec![None; GRIDS.len()],
        ..Default::default()
    };
    let a = side.arena.clone();
    let r: Result<(), String> = async {
        let a2 = a.clone();
        let (bot, cap) = enter(&side, 0, 1, &move |p, name| {
            vec![format!(
                "UPDATE {p}character_data SET level = 60, cur_hp = 999999, zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {} WHERE name = '{name}'",
                a2.zone_id, a2.x, a2.y, a2.z
            )]
        })
        .await?;
        let t0 = eq_clock::Instant::now();
        eq_bot::time::sleep(Duration::from_secs(secs)).await;
        // the entity ids by name, from the zone entries
        let ids: Vec<Option<u16>> = GRIDS
            .iter()
            .map(|(n, ..)| bot.with_model(|m| m.spawn_by_name(n).map(|s| s.info.id as u16)))
            .collect();
        let _ = ids;
        let mut by_id = std::collections::BTreeMap::<u16, usize>::new();
        for c in cap.lock().unwrap().iter().filter(|c| !c.sent && op_name(c) == "OP_ZoneEntry") {
            for (i, (n, ..)) in GRIDS.iter().enumerate() {
                if c.body.starts_with(n.as_bytes())
                    && let Some(z) = c.body.iter().position(|&x| x == 0)
                    && let Some(b) = c.body.get(z + 1..z + 3)
                {
                    by_id.insert(u16::from_le_bytes([b[0], b[1]]), i);
                }
            }
        }
        for c in cap.lock().unwrap().iter().filter(|c| !c.sent && op_name(c) == "OP_ClientUpdate") {
            let Some(u) = wire::pos_update(&c.body) else { continue };
            let Some(&i) = by_id.get(&u.id) else { continue };
            let t = c.at.saturating_duration_since(t0).as_secs_f64();
            let (x0, y0) = wp(&a, i, 0);
            if out.first_move[i].is_none() && (u.x - x0).hypot(u.y - y0) > 1.0 {
                out.first_move[i] = Some(t);
            }
            for k in 0..WPS {
                let (x, y) = wp(&a, i, k);
                if (u.x - x).hypot(u.y - y) <= 0.7 {
                    // a stop and a start at the same waypoint come twice: one visit
                    match out.visits[i].last_mut() {
                        Some(l) if l.1 == k && t - l.2 <= 14.0 => l.2 = t,
                        _ => out.visits[i].push((t, k, t)),
                    }
                }
            }
        }
        drop(bot);
        Ok(())
    }
    .await;
    out.err = r.err();
    out
}

pub fn compare(cpp: &Walk, rust: &Walk) -> Vec<String> {
    let mut bad = vec![];
    for (s, w) in [("C++", cpp), ("Rust", rust)] {
        if let Some(e) = &w.err {
            bad.push(format!("{s}: {e}"));
        }
    }
    for (i, (name, ty, ty2, pause)) in GRIDS.iter().enumerate() {
        let seq = |w: &Walk| w.visits[i].iter().map(|v| v.1).collect::<Vec<_>>();
        let (sa, sb) = (seq(cpp), seq(rust));
        let gaps = |w: &Walk| {
            w.visits[i]
                .windows(2)
                .filter(|p| p[0].1 != p[1].1)
                .map(|p| p[1].0 - p[0].0)
                .collect::<Vec<_>>()
        };
        let (ga, gb) = (moments(&gaps(cpp)), moments(&gaps(rust)));
        // how long the NPC stood at a waypoint: from its stop to the update that sent it off (not the first, which the
        // bot may have joined half way)
        let stand = |w: &Walk| {
            w.visits[i]
                .iter()
                .skip(1)
                .map(|v| v.2 - v.0)
                .collect::<Vec<_>>()
        };
        let (pa, pb) = (moments(&stand(cpp)), moments(&stand(rust)));
        eprintln!(
            "GRID {name}: stood at a waypoint {:.2} | {:.2} s on average ({} | {} visits)",
            pa.mean, pb.mean, pa.n, pb.n
        );
        if pa.n >= 8 && pb.n >= 8 && (pa.mean - pb.mean).abs() > 1.0 {
            let (_, p) = welch(pa, pb);
            // pause type 1 stands the pause exactly, so a difference with few visits is one. Type 0 stands `pause -
            // Int(0, pause - 1) / 2` (waypoints.cpp:550: 6 to 10 s for 10, mean 8, sd ~1.4) and type 2 a uniform draw of 0
            // to the pause: a mean of 17 visits is within a second of the other by chance, so they go by the test
            if (*ty2 == 1 && pa.n < 30) || p < ALPHA {
                bad.push(format!(
                    "{name}: the NPC stands {:.2} s at a waypoint on C++, {:.2} s on Rust",
                    pa.mean, pb.mean
                ));
            }
        }
        eprintln!(
            "GRID {name} (type {ty}, pause type {ty2}, {pause} s): visits {} | {}, first move after zone-in {:?} | {:?}, mean time between visits {:.2} | {:.2} s",
            sa.len(),
            sb.len(),
            cpp.first_move[i],
            rust.first_move[i],
            ga.mean,
            gb.mean
        );
        eprintln!("GRID {name}: C++ {:?}", &sa[..sa.len().min(40)]);
        eprintln!("GRID {name}: Rust {:?}", &sb[..sb.len().min(40)]);
        if sa.is_empty() != sb.is_empty() {
            bad.push(format!(
                "{name}: {} visits on C++, {} on Rust",
                sa.len(),
                sb.len()
            ));
            continue;
        }
        // the transitions: next waypoint after each waypoint
        let trans = |s: &Vec<usize>| {
            let mut m = [[0u64; WPS]; WPS];
            for p in s.windows(2) {
                m[p[0]][p[1]] += 1;
            }
            m
        };
        let (ta, tb) = (trans(&sa), trans(&sb));
        let deterministic = matches!(ty, 0 | 3);
        if deterministic {
            // the sequences themselves: the same walk, whatever the length
            let n = sa.len().min(sb.len());
            let cut = |s: &Vec<usize>| s[..n].to_vec();
            // the first visit depends on when the bot arrived: compare from the first return to waypoint 0
            let from0 = |s: &Vec<usize>| {
                s.iter()
                    .position(|k| *k == 0)
                    .map_or(vec![], |p| s[p..].to_vec())
            };
            let (fa, fb) = (from0(&cut(&sa)), from0(&cut(&sb)));
            let m = fa.len().min(fb.len());
            if m > 3 && fa[..m] != fb[..m] {
                bad.push(format!(
                    "{name}: the walks differ: C++ {:?}, Rust {:?}",
                    &fa[..m.min(20)],
                    &fb[..m.min(20)]
                ));
            }
        } else {
            let mut worst = 1.0f64;
            for k in 0..WPS {
                let (a, b): (Vec<u64>, Vec<u64>) = (ta[k].to_vec(), tb[k].to_vec());
                if a.iter().sum::<u64>() >= 15 && b.iter().sum::<u64>() >= 15 {
                    let (_, _, p) = chi2_hist(&a, &b);
                    worst = worst.min(p);
                    eprintln!(
                        "GRID {name}: from waypoint {k}: next C++ {a:?}, Rust {b:?}, p {p:.4}"
                    );
                }
            }
            if worst < ALPHA * 5.0 {
                bad.push(format!(
                    "{name}: where the NPC goes next differs (p {worst:.5})"
                ));
            }
        }
        // the time of a hop (travel plus pause): deterministic types must agree closely, the random pause on the mean
        if ga.n >= 8 && gb.n >= 8 {
            let (_, p) = welch(ga, gb);
            if p < ALPHA && (ga.mean - gb.mean).abs() > 1.0 {
                bad.push(format!(
                    "{name}: a hop takes {:.2} s on C++, {:.2} s on Rust",
                    ga.mean, gb.mean
                ));
            }
        }
    }
    bad
}
