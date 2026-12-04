//! Port of zone/pathfinder_interface.*, pathfinder_null.*, pathfinder_nav_mesh.* and
//! pathfinder_waypoint.*.

use crate::detour::{
    self, DT_STRAIGHTPATH_ALL_CROSSINGS, DT_STRAIGHTPATH_AREA_CROSSINGS,
    DT_STRAIGHTPATH_OFFMESH_CONNECTION, NavMesh, NavMeshParams, NavMeshQuery, PolyRef, QueryFilter,
    status_failed,
};
use crate::position::distance_squared;
use crate::vec::Vec3;
use crate::{Error, Reader, inflate_like_cpp};
use std::path::Path as FsPath;

pub const PATHING_NORMAL: i32 = 1;
pub const PATHING_WATER: i32 = 2;
pub const PATHING_LAVA: i32 = 4;
pub const PATHING_ZONE_LINE: i32 = 8;
pub const PATHING_PVP: i32 = 16;
pub const PATHING_SLIME: i32 = 32;
pub const PATHING_ICE: i32 = 64;
pub const PATHING_VWATER: i32 = 128;
pub const PATHING_GENERAL_AREA: i32 = 256;
pub const PATHING_PORTAL: i32 = 512;
pub const PATHING_PREFER: i32 = 1024;
pub const PATHING_DISABLED: i32 = 2048;
pub const PATHING_ALL: i32 = 65535;
pub const PATHING_NOT_DISABLED: i32 = PATHING_ALL ^ PATHING_DISABLED;

/// RuleI(Pathing, MaxNavmeshNodes) default.
pub const DEFAULT_MAX_NAVMESH_NODES: i32 = 4092;
/// RuleR(Pathing, NavmeshStepSize) default (what `#path show` uses).
pub const DEFAULT_NAVMESH_STEP_SIZE: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathfinderOptions {
    pub flags: i32,
    pub smooth_path: bool,
    pub step_size: f32,
    pub flag_cost: [f32; 10],
    pub offset: f32,
}

impl Default for PathfinderOptions {
    fn default() -> Self {
        PathfinderOptions {
            flags: PATHING_NOT_DISABLED,
            smooth_path: true,
            step_size: 10.0,
            flag_cost: [1.0, 3.0, 5.0, 1.0, 2.0, 2.0, 4.0, 1.0, 0.1, 0.1],
            offset: 3.25,
        }
    }
}

/// IPathNode: a position, or a teleport marker (whose pos is the zero vector).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathNode {
    pub pos: Vec3,
    pub teleport: bool,
}

impl PathNode {
    pub fn at(pos: Vec3) -> Self {
        PathNode {
            pos,
            teleport: false,
        }
    }
    pub fn teleport() -> Self {
        PathNode {
            pos: Vec3::ZERO,
            teleport: true,
        }
    }
}

pub type Path = Vec<PathNode>;

/// IPathfinder. `partial`/`stuck` are in-out like the C++ references: FindRoute/FindPath set
/// `partial` but only ever set `stuck` to true (the caller's value is kept otherwise).
pub trait Pathfinder {
    fn find_route(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        flags: i32,
    ) -> Path;
    fn find_path(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        opts: &PathfinderOptions,
    ) -> Path;
    /// `frand` stands for `zone->random.Real(0.0, 1.0)` cast to float.
    fn get_random_location(
        &mut self,
        start: &Vec3,
        flags: i32,
        frand: &mut dyn FnMut() -> f32,
    ) -> Vec3;
}

/// IPathfinder::Load: the navmesh pathfinder when `<server>/maps/nav/<zone>.nav` exists (even
/// if it fails to load, as in the C++), else the null pathfinder. The zone name is used as given.
pub fn load(server_dir: &FsPath, zone: &str) -> Box<dyn Pathfinder> {
    let path = server_dir
        .join("maps")
        .join("nav")
        .join(format!("{zone}.nav"));
    if std::fs::metadata(&path).is_ok() {
        Box::new(PathfinderNavmesh::new(&path))
    } else {
        Box::new(PathfinderNull)
    }
}

pub struct PathfinderNull;

impl Pathfinder for PathfinderNull {
    fn find_route(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        _flags: i32,
    ) -> Path {
        *partial = false;
        *stuck = false;
        vec![PathNode::at(*start), PathNode::at(*end)]
    }
    fn find_path(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        _opts: &PathfinderOptions,
    ) -> Path {
        *partial = false;
        *stuck = false;
        vec![PathNode::at(*start), PathNode::at(*end)]
    }
    fn get_random_location(
        &mut self,
        _start: &Vec3,
        _flags: i32,
        _frand: &mut dyn FnMut() -> f32,
    ) -> Vec3 {
        Vec3::ZERO
    }
}

pub struct PathfinderNavmesh {
    nav: Option<NavMesh>,
    query: Option<NavMeshQuery>,
    pub max_navmesh_nodes: i32,
}

/// PathfinderNavmesh::Load: "EQNAVMESH", version 2, zlib data of
/// `u32 tile count, dtNavMeshParams, { u32 tile ref, u32 size, tile data }...`.
pub fn load_navmesh(path: &FsPath) -> Result<NavMesh, Error> {
    navmesh_from_bytes(&std::fs::read(path)?)
}

pub fn navmesh_from_bytes(file: &[u8]) -> Result<NavMesh, Error> {
    let mut r = Reader::new(file);
    if r.bytes(9)? != b"EQNAVMESH" {
        return Err(Error::Format("bad navmesh magic"));
    }
    if r.u32()? != 2 {
        return Err(Error::Format("unsupported navmesh version"));
    }
    let data_size = r.u32()?;
    let buffer_size = r.u32()?;
    if data_size == 0 {
        return Err(Error::Truncated);
    }
    if buffer_size > 1 << 30 {
        return Err(Error::Format("navmesh buffer too large"));
    }
    let data = r.bytes(data_size as usize)?;
    let buf = inflate_like_cpp(data, buffer_size as usize);
    let mut b = Reader::new(&buf);
    let tiles = b.u32()?;
    let params = NavMeshParams {
        orig: [b.f32()?, b.f32()?, b.f32()?],
        tile_width: b.f32()?,
        tile_height: b.f32()?,
        max_tiles: b.i32()?,
        max_polys: b.i32()?,
    };
    let mut nav = NavMesh::new(&params).map_err(|_| Error::Format("navmesh init failed"))?;
    for _ in 0..tiles {
        let tile_ref = b.u32()?;
        let size = b.u32()? as i32;
        if tile_ref == 0 || size == 0 {
            return Err(Error::Format("navmesh tile without ref or data"));
        }
        if size < 0 {
            return Err(Error::Format("navmesh tile size"));
        }
        let tile = b.bytes(size as usize)?;
        // like the C++, a tile Detour refuses (bad magic, occupied slot...) is skipped
        let status = nav.add_tile(tile, tile_ref)?;
        if status_failed(status) {
            eprintln!(
                "eq-map: navmesh tile ref {tile_ref} dropped (Detour status {status:#x}); the mesh is partial"
            );
        }
    }
    Ok(nav)
}

impl PathfinderNavmesh {
    /// The constructor: a file that fails to load leaves no mesh, and every query then returns
    /// an empty path (the C++ behaviour). Use [`load_navmesh`] to see the error.
    pub fn new(path: &FsPath) -> Self {
        Self::from_mesh(load_navmesh(path).ok())
    }

    pub fn from_mesh(nav: Option<NavMesh>) -> Self {
        PathfinderNavmesh {
            nav,
            query: None,
            max_navmesh_nodes: DEFAULT_MAX_NAVMESH_NODES,
        }
    }

    pub fn mesh(&self) -> Option<&NavMesh> {
        self.nav.as_ref()
    }

    fn filter(flags: i32, costs: [f32; 10]) -> QueryFilter {
        let mut f = QueryFilter {
            include_flags: flags as u16,
            ..Default::default()
        };
        for (area, cost) in [0usize, 1, 2, 4, 5, 6, 7, 8, 9, 10].into_iter().zip(costs) {
            f.area_cost[area] = cost;
        }
        f
    }

    /// GetPolyHeightOnPath: the first detail triangle (of any poly on the path) under `pos`.
    fn poly_height_on_path(nav: &NavMesh, path: &[PolyRef], pos: &[f32; 3]) -> Option<f32> {
        for &r in path {
            // GetPolyHeightNoConnections
            let Some((it, ip)) = nav.get_tile_and_poly_by_ref(r) else {
                continue;
            };
            let tile = nav.tile(it).expect("valid ref");
            if tile.polys[ip].poly_type() == detour::DT_POLYTYPE_OFFMESH_CONNECTION {
                continue;
            }
            for j in 0..tile.detail_meshes[ip].tri_count as usize {
                let (v, _) = tile.detail_tri(ip, j);
                if let Some(h) = crate::detour::closest_height(pos, &v) {
                    return Some(h);
                }
            }
        }
        None
    }

    /// The shared start of FindRoute / FindPath: init, nearest polys, findPath and the end point.
    #[allow(clippy::too_many_arguments)]
    fn corridor(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        filter: &QueryFilter,
        ext: [f32; 3],
        max_path: usize,
        partial: &mut bool,
        stuck: &mut bool,
    ) -> Option<([f32; 3], [f32; 3], Vec<PolyRef>)> {
        let nav = self.nav.as_ref()?;
        let query = self.query.get_or_insert_with(NavMeshQuery::new);
        query.init(self.max_navmesh_nodes);
        let cur = [start.x, start.z, start.y];
        let dest = [end.x, end.z, end.y];
        // Fixed vs C++: when findNearestPoly fails (non-finite input) the C++ reads an
        // uninitialised ref; here it is 0 (no path).
        let start_ref = query
            .find_nearest_poly(nav, &cur, &ext, filter)
            .map(|r| r.0)
            .unwrap_or(0);
        let end_ref = query
            .find_nearest_poly(nav, &dest, &ext, filter)
            .map(|r| r.0)
            .unwrap_or(0);
        if start_ref == 0 || end_ref == 0 {
            return None;
        }
        let (_, path) = query.find_path(nav, start_ref, end_ref, &cur, &dest, filter, max_path);
        let mut epos = dest;
        if let Some(&last) = path.last()
            && last != end_ref
        {
            if let Ok((p, _)) = query.closest_point_on_poly(nav, last, &dest) {
                epos = p;
            }
            *partial = true;
            let d = distance_squared(&Vec3::from_array(epos), &Vec3::from_array(cur));
            if d < 10000.0 {
                *stuck = true;
            }
        }
        Some((cur, epos, path))
    }
}

impl Pathfinder for PathfinderNavmesh {
    fn find_route(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        flags: i32,
    ) -> Path {
        *partial = false;
        if self.nav.is_none() {
            return Vec::new();
        }
        let filter = Self::filter(flags, [1.0, 3.0, 5.0, 1.0, 2.0, 2.0, 4.0, 1.0, 0.1, 0.1]);
        let Some((cur, epos, path)) =
            self.corridor(start, end, &filter, [5.0, 100.0, 5.0], 1024, partial, stuck)
        else {
            return Vec::new();
        };
        let nav = self.nav.as_ref().expect("checked");
        let query = self.query.as_ref().expect("created in corridor");
        if !path.is_empty() {
            let (status, sp) = query.find_straight_path(
                nav,
                &cur,
                &epos,
                &path,
                2048,
                DT_STRAIGHTPATH_AREA_CROSSINGS,
            );
            if status_failed(status) {
                return Vec::new();
            }
            if !sp.points.is_empty() {
                let mut route = Vec::new();
                for (p, r) in sp.points.iter().zip(&sp.refs) {
                    route.push(PathNode::at(Vec3::new(p[0], p[2], p[1])));
                    if nav.get_poly_flags(*r).is_some_and(|f| f & 512 != 0) {
                        route.push(PathNode::teleport());
                    }
                }
                return route;
            }
        }
        vec![PathNode::at(*end)]
    }

    fn find_path(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        opts: &PathfinderOptions,
    ) -> Path {
        *partial = false;
        if self.nav.is_none() {
            return Vec::new();
        }
        let filter = Self::filter(opts.flags, opts.flag_cost);
        let Some((cur, epos, path)) = self.corridor(
            start,
            end,
            &filter,
            [10.0, 200.0, 10.0],
            256,
            partial,
            stuck,
        ) else {
            return Vec::new();
        };
        if path.is_empty() {
            return Vec::new();
        }
        let nav = self.nav.as_ref().expect("checked");
        let query = self.query.as_ref().expect("created in corridor");
        // Fixed vs C++: the C++ passes 2048 as the size of 256-entry stack arrays; here they
        // really hold 2048.
        let (status, sp) = query.find_straight_path(
            nav,
            &cur,
            &epos,
            &path,
            2048,
            DT_STRAIGHTPATH_AREA_CROSSINGS | DT_STRAIGHTPATH_ALL_CROSSINGS,
        );
        if status_failed(status) || sp.points.is_empty() {
            return Vec::new();
        }
        let mut pts = sp.points.clone();
        let flags = &sp.flags;
        let refs = &sp.refs;
        let n = pts.len();
        let mut route = Vec::new();
        if !opts.smooth_path {
            for i in 0..n {
                route.push(PathNode::at(Vec3::new(pts[i][0], pts[i][2], pts[i][1])));
                if nav.get_poly_flags(refs[i]).is_some_and(|f| f & 512 != 0) {
                    route.push(PathNode::teleport());
                }
            }
            return route;
        }
        if flags[0] & DT_STRAIGHTPATH_OFFMESH_CONNECTION == 0
            && let Some(h) = Self::poly_height_on_path(nav, &path, &pts[0])
        {
            // modifies straight_path[0] in place, which the first segment below starts from
            pts[0][1] = h + opts.offset;
        }
        route.push(PathNode::at(Vec3::new(pts[0][0], pts[0][2], pts[0][1])));
        for i in 0..n - 1 {
            if flags[i] & DT_STRAIGHTPATH_OFFMESH_CONNECTION != 0 {
                let p2 = pts[i + 1];
                route.push(PathNode::at(Vec3::new(p2[0], p2[2], p2[1])));
                if nav.get_poly_flags(refs[i]).is_some_and(|f| f & 512 != 0) {
                    route.push(PathNode::teleport());
                }
                continue;
            }
            let p1 = Vec3::from_array(pts[i]);
            let p2 = Vec3::from_array(pts[i + 1]);
            let dist = p1.distance(p2);
            let dir = (p2 - p1).normalize();
            let mut total = 0.0f32;
            while total < dist {
                let mut current;
                let dist_to_move = opts.step_size;
                let ff = opts.step_size / 2.0;
                if total + dist_to_move + ff >= dist || total + dist_to_move <= total {
                    // Fixed vs C++: a step that no longer moves `total` (step_size <= 0, or a
                    // segment so long that total + step == total) loops forever in the C++,
                    // pushing nodes until memory runs out; here it ends the segment.
                    current = p2;
                    total = dist;
                } else {
                    total += dist_to_move;
                    current = p1 + dir * total;
                }
                if let Some(h) = Self::poly_height_on_path(nav, &path, &current.to_array()) {
                    current.y = h + opts.offset;
                }
                route.push(PathNode::at(Vec3::new(current.x, current.z, current.y)));
            }
        }
        route
    }

    fn get_random_location(
        &mut self,
        start: &Vec3,
        flags: i32,
        frand: &mut dyn FnMut() -> f32,
    ) -> Vec3 {
        if start.x == 0.0 && start.y as f64 == 0.0 {
            return Vec3::ZERO;
        }
        let Some(nav) = self.nav.as_ref() else {
            return Vec3::ZERO;
        };
        let query = self.query.get_or_insert_with(|| {
            let mut q = NavMeshQuery::new();
            q.init(self.max_navmesh_nodes);
            q
        });
        let filter = Self::filter(flags, [1.0, 3.0, 5.0, 1.0, 2.0, 2.0, 4.0, 1.0, 0.1, 0.1]);
        let cur = [start.x, start.z, start.y];
        let start_ref = query
            .find_nearest_poly(nav, &cur, &[5.0, 100.0, 5.0], &filter)
            .map(|r| r.0)
            .unwrap_or(0);
        if start_ref == 0 {
            return Vec3::ZERO;
        }
        match query.find_random_point_around_circle(nav, start_ref, &cur, 100.0, &filter, frand) {
            Ok((_, p)) => Vec3::new(p[0], p[2], p[1]),
            Err(_) => Vec3::ZERO,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Waypoint pathfinder (.path files). Not built into zone.exe (it is missing from
// zone/CMakeLists.txt and does not implement FindPath); ported for completeness.

#[derive(Clone, Copy, Debug)]
pub struct WaypointEdge {
    pub distance: f32,
    pub teleport: bool,
    pub door_id: i32,
}

#[derive(Clone, Debug)]
pub struct WaypointNode {
    pub id: i32,
    pub v: Vec3,
    pub best_z: f32,
    /// std::map<int, Edge>: sorted by target id
    pub edges: std::collections::BTreeMap<i32, WaypointEdge>,
}

pub struct PathfinderWaypoint {
    pub nodes: Vec<WaypointNode>,
    /// adjacency (target, weight) per vertex, in boost add_edge order
    graph: Vec<Vec<(usize, f32)>>,
}

impl PathfinderWaypoint {
    pub fn load(path: &FsPath) -> Result<Self, Error> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Load / LoadV2 / LoadV3. Fixed vs C++: short reads are errors (the C++ never checks fread)
    /// and edge targets outside the node list are errors (out-of-bounds in the C++ graph).
    pub fn from_bytes(data: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(data);
        if r.bytes(9)? != b"EQEMUPATH" {
            return Err(Error::Format("bad path file magic"));
        }
        let version = r.u32()?;
        let count = r.u32()?;
        let mut nodes = Vec::new();
        match version {
            2 => {
                // pack(1) PathNode: u16 id, vec3, bestz, 50 x { i16 id, f32 distance, u8 teleport, i16 door }
                if count as u64 * (2 + 12 + 4 + 50 * 9) > r.remaining() as u64 {
                    return Err(Error::Truncated);
                }
                let max_id = count as i32 - 1;
                let mut raw = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let _id = r.u16()?;
                    let v = r.vec3()?;
                    let best_z = r.f32()?;
                    let mut neis = Vec::with_capacity(50);
                    for _ in 0..50 {
                        let id = r.u16()? as i16;
                        let distance = r.f32()?;
                        let teleport = r.u8()?;
                        let door = r.u16()? as i16;
                        neis.push((id, distance, teleport, door));
                    }
                    raw.push((v, best_z, neis));
                }
                for (i, (v, best_z, neis)) in raw.into_iter().enumerate() {
                    let mut node = WaypointNode {
                        id: i as i32,
                        v,
                        best_z,
                        edges: Default::default(),
                    };
                    for (id, distance, teleport, door) in neis {
                        if id as i32 > max_id {
                            // the C++ logs it, marks the file invalid and still adds the edge
                            return Err(Error::Format("path node neighbour out of range"));
                        }
                        if id > 0 {
                            node.edges.insert(
                                id as i32,
                                WaypointEdge {
                                    distance,
                                    teleport: teleport != 0,
                                    door_id: door as i32,
                                },
                            );
                        }
                    }
                    nodes.push(node);
                }
            }
            3 => {
                let edge_count = r.u32()?;
                if count as u64 * 20 > r.remaining() as u64 {
                    return Err(Error::Truncated);
                }
                for _ in 0..count {
                    let id = r.u32()?;
                    let v = r.vec3()?;
                    let best_z = r.f32()?;
                    nodes.push(WaypointNode {
                        id: id as i32,
                        v,
                        best_z,
                        edges: Default::default(),
                    });
                }
                for _ in 0..edge_count {
                    let from = r.u32()? as usize;
                    let to = r.u32()?;
                    let teleport = r.u8()? as i8;
                    let distance = r.f32()?;
                    let door_id = r.i32()?;
                    let n = nodes
                        .get_mut(from)
                        .ok_or(Error::Format("path edge out of range"))?;
                    n.edges.insert(
                        to as i32,
                        WaypointEdge {
                            distance,
                            teleport: teleport > 0,
                            door_id,
                        },
                    );
                }
            }
            _ => return Err(Error::Format("unsupported path file version")),
        }
        // BuildGraph: vertex per node (vecS), edges node.id -> target in map order
        let nv = nodes.len();
        let mut graph = vec![Vec::new(); nv];
        for n in &nodes {
            for (&to, e) in &n.edges {
                if n.id < 0 || n.id as usize >= nv || to < 0 || to as usize >= nv {
                    return Err(Error::Format("path edge out of range"));
                }
                graph[n.id as usize].push((to as usize, e.distance));
            }
        }
        Ok(PathfinderWaypoint { nodes, graph })
    }

    /// rtree nearest(point, 1). shortcut: linear scan, ties go to the lowest index (the boost
    /// rtree's tie order is not reproduced); fine for the node counts .path files have.
    fn nearest(&self, p: &Vec3) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            let d = distance_squared(&n.v, p);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        best.map(|b| self.nodes[b.0].id as usize)
            .filter(|&i| i < self.nodes.len())
    }

    /// boost::astar_search with the goal visitor: predecessor map when the goal is examined.
    fn astar(&self, s: usize, goal: usize) -> Option<Vec<usize>> {
        let n = self.nodes.len();
        let h = |u: usize| {
            let (a, b) = (&self.nodes[goal].v, &self.nodes[u].v);
            let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
            (dx * dx + dy * dy + dz * dz).sqrt()
        };
        let inf = f32::MAX;
        let combine = |a: f32, b: f32| if a == inf || b == inf { inf } else { a + b };
        let mut d = vec![inf; n];
        let mut cost = vec![inf; n];
        let mut pred: Vec<usize> = (0..n).collect();
        let mut color = vec![0u8; n]; // white, gray, black
        d[s] = 0.0;
        cost[s] = h(s);
        let mut heap = DaryHeap::new(n);
        color[s] = 1;
        heap.push(s, &cost);
        while let Some(u) = heap.pop(&cost) {
            if u == goal {
                return Some(pred);
            }
            for &(v, w) in &self.graph[u] {
                let nd = combine(d[u], w);
                let decreased = nd < d[v] && {
                    d[v] = nd;
                    pred[v] = u;
                    true
                };
                match color[v] {
                    0 => {
                        if decreased {
                            cost[v] = combine(d[v], h(v));
                        }
                        color[v] = 1;
                        heap.push(v, &cost);
                    }
                    1 => {
                        if decreased {
                            cost[v] = combine(d[v], h(v));
                            heap.update(v, &cost);
                        }
                    }
                    _ => {
                        if decreased {
                            cost[v] = combine(d[v], h(v));
                            heap.push(v, &cost);
                            color[v] = 1;
                        }
                    }
                }
            }
            color[u] = 2;
        }
        None
    }
}

/// boost::d_ary_heap_indirect<Vertex, 4> ordered by `cost`.
struct DaryHeap {
    data: Vec<usize>,
    index: Vec<usize>,
}

impl DaryHeap {
    const ARITY: usize = 4;
    fn new(n: usize) -> Self {
        DaryHeap {
            data: Vec::new(),
            index: vec![usize::MAX; n],
        }
    }
    fn push(&mut self, v: usize, cost: &[f32]) {
        let i = self.data.len();
        self.data.push(v);
        self.index[v] = i;
        self.up(i, cost);
    }
    fn update(&mut self, v: usize, cost: &[f32]) {
        if self.index[v] != usize::MAX {
            self.up(self.index[v], cost);
        }
    }
    fn pop(&mut self, cost: &[f32]) -> Option<usize> {
        let top = *self.data.first()?;
        self.index[top] = usize::MAX;
        let last = self.data.pop().expect("non-empty");
        if !self.data.is_empty() {
            self.data[0] = last;
            self.index[last] = 0;
            self.down(cost);
        }
        Some(top)
    }
    fn up(&mut self, mut i: usize, cost: &[f32]) {
        let moving = self.data[i];
        while i > 0 {
            let parent = (i - 1) / Self::ARITY;
            if cost[moving] < cost[self.data[parent]] {
                self.data[i] = self.data[parent];
                self.index[self.data[i]] = i;
                i = parent;
            } else {
                break;
            }
        }
        self.data[i] = moving;
        self.index[moving] = i;
    }
    fn down(&mut self, cost: &[f32]) {
        let size = self.data.len();
        let mut i = 0;
        let moving = self.data[0];
        loop {
            let first = i * Self::ARITY + 1;
            if first >= size {
                break;
            }
            let end = (first + Self::ARITY).min(size);
            let mut smallest = first;
            for c in first + 1..end {
                if cost[self.data[c]] < cost[self.data[smallest]] {
                    smallest = c;
                }
            }
            if cost[self.data[smallest]] < cost[moving] {
                self.data.swap(smallest, i);
                self.index[self.data[i]] = i;
                self.index[self.data[smallest]] = smallest;
                i = smallest;
            } else {
                break;
            }
        }
    }
}

impl Pathfinder for PathfinderWaypoint {
    fn find_route(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        _flags: i32,
    ) -> Path {
        *stuck = false;
        *partial = false;
        let (Some(ns), Some(ne)) = (self.nearest(start), self.nearest(end)) else {
            return Vec::new();
        };
        if ns == ne {
            return vec![PathNode::at(*start), PathNode::at(*end)];
        }
        let Some(p) = self.astar(ns, ne) else {
            return Vec::new();
        };
        let mut route = std::collections::VecDeque::new();
        route.push_front(PathNode::at(*end));
        let mut v = ne;
        loop {
            if p[v] == v {
                route.push_front(PathNode::at(self.nodes[v].v));
                break;
            }
            // Kept C++ bug: the teleport flag is looked up with p[v + 1], not p[v]
            // (past the end of p for the last vertex: treated as "no edge").
            let node = &self.nodes[v];
            let tele = p
                .get(v + 1)
                .and_then(|&k| node.edges.get(&(k as i32)))
                .is_some_and(|e| e.teleport);
            route.push_front(PathNode::at(node.v));
            if tele {
                route.push_front(PathNode::teleport());
            }
            v = p[v];
        }
        route.push_front(PathNode::at(*start));
        route.into()
    }

    /// Not in the C++ class (pure virtual there, so it never compiled into zone.exe); behaves as
    /// FindRoute.
    fn find_path(
        &mut self,
        start: &Vec3,
        end: &Vec3,
        partial: &mut bool,
        stuck: &mut bool,
        opts: &PathfinderOptions,
    ) -> Path {
        self.find_route(start, end, partial, stuck, opts.flags)
    }

    /// `frand` in [0, 1) picks the node (the C++ uses zone->random.Int(0, n - 1)).
    fn get_random_location(
        &mut self,
        _start: &Vec3,
        _flags: i32,
        frand: &mut dyn FnMut() -> f32,
    ) -> Vec3 {
        if self.nodes.is_empty() {
            return Vec3::ZERO;
        }
        let idx = ((frand() * self.nodes.len() as f32) as usize).min(self.nodes.len() - 1);
        self.nodes[idx].v
    }
}
