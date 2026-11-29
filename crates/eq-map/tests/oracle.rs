//! Replays the vectors written by oracle/oracle.cpp (a harness built from the public EQEmu
//! map / water / pathfinder sources and recastnavigation Detour, see oracle/build.sh) and
//! requires bit-identical answers.
//!
//! - position.txt needs no data and always runs.
//! - the zone files need the maps folder they were generated from: EQEMU_SERVER_DIR/maps
//!   (skipped with a message when it is not set).

#![allow(clippy::needless_range_loop)]

use eq_map::pathfinder::{Pathfinder, PathfinderNavmesh, PathfinderOptions};
use eq_map::position::*;
use eq_map::water::WaterMap;
use eq_map::{Map, Vec2, Vec3, Vec4};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors")
}

fn read_gz(p: &Path) -> String {
    let mut s = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(p).unwrap())
        .read_to_string(&mut s)
        .unwrap();
    s
}

fn f(t: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(t, 16).unwrap_or_else(|_| panic!("bad float token {t}")))
}

struct Toks<'a>(std::str::SplitWhitespace<'a>);
impl<'a> Toks<'a> {
    fn s(&mut self) -> &'a str {
        self.0.next().expect("token")
    }
    fn f(&mut self) -> f32 {
        f(self.s())
    }
    fn v(&mut self) -> Vec3 {
        Vec3::new(self.f(), self.f(), self.f())
    }
    fn v4(&mut self) -> Vec4 {
        Vec4::new(self.f(), self.f(), self.f(), self.f())
    }
    fn i(&mut self) -> i64 {
        self.s().parse().unwrap()
    }
}

fn bits(v: &Vec3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

const SENT: Vec3 = Vec3::new(1.5, -2.25, 3.125);

/// zone->random in the oracle shim: splitmix64 -> [0, 1).
struct ShimRandom(u64);
impl ShimRandom {
    fn real(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^= z >> 31;
        ((z >> 11) as f64 * (1.0 / 9007199254740992.0)) as f32
    }
}

fn fnv(mut h: u64, v: u32) -> u64 {
    for i in 0..4 {
        h ^= ((v >> (i * 8)) & 0xff) as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn path_matches(t: &mut Toks, p: &[eq_map::pathfinder::PathNode]) -> bool {
    let n = t.i() as usize;
    let mut ok = n == p.len();
    for i in 0..n {
        let tele = t.i() == 1;
        let v = t.v();
        if ok && (p[i].teleport != tele || bits(&p[i].pos) != bits(&v)) {
            ok = false;
        }
    }
    ok
}

#[derive(Default)]
struct Tally(BTreeMap<String, (usize, usize)>);
impl Tally {
    fn add(&mut self, kind: &str, ok: bool, line: &str) {
        let e = self.0.entry(kind.to_string()).or_default();
        e.0 += 1;
        if !ok {
            if e.1 < 3 {
                eprintln!("MISMATCH {line}");
            }
            e.1 += 1;
        }
    }
}

#[test]
fn oracle_zones() {
    let Some(server) = std::env::var_os("EQEMU_SERVER_DIR") else {
        eprintln!(
            "skipped: set EQEMU_SERVER_DIR (the maps folder the vectors came from is <dir>/maps)"
        );
        return;
    };
    let maps_root = PathBuf::from(server).join("maps");
    if !maps_root.join("base").is_dir() {
        eprintln!("skipped: {} has no base/ folder", maps_root.display());
        return;
    }
    let mut tally = Tally::default();
    let mut files: Vec<_> = std::fs::read_dir(vectors())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let mut zones = 0;
    for file in files {
        if file.file_name().unwrap() == "position.txt.gz" {
            continue;
        }
        zones += 1;
        replay_zone(&maps_root, &read_gz(&file), &mut tally);
    }
    let mut bad = 0;
    for (k, (n, b)) in &tally.0 {
        eprintln!("{k:6} {n:7} vectors, {b} mismatches");
        bad += b;
    }
    eprintln!("{zones} zones");
    assert!(zones >= 20, "expected the committed vectors");
    assert_eq!(bad, 0, "Rust differs from the C++ oracle");
}

fn replay_zone(maps_root: &Path, text: &str, tally: &mut Tally) {
    let mut map: Option<Map> = None;
    let mut water: Option<WaterMap> = None;
    let mut nav: Option<PathfinderNavmesh> = None;
    let mut random = ShimRandom(0);
    let mut dir = maps_root.to_path_buf();
    let mut name = String::new();
    for line in text.lines() {
        let (left, right) = line.split_once(" | ").unwrap_or((line, ""));
        let mut t = Toks(left.split_whitespace());
        let mut r = Toks(right.split_whitespace());
        let kind = t.s();
        match kind {
            "ZONE" => {
                name = t.s().to_string();
                let sub = t.s();
                let spec = if sub == "-" {
                    name.clone()
                } else {
                    format!("{name}@{sub}")
                };
                if sub != "-" {
                    dir = maps_root.join(sub);
                }
                let mut seed: u64 = 0x1234567;
                for c in spec.bytes() {
                    seed = seed.wrapping_mul(131).wrapping_add(c as u64);
                }
                random = ShimRandom(seed ^ 0x5555);
                let loaded = t.i() == 1;
                let hash = u64::from_str_radix(t.s(), 16).unwrap();
                let (vc, tc) = (t.i() as usize, t.i() as usize);
                let _bmin = t.v();
                let _bmax = t.v();
                let (underworld, max_z) = (t.f(), t.f());
                let m = Map::load(&dir.join("base").join(format!("{name}.map")));
                let ok = match &m {
                    Ok(m) => {
                        let mut h = 0xcbf29ce484222325u64;
                        for v in m.mesh().vertices() {
                            h = fnv(h, v.to_bits());
                        }
                        for &i in m.mesh().indices() {
                            h = fnv(h, i);
                        }
                        loaded
                            && h == hash
                            && m.mesh().vertex_count() == vc
                            && m.mesh().triangle_count() == tc
                    }
                    Err(_) => !loaded,
                };
                tally.add("MESH", ok, line);
                map = m.ok();
                if let Some(m) = map.as_mut() {
                    m.limits.underworld = underworld;
                    m.limits.max_z = max_z;
                }
            }
            "BZ" => {
                let m = map.as_ref().unwrap();
                let mut s = t.v();
                let mut res = SENT;
                let z = m.find_best_z(&mut s, Some(&mut res));
                let ok = z.to_bits() == r.f().to_bits()
                    && bits(&res) == bits(&r.v())
                    && s.z.to_bits() == r.f().to_bits();
                tally.add(kind, ok, line);
            }
            "CZ" | "CE" | "GR" => {
                let m = map.as_ref().unwrap();
                let s = t.v();
                let mut res = SENT;
                let z = match kind {
                    "CZ" => m.find_closest_z(&s, Some(&mut res)),
                    "CE" => m.find_ceiling(&s, Some(&mut res)),
                    _ => m.find_ground(&s, Some(&mut res)),
                };
                tally.add(
                    kind,
                    z.to_bits() == r.f().to_bits() && bits(&res) == bits(&r.v()),
                    line,
                );
            }
            "LOS" => {
                let m = map.as_ref().unwrap();
                let (a, b) = (t.v(), t.v());
                tally.add(kind, m.check_los(a, b) == (r.i() == 1), line);
            }
            "LI" => {
                let m = map.as_ref().unwrap();
                let (a, b) = (t.v(), t.v());
                let mut res = SENT;
                let hit = m.line_intersects_zone(a, b, 0.0, Some(&mut res));
                tally.add(
                    kind,
                    hit == (r.i() == 1) && bits(&res) == bits(&r.v()),
                    line,
                );
            }
            "CC" => {
                let m = map.as_ref().unwrap();
                let (a, b) = (t.v(), t.v());
                let mut n = SENT;
                let mut d = 7.75f32;
                let hit = m.do_collision_check(a, b, &mut n, &mut d);
                tally.add(
                    kind,
                    hit == (r.i() == 1)
                        && bits(&n) == bits(&r.v())
                        && d.to_bits() == r.f().to_bits(),
                    line,
                );
            }
            "NZ" => {
                let m = map.as_ref().unwrap();
                let (a, b, step) = (t.v(), t.v(), t.f());
                let mut res = SENT;
                let hit = m.line_intersects_zone_no_z_leaps(a, b, step, Some(&mut res));
                tally.add(
                    kind,
                    hit == (r.i() == 1) && bits(&res) == bits(&r.v()),
                    line,
                );
            }
            "WATER" => {
                let loaded = t.i() == 1;
                water = WaterMap::load_water_map_file(&dir, &name).ok();
                tally.add("WLOAD", water.is_some() == loaded, line);
            }
            "WT" => {
                let w = water.as_ref().unwrap();
                let p = t.v();
                let rt = w.return_region_type(&p).0 as i64;
                let mask = w.in_water(&p) as i64
                    | (w.in_vwater(&p) as i64) << 1
                    | (w.in_lava(&p) as i64) << 2
                    | (w.in_liquid(&p) as i64) << 3
                    | (w.in_pvp(&p) as i64) << 4
                    | (w.in_zone_line(&p) as i64) << 5;
                tally.add(kind, rt == r.i() && mask == r.i(), line);
            }
            "NAV" => {
                if t.i() == 1 {
                    let pf = PathfinderNavmesh::new(&dir.join("nav").join(format!("{name}.nav")));
                    tally.add("NLOAD", pf.mesh().is_some(), line);
                    nav = Some(pf);
                }
            }
            "RT" => {
                let pf = nav.as_mut().unwrap();
                let flags = t.i() as i32;
                let (a, b) = (t.v(), t.v());
                let (mut partial, mut stuck) = (false, false);
                let p = pf.find_route(&a, &b, &mut partial, &mut stuck, flags);
                let ok =
                    partial == (r.i() == 1) && stuck == (r.i() == 1) && path_matches(&mut r, &p);
                tally.add(kind, ok, line);
            }
            "FP" => {
                let pf = nav.as_mut().unwrap();
                let mut o = PathfinderOptions {
                    flags: t.i() as i32,
                    smooth_path: t.i() == 1,
                    ..Default::default()
                };
                o.step_size = t.f();
                o.offset = t.f();
                for c in o.flag_cost.iter_mut() {
                    *c = t.f();
                }
                let (a, b) = (t.v(), t.v());
                let (mut partial, mut stuck) = (false, false);
                let p = pf.find_path(&a, &b, &mut partial, &mut stuck, &o);
                let ok =
                    partial == (r.i() == 1) && stuck == (r.i() == 1) && path_matches(&mut r, &p);
                tally.add(kind, ok, line);
            }
            "RL" => {
                let pf = nav.as_mut().unwrap();
                let flags = t.i() as i32;
                let a = t.v();
                let got = pf.get_random_location(&a, flags, &mut || random.real());
                tally.add(kind, bits(&got) == bits(&r.v()), line);
            }
            _ => panic!("unknown vector line {line}"),
        }
    }
}

#[test]
fn oracle_position() {
    let text = read_gz(&vectors().join("position.txt.gz"));
    let mut tally = Tally::default();
    for line in text.lines() {
        let (left, right) = line.split_once(" | ").unwrap();
        let mut t = Toks(left.split_whitespace());
        assert_eq!(t.s(), "PO");
        let (a, b, c) = (t.v4(), t.v4(), t.v4());
        let (h1, h2, rad_f, ht, ze) = (t.f(), t.f(), t.f(), t.f(), t.f());
        let (off, rad, lim, area) = (t.i() as u32, t.i() as u32, t.i() as u32, t.i() as u32);
        let mut parts = right.splitn(15, ' ');
        let flags = parts.next().unwrap();
        let (a3, b3, c3) = (a.xyz(), b.xyz(), c.xyz());
        let (a2, b2, c2): (Vec2, Vec2, Vec2) = (a.xy(), b.xy(), c.xy());
        let got_flags: String = [
            is_within_axis_aligned_box(&a3, &b3, &c3),
            is_within_axis_aligned_box2(&a2, &b2, &c2),
            is_origin(&a3),
            is_origin4(&a),
            is_heading_equal(h1, h2),
            is_position_equal2(&a2, &b2),
            is_position_equal(&a3, &b3),
            is_position_equal4(&a, &b),
            is_position_equal_within_certain_z(&a3, &b3, ze),
            is_position_equal_within_certain_z4(&a, &b, ze),
            is_position_within_simple_cylinder(&a3, &b3, rad_f, ht),
            is_position_within_simple_cylinder4(&a, &b, rad_f, ht),
            is_within_circular_arc(&a, &b, off, rad, lim),
            is_within_square(&a, area, &b),
        ]
        .iter()
        .map(|&x| if x { '1' } else { '0' })
        .collect();
        tally.add("PFLAGS", got_flags == flags, line);
        let floats = [
            distance_squared2(&a2, &b2),
            distance2(&a2, &b2),
            distance_squared(&a3, &b3),
            distance(&a3, &b3),
            distance_no_z(&a3, &b3),
            distance_squared_no_z(&a3, &b3),
            distance_squared4(&a, &b),
            distance4(&a, &b),
            distance_no_z4(&a, &b),
            distance_squared_no_z4(&a, &b),
            get_reciprocal_heading4(&a),
            get_reciprocal_heading(h1),
            calculate_heading_angle_between_positions(a.x, a.y, b.x, b.y),
        ];
        let ok = floats
            .iter()
            .all(|x| x.to_bits() == f(parts.next().unwrap()).to_bits());
        tally.add("PFLOAT", ok, line);
        let s = format!("{} {} {}", to_string4(&a), to_string3(&a3), to_string2(&a2));
        tally.add("PSTR", parts.next().unwrap() == s, line);
    }
    let mut bad = 0;
    for (k, (n, b)) in &tally.0 {
        eprintln!("{k:6} {n:7} vectors, {b} mismatches");
        bad += b;
    }
    assert_eq!(bad, 0);
}
