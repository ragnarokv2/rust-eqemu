//! Behaviour checks on the hand-built files (expected values worked out from the C++ source;
//! the real-data comparison against the C++ is tests/oracle.rs).

mod common;

use common::*;
use eq_map::map::check_los_fn;
use eq_map::pathfinder::{
    self, Pathfinder, PathfinderNavmesh, PathfinderNull, PathfinderOptions, PathfinderWaypoint,
};
use eq_map::water::{RegionType, WaterMap};
use eq_map::{BEST_Z_INVALID, Map, Vec3};

#[test]
fn map_v1_z_and_los() {
    let m = Map::from_bytes(&map_v1()).unwrap();
    assert_eq!(m.version(), 1);
    // FindBestZ adds the height-adjust rule (1) to start.z and the caller sees it
    let mut s = Vec3::new(10.0, 10.0, 5.0);
    let mut hit = Vec3::ZERO;
    assert_eq!(m.find_best_z(&mut s, Some(&mut hit)), 0.0);
    assert_eq!(s.z, 6.0);
    assert_eq!(hit, Vec3::new(10.0, 10.0, 0.0));
    // nothing below or above outside the floor
    let mut s = Vec3::new(-10.0, 10.0, 5.0);
    assert_eq!(m.find_best_z(&mut s, None), BEST_Z_INVALID);
    // the wall at x = 50 blocks sight, not over it
    assert!(!m.check_los(Vec3::new(10.0, 50.0, 5.0), Vec3::new(90.0, 50.0, 5.0)));
    assert!(m.check_los(Vec3::new(10.0, 50.0, 30.0), Vec3::new(90.0, 50.0, 30.0)));
    // CheckLosFN: eyes at z + size/2*0.9 (6 when size 0), target at z + size/2*0.5
    assert!(check_los_fn(
        &m,
        Vec3::new(10.0, 50.0, 18.0),
        0.0,
        Vec3::new(90.0, 50.0, 18.0),
        0.0
    ));
    assert!(!check_los_fn(
        &m,
        Vec3::new(10.0, 50.0, 10.0),
        0.0,
        Vec3::new(90.0, 50.0, 10.0),
        0.0
    ));
    // underworld hides the floor from FindBestZ and FindGround
    let mut m = m;
    m.limits.underworld = 1.0;
    let mut s = Vec3::new(10.0, 10.0, 5.0);
    assert_eq!(m.find_best_z(&mut s, None), BEST_Z_INVALID);
    assert_eq!(
        m.find_ground(&Vec3::new(10.0, 10.0, 5.0), None),
        BEST_Z_INVALID
    );
}

#[test]
fn no_z_leaps_terminates_on_stuck_steps() {
    let m = Map::from_bytes(&map_v1()).unwrap();
    // at |x| > 32768 a 0.001 step cannot change x: the C++ loops forever
    let a = Vec3::new(40000.0, 0.0, 5.0);
    let b = Vec3::new(40000.01, 1000.0, 5.0);
    assert!(!m.line_intersects_zone_no_z_leaps(a, b, 1.0, None));
    // stepping off the floor edge (ground -99999 -> 0) is not a leap, a wall hit is a hit
    assert!(m.line_intersects_zone_no_z_leaps(
        Vec3::new(10.0, 50.0, 5.0),
        Vec3::new(90.0, 50.0, 5.0),
        5.0,
        None
    ));
}

#[test]
fn map_v2_builds_all_parts() {
    let m = Map::from_bytes(&map_v2()).unwrap();
    assert_eq!(m.version(), 2);
    // floor triangle + 1 placeable poly + 1 group poly + flat tile (2) + terrain (3 quads * 2)
    assert_eq!(m.mesh().triangle_count(), 1 + 1 + 1 + 2 + 6);
    let mut s = Vec3::new(-90.0, -90.0, 0.0);
    assert_eq!(m.find_best_z(&mut s, None), -10.0); // the flat tile (-100..-84) at z -10
}

#[test]
fn water_maps() {
    let w = WaterMap::from_bytes(&water_v1()).unwrap();
    // the lookup swaps x and y: the BSP splits on world y
    assert_eq!(
        w.return_region_type(&Vec3::new(0.0, 60.0, 0.0)),
        RegionType::WATER
    );
    assert_eq!(
        w.return_region_type(&Vec3::new(60.0, 0.0, 0.0)),
        RegionType::NORMAL
    );
    assert!(w.in_liquid(&Vec3::new(0.0, 60.0, 0.0)));
    let w = WaterMap::from_bytes(&water_v2()).unwrap();
    assert_eq!(
        w.return_region_type(&Vec3::new(20.0, 10.0, 0.0)),
        RegionType::LAVA
    );
    assert!(w.in_lava(&Vec3::new(20.0, 10.0, 0.0)));
    assert!(w.in_water(&Vec3::new(-30.0, -30.0, 0.0)));
    assert_eq!(
        w.return_region_type(&Vec3::new(0.0, 0.0, 0.0)),
        RegionType::NORMAL
    );
    // a BSP child outside the tree reads out of bounds in the C++; here it is NORMAL
    let mut bad = water_v1();
    bad[14 + 4 + 28..14 + 4 + 32].copy_from_slice(&99i32.to_le_bytes());
    let w = WaterMap::from_bytes(&bad).unwrap();
    assert_eq!(
        w.return_region_type(&Vec3::new(0.0, 60.0, 0.0)),
        RegionType::NORMAL
    );
}

#[test]
fn navmesh_paths_cross_tiles() {
    let nav = pathfinder::navmesh_from_bytes(&navmesh()).unwrap();
    let mut pf = PathfinderNavmesh::from_mesh(Some(nav));
    // zone coords are (x, y, z) with nav (x, z, y): from tile 0 to tile 1
    let (a, b) = (Vec3::new(5.0, 5.0, 0.0), Vec3::new(35.0, 15.0, 0.0));
    let (mut partial, mut stuck) = (false, false);
    let route = pf.find_route(
        &a,
        &b,
        &mut partial,
        &mut stuck,
        pathfinder::PATHING_NOT_DISABLED,
    );
    assert!(!partial && !stuck);
    assert_eq!(route.first().unwrap().pos, a);
    assert_eq!(route.last().unwrap().pos, b);
    let path = pf.find_path(
        &a,
        &b,
        &mut partial,
        &mut stuck,
        &PathfinderOptions::default(),
    );
    // smoothed every <= 10 units, at height + offset 3.25
    assert!(path.len() >= 3);
    assert!(path.iter().all(|n| n.pos.z == 3.25));
    assert_eq!(path.last().unwrap().pos, Vec3::new(35.0, 15.0, 3.25));
    // excluding all flags: no start poly, empty path
    assert!(
        pf.find_route(&a, &b, &mut partial, &mut stuck, 0)
            .is_empty()
    );
    // off the mesh entirely
    assert!(
        pf.find_route(
            &Vec3::new(500.0, 500.0, 0.0),
            &b,
            &mut partial,
            &mut stuck,
            65535
        )
        .is_empty()
    );
    let mut r = 0.25f32;
    let p = pf.get_random_location(&a, 65535, &mut || {
        r = (r + 0.37) % 1.0;
        r
    });
    assert!(p != Vec3::ZERO && p.x >= 0.0 && p.x <= 40.0 && p.y >= 0.0 && p.y <= 20.0);
    assert_eq!(
        pf.get_random_location(&Vec3::new(0.0, 0.0, 5.0), 65535, &mut || 0.5),
        Vec3::ZERO
    );
}

#[test]
fn null_and_missing_navmesh() {
    let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0));
    let (mut partial, mut stuck) = (true, true);
    let p = PathfinderNull.find_route(&a, &b, &mut partial, &mut stuck, 0);
    assert_eq!(p.iter().map(|n| n.pos).collect::<Vec<_>>(), vec![a, b]);
    assert!(!partial && !stuck);
    // no nav file -> null pathfinder; a nav file that fails to load -> navmesh with no mesh
    let mut pf = pathfinder::load(std::path::Path::new("does-not-exist"), "nozone");
    assert_eq!(pf.find_route(&a, &b, &mut partial, &mut stuck, 0).len(), 2);
    let mut broken = PathfinderNavmesh::from_mesh(None);
    assert!(
        broken
            .find_route(&a, &b, &mut partial, &mut stuck, 0)
            .is_empty()
    );
}

#[test]
fn waypoint_route() {
    let mut pf = PathfinderWaypoint::from_bytes(&path_v3()).unwrap();
    let (mut partial, mut stuck) = (false, false);
    let start = Vec3::new(1.0, 1.0, 0.0);
    let end = Vec3::new(39.0, 1.0, 0.0);
    let route = pf.find_route(&start, &end, &mut partial, &mut stuck, 0);
    // 0-1-2-3-4 costs 40, the 0->3 shortcut costs 60: start, nodes 0..4, end
    let xs: Vec<f32> = route.iter().map(|n| n.pos.x).collect();
    assert_eq!(xs, vec![1.0, 0.0, 10.0, 20.0, 30.0, 40.0, 39.0]);
    // same nearest node: just start and end
    assert_eq!(
        pf.find_route(
            &start,
            &Vec3::new(2.0, 0.0, 0.0),
            &mut partial,
            &mut stuck,
            0
        )
        .len(),
        2
    );
}
