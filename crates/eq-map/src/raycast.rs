//! Port of zone/raycast_mesh.cpp (John W. Ratcliff's AABB tree, MIT, as modified by EQEmu).
//!
//! Same tree (same split rule, node order and leaf layout) and the same float operations, so a
//! ray hits the same triangle at the same distance as the C++. The C++ marks each triangle with a
//! per-ray frame counter so a triangle in two leaves is tested once; testing it twice gives the
//! same `t` and is never accepted twice (`t == nearest && tri < nearest_tri` is false for the
//! same triangle), so the counter is dropped and `raycast` takes `&self`.

const TRI_EOF: u32 = 0xFFFF_FFFF;
const RAYAABB_EPSILON: f32 = 0.00001;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    fn include(&mut self, v: &[f32]) {
        for i in 0..3 {
            if v[i] < self.min[i] {
                self.min[i] = v[i];
            }
            if v[i] > self.max[i] {
                self.max[i] = v[i];
            }
        }
    }
    fn set(&mut self, v: &[f32]) {
        self.min.copy_from_slice(&v[..3]);
        self.max.copy_from_slice(&v[..3]);
    }
    fn clip_code(&self, p: &[f32]) -> u32 {
        let mut ret = 0;
        for a in 0..3 {
            if p[a] < self.min[a] {
                ret |= 1 << (a * 2);
            } else if p[a] > self.max[a] {
                ret |= 2 << (a * 2);
            }
        }
        ret
    }
    /// containsTriangleExact: (inside, orCode)
    fn contains_triangle_exact(&self, p1: &[f32], p2: &[f32], p3: &[f32]) -> (bool, u32) {
        let (c1, c2, c3) = (self.clip_code(p1), self.clip_code(p2), self.clip_code(p3));
        ((c1 & c2 & c3) == 0, c1 | c2 | c3)
    }
    fn clamp(&mut self, b: &Bounds) {
        for i in 0..3 {
            if self.min[i] < b.min[i] {
                self.min[i] = b.min[i];
            }
            if self.max[i] > b.max[i] {
                self.max[i] = b.max[i];
            }
        }
    }
}

struct Node {
    bounds: Bounds,
    left: u32,
    right: u32,
    leaf: u32,
}

pub struct RaycastMesh {
    verts: Vec<f32>,
    indices: Vec<u32>,
    nodes: Vec<Node>,
    leaf_tris: Vec<u32>,
    face_normals: std::sync::OnceLock<Vec<f32>>,
}

/// A ray hit: distance along the ray and the triangle hit.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub t: f32,
    pub tri: u32,
    pub dir: [f32; 3],
}

impl RaycastMesh {
    /// createRaycastMesh with the default maxDepth 15, minLeafSize 4, minAxisSize 0.01.
    /// `indices` must index `verts` (3 floats per vertex); the map loader checks that.
    pub(crate) fn new(verts: Vec<f32>, indices: Vec<u32>) -> Self {
        let tcount = indices.len() / 3;
        let mut m = RaycastMesh {
            verts,
            indices,
            nodes: Vec::new(),
            leaf_tris: Vec::new(),
            face_normals: std::sync::OnceLock::new(),
        };
        // The C++ reads vertex 0 even for an empty mesh (garbage bounds); an empty mesh has no
        // triangles, so its bounds never matter.
        let mut root = Bounds::default();
        if m.verts.len() >= 3 {
            root.set(&m.verts[0..3]);
            for v in m.verts.as_chunks::<3>().0.iter().skip(1) {
                root.include(v);
            }
        }
        m.nodes.push(Node {
            bounds: root,
            left: NONE,
            right: NONE,
            leaf: TRI_EOF,
        });
        let tris: Vec<u32> = (0..tcount as u32).collect();
        m.split(0, &tris, 0, 15, 4, 0.01);
        m
    }

    pub fn vertex_count(&self) -> usize {
        self.verts.len() / 3
    }
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn vertices(&self) -> &[f32] {
        &self.verts
    }
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    fn tri(&self, t: u32) -> (&[f32], &[f32], &[f32]) {
        let i = t as usize * 3;
        let v = |k: usize| {
            let o = self.indices[i + k] as usize * 3;
            &self.verts[o..o + 3]
        };
        (v(0), v(1), v(2))
    }

    #[allow(clippy::too_many_arguments)]
    fn split(
        &mut self,
        node: usize,
        tris: &[u32],
        depth: u32,
        max_depth: u32,
        min_leaf: u32,
        min_axis: f32,
    ) {
        let b = self.nodes[node].bounds;
        let dx = b.max[0] - b.min[0];
        let dy = b.max[1] - b.min[1];
        let dz = b.max[2] - b.min[2];
        let mut axis = 0;
        let mut laxis = dx;
        if dy > dx {
            axis = 1;
            laxis = dy;
        }
        if dz > dx && dz > dy {
            axis = 2;
            laxis = dz;
        }
        let count = tris.len() as u32;
        if count < min_leaf || depth >= max_depth || laxis < min_axis {
            self.nodes[node].leaf = self.leaf_tris.len() as u32;
            self.leaf_tris.push(count);
            self.leaf_tris.extend_from_slice(tris);
            return;
        }
        let center = [
            (b.min[0] + b.max[0]) * 0.5,
            (b.min[1] + b.max[1]) * 0.5,
            (b.min[2] + b.max[2]) * 0.5,
        ];
        let mut b1 = b;
        let mut b2 = b;
        b1.max[axis] = center[axis];
        b2.min[axis] = center[axis];

        let mut left_b = Bounds::default();
        let mut right_b = Bounds::default();
        let mut left = Vec::new();
        let mut right = Vec::new();
        for &t in tris {
            let (p1, p2, p3) = self.tri(t);
            let (in1, or_code) = b1.contains_triangle_exact(p1, p2, p3);
            if in1 {
                if left.is_empty() {
                    left_b.set(p1);
                }
                left_b.include(p1);
                left_b.include(p2);
                left_b.include(p3);
                left.push(t);
            }
            // C++: `orCode && b2.containsTriangleExact(...)`; orCode is 0xFFFFFFFF never here
            if or_code != 0 && b2.contains_triangle_exact(p1, p2, p3).0 {
                if right.is_empty() {
                    right_b.set(p1);
                }
                right_b.include(p1);
                right_b.include(p2);
                right_b.include(p3);
                right.push(t);
            }
        }
        if !left.is_empty() {
            left_b.clamp(&b1);
            let n = self.nodes.len();
            self.nodes.push(Node {
                bounds: left_b,
                left: NONE,
                right: NONE,
                leaf: TRI_EOF,
            });
            self.nodes[node].left = n as u32;
            self.split(n, &left, depth + 1, max_depth, min_leaf, min_axis);
        }
        if !right.is_empty() {
            right_b.clamp(&b2);
            let n = self.nodes.len();
            self.nodes.push(Node {
                bounds: right_b,
                left: NONE,
                right: NONE,
                leaf: TRI_EOF,
            });
            self.nodes[node].right = n as u32;
            self.split(n, &right, depth + 1, max_depth, min_leaf, min_axis);
        }
    }

    /// RaycastMesh::raycast: the nearest triangle hit on the segment from..to, if any.
    pub fn raycast(&self, from: &[f32; 3], to: &[f32; 3]) -> Option<Hit> {
        let mut dir = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let distance = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        if distance < 0.000_000_000_1 {
            return None;
        }
        let recip = 1.0 / distance;
        dir[0] *= recip;
        dir[1] *= recip;
        dir[2] *= recip;
        let mut nearest = distance;
        let mut nearest_tri = TRI_EOF;
        let mut hit = false;
        self.raycast_node(0, from, &dir, &mut nearest, &mut nearest_tri, &mut hit);
        hit.then_some(Hit {
            t: nearest,
            tri: nearest_tri,
            dir,
        })
    }

    fn raycast_node(
        &self,
        n: usize,
        from: &[f32; 3],
        dir: &[f32; 3],
        nearest: &mut f32,
        nearest_tri: &mut u32,
        hit: &mut bool,
    ) {
        let node = &self.nodes[n];
        if !intersect_line_segment_aabb(&node.bounds, from, dir, *nearest) {
            return;
        }
        if node.leaf != TRI_EOF {
            let start = node.leaf as usize;
            let count = self.leaf_tris[start] as usize;
            for &tri in &self.leaf_tris[start + 1..start + 1 + count] {
                let (p1, p2, p3) = self.tri(tri);
                if let Some(t) = ray_intersects_triangle(from, dir, p1, p2, p3) {
                    let accept = t == *nearest && tri < *nearest_tri;
                    if t < *nearest || accept {
                        *nearest = t;
                        *nearest_tri = tri;
                        *hit = true;
                    }
                }
            }
        } else {
            if node.left != NONE {
                self.raycast_node(node.left as usize, from, dir, nearest, nearest_tri, hit);
            }
            if node.right != NONE {
                self.raycast_node(node.right as usize, from, dir, nearest, nearest_tri, hit);
            }
        }
    }

    /// getFaceNormal: computePlane(p3, p2, p1) of the triangle (computed once for the mesh).
    pub fn face_normal(&self, tri: u32) -> [f32; 3] {
        let normals = self.face_normals.get_or_init(|| {
            let mut n = Vec::with_capacity(self.indices.len());
            for t in 0..self.triangle_count() as u32 {
                let (p1, p2, p3) = self.tri(t);
                n.extend_from_slice(&compute_plane(p3, p2, p1));
            }
            n
        });
        let i = tri as usize * 3;
        [normals[i], normals[i + 1], normals[i + 2]]
    }
}

fn intersect_ray_aabb(
    min: &[f32; 3],
    max: &[f32; 3],
    origin: &[f32; 3],
    dir: &[f32; 3],
    coord: &mut [f32; 3],
) -> bool {
    let mut inside = true;
    let mut max_t = [-1.0f32; 3];
    for i in 0..3 {
        if origin[i] < min[i] {
            coord[i] = min[i];
            inside = false;
            if dir[i].to_bits() != 0 {
                max_t[i] = (min[i] - origin[i]) / dir[i];
            }
        } else if origin[i] > max[i] {
            coord[i] = max[i];
            inside = false;
            if dir[i].to_bits() != 0 {
                max_t[i] = (max[i] - origin[i]) / dir[i];
            }
        }
    }
    if inside {
        *coord = *origin;
        return true;
    }
    let mut which = 0;
    if max_t[1] > max_t[which] {
        which = 1;
    }
    if max_t[2] > max_t[which] {
        which = 2;
    }
    if max_t[which].to_bits() & 0x8000_0000 != 0 {
        return false;
    }
    for i in 0..3 {
        if i != which {
            coord[i] = origin[i] + max_t[which] * dir[i];
            if coord[i] < min[i] - RAYAABB_EPSILON || coord[i] > max[i] + RAYAABB_EPSILON {
                return false;
            }
        }
    }
    true
}

fn intersect_line_segment_aabb(b: &Bounds, p1: &[f32; 3], dir: &[f32; 3], dist: f32) -> bool {
    if dist > RAYAABB_EPSILON {
        let mut sect = [0.0f32; 3];
        if intersect_ray_aabb(&b.min, &b.max, p1, dir, &mut sect) {
            let dx = p1[0] - sect[0];
            let dy = p1[1] - sect[1];
            let dz = p1[2] - sect[2];
            let d = dx * dx + dy * dy + dz * dz;
            return d < dist * dist;
        }
    }
    false
}

fn sub(a: &[f32], b: &[f32]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(b: &[f32], c: &[f32]) -> [f32; 3] {
    [
        b[1] * c[2] - c[1] * b[2],
        b[2] * c[0] - c[2] * b[0],
        b[0] * c[1] - c[0] * b[1],
    ]
}
fn dot(v: &[f32], q: &[f32]) -> f32 {
    v[0] * q[0] + v[1] * q[1] + v[2] * q[2]
}

fn ray_intersects_triangle(
    p: &[f32; 3],
    d: &[f32; 3],
    v0: &[f32],
    v1: &[f32],
    v2: &[f32],
) -> Option<f32> {
    let e1 = sub(v1, v0);
    let e2 = sub(v2, v0);
    let h = cross(d, &e2);
    let a = dot(&e1, &h);
    // the C++ compares against double literals
    if (a as f64) > -0.00001 && (a as f64) < 0.00001 {
        return None;
    }
    let f = 1.0 / a;
    let s = sub(p, v0);
    let u = f * dot(&s, &h);
    if u < 0.0 || u > 1.0 {
        return None;
    }
    let q = cross(&s, &e1);
    let v = f * dot(d, &q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * dot(&e2, &q);
    (t > 0.0).then_some(t)
}

fn compute_plane(a: &[f32], b: &[f32], c: &[f32]) -> [f32; 3] {
    let vx = b[0] - c[0];
    let vy = b[1] - c[1];
    let vz = b[2] - c[2];
    let wx = a[0] - b[0];
    let wy = a[1] - b[1];
    let wz = a[2] - b[2];
    let vw_x = vy * wz - vz * wy;
    let vw_y = vz * wx - vx * wz;
    let vw_z = vx * wy - vy * wx;
    let mut mag = (vw_x * vw_x + vw_y * vw_y + vw_z * vw_z).sqrt();
    if mag < 0.000001 {
        mag = 0.0;
    } else {
        mag = 1.0 / mag;
    }
    [vw_x * mag, vw_y * mag, vw_z * mag]
}
