//! Small hand-built map, water, navmesh and path files for the tests that need no server.
#![allow(dead_code, clippy::needless_range_loop)]

use std::io::Write;

pub struct W(pub Vec<u8>);
impl W {
    pub fn new() -> Self {
        W(Vec::new())
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn fs(&mut self, v: &[f32]) -> &mut Self {
        for &x in v {
            self.f(x);
        }
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
}

pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// header + zlib payload, the layout of V2 maps (after the version) and navmeshes
pub fn wrap_compressed(prefix: &[u8], payload: &[u8]) -> Vec<u8> {
    let z = zlib(payload);
    let mut w = W::new();
    w.bytes(prefix)
        .u32(z.len() as u32)
        .u32(payload.len() as u32)
        .bytes(&z);
    w.0
}

/// V1 map: a 100x100 floor at z=0 (two triangles) and a wall at x=50 from z 0..20.
pub fn map_v1() -> Vec<u8> {
    let faces: [[f32; 9]; 4] = [
        [0., 0., 0., 100., 0., 0., 100., 100., 0.],
        [0., 0., 0., 100., 100., 0., 0., 100., 0.],
        [50., 0., 0., 50., 100., 0., 50., 100., 20.],
        [50., 0., 0., 50., 100., 20., 50., 0., 20.],
    ];
    let mut w = W::new();
    w.u32(0x0100_0000).u32(faces.len() as u32).u16(0).u32(0);
    for f in faces {
        w.fs(&f).fs(&[0., 0., 1., 0.]);
    }
    w.0
}

/// V2 map payload: one floor triangle, a model with a placeable and a group, a flat tile and a
/// 2x2 terrain tile.
pub fn map_v2_payload() -> Vec<u8> {
    let mut w = W::new();
    // vert, ind, nc_vert, nc_ind, model, plac, plac_group, tile counts, quads_per_tile, units
    w.u32(3)
        .u32(3)
        .u32(1)
        .u32(1)
        .u32(1)
        .u32(1)
        .u32(1)
        .u32(2)
        .u32(2)
        .f(8.0);
    w.fs(&[0., 0., -50., 200., 0., -50., 0., 200., -50.])
        .u32(0)
        .u32(1)
        .u32(2);
    w.fs(&[1., 2., 3.]).u32(0);
    w.bytes(b"BOX\0").u32(3).u32(2);
    w.fs(&[0., 0., 0., 10., 0., 0., 0., 10., 0.]);
    w.u32(0).u32(1).u32(2).u8(1).u32(0).u32(2).u32(1).u8(0);
    // placeable
    w.bytes(b"BOX\0")
        .fs(&[5., 6., 7., 0.1, 0.2, 0.3, 1., 2., 1.]);
    // group with one placeable
    w.fs(&[1., 2., 3., 10., 20., 30., 1., 1., 1., 4., 5., 6.])
        .u32(1);
    w.bytes(b"BOX\0")
        .fs(&[1., 1., 1., 15., 25., 35., 1., 1., 1.]);
    // flat tile
    w.u8(1).f(-100.).f(-100.).f(-10.);
    // terrain tile: 4 quad flags (one hidden), 9 heights
    w.u8(0)
        .f(300.)
        .f(300.)
        .bytes(&[0, 1, 0, 0])
        .fs(&[0., 1., 2., 3., 4., 5., 6., 7., 8.]);
    w.0
}

pub fn map_v2() -> Vec<u8> {
    let mut w = W::new();
    w.u32(0x0200_0000);
    wrap_compressed(&w.0, &map_v2_payload())
}

/// Water V1: root splits on x (in the swapped frame: world y) at 50: water for y > 50.
pub fn water_v1() -> Vec<u8> {
    let mut w = W::new();
    w.bytes(b"EQEMUWATER").u32(1).u32(3);
    // node_number, normal, split, region, special, left, right
    w.i32(1).fs(&[1., 0., 0., -50.]).i32(0).i32(0).i32(2).i32(3);
    w.i32(2).fs(&[0., 0., 0., 0.]).i32(0).i32(1).i32(0).i32(0);
    w.i32(3).fs(&[0., 0., 0., 0.]).i32(0).i32(0).i32(0).i32(0);
    w.0
}

/// Water V2: a lava box and a rotated water box.
pub fn water_v2() -> Vec<u8> {
    let mut w = W::new();
    w.bytes(b"EQEMUWATER").u32(2).u32(2);
    w.u32(2)
        .fs(&[10., 20., 0., 0., 0., 0., 1., 1., 1., 5., 5., 5.]);
    w.u32(1)
        .fs(&[-30., -30., 0., 0., 0., 45., 2., 1., 1., 5., 5., 5.]);
    w.0
}

/// One 20x20 navmesh tile (x/z 0..20, height 0) made of 8 triangles in a 2x2 grid of squares,
/// plus a bidirectional off-mesh connection (flag 512 = portal) from (2,0,2) to (18,0,18).
pub fn navmesh_tile(x: i32, y: i32, origin: [f32; 2]) -> Vec<u8> {
    let s = 10.0f32;
    let mut verts = Vec::new();
    for j in 0..3 {
        for i in 0..3 {
            verts.push([origin[0] + i as f32 * s, 0.0, origin[1] + j as f32 * s]);
        }
    }
    // offmesh endpoints
    verts.push([origin[0] + 2., 0., origin[1] + 2.]);
    verts.push([origin[0] + 18., 0., origin[1] + 18.]);
    let vid = |i: u16, j: u16| j * 3 + i;
    // each square (i,j) -> two triangles: (a,b,c) and (a,c,d), a=(i,j) b=(i+1,j) c=(i+1,j+1) d=(i,j+1)
    let mut polys: Vec<([u16; 3], [u16; 3], u16, u8)> = Vec::new();
    let tri_index = |i: u16, j: u16, k: u16| (j * 2 + i) * 2 + k; // k: 0 = abc, 1 = acd
    for j in 0..2u16 {
        for i in 0..2u16 {
            let (a, b, c, d) = (vid(i, j), vid(i + 1, j), vid(i + 1, j + 1), vid(i, j + 1));
            let area = if i == 1 && j == 1 { 1 } else { 0 }; // one water square
            // tri abc: edges ab (south), bc (east), ca (diagonal)
            let south = if j > 0 { tri_index(i, j - 1, 1) + 1 } else { 0 };
            let east = if i < 1 {
                tri_index(i + 1, j, 1) + 1
            } else {
                0x8000
            }; // tile border +x
            polys.push(([a, b, c], [south, east, tri_index(i, j, 1) + 1], 1, area));
            // tri acd: edges ac (diagonal), cd (north), da (west)
            let north = if j < 1 { tri_index(i, j + 1, 0) + 1 } else { 0 };
            let west = if i > 0 {
                tri_index(i - 1, j, 0) + 1
            } else {
                0x8004
            }; // tile border -x
            polys.push(([a, c, d], [tri_index(i, j, 0) + 1, north, west], 1, area));
        }
    }
    let npolys = polys.len() as i32 + 1;
    let mut w = W::new();
    w.i32(i32::from_be_bytes(*b"DNAV"))
        .i32(7)
        .i32(x)
        .i32(y)
        .i32(0)
        .u32(0);
    w.i32(npolys)
        .i32(verts.len() as i32)
        .i32(64)
        .i32(npolys - 1)
        .i32(0)
        .i32(npolys - 1)
        .i32(0)
        .i32(1)
        .i32(npolys - 1);
    w.fs(&[2.0, 0.5, 0.9])
        .fs(&[origin[0], -1., origin[1]])
        .fs(&[origin[0] + 20., 1., origin[1] + 20.])
        .f(1.0);
    for v in &verts {
        w.fs(v);
    }
    for (vs, neis, flags, area) in &polys {
        w.u32(0);
        for k in 0..6 {
            w.u16(if k < 3 { vs[k] } else { 0 });
        }
        for k in 0..6 {
            w.u16(if k < 3 { neis[k] } else { 0 });
        }
        w.u16(*flags).u8(3).u8(*area);
    }
    // the off-mesh poly
    w.u32(0);
    for k in 0..6 {
        w.u16(if k == 0 {
            9
        } else if k == 1 {
            10
        } else {
            0
        });
    }
    for _ in 0..6 {
        w.u16(0);
    }
    w.u16(512).u8(2).u8(1 << 6);
    w.bytes(&vec![0u8; 64 * 12]);
    for i in 0..npolys - 1 {
        w.u32(0).u32(i as u32).u8(0).u8(1).u16(0);
    }
    for _ in 0..npolys - 1 {
        w.bytes(&[0, 1, 2, 0x15]);
    }
    w.fs(&[
        origin[0] + 2.,
        0.,
        origin[1] + 2.,
        origin[0] + 18.,
        0.,
        origin[1] + 18.,
    ])
    .f(1.0)
    .u16(npolys as u16 - 1)
    .u8(1)
    .u8(0xff)
    .u32(7);
    w.0
}

pub fn navmesh() -> Vec<u8> {
    let mut p = W::new();
    // one tile per slot, 2x1 tiles side by side
    p.u32(2).fs(&[0., 0., 0.]).f(20.).f(20.).i32(4).i32(32);
    let t0 = navmesh_tile(0, 0, [0., 0.]);
    let t1 = navmesh_tile(1, 0, [20., 0.]);
    // tileBits = ilog2(nextPow2(4)) = 2, polyBits = ilog2(nextPow2(32)) = 5; salt 1
    for (i, t) in [t0, t1].iter().enumerate() {
        p.u32((1 << 7) | ((i as u32) << 5))
            .u32(t.len() as u32)
            .bytes(t);
    }
    let mut h = W::new();
    h.bytes(b"EQNAVMESH").u32(2);
    wrap_compressed(&h.0, &p.0)
}

/// Waypoint V3 file: nodes 0..4 on a line plus a shortcut 0 -> 3 marked teleport.
pub fn path_v3() -> Vec<u8> {
    let mut w = W::new();
    let edges: [(u32, u32, i8, f32); 5] = [
        (0, 1, 0, 10.),
        (1, 2, 0, 10.),
        (2, 3, 0, 10.),
        (3, 4, 0, 10.),
        (0, 3, 1, 50.),
    ];
    w.bytes(b"EQEMUPATH").u32(3).u32(5).u32(edges.len() as u32);
    for i in 0..5u32 {
        w.u32(i).fs(&[i as f32 * 10., 0., 0., 0.]);
    }
    for (a, b, t, d) in edges {
        w.u32(a).u32(b).u8(t as u8).f(d).i32(-1);
    }
    w.0
}
