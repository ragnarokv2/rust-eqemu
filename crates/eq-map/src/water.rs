//! Port of zone/water_map.cpp, water_map_v1.cpp (BSP tree), water_map_v2.cpp (oriented boxes)
//! and oriented_bounding_box.cpp (with glm's mat4 arithmetic order).

use crate::vec::Vec3;
use crate::{Error, Reader};
use std::path::Path;

/// WaterRegionType. A V1 BSP leaf can hold any int32, so this is not a closed enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionType(pub i32);

impl RegionType {
    pub const UNSUPPORTED: RegionType = RegionType(-2);
    pub const UNTAGGED: RegionType = RegionType(-1);
    pub const NORMAL: RegionType = RegionType(0);
    pub const WATER: RegionType = RegionType(1);
    pub const LAVA: RegionType = RegionType(2);
    pub const ZONE_LINE: RegionType = RegionType(3);
    pub const PVP: RegionType = RegionType(4);
    pub const SLIME: RegionType = RegionType(5);
    pub const ICE: RegionType = RegionType(6);
    pub const VWATER: RegionType = RegionType(7);
}

#[derive(Clone, Copy)]
pub struct BspNode {
    normal: [f32; 3],
    split_distance: f32,
    special: i32,
    left: i32,
    right: i32,
}

pub enum WaterMap {
    V1(Vec<BspNode>),
    V2(Vec<(RegionType, OrientedBoundingBox)>),
}

impl WaterMap {
    /// WaterMap::LoadWaterMapfile: `<maps>/water/<zone lowercased>.wtr`.
    pub fn load_water_map_file(maps_dir: &Path, zone: &str) -> Result<WaterMap, Error> {
        WaterMap::from_bytes(&std::fs::read(
            maps_dir
                .join("water")
                .join(format!("{}.wtr", zone.to_ascii_lowercase())),
        )?)
    }

    pub fn from_bytes(data: &[u8]) -> Result<WaterMap, Error> {
        let mut r = Reader::new(data);
        if r.bytes(10)? != b"EQEMUWATER" {
            return Err(Error::Format("bad water map magic"));
        }
        match r.u32()? {
            1 => {
                let n = r.u32()?;
                if n as u64 * 36 > r.remaining() as u64 {
                    return Err(Error::Truncated);
                }
                let mut nodes = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let _node_number = r.i32()?;
                    let normal = [r.f32()?, r.f32()?, r.f32()?];
                    let split_distance = r.f32()?;
                    let _region = r.i32()?;
                    let special = r.i32()?;
                    let left = r.i32()?;
                    let right = r.i32()?;
                    nodes.push(BspNode {
                        normal,
                        split_distance,
                        special,
                        left,
                        right,
                    });
                }
                Ok(WaterMap::V1(nodes))
            }
            2 => {
                let n = r.u32()?;
                let mut regions = Vec::with_capacity(r.capped(n, 52));
                for _ in 0..n {
                    let t = r.u32()? as i32;
                    let mut v = [0f32; 12];
                    for f in v.iter_mut() {
                        *f = r.f32()?;
                    }
                    let obb = OrientedBoundingBox::new(
                        Vec3::new(v[0], v[1], v[2]),
                        Vec3::new(v[3], v[4], v[5]),
                        Vec3::new(v[6], v[7], v[8]),
                        Vec3::new(v[9], v[10], v[11]),
                    );
                    regions.push((RegionType(t), obb));
                }
                Ok(WaterMap::V2(regions))
            }
            _ => Err(Error::Format("unsupported water map version")),
        }
    }

    pub fn version(&self) -> u32 {
        match self {
            WaterMap::V1(_) => 1,
            WaterMap::V2(_) => 2,
        }
    }

    /// ReturnRegionType. Both versions look the point up with x and y swapped.
    pub fn return_region_type(&self, loc: &Vec3) -> RegionType {
        let p = Vec3::new(loc.y, loc.x, loc.z);
        match self {
            WaterMap::V1(nodes) => bsp_region_type(nodes, &p),
            WaterMap::V2(regions) => regions
                .iter()
                .find(|(_, b)| b.contains_point(&p))
                .map(|(t, _)| *t)
                .unwrap_or(RegionType::NORMAL),
        }
    }

    pub fn in_water(&self, loc: &Vec3) -> bool {
        self.return_region_type(loc) == RegionType::WATER
    }
    pub fn in_vwater(&self, loc: &Vec3) -> bool {
        self.return_region_type(loc) == RegionType::VWATER
    }
    pub fn in_lava(&self, loc: &Vec3) -> bool {
        self.return_region_type(loc) == RegionType::LAVA
    }
    /// V1: water or lava. V2: water, vwater or lava (the two C++ classes differ).
    pub fn in_liquid(&self, loc: &Vec3) -> bool {
        let rt = self.return_region_type(loc);
        match self {
            WaterMap::V1(_) => rt == RegionType::WATER || rt == RegionType::LAVA,
            WaterMap::V2(_) => {
                rt == RegionType::WATER || rt == RegionType::VWATER || rt == RegionType::LAVA
            }
        }
    }
    pub fn in_pvp(&self, loc: &Vec3) -> bool {
        self.return_region_type(loc) == RegionType::PVP
    }
    pub fn in_zone_line(&self, loc: &Vec3) -> bool {
        self.return_region_type(loc) == RegionType::ZONE_LINE
    }
}

/// WaterMapV1::BSPReturnRegionType from node 1. Fixed vs C++: a child index outside the tree,
/// an empty tree or a cycle (out-of-bounds read / endless recursion in the C++) gives NORMAL.
fn bsp_region_type(nodes: &[BspNode], p: &Vec3) -> RegionType {
    let mut n: i32 = 1;
    for _ in 0..nodes.len() {
        let Some(node) = (n as usize).checked_sub(1).and_then(|i| nodes.get(i)) else {
            break;
        };
        if node.left == 0 && node.right == 0 {
            return RegionType(node.special);
        }
        let d = p.x * node.normal[0]
            + p.y * node.normal[1]
            + p.z * node.normal[2]
            + node.split_distance;
        if d == 0.0 {
            return RegionType::NORMAL;
        }
        let next = if d > 0.0 { node.left } else { node.right };
        if next == 0 {
            return RegionType::NORMAL;
        }
        n = next;
    }
    RegionType::NORMAL
}

/// glm::mat4: four columns, `m[col][row]`.
type Mat4 = [[f32; 4]; 4];

const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn col_mul_add(a: [f32; 4], s: f32, acc: [f32; 4]) -> [f32; 4] {
    [
        acc[0] + a[0] * s,
        acc[1] + a[1] * s,
        acc[2] + a[2] * s,
        acc[3] + a[3] * s,
    ]
}

/// glm mat4 * mat4: `A0*B[0] + A1*B[1] + A2*B[2] + A3*B[3]`, left to right.
fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut r = [[0.0; 4]; 4];
    for c in 0..4 {
        let first = [
            a[0][0] * b[c][0],
            a[0][1] * b[c][0],
            a[0][2] * b[c][0],
            a[0][3] * b[c][0],
        ];
        r[c] = col_mul_add(
            a[3],
            b[c][3],
            col_mul_add(a[2], b[c][2], col_mul_add(a[1], b[c][1], first)),
        );
    }
    r
}

/// glm mat4 * vec4: `(m0*v0 + m1*v1) + (m2*v2 + m3*v3)`.
fn mat_mul_vec(m: &Mat4, v: [f32; 4]) -> [f32; 4] {
    let mut r = [0.0; 4];
    for i in 0..4 {
        r[i] = (m[0][i] * v[0] + m[1][i] * v[1]) + (m[2][i] * v[2] + m[3][i] * v[3]);
    }
    r
}

/// glm::inverse (detail::compute_inverse<4, 4>), same expression order.
fn inverse(m: &Mat4) -> Mat4 {
    let c00 = m[2][2] * m[3][3] - m[3][2] * m[2][3];
    let c02 = m[1][2] * m[3][3] - m[3][2] * m[1][3];
    let c03 = m[1][2] * m[2][3] - m[2][2] * m[1][3];
    let c04 = m[2][1] * m[3][3] - m[3][1] * m[2][3];
    let c06 = m[1][1] * m[3][3] - m[3][1] * m[1][3];
    let c07 = m[1][1] * m[2][3] - m[2][1] * m[1][3];
    let c08 = m[2][1] * m[3][2] - m[3][1] * m[2][2];
    let c10 = m[1][1] * m[3][2] - m[3][1] * m[1][2];
    let c11 = m[1][1] * m[2][2] - m[2][1] * m[1][2];
    let c12 = m[2][0] * m[3][3] - m[3][0] * m[2][3];
    let c14 = m[1][0] * m[3][3] - m[3][0] * m[1][3];
    let c15 = m[1][0] * m[2][3] - m[2][0] * m[1][3];
    let c16 = m[2][0] * m[3][2] - m[3][0] * m[2][2];
    let c18 = m[1][0] * m[3][2] - m[3][0] * m[1][2];
    let c19 = m[1][0] * m[2][2] - m[2][0] * m[1][2];
    let c20 = m[2][0] * m[3][1] - m[3][0] * m[2][1];
    let c22 = m[1][0] * m[3][1] - m[3][0] * m[1][1];
    let c23 = m[1][0] * m[2][1] - m[2][0] * m[1][1];
    let fac0 = [c00, c00, c02, c03];
    let fac1 = [c04, c04, c06, c07];
    let fac2 = [c08, c08, c10, c11];
    let fac3 = [c12, c12, c14, c15];
    let fac4 = [c16, c16, c18, c19];
    let fac5 = [c20, c20, c22, c23];
    let vec0 = [m[1][0], m[0][0], m[0][0], m[0][0]];
    let vec1 = [m[1][1], m[0][1], m[0][1], m[0][1]];
    let vec2 = [m[1][2], m[0][2], m[0][2], m[0][2]];
    let vec3 = [m[1][3], m[0][3], m[0][3], m[0][3]];
    // Inv = (A * F - B * G) + C * H, component-wise
    let inv =
        |a: &[f32; 4], f: &[f32; 4], b: &[f32; 4], g: &[f32; 4], c: &[f32; 4], h: &[f32; 4]| {
            let mut r = [0.0f32; 4];
            for i in 0..4 {
                r[i] = (a[i] * f[i] - b[i] * g[i]) + c[i] * h[i];
            }
            r
        };
    let inv0 = inv(&vec1, &fac0, &vec2, &fac1, &vec3, &fac2);
    let inv1 = inv(&vec0, &fac0, &vec2, &fac3, &vec3, &fac4);
    let inv2 = inv(&vec0, &fac1, &vec1, &fac3, &vec3, &fac5);
    let inv3 = inv(&vec0, &fac2, &vec1, &fac4, &vec2, &fac5);
    let sign_a = [1.0f32, -1.0, 1.0, -1.0];
    let sign_b = [-1.0f32, 1.0, -1.0, 1.0];
    let mut r: Mat4 = [[0.0; 4]; 4];
    for i in 0..4 {
        r[0][i] = inv0[i] * sign_a[i];
        r[1][i] = inv1[i] * sign_b[i];
        r[2][i] = inv2[i] * sign_a[i];
        r[3][i] = inv3[i] * sign_b[i];
    }
    let row0 = [r[0][0], r[1][0], r[2][0], r[3][0]];
    let dot0 = [
        m[0][0] * row0[0],
        m[0][1] * row0[1],
        m[0][2] * row0[2],
        m[0][3] * row0[3],
    ];
    let dot1 = (dot0[0] + dot0[1]) + (dot0[2] + dot0[3]);
    let one_over_det = 1.0 / dot1;
    for col in r.iter_mut() {
        for v in col.iter_mut() {
            *v *= one_over_det;
        }
    }
    r
}

pub struct OrientedBoundingBox {
    min: [f32; 3],
    max: [f32; 3],
    inverted: Mat4,
}

impl OrientedBoundingBox {
    pub fn new(pos: Vec3, rot: Vec3, scale: Vec3, extents: Vec3) -> Self {
        let mut min = [-extents.x, -extents.y, -extents.z];
        let mut max = [extents.x, extents.y, extents.z];
        for i in 0..3 {
            if min[i] > max[i] {
                std::mem::swap(&mut min[i], &mut max[i]);
            }
        }
        const D2R: f32 = 3.14159;
        let (rx, ry, rz) = (
            rot.x * D2R / 180.0,
            rot.y * D2R / 180.0,
            rot.z * D2R / 180.0,
        );
        let mut rot_x = IDENTITY;
        rot_x[1][1] = rx.cos();
        rot_x[2][1] = -rx.sin();
        rot_x[1][2] = rx.sin();
        rot_x[2][2] = rx.cos();
        let mut rot_y = IDENTITY;
        rot_y[0][0] = ry.cos();
        rot_y[2][0] = ry.sin();
        rot_y[0][2] = -ry.sin();
        rot_y[2][2] = ry.cos();
        let mut rot_z = IDENTITY;
        rot_z[0][0] = rz.cos();
        rot_z[1][0] = -rz.sin();
        rot_z[0][1] = rz.sin();
        rot_z[1][1] = rz.cos();
        let mut t = mat_mul(&mat_mul(&rot_z, &rot_y), &rot_x);
        let mut s = IDENTITY;
        s[0][0] = scale.x;
        s[1][1] = scale.y;
        s[2][2] = scale.z;
        t = mat_mul(&s, &t);
        let mut tr = IDENTITY;
        tr[3][0] = pos.x;
        tr[3][1] = pos.y;
        tr[3][2] = pos.z;
        t = mat_mul(&tr, &t);
        OrientedBoundingBox {
            min,
            max,
            inverted: inverse(&t),
        }
    }

    pub fn contains_point(&self, p: &Vec3) -> bool {
        let b = mat_mul_vec(&self.inverted, [p.x, p.y, p.z, 1.0]);
        b[0] >= self.min[0]
            && b[0] <= self.max[0]
            && b[1] >= self.min[1]
            && b[1] <= self.max[1]
            && b[2] >= self.min[2]
            && b[2] <= self.max[2]
    }
}
