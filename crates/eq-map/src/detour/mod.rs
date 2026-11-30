//! Port of the recastnavigation Detour runtime upstream EQEmu links (recastnavigation 1.6.0, from vcpkg;
//! 32-bit poly refs, no DT_VIRTUAL_QUERYFILTER): dtNavMesh (tile loading and linking),
//! dtNavMeshQuery (findNearestPoly, findPath, findStraightPath, closestPointOnPoly,
//! findRandomPointAroundCircle, getPolyHeight), dtNodePool/dtNodeQueue and DetourCommon.
//! Only what the zone pathfinder calls is ported (no raycast, sliced pathfinding, tile removal,
//! tile state or the Recast builder). Detour is zlib-licensed (Copyright (c) 2009-2010 Mikko
//! Mononen); this port is distributed with the rest of the crate under GPL-3.0-or-later.

mod common;
mod navmesh;
mod node;
mod query;

pub use navmesh::{MeshHeader, NavMesh, NavMeshParams, OffMeshConnection, Poly, PolyDetail, Tile};
pub use query::{NavMeshQuery, QueryFilter};

pub type PolyRef = u32;
pub type Status = u32;

pub const DT_FAILURE: Status = 1 << 31;
pub const DT_SUCCESS: Status = 1 << 30;
pub const DT_IN_PROGRESS: Status = 1 << 29;
pub const DT_WRONG_MAGIC: Status = 1 << 0;
pub const DT_WRONG_VERSION: Status = 1 << 1;
pub const DT_OUT_OF_MEMORY: Status = 1 << 2;
pub const DT_INVALID_PARAM: Status = 1 << 3;
pub const DT_BUFFER_TOO_SMALL: Status = 1 << 4;
pub const DT_OUT_OF_NODES: Status = 1 << 5;
pub const DT_PARTIAL_RESULT: Status = 1 << 6;
pub const DT_ALREADY_OCCUPIED: Status = 1 << 7;

pub fn status_succeed(s: Status) -> bool {
    s & DT_SUCCESS != 0
}
pub fn status_failed(s: Status) -> bool {
    s & DT_FAILURE != 0
}

pub const DT_VERTS_PER_POLYGON: usize = 6;
pub const DT_NAVMESH_MAGIC: i32 =
    (b'D' as i32) << 24 | (b'N' as i32) << 16 | (b'A' as i32) << 8 | b'V' as i32;
pub const DT_NAVMESH_VERSION: i32 = 7;
pub const DT_EXT_LINK: u16 = 0x8000;
pub const DT_NULL_LINK: u32 = 0xffff_ffff;
pub const DT_OFFMESH_CON_BIDIR: u8 = 1;
pub const DT_MAX_AREAS: usize = 64;
pub const DT_TILE_FREE_DATA: i32 = 1;

pub const DT_STRAIGHTPATH_START: u8 = 0x01;
pub const DT_STRAIGHTPATH_END: u8 = 0x02;
pub const DT_STRAIGHTPATH_OFFMESH_CONNECTION: u8 = 0x04;
pub const DT_STRAIGHTPATH_AREA_CROSSINGS: i32 = 0x01;
pub const DT_STRAIGHTPATH_ALL_CROSSINGS: i32 = 0x02;

pub const DT_POLYTYPE_GROUND: u8 = 0;
pub const DT_POLYTYPE_OFFMESH_CONNECTION: u8 = 1;

/// MSVC x64 float -> int conversion (cvttss2si): out of range or NaN gives INT_MIN.
pub(crate) fn f2i(f: f32) -> i32 {
    if f >= -2147483648.0 && f < 2147483648.0 {
        f as i32
    } else {
        i32::MIN
    }
}

pub(crate) fn next_pow2(mut v: u32) -> u32 {
    v = v.wrapping_sub(1);
    v |= v >> 1;
    v |= v >> 2;
    v |= v >> 4;
    v |= v >> 8;
    v |= v >> 16;
    v.wrapping_add(1)
}

pub(crate) fn ilog2(mut v: u32) -> u32 {
    let mut r = ((v > 0xffff) as u32) << 4;
    v >>= r;
    let mut shift = ((v > 0xff) as u32) << 3;
    v >>= shift;
    r |= shift;
    shift = ((v > 0xf) as u32) << 2;
    v >>= shift;
    r |= shift;
    shift = ((v > 0x3) as u32) << 1;
    v >>= shift;
    r |= shift;
    r | (v >> 1)
}

/// dtClosestHeightPointTriangle on a detail triangle.
pub(crate) fn closest_height(p: &[f32; 3], v: &[[f32; 3]; 3]) -> Option<f32> {
    common::closest_height_point_triangle(p, &v[0], &v[1], &v[2])
}
