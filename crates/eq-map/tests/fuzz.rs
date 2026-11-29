//! Corrupt and truncated map / water / navmesh / path files must give Err (or a usable object),
//! never a panic, and queries on whatever loads must not panic either.
//! Inputs: the hand-built files in common/, plus real files from EQEMU_SERVER_DIR/maps if set.

mod common;

use common::*;
use eq_map::pathfinder::{
    Pathfinder, PathfinderNavmesh, PathfinderOptions, PathfinderWaypoint, navmesh_from_bytes,
};
use eq_map::water::WaterMap;
use eq_map::{Map, Vec3};
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn f(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * (self.next() % 10000) as f32 / 10000.0
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Map,
    Water,
    Nav,
    Path,
}

fn exercise(kind: Kind, data: &[u8], rng: &mut Rng) {
    match kind {
        Kind::Map => {
            if let Ok(m) = Map::from_bytes(data) {
                for _ in 0..4 {
                    let mut p =
                        Vec3::new(rng.f(-500., 500.), rng.f(-500., 500.), rng.f(-100., 100.));
                    m.find_best_z(&mut p, None);
                    m.find_closest_z(&p, None);
                    let q = Vec3::new(rng.f(-500., 500.), rng.f(-500., 500.), rng.f(-100., 100.));
                    m.check_los(p, q);
                    let (mut n, mut d) = (Vec3::ZERO, 0.0);
                    m.do_collision_check(p, q, &mut n, &mut d);
                    m.line_intersects_zone_no_z_leaps(p, q, 50.0, None);
                }
            }
        }
        Kind::Water => {
            if let Ok(w) = WaterMap::from_bytes(data) {
                for _ in 0..8 {
                    let p = Vec3::new(rng.f(-100., 100.), rng.f(-100., 100.), rng.f(-50., 50.));
                    w.return_region_type(&p);
                    w.in_liquid(&p);
                }
            }
        }
        Kind::Nav => {
            if let Ok(nav) = navmesh_from_bytes(data) {
                let p = nav.params();
                let (ox, oz, w, h) = (
                    p.orig[0],
                    p.orig[2],
                    p.tile_width.abs().min(1e4),
                    p.tile_height.abs().min(1e4),
                );
                let mut pf = PathfinderNavmesh::from_mesh(Some(nav));
                for _ in 0..3 {
                    let a = Vec3::new(rng.f(ox, ox + 2. * w), rng.f(oz, oz + h), 0.0);
                    let b = Vec3::new(rng.f(ox, ox + 2. * w), rng.f(oz, oz + h), 0.0);
                    let (mut partial, mut stuck) = (false, false);
                    pf.find_route(&a, &b, &mut partial, &mut stuck, 65535);
                    pf.find_path(
                        &a,
                        &b,
                        &mut partial,
                        &mut stuck,
                        &PathfinderOptions::default(),
                    );
                    let mut s = 1u64;
                    pf.get_random_location(&a, 65535, &mut || {
                        s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
                        (s >> 40) as f32 / (1u64 << 24) as f32
                    });
                }
            }
        }
        Kind::Path => {
            if let Ok(mut pf) = PathfinderWaypoint::from_bytes(data) {
                let (mut partial, mut stuck) = (false, false);
                pf.find_route(
                    &Vec3::new(0., 0., 0.),
                    &Vec3::new(40., 0., 0.),
                    &mut partial,
                    &mut stuck,
                    0,
                );
            }
        }
    }
}

fn fuzz(name: &str, kind: Kind, base: &[u8], rounds: usize) {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ base.len() as u64);
    let mut cases: Vec<Vec<u8>> = Vec::new();
    // truncations
    if base.len() <= 4096 {
        cases.extend((0..base.len()).map(|n| base[..n].to_vec()));
    } else {
        cases.extend((0..200).map(|_| base[..rng.below(base.len())].to_vec()));
    }
    // byte flips and overwrites
    for _ in 0..rounds {
        let mut d = base.to_vec();
        for _ in 0..1 + rng.below(4) {
            let i = rng.below(d.len());
            d[i] = if rng.below(3) == 0 {
                0xff
            } else {
                d[i] ^ (1 << rng.below(8))
            };
        }
        cases.push(d);
    }
    for (i, d) in cases.iter().enumerate() {
        let r = catch_unwind(AssertUnwindSafe(|| {
            exercise(kind, d, &mut Rng(i as u64 + 1))
        }));
        assert!(r.is_ok(), "{name}: case {i} ({} bytes) panicked", d.len());
    }
}

/// Mutates the zlib payload of a V2 map / navmesh and recompresses it, so the parser (not
/// zlib) sees the corruption.
fn fuzz_payload(name: &str, kind: Kind, prefix: &[u8], payload: &[u8], rounds: usize) {
    let mut rng = Rng(0x1234_5678 ^ payload.len() as u64);
    for i in 0..rounds {
        let mut p = payload.to_vec();
        match rng.below(3) {
            0 => p.truncate(rng.below(p.len())),
            _ => {
                for _ in 0..1 + rng.below(4) {
                    let k = rng.below(p.len());
                    p[k] = if rng.below(3) == 0 {
                        0xff
                    } else {
                        p[k] ^ (1 << rng.below(8))
                    };
                }
            }
        }
        let file = wrap_compressed(prefix, &p);
        let r = catch_unwind(AssertUnwindSafe(|| {
            exercise(kind, &file, &mut Rng(i as u64 + 7))
        }));
        assert!(r.is_ok(), "{name}: payload case {i} panicked");
    }
}

fn nav_payload(file: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&file[21..])
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[test]
fn synthetic_files_load() {
    assert!(Map::from_bytes(&map_v1()).is_ok());
    assert!(Map::from_bytes(&map_v2()).is_ok());
    assert!(WaterMap::from_bytes(&water_v1()).is_ok());
    assert!(WaterMap::from_bytes(&water_v2()).is_ok());
    let nav = navmesh_from_bytes(&navmesh()).unwrap();
    assert!(nav.tile(0).is_some() && nav.tile(1).is_some());
    assert!(PathfinderWaypoint::from_bytes(&path_v3()).is_ok());
}

#[test]
fn fuzz_synthetic() {
    fuzz("map v1", Kind::Map, &map_v1(), 2000);
    fuzz("map v2", Kind::Map, &map_v2(), 2000);
    fuzz_payload(
        "map v2",
        Kind::Map,
        &0x0200_0000u32.to_le_bytes(),
        &map_v2_payload(),
        3000,
    );
    fuzz("water v1", Kind::Water, &water_v1(), 2000);
    fuzz("water v2", Kind::Water, &water_v2(), 2000);
    fuzz("navmesh", Kind::Nav, &navmesh(), 1000);
    let mut h = b"EQNAVMESH".to_vec();
    h.extend_from_slice(&2u32.to_le_bytes());
    fuzz_payload("navmesh", Kind::Nav, &h, &nav_payload(&navmesh()), 4000);
    fuzz("path v3", Kind::Path, &path_v3(), 2000);
}

#[test]
fn fuzz_real_files() {
    let Some(server) = std::env::var_os("EQEMU_SERVER_DIR") else {
        eprintln!("skipped: set EQEMU_SERVER_DIR to fuzz real map files");
        return;
    };
    let maps = std::path::PathBuf::from(server).join("maps");
    let read = |p: &str| std::fs::read(maps.join(p)).ok();
    for (p, kind) in [
        ("base/frogequip.map", Kind::Map),
        ("base/kedge.map", Kind::Map),
        ("water/kedge.wtr", Kind::Water),
        ("water/arena.wtr", Kind::Water),
        ("nav/befallen.nav", Kind::Nav),
    ] {
        let Some(data) = read(p) else {
            eprintln!("skipped {p}: not found");
            continue;
        };
        fuzz(p, kind, &data, 150);
        match kind {
            Kind::Map if data[3] == 2 => {
                let mut payload = Vec::new();
                flate2::read::ZlibDecoder::new(&data[12..])
                    .read_to_end(&mut payload)
                    .unwrap();
                fuzz_payload(p, kind, &data[..4], &payload, 150);
            }
            Kind::Nav => fuzz_payload(p, kind, &data[..13], &nav_payload(&data), 150),
            _ => {}
        }
    }
}
