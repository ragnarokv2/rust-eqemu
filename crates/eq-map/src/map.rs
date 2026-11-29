//! Port of zone/map.cpp: .map loading (V1 raw triangles, V2 zlib-compressed terrain + models)
//! and the Z / line-of-sight queries zone code makes.

use crate::raycast::RaycastMesh;
use crate::vec::Vec3;
use crate::{Error, Reader, inflate_like_cpp};
use std::collections::HashMap;
use std::path::Path;

pub const BEST_Z_INVALID: f32 = -99999.0;

/// Zone values Map reads through globals in the C++: `zone->newzone_data.underworld`,
/// `zone->newzone_data.max_z` and `RuleI(Map, FindBestZHeightAdjust)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneLimits {
    pub underworld: f32,
    pub max_z: f32,
    pub find_best_z_height_adjust: i32,
}

impl Default for ZoneLimits {
    fn default() -> Self {
        // RuleI(Map, FindBestZHeightAdjust) defaults to 1
        Self {
            underworld: 0.0,
            max_z: 0.0,
            find_best_z_height_adjust: 1,
        }
    }
}

pub struct Map {
    mesh: RaycastMesh,
    pub limits: ZoneLimits,
    version: u32,
}

/// Map V2 caps (not in the C++, which allocates whatever the header says).
const MAX_INFLATED: u32 = 1 << 30;

impl Map {
    /// Map::LoadMapFile: `<maps>/base/<zone lowercased>.map`.
    pub fn load_map_file(maps_dir: &Path, zone: &str) -> Result<Map, Error> {
        Map::load(
            &maps_dir
                .join("base")
                .join(format!("{}.map", zone.to_ascii_lowercase())),
        )
    }

    /// Map::Load (without USE_MAP_MMFS, the default build).
    pub fn load(path: &Path) -> Result<Map, Error> {
        Map::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Map, Error> {
        let mut r = Reader::new(data);
        let version = r.u32()?;
        let (verts, indices) = match version {
            0x0100_0000 => load_v1(&mut r)?,
            0x0200_0000 => load_v2(&mut r)?,
            _ => return Err(Error::Format("unknown map version")),
        };
        let vcount = verts.len() / 3;
        if indices.iter().any(|&i| i as usize >= vcount) {
            return Err(Error::Format("map index out of range"));
        }
        Ok(Map {
            mesh: RaycastMesh::new(verts, indices),
            limits: ZoneLimits::default(),
            version: version >> 24,
        })
    }

    /// 1 or 2.
    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn mesh(&self) -> &RaycastMesh {
        &self.mesh
    }

    fn ray(&self, from: Vec3, to: Vec3, result: Option<&mut Vec3>) -> bool {
        match self.mesh.raycast(&from.to_array(), &to.to_array()) {
            Some(h) => {
                if let Some(r) = result {
                    *r = hit_location(&from, &h.dir, h.t);
                }
                true
            }
            None => false,
        }
    }

    /// Map::FindBestZ. Adds the height adjust rule to `start.z` (the caller sees it, like the C++).
    pub fn find_best_z(&self, start: &mut Vec3, result: Option<&mut Vec3>) -> f32 {
        let mut tmp = Vec3::ZERO;
        let result = result.unwrap_or(&mut tmp);
        start.z += self.limits.find_best_z_height_adjust as f32;
        let from = *start;
        let mut to = Vec3::new(start.x, start.y, BEST_Z_INVALID);
        let mut hit = self.ray(from, to, Some(result));
        if hit && self.limits.underworld != 0.0 && result.z < self.limits.underworld {
            hit = false;
        }
        if hit {
            return result.z;
        }
        to.z = -BEST_Z_INVALID;
        hit = self.ray(from, to, Some(result));
        if self.limits.max_z != 0.0 && result.z > self.limits.max_z {
            hit = false;
        }
        if hit { result.z } else { BEST_Z_INVALID }
    }

    /// Map::FindClosestZ: the nearer of the surfaces below and above.
    pub fn find_closest_z(&self, start: &Vec3, result: Option<&mut Vec3>) -> f32 {
        let mut tmp = Vec3::ZERO;
        let result = result.unwrap_or(&mut tmp);
        let mut closest = BEST_Z_INVALID;
        let from = *start;
        let mut to = Vec3::new(start.x, start.y, BEST_Z_INVALID);
        if self.ray(from, to, Some(result)) {
            closest = result.z;
        }
        to.z = -BEST_Z_INVALID;
        if self.ray(from, to, Some(result)) && (from.z - result.z).abs() < (closest - from.z).abs()
        {
            return result.z;
        }
        closest
    }

    /// Map::FindCeiling: the surface above, ignoring max_z.
    pub fn find_ceiling(&self, start: &Vec3, result: Option<&mut Vec3>) -> f32 {
        let mut tmp = Vec3::ZERO;
        let result = result.unwrap_or(&mut tmp);
        let to = Vec3::new(start.x, start.y, -BEST_Z_INVALID);
        if self.ray(*start, to, Some(result)) {
            result.z
        } else {
            BEST_Z_INVALID
        }
    }

    /// Map::FindGround: the surface below, honouring underworld.
    pub fn find_ground(&self, start: &Vec3, result: Option<&mut Vec3>) -> f32 {
        let mut tmp = Vec3::ZERO;
        let result = result.unwrap_or(&mut tmp);
        let to = Vec3::new(start.x, start.y, BEST_Z_INVALID);
        let mut hit = self.ray(*start, to, Some(result));
        if hit && self.limits.underworld != 0.0 && result.z < self.limits.underworld {
            hit = false;
        }
        if hit { result.z } else { BEST_Z_INVALID }
    }

    /// Map::LineIntersectsZone (`step` is unused, as in the C++).
    pub fn line_intersects_zone(
        &self,
        start: Vec3,
        end: Vec3,
        _step: f32,
        result: Option<&mut Vec3>,
    ) -> bool {
        self.ray(start, end, result)
    }

    /// Map::LineIntersectsZoneNoZLeaps: walks the line in `step_mag` steps and reports a hit if
    /// the ground under two consecutive steps differs by 12 or more, or if the whole line hits
    /// the mesh (the C++ re-tests the whole start..end line every step; the answer cannot change,
    /// so it is tested once).
    pub fn line_intersects_zone_no_z_leaps(
        &self,
        start: Vec3,
        end: Vec3,
        step_mag: f32,
        mut result: Option<&mut Vec3>,
    ) -> bool {
        let mut z = BEST_Z_INVALID;
        let mut cur = start;
        let mut step = end - start;
        let factor = step_mag / (step.x * step.x + step.y * step.y + step.z * step.z).sqrt();
        step = Vec3::new(step.x * factor, step.y * factor, step.z * factor);
        for s in [&mut step.x, &mut step.y, &mut step.z] {
            if *s > 0.0 && *s < 0.001 {
                *s = 0.001;
            }
        }
        for s in [&mut step.x, &mut step.y, &mut step.z] {
            if *s < 0.0 && *s > -0.001 {
                *s = -0.001;
            }
        }
        let mut first = true;
        while cur.x != end.x || cur.y != end.y || cur.z != end.z {
            let mut me = cur;
            let best_z = self.find_best_z(&mut me, None);
            let mut diff = best_z - z;
            diff = if diff < 0.0 { -diff } else { diff };
            if z <= BEST_Z_INVALID || best_z <= BEST_Z_INVALID || diff < 12.0 {
                z = best_z;
            } else {
                return true;
            }
            if first {
                first = false;
                if self.line_intersects_zone(start, end, step_mag, result.as_deref_mut()) {
                    return true;
                }
            }
            let before = cur;
            if cur.x != end.x {
                cur.x += step.x;
            }
            if cur.y != end.y {
                cur.y += step.y;
            }
            if cur.z != end.z {
                cur.z += step.z;
            }
            if (cur.x > end.x && end.x >= start.x)
                || (cur.x < end.x && end.x <= start.x)
                || step.x == 0.0
            {
                cur.x = end.x;
            }
            if (cur.y > end.y && end.y >= start.y)
                || (cur.y < end.y && end.y <= start.y)
                || step.y == 0.0
            {
                cur.y = end.y;
            }
            if (cur.z > end.z && end.z >= start.z)
                || (cur.z < end.z && end.z < start.z)
                || step.z == 0.0
            {
                cur.z = end.z;
            }
            // Fixed vs C++: a step too small to change a coordinate (|coord| > 32768 with the
            // 0.001 minimum step, or NaN input) loops forever in the C++.
            if bits(&cur) == bits(&before) {
                return false;
            }
        }
        false
    }

    /// Map::CheckLoS: true when nothing is between the two points.
    pub fn check_los(&self, myloc: Vec3, oloc: Vec3) -> bool {
        !self.ray(myloc, oloc, None)
    }

    /// Map::DoCollisionCheck: true on a hit; then `outnorm` is the face normal and `distance` the
    /// distance along the segment.
    pub fn do_collision_check(
        &self,
        myloc: Vec3,
        oloc: Vec3,
        outnorm: &mut Vec3,
        distance: &mut f32,
    ) -> bool {
        match self.mesh.raycast(&myloc.to_array(), &oloc.to_array()) {
            Some(h) => {
                *outnorm = Vec3::from_array(self.mesh.face_normal(h.tri));
                *distance = h.t;
                true
            }
            None => false,
        }
    }
}

fn bits(v: &Vec3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn hit_location(from: &Vec3, dir: &[f32; 3], t: f32) -> Vec3 {
    Vec3::new(
        from.x + dir[0] * t,
        from.y + dir[1] * t,
        from.z + dir[2] * t,
    )
}

/// Mob::CheckLosFN(glm::vec3, float, glm::vec3, float) from aggro.cpp: eye heights from the
/// sizes (6 when 0) times HEAD_POSITION 0.9 / SEE_POSITION 0.5, then CheckLoS.
pub fn check_los_fn(
    map: &Map,
    mut watcher: Vec3,
    size_watcher: f32,
    mut target: Vec3,
    size_target: f32,
) -> bool {
    watcher.z += (if size_watcher == 0.0 {
        6.0
    } else {
        size_watcher
    }) / 2.0
        * 0.9;
    target.z += (if size_target == 0.0 { 6.0 } else { size_target }) / 2.0 * 0.5;
    map.check_los(watcher, target)
}

fn load_v1(r: &mut Reader) -> Result<(Vec<f32>, Vec<u32>), Error> {
    let face_count = r.u32()?;
    let _node_count = r.u16()?;
    let _facelist_count = r.u32()?;
    // 3 vertices + 4 normal floats per face; checked up front instead of failing at EOF
    if (face_count as u64) * 52 > r.remaining() as u64 {
        return Err(Error::Truncated);
    }
    let mut verts = Vec::with_capacity(face_count as usize * 9);
    let mut indices = Vec::with_capacity(face_count as usize * 3);
    for _ in 0..face_count {
        for _ in 0..9 {
            verts.push(r.f32()?);
        }
        r.skip(16)?;
        let sz = (verts.len() / 3 - 3) as u32;
        indices.extend_from_slice(&[sz, sz + 1, sz + 2]);
    }
    Ok((verts, indices))
}

struct Model {
    verts: Vec<Vec3>,
    polys: Vec<(u32, u32, u32, u8)>,
}

fn load_v2(file: &mut Reader) -> Result<(Vec<f32>, Vec<u32>), Error> {
    let data_size = file.u32()?;
    let buffer_size = file.u32()?;
    if data_size == 0 {
        return Err(Error::Truncated); // fread of 0 bytes "fails" in the C++
    }
    if buffer_size > MAX_INFLATED {
        return Err(Error::Format("map buffer too large"));
    }
    let data = file.bytes(data_size as usize)?;
    // The C++ ignores InflateData's result: a short or corrupt stream leaves zeros behind.
    let buf = inflate_like_cpp(data, buffer_size as usize);
    let mut r = Reader::new(&buf);

    let vert_count = r.u32()?;
    let ind_count = r.u32()?;
    let nc_vert_count = r.u32()?;
    let nc_ind_count = r.u32()?;
    let model_count = r.u32()?;
    let plac_count = r.u32()?;
    let plac_group_count = r.u32()?;
    let tile_count = r.u32()?;
    let quads_per_tile = r.u32()?;
    let units_per_vertex = r.f32()?;

    let mut verts: Vec<Vec3> = Vec::with_capacity(r.capped(vert_count, 12));
    let mut indices: Vec<u32> = Vec::with_capacity(r.capped(ind_count, 4));
    for _ in 0..vert_count {
        verts.push(r.vec3()?);
    }
    for _ in 0..ind_count {
        indices.push(r.u32()?);
    }
    r.skip(nc_vert_count as usize * 12)?;
    r.skip(nc_ind_count as usize * 4)?;

    let mut models: HashMap<Vec<u8>, Model> = HashMap::new();
    for _ in 0..model_count {
        let name = r.cstr()?.to_vec();
        let vc = r.u32()?;
        let pc = r.u32()?;
        let mut m = Model {
            verts: Vec::with_capacity(r.capped(vc, 12)),
            polys: Vec::with_capacity(r.capped(pc, 13)),
        };
        for _ in 0..vc {
            m.verts.push(r.vec3()?);
        }
        for _ in 0..pc {
            let p = (r.u32()?, r.u32()?, r.u32()?, r.u8()?);
            if p.3 != 0 && [p.0, p.1, p.2].iter().any(|&v| v as usize >= m.verts.len()) {
                return Err(Error::Format("model poly vertex out of range"));
            }
            m.polys.push(p);
        }
        models.insert(name, m);
    }

    for _ in 0..plac_count {
        let name = r.cstr()?;
        let (x, y, z) = (r.f32()?, r.f32()?, r.f32()?);
        let (x_rot, y_rot, z_rot) = (r.f32()?, r.f32()?, r.f32()?);
        let (x_scale, y_scale, z_scale) = (r.f32()?, r.f32()?, r.f32()?);
        let Some(model) = models.get(name) else {
            continue;
        };
        for &(a, b, c, vis) in &model.polys {
            if vis == 0 {
                continue;
            }
            for vi in [a, b, c] {
                let mut v = model.verts[vi as usize];
                rotate_vertex(&mut v, x_rot, y_rot, z_rot);
                scale_vertex(&mut v, x_scale, y_scale, z_scale);
                translate_vertex(&mut v, x, y, z);
                verts.push(Vec3::new(v.y, v.x, v.z)); // x/y swapped
            }
            let n = verts.len() as u32;
            indices.extend_from_slice(&[n - 3, n - 2, n - 1]);
        }
    }

    const D2R: f32 = 3.14159;
    for _ in 0..plac_group_count {
        let (x, y, z) = (r.f32()?, r.f32()?, r.f32()?);
        let (x_rot, y_rot, z_rot) = (r.f32()?, r.f32()?, r.f32()?);
        let (x_scale, y_scale, z_scale) = (r.f32()?, r.f32()?, r.f32()?);
        let (x_tile, y_tile, z_tile) = (r.f32()?, r.f32()?, r.f32()?);
        let p_count = r.u32()?;
        for _ in 0..p_count {
            let name = r.cstr()?;
            let (p_x, p_y, p_z) = (r.f32()?, r.f32()?, r.f32()?);
            // `*(float*)buf * 3.14159f / 180`: float * float / int
            let p_x_rot = r.f32()? * D2R / 180.0;
            let p_y_rot = r.f32()? * D2R / 180.0;
            let p_z_rot = r.f32()? * D2R / 180.0;
            let (p_x_scale, p_y_scale, p_z_scale) = (r.f32()?, r.f32()?, r.f32()?);
            let Some(model) = models.get(name) else {
                continue;
            };
            for &(a, b, c, vis) in &model.polys {
                if vis == 0 {
                    continue;
                }
                let mut vs = [
                    model.verts[a as usize],
                    model.verts[b as usize],
                    model.verts[c as usize],
                ];
                for v in &mut vs {
                    scale_vertex(v, p_x_scale, p_y_scale, p_z_scale);
                    translate_vertex(v, p_x, p_y, p_z);
                    rotate_vertex(v, x_rot * D2R / 180.0, 0.0, 0.0);
                    rotate_vertex(v, 0.0, y_rot * D2R / 180.0, 0.0);
                }
                let mut correction = Vec3::new(p_x, p_y, p_z);
                rotate_vertex(&mut correction, x_rot * D2R / 180.0, 0.0, 0.0);
                for v in &mut vs {
                    translate_vertex(v, -correction.x, -correction.y, -correction.z);
                    rotate_vertex(v, p_x_rot, 0.0, 0.0);
                    rotate_vertex(v, 0.0, -p_y_rot, 0.0);
                    rotate_vertex(v, 0.0, 0.0, p_z_rot);
                    translate_vertex(v, correction.x, correction.y, correction.z);
                    rotate_vertex(v, 0.0, 0.0, z_rot * D2R / 180.0);
                    scale_vertex(v, x_scale, y_scale, z_scale);
                    translate_vertex(v, x_tile, y_tile, z_tile);
                    translate_vertex(v, x, y, z);
                }
                for v in vs {
                    verts.push(Vec3::new(v.y, v.x, v.z)); // x/y swapped
                }
                let n = verts.len() as u32;
                indices.extend_from_slice(&[n - 3, n - 2, n - 1]);
            }
        }
    }

    let qpt = quads_per_tile;
    // the C++ sizes these in uint32 before reading any tile; here they are sized (and checked
    // against the buffer) at the first non-flat tile, so a huge quads_per_tile cannot exhaust memory
    let ter_quad_count = (qpt as u64) * (qpt as u64);
    let ter_vert_count = (qpt as u64 + 1).saturating_mul(qpt as u64 + 1);
    let mut flags: Vec<u8> = Vec::new();
    let mut floats: Vec<f32> = Vec::new();
    let upv = units_per_vertex;
    for _ in 0..tile_count {
        let flat = r.u8()? != 0;
        let x = r.f32()?;
        let y = r.f32()?;
        if flat {
            let z = r.f32()?;
            let x2 = x + qpt as f32 * upv;
            let y3 = y + qpt as f32 * upv;
            let current_vert = verts.len() as u32 + 3;
            verts.push(Vec3::new(x, y, z));
            verts.push(Vec3::new(x2, y, z));
            verts.push(Vec3::new(x2, y3, z));
            verts.push(Vec3::new(x, y3, z));
            indices.extend_from_slice(&[current_vert, current_vert - 2, current_vert - 1]);
            indices.extend_from_slice(&[current_vert, current_vert - 3, current_vert - 2]);
            continue;
        }
        if ter_quad_count.saturating_add(ter_vert_count.saturating_mul(4)) > r.remaining() as u64 {
            return Err(Error::Truncated);
        }
        flags.resize(ter_quad_count as usize, 0);
        floats.resize(ter_vert_count as usize, 0.0);
        for f in flags.iter_mut() {
            *f = r.u8()?;
        }
        for f in floats.iter_mut() {
            *f = r.f32()?;
        }
        let mut row_number: i32 = -1;
        let mut cur_verts: HashMap<[u32; 3], u32> = HashMap::new();
        let qp = qpt as usize;
        for quad in 0..ter_quad_count as u32 {
            if quad % qpt == 0 {
                row_number += 1;
            }
            if flags[quad as usize] & 0x01 != 0 {
                continue;
            }
            let q = quad as usize;
            let row = row_number as usize;
            let v1x = x + row_number as f32 * upv;
            let v1y = y + (quad % qpt) as f32 * upv;
            let corners = [
                Vec3::new(v1x, v1y, floats[q + row]),
                Vec3::new(v1x + upv, v1y, floats[q + row + qp + 1]),
                Vec3::new(v1x + upv, v1y + upv, floats[q + row + qp + 2]),
                Vec3::new(v1x, v1y + upv, floats[q + row + 1]),
            ];
            let mut ids = [0u32; 4];
            for (k, c) in corners.iter().enumerate() {
                // std::map<tuple<float,float,float>> treats -0 and +0 as the same key
                let key = [key_bits(c.x), key_bits(c.y), key_bits(c.z)];
                ids[k] = *cur_verts.entry(key).or_insert_with(|| {
                    verts.push(*c);
                    verts.len() as u32 - 1
                });
            }
            let [i1, i2, i3, i4] = ids;
            indices.extend_from_slice(&[i4, i2, i3, i4, i1, i2]);
        }
    }

    let face_count = indices.len() / 3;
    indices.truncate(face_count * 3);
    let mut flat = Vec::with_capacity(verts.len() * 3);
    for v in verts {
        flat.extend_from_slice(&[v.x, v.y, v.z]);
    }
    Ok((flat, indices))
}

fn key_bits(f: f32) -> u32 {
    if f == 0.0 { 0 } else { f.to_bits() }
}

fn rotate_vertex(v: &mut Vec3, rx: f32, ry: f32, rz: f32) {
    let mut nv = *v;
    nv.y = (rx.cos() * v.y) - (rx.sin() * v.z);
    nv.z = (rx.sin() * v.y) + (rx.cos() * v.z);
    *v = nv;
    nv.x = (ry.cos() * v.x) + (ry.sin() * v.z);
    nv.z = -(ry.sin() * v.x) + (ry.cos() * v.z);
    *v = nv;
    nv.x = (rz.cos() * v.x) - (rz.sin() * v.y);
    nv.y = (rz.sin() * v.x) + (rz.cos() * v.y);
    *v = nv;
}

fn scale_vertex(v: &mut Vec3, sx: f32, sy: f32, sz: f32) {
    v.x *= sx;
    v.y *= sy;
    v.z *= sz;
}

fn translate_vertex(v: &mut Vec3, tx: f32, ty: f32, tz: f32) {
    v.x += tx;
    v.y += ty;
    v.z += tz;
}
