//! Replays the vectors the C++ oracles in `oracle/` recorded from the upstream EQEmu sources
//! (oracle/build.sh). Every line is one call; the Rust result must be the same.

use crate::random::Scripted;
use crate::spawngroup::{LimitList, SpawnEntry, SpawnGroup, SpawnGroupList, add_rows};
use crate::structs::emu::TimeOfDay_Struct;

const SPAWNGROUP: &str = include_str!("../oracle/vectors/spawngroup.txt");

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
                for k in 0..4 {
                    assert_eq!(g.roambox[k] as f64, t.f(), "{r}");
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
