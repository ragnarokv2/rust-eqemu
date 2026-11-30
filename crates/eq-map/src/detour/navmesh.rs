//! dtNavMesh: tile storage, poly refs and the links built when a tile is added.

use super::common::*;
use super::*;
use crate::{Error, Reader};

#[derive(Clone, Copy, Debug, Default)]
pub struct Poly {
    pub first_link: u32,
    pub verts: [u16; DT_VERTS_PER_POLYGON],
    pub neis: [u16; DT_VERTS_PER_POLYGON],
    pub flags: u16,
    pub vert_count: u8,
    pub area_and_type: u8,
}

impl Poly {
    pub fn area(&self) -> u8 {
        self.area_and_type & 0x3f
    }
    pub fn poly_type(&self) -> u8 {
        self.area_and_type >> 6
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PolyDetail {
    pub vert_base: u32,
    pub tri_base: u32,
    pub vert_count: u8,
    pub tri_count: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Link {
    pub(crate) r: PolyRef,
    pub(crate) next: u32,
    pub(crate) edge: u8,
    pub(crate) side: u8,
    pub(crate) bmin: u8,
    pub(crate) bmax: u8,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BvNode {
    pub(crate) bmin: [u16; 3],
    pub(crate) bmax: [u16; 3],
    pub(crate) i: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OffMeshConnection {
    pub pos: [f32; 6],
    pub rad: f32,
    pub poly: u16,
    pub flags: u8,
    pub side: u8,
    pub user_id: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MeshHeader {
    pub magic: i32,
    pub version: i32,
    pub x: i32,
    pub y: i32,
    pub layer: i32,
    pub user_id: u32,
    pub poly_count: i32,
    pub vert_count: i32,
    pub max_link_count: i32,
    pub detail_mesh_count: i32,
    pub detail_vert_count: i32,
    pub detail_tri_count: i32,
    pub bv_node_count: i32,
    pub off_mesh_con_count: i32,
    pub off_mesh_base: i32,
    pub walkable_height: f32,
    pub walkable_radius: f32,
    pub walkable_climb: f32,
    pub bmin: [f32; 3],
    pub bmax: [f32; 3],
    pub bv_quant_factor: f32,
}

pub struct Tile {
    pub header: MeshHeader,
    pub verts: Vec<f32>,
    pub polys: Vec<Poly>,
    pub(crate) links: Vec<Link>,
    pub(crate) links_free_list: u32,
    pub detail_meshes: Vec<PolyDetail>,
    pub detail_verts: Vec<f32>,
    pub detail_tris: Vec<u8>,
    pub(crate) bv_tree: Vec<BvNode>,
    pub off_mesh_cons: Vec<OffMeshConnection>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NavMeshParams {
    pub orig: [f32; 3],
    pub tile_width: f32,
    pub tile_height: f32,
    pub max_tiles: i32,
    pub max_polys: i32,
}

const NONE: u32 = u32::MAX;

struct Slot {
    salt: u32,
    /// free list or position-lookup chain (dtMeshTile::next)
    next: u32,
    tile: Option<Box<Tile>>,
}

pub struct NavMesh {
    params: NavMeshParams,
    lut_mask: i32,
    pos_lookup: Vec<u32>,
    next_free: u32,
    slots: Vec<Slot>,
    salt_bits: u32,
    tile_bits: u32,
    poly_bits: u32,
    /// min/max tile x and y of the added tiles (not in the C++, see `tile_range`)
    extent: Option<[i32; 4]>,
}

/// Larger tile tables are refused like a failed allocation (the C++ would try to allocate them).
const MAX_TILES: i32 = 1 << 22;

fn align4(x: usize) -> usize {
    (x + 3) & !3
}

fn section<'a>(r: &mut Reader<'a>, bytes: usize) -> Result<Reader<'a>, Error> {
    Ok(Reader::new(r.bytes(align4(bytes))?))
}

fn compute_tile_hash(x: i32, y: i32, mask: i32) -> usize {
    let n = 0x8da6_b343u32
        .wrapping_mul(x as u32)
        .wrapping_add(0xd816_3841u32.wrapping_mul(y as u32));
    (n & mask as u32) as usize
}

fn opposite_tile(side: i32) -> i32 {
    (side + 4) & 0x7
}

fn slab_coord(va: &V3, side: i32) -> f32 {
    if side == 0 || side == 4 {
        va[0]
    } else if side == 2 || side == 6 {
        va[2]
    } else {
        0.0
    }
}

/// calcSlabEndPoints. For odd sides the C++ leaves bmin/bmax uninitialised (Recast never writes
/// them); here they stay 0.
fn slab_end_points(va: &V3, vb: &V3, side: i32) -> ([f32; 2], [f32; 2]) {
    let (k, ok) = if side == 0 || side == 4 {
        (2, true)
    } else if side == 2 || side == 6 {
        (0, true)
    } else {
        (0, false)
    };
    if !ok {
        return ([0.0; 2], [0.0; 2]);
    }
    if va[k] < vb[k] {
        ([va[k], va[1]], [vb[k], vb[1]])
    } else {
        ([vb[k], vb[1]], [va[k], va[1]])
    }
}

fn overlap_slabs(
    amin: &[f32; 2],
    amax: &[f32; 2],
    bmin: &[f32; 2],
    bmax: &[f32; 2],
    px: f32,
    py: f32,
) -> bool {
    let minx = dmax(amin[0] + px, bmin[0] + px);
    let maxx = dmin(amax[0] - px, bmax[0] - px);
    if minx > maxx {
        return false;
    }
    let ad = (amax[1] - amin[1]) / (amax[0] - amin[0]);
    let ak = amin[1] - ad * amin[0];
    let bd = (bmax[1] - bmin[1]) / (bmax[0] - bmin[0]);
    let bk = bmin[1] - bd * bmin[0];
    let aminy = ad * minx + ak;
    let amaxy = ad * maxx + ak;
    let bminy = bd * minx + bk;
    let bmaxy = bd * maxx + bk;
    let dmn = bminy - aminy;
    let dmx = bmaxy - amaxy;
    if dmn * dmx < 0.0 {
        return true;
    }
    let thr = (py * 2.0) * (py * 2.0);
    dmn * dmn <= thr || dmx * dmx <= thr
}

impl Tile {
    pub(crate) fn vert(&self, i: u16) -> V3 {
        v(&self.verts, i as usize)
    }

    /// The vertices of detail triangle `j` of poly `ip`.
    pub(crate) fn detail_tri(&self, ip: usize, j: usize) -> ([V3; 3], u8) {
        let poly = &self.polys[ip];
        let pd = &self.detail_meshes[ip];
        let t = (pd.tri_base as usize + j) * 4;
        let tris = &self.detail_tris[t..t + 4];
        let mut out = [[0.0; 3]; 3];
        for k in 0..3 {
            out[k] = if tris[k] < poly.vert_count {
                self.vert(poly.verts[tris[k] as usize])
            } else {
                v(
                    &self.detail_verts,
                    pd.vert_base as usize + (tris[k] - poly.vert_count) as usize,
                )
            };
        }
        (out, tris[3])
    }

    fn alloc_link(&mut self) -> u32 {
        if self.links_free_list == DT_NULL_LINK {
            return DT_NULL_LINK;
        }
        let link = self.links_free_list;
        self.links_free_list = self.links[link as usize].next;
        link
    }

    /// Parses and checks dtCreateNavMeshData output. The C++ trusts every count and index; here
    /// anything that would read or write outside the tile is an error.
    fn parse(data: &[u8]) -> Result<Tile, Error> {
        let mut r = Reader::new(data);
        let mut h = MeshHeader {
            magic: r.i32()?,
            version: r.i32()?,
            x: r.i32()?,
            y: r.i32()?,
            layer: r.i32()?,
            user_id: r.u32()?,
            poly_count: r.i32()?,
            vert_count: r.i32()?,
            max_link_count: r.i32()?,
            detail_mesh_count: r.i32()?,
            detail_vert_count: r.i32()?,
            detail_tri_count: r.i32()?,
            bv_node_count: r.i32()?,
            off_mesh_con_count: r.i32()?,
            off_mesh_base: r.i32()?,
            ..Default::default()
        };
        h.walkable_height = r.f32()?;
        h.walkable_radius = r.f32()?;
        h.walkable_climb = r.f32()?;
        h.bmin = [r.f32()?, r.f32()?, r.f32()?];
        h.bmax = [r.f32()?, r.f32()?, r.f32()?];
        h.bv_quant_factor = r.f32()?;
        let counts = [
            h.poly_count,
            h.vert_count,
            h.max_link_count,
            h.detail_mesh_count,
            h.detail_vert_count,
            h.detail_tri_count,
            h.bv_node_count,
            h.off_mesh_con_count,
        ];
        if counts.iter().any(|&c| !(0..=1 << 24).contains(&c)) {
            return Err(Error::Format("navmesh tile count out of range"));
        }
        let n = |c: i32| c as usize;
        // sections are cut (and their sizes checked against the data) before anything is allocated
        let mut vr = section(&mut r, 12 * n(h.vert_count))?;
        let mut pr = section(&mut r, 32 * n(h.poly_count))?;
        section(&mut r, 12 * n(h.max_link_count))?; // links: rebuilt below, the stored ones are unused
        let mut dr = section(&mut r, 12 * n(h.detail_mesh_count))?;
        let mut dvr = section(&mut r, 12 * n(h.detail_vert_count))?;
        let mut dtr = section(&mut r, 4 * n(h.detail_tri_count))?;
        let mut br = section(&mut r, 16 * n(h.bv_node_count))?;
        let mut or = section(&mut r, 36 * n(h.off_mesh_con_count))?;
        let mut t = Tile {
            header: h,
            verts: Vec::with_capacity(n(h.vert_count) * 3),
            polys: Vec::with_capacity(n(h.poly_count)),
            links: vec![Link::default(); n(h.max_link_count)],
            links_free_list: 0,
            detail_meshes: Vec::with_capacity(n(h.detail_mesh_count)),
            detail_verts: Vec::with_capacity(n(h.detail_vert_count) * 3),
            detail_tris: Vec::new(),
            bv_tree: Vec::with_capacity(n(h.bv_node_count)),
            off_mesh_cons: Vec::with_capacity(n(h.off_mesh_con_count)),
        };
        for _ in 0..n(h.vert_count) * 3 {
            t.verts.push(vr.f32()?);
        }
        for _ in 0..n(h.poly_count) {
            let mut p = Poly {
                first_link: pr.u32()?,
                ..Default::default()
            };
            for k in 0..DT_VERTS_PER_POLYGON {
                p.verts[k] = pr.u16()?;
            }
            for k in 0..DT_VERTS_PER_POLYGON {
                p.neis[k] = pr.u16()?;
            }
            p.flags = pr.u16()?;
            p.vert_count = pr.u8()?;
            p.area_and_type = pr.u8()?;
            t.polys.push(p);
        }
        for _ in 0..n(h.detail_mesh_count) {
            let d = PolyDetail {
                vert_base: dr.u32()?,
                tri_base: dr.u32()?,
                vert_count: dr.u8()?,
                tri_count: dr.u8()?,
            };
            dr.skip(2)?;
            t.detail_meshes.push(d);
        }
        for _ in 0..n(h.detail_vert_count) * 3 {
            t.detail_verts.push(dvr.f32()?);
        }
        t.detail_tris = dtr.bytes(4 * n(h.detail_tri_count))?.to_vec();
        for _ in 0..n(h.bv_node_count) {
            let b = BvNode {
                bmin: [br.u16()?, br.u16()?, br.u16()?],
                bmax: [br.u16()?, br.u16()?, br.u16()?],
                i: br.i32()?,
            };
            t.bv_tree.push(b);
        }
        for _ in 0..n(h.off_mesh_con_count) {
            let mut c = OffMeshConnection::default();
            for k in 0..6 {
                c.pos[k] = or.f32()?;
            }
            c.rad = or.f32()?;
            c.poly = or.u16()?;
            c.flags = or.u8()?;
            c.side = or.u8()?;
            c.user_id = or.u32()?;
            t.off_mesh_cons.push(c);
        }
        t.validate()?;
        Ok(t)
    }

    fn validate(&self) -> Result<(), Error> {
        let bad = |m| Err(Error::Format(m));
        // Not checked by the C++. Non-finite or absurd coordinates make path costs NaN, and
        // findPath then reopens nodes forever (a hang in the C++ too). EQ zones are within
        // +-1e5; 1e7 leaves room and keeps every distance finite.
        let sane = |v: &f32| v.is_finite() && v.abs() < 1e7;
        let con_pos = self
            .off_mesh_cons
            .iter()
            .flat_map(|c| c.pos.iter().chain(std::iter::once(&c.rad)));
        if !self
            .verts
            .iter()
            .chain(&self.detail_verts)
            .chain(con_pos)
            .all(sane)
        {
            return bad("navmesh coordinate out of range");
        }
        let nverts = self.verts.len() / 3;
        let npolys = self.polys.len();
        for (ip, p) in self.polys.iter().enumerate() {
            let nv = p.vert_count as usize;
            let offmesh = p.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION;
            if nv > DT_VERTS_PER_POLYGON || (offmesh && nv < 2) || (!offmesh && nv < 3) {
                return bad("navmesh poly vertex count");
            }
            if p.verts[..nv].iter().any(|&i| i as usize >= nverts) {
                return bad("navmesh poly vertex out of range");
            }
            for &nei in &p.neis[..nv] {
                if nei != 0 && nei & DT_EXT_LINK == 0 && nei as usize - 1 >= npolys {
                    return bad("navmesh poly neighbour out of range");
                }
            }
            if offmesh {
                continue;
            }
            let Some(pd) = self.detail_meshes.get(ip) else {
                return bad("navmesh detail mesh missing");
            };
            if pd.tri_base as usize + pd.tri_count as usize > self.detail_tris.len() / 4 {
                return bad("navmesh detail triangles out of range");
            }
            for j in 0..pd.tri_count as usize {
                let tr = (pd.tri_base as usize + j) * 4;
                for &k in &self.detail_tris[tr..tr + 3] {
                    if k >= p.vert_count
                        && pd.vert_base as usize + (k - p.vert_count) as usize
                            >= self.detail_verts.len() / 3
                    {
                        return bad("navmesh detail vertex out of range");
                    }
                }
            }
        }
        if self
            .bv_tree
            .iter()
            .any(|b| b.i >= 0 && b.i as usize >= npolys)
        {
            return bad("navmesh bv node out of range");
        }
        // the connection's poly must be an off-mesh poly: its links carry edge 0/1/0xff
        if self.off_mesh_cons.iter().any(|c| {
            c.poly as usize >= npolys
                || self.polys[c.poly as usize].poly_type() != DT_POLYTYPE_OFFMESH_CONNECTION
        }) {
            return bad("navmesh off-mesh connection out of range");
        }
        Ok(())
    }
}

impl NavMesh {
    /// dtNavMesh::init(params).
    pub fn new(params: &NavMeshParams) -> Result<NavMesh, Status> {
        if params.max_tiles < 0 || params.max_tiles > MAX_TILES {
            return Err(DT_FAILURE | DT_OUT_OF_MEMORY);
        }
        let mut lut_size = next_pow2((params.max_tiles / 4) as u32) as i32;
        if lut_size == 0 {
            lut_size = 1;
        }
        let max_tiles = params.max_tiles as usize;
        let mut slots: Vec<Slot> = (0..max_tiles)
            .map(|_| Slot {
                salt: 1,
                next: NONE,
                tile: None,
            })
            .collect();
        for i in 0..max_tiles {
            slots[i].next = if i + 1 < max_tiles {
                i as u32 + 1
            } else {
                NONE
            };
        }
        let tile_bits = ilog2(next_pow2(params.max_tiles as u32));
        let poly_bits = ilog2(next_pow2(params.max_polys as u32));
        // Fixed vs C++: there `32 - tile_bits - poly_bits` is unsigned, so a sum over 32 wraps,
        // passes the check with 31 salt bits and the refs then overflow; here it fails.
        let salt_bits = 31u32.min(32u32.saturating_sub(tile_bits + poly_bits));
        if salt_bits < 10 {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        Ok(NavMesh {
            params: *params,
            lut_mask: lut_size - 1,
            pos_lookup: vec![NONE; lut_size as usize],
            next_free: if max_tiles > 0 { 0 } else { NONE },
            slots,
            salt_bits,
            tile_bits,
            poly_bits,
            extent: None,
        })
    }

    pub fn params(&self) -> &NavMeshParams {
        &self.params
    }

    pub fn encode_poly_id(&self, salt: u32, it: u32, ip: u32) -> PolyRef {
        salt.wrapping_shl(self.poly_bits + self.tile_bits) | it.wrapping_shl(self.poly_bits) | ip
    }
    fn mask(bits: u32) -> u32 {
        1u32.wrapping_shl(bits).wrapping_sub(1)
    }
    pub fn decode_poly_id(&self, r: PolyRef) -> (u32, u32, u32) {
        (
            self.decode_salt(r),
            self.decode_tile(r),
            self.decode_poly(r),
        )
    }
    fn decode_salt(&self, r: PolyRef) -> u32 {
        r.wrapping_shr(self.poly_bits + self.tile_bits) & Self::mask(self.salt_bits)
    }
    fn decode_tile(&self, r: PolyRef) -> u32 {
        r.wrapping_shr(self.poly_bits) & Self::mask(self.tile_bits)
    }
    pub(crate) fn decode_poly(&self, r: PolyRef) -> u32 {
        r & Self::mask(self.poly_bits)
    }

    pub(crate) fn poly_ref_base(&self, it: usize) -> PolyRef {
        self.encode_poly_id(self.slots[it].salt, it as u32, 0)
    }

    pub fn max_tiles(&self) -> usize {
        self.slots.len()
    }
    pub fn tile(&self, i: usize) -> Option<&Tile> {
        self.slots.get(i).and_then(|s| s.tile.as_deref())
    }
    fn tile_mut(&mut self, i: usize) -> &mut Tile {
        self.slots[i].tile.as_deref_mut().expect("tile slot in use")
    }
    fn tile_ref(&self, i: usize) -> &Tile {
        self.slots[i].tile.as_deref().expect("tile slot in use")
    }

    /// dtNavMesh::addTile with DT_TILE_FREE_DATA. Ok(status) for the C++ outcomes (a failed
    /// status means the tile was not added, as in the C++); Err when the tile data is corrupt.
    pub fn add_tile(&mut self, data: &[u8], last_ref: u32) -> Result<Status, Error> {
        let mut hr = Reader::new(data);
        let magic = hr.i32()?;
        let version = hr.i32()?;
        if magic != DT_NAVMESH_MAGIC {
            return Ok(DT_FAILURE | DT_WRONG_MAGIC);
        }
        if version != DT_NAVMESH_VERSION {
            return Ok(DT_FAILURE | DT_WRONG_VERSION);
        }
        let tile = Tile::parse(data)?;
        // recastnavigation 1.6.0: more polys than the ref's poly bits hold is rejected
        if tile.polys.len() as u64 > 1u64 << self.poly_bits.min(32) {
            return Ok(DT_FAILURE | DT_INVALID_PARAM);
        }
        let h = tile.header;
        if self.get_tile_at(h.x, h.y, h.layer).is_some() {
            return Ok(DT_FAILURE | DT_ALREADY_OCCUPIED);
        }
        let it: usize;
        if last_ref == 0 {
            if self.next_free == NONE {
                return Ok(DT_FAILURE | DT_OUT_OF_MEMORY);
            }
            it = self.next_free as usize;
            self.next_free = self.slots[it].next;
            self.slots[it].next = NONE;
        } else {
            let target = self.decode_tile(last_ref) as usize;
            if target >= self.slots.len() {
                return Ok(DT_FAILURE | DT_OUT_OF_MEMORY);
            }
            let mut prev = NONE;
            let mut cur = self.next_free;
            while cur != NONE && cur as usize != target {
                prev = cur;
                cur = self.slots[cur as usize].next;
            }
            if cur as usize != target {
                return Ok(DT_FAILURE | DT_OUT_OF_MEMORY);
            }
            if prev == NONE {
                self.next_free = self.slots[target].next;
            } else {
                self.slots[prev as usize].next = self.slots[target].next;
            }
            self.slots[target].salt = self.decode_salt(last_ref);
            it = target;
        }
        let e = self.extent.get_or_insert([h.x, h.x, h.y, h.y]);
        *e = [e[0].min(h.x), e[1].max(h.x), e[2].min(h.y), e[3].max(h.y)];
        let hash = compute_tile_hash(h.x, h.y, self.lut_mask);
        self.slots[it].next = self.pos_lookup[hash];
        self.pos_lookup[hash] = it as u32;

        let mut tile = tile;
        let mlc = tile.links.len();
        if mlc == 0 {
            // the C++ writes links[-1] here; with no links there is nothing to allocate
            tile.links_free_list = DT_NULL_LINK;
        } else {
            tile.links_free_list = 0;
            tile.links[mlc - 1].next = DT_NULL_LINK;
            for i in 0..mlc - 1 {
                tile.links[i].next = i as u32 + 1;
            }
        }
        self.slots[it].tile = Some(Box::new(tile));

        self.connect_int_links(it);
        self.base_off_mesh_links(it);
        self.connect_ext_off_mesh_links(it, it, -1);

        const MAX_NEIS: usize = 32;
        let neis = self.get_tiles_at(h.x, h.y, MAX_NEIS);
        for &j in &neis {
            if j == it {
                continue;
            }
            self.connect_ext_links(it, j, -1);
            self.connect_ext_links(j, it, -1);
            self.connect_ext_off_mesh_links(it, j, -1);
            self.connect_ext_off_mesh_links(j, it, -1);
        }
        for i in 0..8 {
            let neis = self.get_neighbour_tiles_at(h.x, h.y, i, MAX_NEIS);
            for &j in &neis {
                self.connect_ext_links(it, j, i);
                self.connect_ext_links(j, it, opposite_tile(i));
                self.connect_ext_off_mesh_links(it, j, i);
                self.connect_ext_off_mesh_links(j, it, opposite_tile(i));
            }
        }
        Ok(DT_SUCCESS)
    }

    fn chain(&self, x: i32, y: i32) -> impl Iterator<Item = usize> + '_ {
        let mut cur = self.pos_lookup[compute_tile_hash(x, y, self.lut_mask)];
        std::iter::from_fn(move || {
            if cur == NONE {
                return None;
            }
            let i = cur as usize;
            cur = self.slots[i].next;
            Some(i)
        })
    }

    pub fn get_tile_at(&self, x: i32, y: i32, layer: i32) -> Option<usize> {
        self.chain(x, y).find(|&i| {
            self.tile(i)
                .is_some_and(|t| t.header.x == x && t.header.y == y && t.header.layer == layer)
        })
    }

    pub(crate) fn get_tiles_at(&self, x: i32, y: i32, max: usize) -> Vec<usize> {
        self.chain(x, y)
            .filter(|&i| {
                self.tile(i)
                    .is_some_and(|t| t.header.x == x && t.header.y == y)
            })
            .take(max)
            .collect()
    }

    fn get_neighbour_tiles_at(&self, x: i32, y: i32, side: i32, max: usize) -> Vec<usize> {
        // int arithmetic in the C++ (overflow at i32::MAX is UB there); wraps here
        let (dx, dy) = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ]
        .get(side as usize)
        .copied()
        .unwrap_or((0, 0));
        let (nx, ny) = (x.wrapping_add(dx), y.wrapping_add(dy));
        self.get_tiles_at(nx, ny, max)
    }

    /// The tile columns/rows a query from `bmin` to `bmax` visits, limited to where tiles exist:
    /// same tiles as the C++ loop, which with a corrupt tile size can run for 2^64 iterations.
    pub(crate) fn tile_range(&self, bmin: &V3, bmax: &V3) -> Option<(i32, i32, i32, i32)> {
        let [ex0, ex1, ey0, ey1] = self.extent?;
        let (minx, miny) = self.calc_tile_loc(bmin);
        let (maxx, maxy) = self.calc_tile_loc(bmax);
        let r = (minx.max(ex0), maxx.min(ex1), miny.max(ey0), maxy.min(ey1));
        (r.0 <= r.1 && r.2 <= r.3).then_some(r)
    }

    pub(crate) fn calc_tile_loc(&self, pos: &V3) -> (i32, i32) {
        (
            f2i(((pos[0] - self.params.orig[0]) / self.params.tile_width).floor()),
            f2i(((pos[2] - self.params.orig[2]) / self.params.tile_height).floor()),
        )
    }

    fn find_connecting_polys(
        &self,
        va: &V3,
        vb: &V3,
        target: usize,
        side: i32,
        maxcon: usize,
    ) -> Vec<(PolyRef, [f32; 2])> {
        let tile = self.tile_ref(target);
        let (amin, amax) = slab_end_points(va, vb, side);
        let apos = slab_coord(va, side);
        let m = DT_EXT_LINK | side as u16;
        let base = self.poly_ref_base(target);
        let mut out = Vec::new();
        for (i, poly) in tile.polys.iter().enumerate() {
            let nv = poly.vert_count as usize;
            for j in 0..nv {
                if poly.neis[j] != m {
                    continue;
                }
                let vc = tile.vert(poly.verts[j]);
                let vd = tile.vert(poly.verts[(j + 1) % nv]);
                let bpos = slab_coord(&vc, side);
                if (apos - bpos).abs() > 0.01 {
                    continue;
                }
                let (bmin, bmax) = slab_end_points(&vc, &vd, side);
                if !overlap_slabs(&amin, &amax, &bmin, &bmax, 0.01, tile.header.walkable_climb) {
                    continue;
                }
                if out.len() < maxcon {
                    out.push((
                        base | i as u32,
                        [dmax(amin[0], bmin[0]), dmin(amax[0], bmax[0])],
                    ));
                }
                break;
            }
        }
        out
    }

    fn connect_ext_links(&mut self, ti: usize, target: usize, side: i32) {
        let npolys = self.tile_ref(ti).polys.len();
        for i in 0..npolys {
            let poly = self.tile_ref(ti).polys[i];
            let nv = poly.vert_count as usize;
            for j in 0..nv {
                if poly.neis[j] & DT_EXT_LINK == 0 {
                    continue;
                }
                let dir = (poly.neis[j] & 0xff) as i32;
                if side != -1 && dir != side {
                    continue;
                }
                let va = self.tile_ref(ti).vert(poly.verts[j]);
                let vb = self.tile_ref(ti).vert(poly.verts[(j + 1) % nv]);
                let nei = self.find_connecting_polys(&va, &vb, target, opposite_tile(dir), 4);
                let tile = self.tile_mut(ti);
                for (r, area) in nei {
                    let idx = tile.alloc_link();
                    if idx == DT_NULL_LINK {
                        continue;
                    }
                    let first = tile.polys[i].first_link;
                    let link = &mut tile.links[idx as usize];
                    link.r = r;
                    link.edge = j as u8;
                    link.side = dir as u8;
                    link.next = first;
                    let k = if dir == 0 || dir == 4 {
                        Some(2)
                    } else if dir == 2 || dir == 6 {
                        Some(0)
                    } else {
                        None
                    };
                    if let Some(k) = k {
                        let mut tmin = (area[0] - va[k]) / (vb[k] - va[k]);
                        let mut tmax = (area[1] - va[k]) / (vb[k] - va[k]);
                        if tmin > tmax {
                            std::mem::swap(&mut tmin, &mut tmax);
                        }
                        // roundf: recastnavigation 1.6.0 (the EQEmu fork truncated)
                        link.bmin = (clamp(tmin, 0.0, 1.0) * 255.0).round() as u8;
                        link.bmax = (clamp(tmax, 0.0, 1.0) * 255.0).round() as u8;
                    }
                    tile.polys[i].first_link = idx;
                }
            }
        }
    }

    fn connect_ext_off_mesh_links(&mut self, ti: usize, target: usize, side: i32) {
        let opposite_side: u8 = if side == -1 {
            0xff
        } else {
            opposite_tile(side) as u8
        };
        let ncons = self.tile_ref(target).off_mesh_cons.len();
        for i in 0..ncons {
            let (con, target_poly, climb) = {
                let t = self.tile_ref(target);
                let c = t.off_mesh_cons[i];
                (c, t.polys[c.poly as usize], t.header.walkable_climb)
            };
            if con.side != opposite_side {
                continue;
            }
            if target_poly.first_link == DT_NULL_LINK {
                continue;
            }
            let half = [con.rad, climb, con.rad];
            let p = [con.pos[3], con.pos[4], con.pos[5]];
            let Some((r, nearest)) = self.find_nearest_poly_in_tile(ti, &p, &half) else {
                continue;
            };
            if (nearest[0] - p[0]) * (nearest[0] - p[0]) + (nearest[2] - p[2]) * (nearest[2] - p[2])
                > con.rad * con.rad
            {
                continue;
            }
            let land = self.decode_poly(r) as u16 as usize;
            let target_base = self.poly_ref_base(target);
            {
                let t = self.tile_mut(target);
                let vi = t.polys[con.poly as usize].verts[1] as usize * 3;
                t.verts[vi..vi + 3].copy_from_slice(&nearest);
                let idx = t.alloc_link();
                if idx != DT_NULL_LINK {
                    let first = t.polys[con.poly as usize].first_link;
                    t.links[idx as usize] = Link {
                        r,
                        next: first,
                        edge: 1,
                        side: opposite_side,
                        bmin: 0,
                        bmax: 0,
                    };
                    t.polys[con.poly as usize].first_link = idx;
                }
            }
            if con.flags & DT_OFFMESH_CON_BIDIR != 0 {
                let t = self.tile_mut(ti);
                let tidx = t.alloc_link();
                if tidx != DT_NULL_LINK && land < t.polys.len() {
                    let first = t.polys[land].first_link;
                    let s = if side == -1 { 0xff } else { side as u8 };
                    t.links[tidx as usize] = Link {
                        r: target_base | con.poly as u32,
                        next: first,
                        edge: 0xff,
                        side: s,
                        bmin: 0,
                        bmax: 0,
                    };
                    t.polys[land].first_link = tidx;
                }
            }
        }
    }

    fn connect_int_links(&mut self, ti: usize) {
        let base = self.poly_ref_base(ti);
        let t = self.tile_mut(ti);
        for i in 0..t.polys.len() {
            t.polys[i].first_link = DT_NULL_LINK;
            if t.polys[i].poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
                continue;
            }
            for j in (0..t.polys[i].vert_count as usize).rev() {
                let nei = t.polys[i].neis[j];
                if nei == 0 || nei & DT_EXT_LINK != 0 {
                    continue;
                }
                let idx = t.alloc_link();
                if idx != DT_NULL_LINK {
                    let first = t.polys[i].first_link;
                    t.links[idx as usize] = Link {
                        r: base | (nei as u32 - 1),
                        next: first,
                        edge: j as u8,
                        side: 0xff,
                        bmin: 0,
                        bmax: 0,
                    };
                    t.polys[i].first_link = idx;
                }
            }
        }
    }

    fn base_off_mesh_links(&mut self, ti: usize) {
        let base = self.poly_ref_base(ti);
        let ncons = self.tile_ref(ti).off_mesh_cons.len();
        for i in 0..ncons {
            let (con, climb) = {
                let t = self.tile_ref(ti);
                (t.off_mesh_cons[i], t.header.walkable_climb)
            };
            let half = [con.rad, climb, con.rad];
            let p = [con.pos[0], con.pos[1], con.pos[2]];
            let Some((r, nearest)) = self.find_nearest_poly_in_tile(ti, &p, &half) else {
                continue;
            };
            if (nearest[0] - p[0]) * (nearest[0] - p[0]) + (nearest[2] - p[2]) * (nearest[2] - p[2])
                > con.rad * con.rad
            {
                continue;
            }
            let land = self.decode_poly(r) as u16 as usize;
            let t = self.tile_mut(ti);
            let cp = con.poly as usize;
            let vi = t.polys[cp].verts[0] as usize * 3;
            t.verts[vi..vi + 3].copy_from_slice(&nearest);
            let idx = t.alloc_link();
            if idx != DT_NULL_LINK {
                let first = t.polys[cp].first_link;
                t.links[idx as usize] = Link {
                    r,
                    next: first,
                    edge: 0,
                    side: 0xff,
                    bmin: 0,
                    bmax: 0,
                };
                t.polys[cp].first_link = idx;
            }
            let tidx = t.alloc_link();
            if tidx != DT_NULL_LINK && land < t.polys.len() {
                let first = t.polys[land].first_link;
                t.links[tidx as usize] = Link {
                    r: base | con.poly as u32,
                    next: first,
                    edge: 0xff,
                    side: 0xff,
                    bmin: 0,
                    bmax: 0,
                };
                t.polys[land].first_link = tidx;
            }
        }
    }

    /// closestPointOnDetailEdges<onlyBoundary>; None when no edge qualifies (the C++
    /// dereferences a null pointer then).
    fn closest_point_on_detail_edges(
        &self,
        tile: &Tile,
        ip: usize,
        pos: &V3,
        only_boundary: bool,
    ) -> Option<V3> {
        let pd = &tile.detail_meshes[ip];
        let mut dmin_ = f32::MAX;
        let mut tmin = 0.0;
        let mut best: Option<(V3, V3)> = None;
        const ANY_BOUNDARY_EDGE: u8 = 1 | (1 << 2) | (1 << 4);
        for i in 0..pd.tri_count as usize {
            let (vv, flags) = tile.detail_tri(ip, i);
            if only_boundary && flags & ANY_BOUNDARY_EDGE == 0 {
                continue;
            }
            let t_idx = {
                let t = (pd.tri_base as usize + i) * 4;
                [
                    tile.detail_tris[t],
                    tile.detail_tris[t + 1],
                    tile.detail_tris[t + 2],
                ]
            };
            let mut j = 2;
            for k in 0..3 {
                let edge_flags = (flags >> (j * 2)) & 0x3;
                if (edge_flags & 1) == 0 && (only_boundary || t_idx[j] < t_idx[k]) {
                    j = k;
                    continue;
                }
                let (d, t) = distance_pt_seg_sqr_2d(pos, &vv[j], &vv[k]);
                if d < dmin_ {
                    dmin_ = d;
                    tmin = t;
                    best = Some((vv[j], vv[k]));
                }
                j = k;
            }
        }
        best.map(|(a, b)| vlerp(&a, &b, tmin))
    }

    /// dtNavMesh::getPolyHeight
    pub(crate) fn get_poly_height(&self, tile: &Tile, ip: usize, pos: &V3) -> Option<f32> {
        let poly = &tile.polys[ip];
        if poly.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
            return None;
        }
        let nv = poly.vert_count as usize;
        let mut verts = [0.0f32; DT_VERTS_PER_POLYGON * 3];
        for i in 0..nv {
            verts[i * 3..i * 3 + 3].copy_from_slice(&tile.vert(poly.verts[i]));
        }
        if !point_in_polygon(pos, &verts, nv) {
            return None;
        }
        let pd = &tile.detail_meshes[ip];
        for j in 0..pd.tri_count as usize {
            let (vv, _) = tile.detail_tri(ip, j);
            if let Some(h) = closest_height_point_triangle(pos, &vv[0], &vv[1], &vv[2]) {
                return Some(h);
            }
        }
        Some(
            self.closest_point_on_detail_edges(tile, ip, pos, false)
                .unwrap_or(*pos)[1],
        )
    }

    /// dtNavMesh::closestPointOnPoly: (closest, posOverPoly). `r` must be a valid ref.
    pub(crate) fn closest_point_on_poly(&self, r: PolyRef, pos: &V3) -> (V3, bool) {
        let (_, it, ip) = self.decode_poly_id(r);
        let tile = self.tile_ref(it as usize);
        let ip = ip as usize;
        let mut closest = *pos;
        if let Some(h) = self.get_poly_height(tile, ip, pos) {
            closest[1] = h;
            return (closest, true);
        }
        let poly = &tile.polys[ip];
        if poly.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
            let v0 = tile.vert(poly.verts[0]);
            let v1 = tile.vert(poly.verts[1]);
            let (_, t) = distance_pt_seg_sqr_2d(pos, &v0, &v1);
            return (vlerp(&v0, &v1, t), false);
        }
        (
            self.closest_point_on_detail_edges(tile, ip, pos, true)
                .unwrap_or(closest),
            false,
        )
    }

    fn find_nearest_poly_in_tile(
        &self,
        ti: usize,
        center: &V3,
        half: &V3,
    ) -> Option<(PolyRef, V3)> {
        let bmin = vsub(center, half);
        let bmax = vadd(center, half);
        let polys = self.query_polygons_in_tile(ti, &bmin, &bmax, 128);
        let climb = self.tile_ref(ti).header.walkable_climb;
        let mut nearest = 0;
        let mut nearest_pt = [0.0; 3];
        let mut nearest_d = f32::MAX;
        for r in polys {
            let (closest, over) = self.closest_point_on_poly(r, center);
            let diff = vsub(center, &closest);
            let d = if over {
                let d = diff[1].abs() - climb;
                if d > 0.0 { d * d } else { 0.0 }
            } else {
                vlen_sqr(&diff)
            };
            if d < nearest_d {
                nearest_pt = closest;
                nearest_d = d;
                nearest = r;
            }
        }
        (nearest != 0).then_some((nearest, nearest_pt))
    }

    /// Walks the tile's BV tree (or its polys) for polys overlapping qmin..qmax, calling `f`
    /// with each ref and poly index, in the C++ order. Shared by dtNavMesh and dtNavMeshQuery.
    pub(crate) fn for_polys_in_tile(
        &self,
        ti: usize,
        qmin: &V3,
        qmax: &V3,
        mut f: impl FnMut(PolyRef, usize, &Poly),
    ) {
        let tile = self.tile_ref(ti);
        let base = self.poly_ref_base(ti);
        if !tile.bv_tree.is_empty() {
            let h = &tile.header;
            let (tbmin, tbmax, qfac) = (h.bmin, h.bmax, h.bv_quant_factor);
            let q = |v: f32, a: usize| clamp(v, tbmin[a], tbmax[a]) - tbmin[a];
            let bmin = [
                f2i(qfac * q(qmin[0], 0)) as u16 & 0xfffe,
                f2i(qfac * q(qmin[1], 1)) as u16 & 0xfffe,
                f2i(qfac * q(qmin[2], 2)) as u16 & 0xfffe,
            ];
            let bmax = [
                f2i(qfac * q(qmax[0], 0) + 1.0) as u16 | 1,
                f2i(qfac * q(qmax[1], 1) + 1.0) as u16 | 1,
                f2i(qfac * q(qmax[2], 2) + 1.0) as u16 | 1,
            ];
            let mut n = 0usize;
            while n < tile.bv_tree.len() {
                let node = &tile.bv_tree[n];
                let overlap = overlap_quant_bounds(&bmin, &bmax, &node.bmin, &node.bmax);
                let leaf = node.i >= 0;
                if leaf && overlap {
                    let i = node.i as usize;
                    f(base | i as u32, i, &tile.polys[i]);
                }
                if overlap || leaf {
                    n += 1;
                } else {
                    // escape index (node.i < 0 here)
                    n += (node.i as i64).unsigned_abs() as usize;
                }
            }
        } else {
            for (i, p) in tile.polys.iter().enumerate() {
                if p.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
                    continue;
                }
                let mut bmin = tile.vert(p.verts[0]);
                let mut bmax = bmin;
                for j in 1..p.vert_count as usize {
                    let vv = tile.vert(p.verts[j]);
                    vmin(&mut bmin, &vv);
                    vmax(&mut bmax, &vv);
                }
                if overlap_bounds(qmin, qmax, &bmin, &bmax) {
                    f(base | i as u32, i, p);
                }
            }
        }
    }

    fn query_polygons_in_tile(&self, ti: usize, qmin: &V3, qmax: &V3, max: usize) -> Vec<PolyRef> {
        let mut out = Vec::new();
        self.for_polys_in_tile(ti, qmin, qmax, |r, _, _| {
            if out.len() < max {
                out.push(r);
            }
        });
        out
    }

    pub fn is_valid_poly_ref(&self, r: PolyRef) -> bool {
        self.get_tile_and_poly_by_ref(r).is_some()
    }

    /// getTileAndPolyByRef: (tile index, poly index)
    pub fn get_tile_and_poly_by_ref(&self, r: PolyRef) -> Option<(usize, usize)> {
        if r == 0 {
            return None;
        }
        let (salt, it, ip) = self.decode_poly_id(r);
        let slot = self.slots.get(it as usize)?;
        let tile = slot.tile.as_deref()?;
        if slot.salt != salt || ip as usize >= tile.polys.len() {
            return None;
        }
        Some((it as usize, ip as usize))
    }

    /// getTileAndPolyByRefUnsafe, for refs that came from this mesh's own links.
    pub(crate) fn tile_and_poly_unsafe(&self, r: PolyRef) -> (&Tile, usize) {
        let (_, it, ip) = self.decode_poly_id(r);
        (self.tile_ref(it as usize), ip as usize)
    }

    pub(crate) fn tile_at(&self, it: usize) -> &Tile {
        self.tile_ref(it)
    }

    pub fn get_poly_flags(&self, r: PolyRef) -> Option<u16> {
        self.get_tile_and_poly_by_ref(r)
            .map(|(it, ip)| self.tile_ref(it).polys[ip].flags)
    }
}
