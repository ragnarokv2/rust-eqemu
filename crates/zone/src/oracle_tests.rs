//! Replays the vectors the C++ oracles in `oracle/` recorded from the upstream EQEmu sources
//! (oracle/build.sh). Every line is one call; the Rust result must be the same.

use crate::random::Scripted;
use crate::spawngroup::{LimitList, SpawnEntry, SpawnGroup, SpawnGroupList, add_rows};
use crate::structs::emu::TimeOfDay_Struct;

const SPAWNGROUP: &str = include_str!("../oracle/vectors/spawngroup.txt");
const MOVEMENT: &str = include_str!("../oracle/vectors/movement.txt");

struct Toks<'a>(std::str::SplitWhitespace<'a>);

impl Toks<'_> {
    fn i(&mut self) -> i64 {
        self.0.next().unwrap().parse().unwrap()
    }
    fn f(&mut self) -> f64 {
        self.0.next().unwrap().parse().unwrap()
    }
    fn s(&mut self) -> &str {
        self.0.next().unwrap()
    }
}

#[test]
fn spawngroup_get_npc_type_matches_the_cpp() {
    let mut n = 0;
    for line in SPAWNGROUP.lines().filter(|l| l.starts_with("GNT ")) {
        let mut t = Toks(line[4..].split_whitespace());
        let id = t.i() as u32;
        let glimit = t.i() as u8;
        let filter = t.i() as u16;
        let hour = t.i() as u8;
        let ne = t.i();
        let entries = (0..ne)
            .map(|_| SpawnEntry {
                npc_type: t.i() as u32,
                chance: t.i() as i32,
                condition_value_filter: t.i() as u16,
                npc_spawn_limit: t.i() as u8,
                min_time: t.i() as u8,
                max_time: t.i() as u8,
            })
            .collect();
        let g = SpawnGroup {
            id,
            name: "g".into(),
            wp_spawns: false,
            roamdist: 0.0,
            roambox: [0.0; 4],
            min_delay: 0,
            delay: 0,
            despawn: 0,
            despawn_timer: 0,
            entries,
            group_spawn_limit: glimit,
        };
        let mut limits = LimitList::new();
        for _ in 0..t.i() {
            let eid = t.i() as u16;
            limits.insert(eid, (t.i() as u32, t.i() as u32));
        }
        let nr = t.i();
        let script: Vec<f64> = (0..nr).map(|_| t.f()).collect();
        assert_eq!(t.s(), "=");
        let want = t.i() as u32;
        let ncalls = t.i();
        let calls: Vec<(f64, f64, f64)> = (0..ncalls).map(|_| (t.f(), t.f(), t.f())).collect();
        let mut tod: TimeOfDay_Struct = crate::pod::zeroed();
        tod.hour = hour;
        let mut r = Scripted::new(&script);
        assert_eq!(
            g.get_npc_type(filter, &limits, &tod, &mut r),
            want,
            "{line}"
        );
        let got: Vec<(f64, f64, f64)> = r.calls.iter().map(|c| (c.1, c.2, c.3)).collect();
        assert_eq!(got, calls, "{line}");
        n += 1;
    }
    assert_eq!(n, 4000);
}

#[test]
fn spawngroup_load_sql_and_rows_match_the_cpp() {
    let id = |n: &str| n.to_string();
    let b = |s: &str| Some(s.as_bytes().to_vec());
    let mut sql = 0;
    let mut lines = SPAWNGROUP.lines().filter(|l| !l.starts_with("GNT "));
    while let Some(l) = lines.next() {
        if let Some(rest) = l.strip_prefix("SQL ") {
            let mut p = rest.split('\t');
            let head: Vec<&str> = p.next().unwrap().split(' ').collect();
            let (zone, version) = (head[0], head[1].parse::<u16>().unwrap());
            let (q1, q2) = crate::spawngroup::load_spawn_groups_sql(
                &id,
                zone,
                version,
                " <crit>",
                " <crit:spawnentry>",
            );
            assert_eq!(q1, p.next().unwrap());
            assert_eq!(q2, p.next().unwrap());
            // the rows the oracle fed LoadSpawnGroups, parsed the same way
            let mut list = SpawnGroupList::new();
            let g = vec![
                vec![
                    b("5"),
                    b("grp"),
                    b("2"),
                    b("10.5"),
                    b("1"),
                    b("-1"),
                    b("2"),
                    b("-2"),
                    b("45000"),
                    b("1"),
                    b("100"),
                    b("15000"),
                    b("1"),
                ],
                vec![
                    b("6"),
                    b("two"),
                    b("0"),
                    b("0"),
                    b("0"),
                    b("0"),
                    b("0"),
                    b("0"),
                    b("0"),
                    b("3"),
                    b("7"),
                    b("0"),
                    b("0"),
                ],
            ];
            let e = vec![
                vec![b("5"), b("77"), b("100"), b("0"), None, b("0"), b("0")],
                vec![b("6"), b("78"), b("40"), b("2"), b("3"), b("4"), b("9")],
                vec![b("9"), b("79"), b("100"), b("0"), b("0"), b("0"), b("0")],
            ];
            add_rows(&mut list, &g, &e);
            for _ in 0..2 {
                let r = lines.next().unwrap();
                let mut t = Toks(r[4..].split_whitespace());
                let g = &list[&(t.i() as u32)];
                assert_eq!(g.wp_spawns as i64, t.i(), "{r}");
                assert_eq!(g.roamdist as f64, t.f(), "{r}");
                for v in g.roambox {
                    assert_eq!(v as f64, t.f(), "{r}");
                }
                assert_eq!(
                    (
                        g.delay as i64,
                        g.despawn as i64,
                        g.despawn_timer as i64,
                        g.min_delay as i64
                    ),
                    (t.i(), t.i(), t.i(), t.i()),
                    "{r}"
                );
                let tod: TimeOfDay_Struct = crate::pod::zeroed();
                let pick = g.get_npc_type(1, &LimitList::new(), &tod, &mut Scripted::new(&[]));
                assert_eq!(pick as i64, t.i(), "{r}");
            }
            sql += 1;
        } else if let Some(rest) = l.strip_prefix("SQLID ") {
            let mut p = rest.split('\t');
            let gid: i32 = p.next().unwrap().parse().unwrap();
            let (q1, q2) = crate::spawngroup::load_spawn_groups_by_id_sql(&id, gid);
            assert_eq!(q1, p.next().unwrap());
            assert_eq!(q2, p.next().unwrap());
            sql += 1;
        }
    }
    assert_eq!(sql, 5);
}

fn hexf(s: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(s, 16).unwrap())
}

/// An NPC with the oracle's fixed speeds (the shim Mob has no buffs and no map).
fn oracle_npc(id: u16, run: i32, walk: i32, pos: [f32; 4]) -> crate::npc::Npc {
    let t = crate::npc_types::NpcType {
        npc_id: 1,
        name: "mob".into(),
        runspeed: 1.25,
        flymode: -1,
        ..Default::default()
    };
    let mut n = crate::npc::Npc::new(std::sync::Arc::new(t), 0, pos, None);
    n.id = id;
    n.base_runspeed = run;
    n.base_walkspeed = walk;
    n
}

#[test]
fn movement_manager_matches_the_cpp() {
    use crate::movement::{self, Ctx, Mode};
    use std::collections::HashMap;
    let rules = crate::rules::Rules::default();
    let mut cases = 0;
    let mut sends = 0;
    for line in MOVEMENT.lines().filter(|l| l.starts_with("MOV ")) {
        let (input, output) = line[4..].split_once(" =").unwrap();
        let mut t = Toks(input.split_whitespace());
        let id = t.i() as u16;
        let (run, walk) = (t.i() as i32, t.i() as i32);
        let pos = [t.f() as f32, t.f() as f32, t.f() as f32, t.f() as f32];
        let mut n = oracle_npc(id, run, walk, pos);
        let nc = t.i();
        let clients: Vec<[f32; 4]> = (0..nc)
            .map(|_| [t.f() as f32, t.f() as f32, t.f() as f32, 0.0])
            .collect();
        let mut seen: Vec<HashMap<u16, [f32; 4]>> = vec![HashMap::new(); nc as usize];
        let mut o = Toks(output.split_whitespace());
        let mut now: u32 = 10000;
        let mut pf = eq_map::pathfinder::PathfinderNull;
        let ns = t.i();
        for _ in 0..ns {
            let mut out = vec![];
            let mode = |m: i64| if m == 1 { Mode::Running } else { Mode::Walking };
            match t.s() {
                "N" => {
                    let (x, y, z, m) = (t.f() as f32, t.f() as f32, t.f() as f32, t.i());
                    let mut c = Ctx {
                        map: None,
                        water: None,
                        pathing: &mut pf,
                        rules: &rules,
                        frame_time: 0.0,
                        now: u64::from(now),
                        out: &mut out,
                    };
                    movement::navigate_to(&mut c, &mut n, x, y, z, mode(m));
                }
                "R" => {
                    let (h, m) = (t.f() as f32, t.i());
                    movement::rotate_to(&mut n, h, mode(m));
                }
                "S" => movement::stop_navigation(&mut n),
                "T" => {
                    let (x, y, z, h) = (t.f() as f32, t.f() as f32, t.f() as f32, t.f() as f32);
                    movement::teleport(&mut n, x, y, z, h);
                }
                "P" => {
                    let ms = t.i() as u32;
                    now += ms;
                    let mut c = Ctx {
                        map: None,
                        water: None,
                        pathing: &mut pf,
                        rules: &rules,
                        frame_time: ms as f64 / 1000.0,
                        now: u64::from(now),
                        out: &mut out,
                    };
                    movement::process(&mut c, &mut n);
                    let want = [hexf(o.s()), hexf(o.s()), hexf(o.s()), hexf(o.s())];
                    assert_eq!(
                        n.position.map(f32::to_bits),
                        want.map(f32::to_bits),
                        "{line}"
                    );
                    assert_eq!(n.moving as i64, o.i(), "{line}");
                    // the clients' side, grouped per client like the oracle prints it
                    let mut got: Vec<Vec<String>> = vec![vec![]; clients.len()];
                    for u in &out {
                        for (i, cp) in clients.iter().enumerate() {
                            if movement::update_wanted(u, cp, seen[i].get(&u.mob_id), 130.0, 600.0)
                            {
                                let b = crate::pod::to_vec(&u.packet);
                                got[i].push(format!(
                                    "{i}:{}",
                                    b.iter().map(|x| format!("{x:02x}")).collect::<String>()
                                ));
                                seen[i].insert(u.mob_id, u.position);
                            }
                        }
                    }
                    let got: Vec<String> = got.into_iter().flatten().collect();
                    let nsent = o.i() as usize;
                    let want: Vec<String> = (0..nsent).map(|_| o.s().to_string()).collect();
                    assert_eq!(got, want, "{line}");
                    sends += nsent;
                }
                x => panic!("step {x}"),
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 600);
    assert!(sends > 500, "{sends}");
    for line in MOVEMENT.lines().filter(|l| l.starts_with("FH ")) {
        let mut t = Toks(line[3..].split_whitespace());
        let h = hexf(t.s());
        assert_eq!(
            movement::fix_heading_misc(h).to_bits(),
            hexf(t.s()).to_bits(),
            "{line}"
        );
        assert_eq!(
            movement::fix_heading(h).to_bits(),
            hexf(t.s()).to_bits(),
            "{line}"
        );
    }
}

const WAYPOINTS: &str = include_str!("../oracle/vectors/waypoints.txt");

/// The oracle's stand-in line of sight: ((int)floorf(x)) % 3 != 0.
fn oracle_los(_: &crate::npc::Npc, x: f32, _: f32, _: f32) -> bool {
    (x.floor() as i32) % 3 != 0
}

/// grid roamer wandertype pausetype cur_wp max_wp patrol cur_wp_pause current[4] walk(en, dur) calls
fn check_npc(n: &crate::npc::Npc, r: &Scripted, o: &mut Toks, line: &str) {
    let w = &n.wp;
    let got = (
        w.grid as i64,
        w.roamer as i64,
        w.wandertype as i64,
        w.pausetype as i64,
        w.cur_wp as i64,
    );
    assert_eq!(got, (o.i(), o.i(), o.i(), o.i(), o.i()), "{line}");
    assert_eq!(
        (w.max_wp as i64, w.patrol as i64, w.cur_wp_pause as i64),
        (o.i(), o.i(), o.i()),
        "{line}"
    );
    for v in w.current {
        assert_eq!(v as f64, o.f(), "{line}");
    }
    assert_eq!(n.ai_walking_timer.enabled() as i64, o.i(), "{line}");
    assert_eq!(n.ai_walking_timer.duration() as i64, o.i(), "{line}");
    let calls: Vec<(f64, f64, f64)> = (0..o.i()).map(|_| (o.f(), o.f(), o.f())).collect();
    let got: Vec<(f64, f64, f64)> = r.calls.iter().map(|c| (c.1, c.2, c.3)).collect();
    assert_eq!(got, calls, "{line}");
}

fn script(t: &mut Toks) -> Scripted {
    let n = t.i();
    Scripted::new(&(0..n).map(|_| t.f()).collect::<Vec<_>>())
}

#[test]
fn waypoints_spawn_timers_names_and_eqtime_match_the_cpp() {
    use crate::movement::{self, Wp};
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for line in WAYPOINTS.lines() {
        let (input, output) = line.split_once(" = ").unwrap();
        if output == "skip" {
            continue;
        }
        let (kind, rest) = input.split_once(' ').unwrap();
        let mut t = Toks(rest.split_whitespace());
        let mut o = Toks(output.split_whitespace());
        *counts.entry(kind).or_default() += 1;
        match kind {
            "CNW" => {
                let mut n = oracle_npc(1, 50, 18, [0.0; 4]);
                n.wp.wandertype = t.i() as i32;
                n.wp.cur_wp = t.i() as i32;
                n.wp.max_wp = t.i() as i32;
                n.wp.patrol = t.i() as i32;
                n.position = [t.f() as f32, t.f() as f32, t.f() as f32, 0.0];
                let nw = t.i();
                n.wp.list = (0..nw)
                    .map(|i| Wp {
                        index: i as i32,
                        x: t.f() as f32,
                        y: t.f() as f32,
                        z: t.f() as f32,
                        pause: t.i() as i32,
                        heading: t.f() as f32,
                        centerpoint: t.i() != 0,
                    })
                    .collect();
                let mut r = script(&mut t);
                movement::calculate_new_waypoint_los(&mut n, &oracle_los, &mut r);
                check_npc(&n, &r, &mut o, line);
            }
            "SWP" => {
                let mut n = oracle_npc(1, 50, 18, [0.0; 4]);
                n.wp.pausetype = t.i() as i32;
                n.wp.cur_wp_pause = t.i() as i32;
                let mut r = script(&mut t);
                movement::set_waypoint_pause(&mut n, &mut r);
                check_npc(&n, &r, &mut o, line);
            }
            "AWP" => {
                use eq_db_repos::tables::grid::Grid;
                use eq_db_repos::tables::grid_entries::GridEntries;
                let mut n = oracle_npc(1, 50, 18, [0.0; 4]);
                let (grid_id, start_wp) = (t.i() as i32, t.i() as i32);
                n.position = [t.f() as f32, t.f() as f32, t.f() as f32, 0.0];
                let grids: Vec<Grid> = (0..t.i())
                    .map(|_| Grid {
                        id: t.i() as i32,
                        zoneid: 1,
                        r#type: t.i() as i32,
                        type2: t.i() as i32,
                    })
                    .collect();
                let entries: Vec<GridEntries> = (0..t.i())
                    .enumerate()
                    .map(|(i, _)| GridEntries {
                        gridid: t.i() as i32,
                        zoneid: 1,
                        number: i as i32,
                        x: t.f() as f32,
                        y: t.f() as f32,
                        z: t.f() as f32,
                        heading: t.f() as f32,
                        pause: t.i() as i32,
                        centerpoint: t.i() as i8,
                    })
                    .collect();
                let mut r = script(&mut t);
                movement::assign_waypoints_los(
                    &mut n,
                    grid_id,
                    start_wp,
                    &grids,
                    &entries,
                    &oracle_los,
                    &mut r,
                );
                check_npc(&n, &r, &mut o, line);
            }
            "S2T" => {
                let (respawn, variance, timeleft, dt) =
                    (t.i() as u32, t.i() as u32, t.i() as u32, t.i() as u32);
                let mut r = script(&mut t);
                let s = crate::spawn2::Spawn2::new(
                    1, 2, [0.0; 4], respawn, variance, timeleft, 0, false, 0, 0, true, 0, &mut r,
                );
                let reset = s.reset_timer(&mut r);
                let desp = s.despawn_timer(dt, &mut r);
                let got = (
                    s.timer.enabled() as i64,
                    s.timer.duration() as i64,
                    reset as i64,
                    desp as i64,
                );
                assert_eq!(got, (o.i(), o.i(), o.i(), o.i()), "{line}");
                let calls: Vec<(f64, f64, f64)> =
                    (0..o.i()).map(|_| (o.f(), o.f(), o.f())).collect();
                let got: Vec<(f64, f64, f64)> = r.calls.iter().map(|c| (c.1, c.2, c.3)).collect();
                assert_eq!(got, calls, "{line}");
            }
            "MNU" => {
                let _base = t.s();
                let names: Vec<String> = (0..t.i()).map(|_| t.s().to_string()).collect();
                let raw = t.s().to_string();
                let name = crate::npc::remove_numbers(raw.as_bytes());
                let u = crate::npc::make_name_unique(&name, names.iter().map(|s| s.as_bytes()));
                assert_eq!(String::from_utf8_lossy(&u), o.s(), "{line}");
            }
            "EQT" => {
                let tod = |t: &mut Toks| TimeOfDay_Struct {
                    hour: t.i() as u8,
                    minute: t.i() as u8,
                    day: t.i() as u8,
                    month: t.i() as u8,
                    year: t.i() as u32,
                };
                let mut a = tod(&mut t);
                let b = tod(&mut t);
                let m = t.i() as u32;
                assert_eq!(
                    crate::eqtime::is_time_before(&a, &b) as i64,
                    o.i(),
                    "{line}"
                );
                crate::eqtime::add_minutes(m, &mut a);
                let y = a.year;
                assert_eq!(
                    (
                        a.hour as i64,
                        a.minute as i64,
                        a.day as i64,
                        a.month as i64,
                        y as i64
                    ),
                    (o.i(), o.i(), o.i(), o.i(), o.i()),
                    "{line}"
                );
            }
            k => panic!("{k}"),
        }
    }
    let total: usize = counts.values().sum();
    assert_eq!(total, 9900 - 109 - 137, "{counts:?}");
}
