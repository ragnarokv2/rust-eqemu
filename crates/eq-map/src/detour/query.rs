//! dtNavMeshQuery: the queries PathfinderNavmesh makes, and dtQueryFilter.

use super::common::*;
use super::navmesh::{NavMesh, Tile};
use super::node::*;
use super::*;

const H_SCALE: f32 = 0.999;

#[derive(Clone, Copy, Debug)]
pub struct QueryFilter {
    pub area_cost: [f32; DT_MAX_AREAS],
    pub include_flags: u16,
    pub exclude_flags: u16,
}

impl Default for QueryFilter {
    fn default() -> Self {
        QueryFilter {
            area_cost: [1.0; DT_MAX_AREAS],
            include_flags: 0xffff,
            exclude_flags: 0,
        }
    }
}

impl QueryFilter {
    pub fn pass_filter(&self, poly: &Poly) -> bool {
        (poly.flags & self.include_flags) != 0 && (poly.flags & self.exclude_flags) == 0
    }
    fn get_cost(&self, pa: &V3, pb: &V3, cur: &Poly) -> f32 {
        vdist(pa, pb) * self.area_cost[cur.area() as usize]
    }
}

/// findStraightPath output (straightPath, straightPathFlags, straightPathRefs).
#[derive(Default, Debug, Clone)]
pub struct StraightPath {
    pub points: Vec<[f32; 3]>,
    pub flags: Vec<u8>,
    pub refs: Vec<PolyRef>,
}

pub struct NavMeshQuery {
    pool: Option<NodePool>,
    open: Option<NodeQueue>,
}

impl Default for NavMeshQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl NavMeshQuery {
    pub fn new() -> Self {
        NavMeshQuery {
            pool: None,
            open: None,
        }
    }

    /// dtNavMeshQuery::init (the tiny node pool is not used by the ported queries).
    pub fn init(&mut self, max_nodes: i32) -> Status {
        if max_nodes > u16::MAX as i32 || max_nodes > (1 << 24) - 1 || max_nodes < 0 {
            return DT_FAILURE | DT_INVALID_PARAM;
        }
        let m = max_nodes as usize;
        match &mut self.pool {
            Some(p) if p.max_nodes() >= m => p.clear(),
            _ => self.pool = Some(NodePool::new(m, next_pow2((max_nodes / 4) as u32) as usize)),
        }
        match &mut self.open {
            Some(q) if q.capacity() >= m => q.clear(),
            _ => self.open = Some(NodeQueue::new(m)),
        }
        DT_SUCCESS
    }

    fn parts(&mut self) -> (&mut NodePool, &mut NodeQueue) {
        (
            self.pool.as_mut().expect("query initialised"),
            self.open.as_mut().expect("query initialised"),
        )
    }

    /// findNearestPoly: Ok((ref, nearest point)); ref 0 when nothing is in range.
    pub fn find_nearest_poly(
        &self,
        nav: &NavMesh,
        center: &V3,
        half: &V3,
        filter: &QueryFilter,
    ) -> Result<(PolyRef, V3), Status> {
        if !visfinite(center) || !visfinite(half) {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        let bmin = vsub(center, half);
        let bmax = vadd(center, half);
        let mut nearest_ref = 0;
        let mut nearest_pt = [0.0f32; 3];
        let mut nearest_d = f32::MAX;
        let Some((minx, maxx, miny, maxy)) = nav.tile_range(&bmin, &bmax) else {
            return Ok((0, nearest_pt));
        };
        for y in miny..=maxy {
            for x in minx..=maxx {
                for ti in nav.get_tiles_at(x, y, 32) {
                    let climb = nav.tile_at(ti).header.walkable_climb;
                    nav.for_polys_in_tile(ti, &bmin, &bmax, |r, _, p| {
                        if !filter.pass_filter(p) {
                            return;
                        }
                        // dtFindNearestPolyQuery::process (batching does not change the order)
                        let (closest, over) = nav.closest_point_on_poly(r, center);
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
                            nearest_ref = r;
                        }
                    });
                }
            }
        }
        Ok((nearest_ref, nearest_pt))
    }

    /// closestPointOnPoly
    pub fn closest_point_on_poly(
        &self,
        nav: &NavMesh,
        r: PolyRef,
        pos: &V3,
    ) -> Result<(V3, bool), Status> {
        if !nav.is_valid_poly_ref(r) || !visfinite(pos) {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        Ok(nav.closest_point_on_poly(r, pos))
    }

    /// closestPointOnPolyBoundary
    pub fn closest_point_on_poly_boundary(
        &self,
        nav: &NavMesh,
        r: PolyRef,
        pos: &V3,
    ) -> Result<V3, Status> {
        let (it, ip) = nav
            .get_tile_and_poly_by_ref(r)
            .ok_or(DT_FAILURE | DT_INVALID_PARAM)?;
        if !visfinite(pos) {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        let tile = nav.tile_at(it);
        let poly = &tile.polys[ip];
        let nv = poly.vert_count as usize;
        let mut verts = [0.0f32; DT_VERTS_PER_POLYGON * 3];
        for i in 0..nv {
            verts[i * 3..i * 3 + 3].copy_from_slice(&tile.vert(poly.verts[i]));
        }
        let mut edged = [0.0f32; DT_VERTS_PER_POLYGON];
        let mut edget = [0.0f32; DT_VERTS_PER_POLYGON];
        if distance_pt_poly_edges_sqr(pos, &verts, nv, &mut edged, &mut edget) {
            return Ok(*pos);
        }
        let mut dmin_ = edged[0];
        let mut imin = 0;
        for (i, &d) in edged.iter().enumerate().take(nv).skip(1) {
            if d < dmin_ {
                dmin_ = d;
                imin = i;
            }
        }
        Ok(vlerp(
            &v(&verts, imin),
            &v(&verts, (imin + 1) % nv),
            edget[imin],
        ))
    }

    /// getPolyHeight
    pub fn get_poly_height(&self, nav: &NavMesh, r: PolyRef, pos: &V3) -> Result<f32, Status> {
        let (it, ip) = nav
            .get_tile_and_poly_by_ref(r)
            .ok_or(DT_FAILURE | DT_INVALID_PARAM)?;
        if !visfinite_2d(pos) {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        let tile = nav.tile_at(it);
        let poly = &tile.polys[ip];
        if poly.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
            let v0 = tile.vert(poly.verts[0]);
            let v1 = tile.vert(poly.verts[1]);
            let (_, t) = distance_pt_seg_sqr_2d(pos, &v0, &v1);
            return Ok(v0[1] + (v1[1] - v0[1]) * t);
        }
        nav.get_poly_height(tile, ip, pos)
            .ok_or(DT_FAILURE | DT_INVALID_PARAM)
    }

    /// getPortalPoints(from, fromPoly, fromTile, to, toPoly, toTile)
    fn portal_points(
        from: PolyRef,
        ft: &Tile,
        fp: &Poly,
        to: PolyRef,
        tt: &Tile,
        tp: &Poly,
    ) -> Option<(V3, V3)> {
        let mut link = None;
        let mut i = fp.first_link;
        while i != DT_NULL_LINK {
            let l = &ft.links[i as usize];
            if l.r == to {
                link = Some(*l);
                break;
            }
            i = l.next;
        }
        let link = link?;
        if fp.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
            // the first link to `to` was found above; its edge picks the vertex
            let vv = ft.vert(fp.verts[link.edge as usize]);
            return Some((vv, vv));
        }
        if tp.poly_type() == DT_POLYTYPE_OFFMESH_CONNECTION {
            let mut i = tp.first_link;
            while i != DT_NULL_LINK {
                let l = &tt.links[i as usize];
                if l.r == from {
                    let vv = tt.vert(tp.verts[l.edge as usize]);
                    return Some((vv, vv));
                }
                i = l.next;
            }
            return None;
        }
        let nv = fp.vert_count as usize;
        let v0 = ft.vert(fp.verts[link.edge as usize]);
        let v1 = ft.vert(fp.verts[(link.edge as usize + 1) % nv]);
        let (mut left, mut right) = (v0, v1);
        if link.side != 0xff && (link.bmin != 0 || link.bmax != 255) {
            let s = 1.0f32 / 255.0;
            let tmin = link.bmin as f32 * s;
            let tmax = link.bmax as f32 * s;
            left = vlerp(&v0, &v1, tmin);
            right = vlerp(&v0, &v1, tmax);
        }
        Some((left, right))
    }

    /// getPortalPoints(from, to, ...) by ref: (left, right, fromType, toType)
    fn portal_points_by_ref(nav: &NavMesh, from: PolyRef, to: PolyRef) -> Option<(V3, V3, u8, u8)> {
        let (fi, fpi) = nav.get_tile_and_poly_by_ref(from)?;
        let (ti, tpi) = nav.get_tile_and_poly_by_ref(to)?;
        let (ft, tt) = (nav.tile_at(fi), nav.tile_at(ti));
        let (fp, tp) = (&ft.polys[fpi], &tt.polys[tpi]);
        let (l, r) = Self::portal_points(from, ft, fp, to, tt, tp)?;
        Some((l, r, fp.poly_type(), tp.poly_type()))
    }

    /// findPath: the poly corridor (at most `max_path`) and the status.
    #[allow(clippy::too_many_arguments)]
    pub fn find_path(
        &mut self,
        nav: &NavMesh,
        start_ref: PolyRef,
        end_ref: PolyRef,
        start_pos: &V3,
        end_pos: &V3,
        filter: &QueryFilter,
        max_path: usize,
    ) -> (Status, Vec<PolyRef>) {
        if !nav.is_valid_poly_ref(start_ref)
            || !nav.is_valid_poly_ref(end_ref)
            || !visfinite(start_pos)
            || !visfinite(end_pos)
            || max_path == 0
        {
            return (DT_FAILURE | DT_INVALID_PARAM, Vec::new());
        }
        if start_ref == end_ref {
            return (DT_SUCCESS, vec![start_ref]);
        }
        let (pool, open) = self.parts();
        pool.clear();
        open.clear();
        let start = pool.get_node(start_ref, 0).expect("empty pool has room");
        {
            let n = &mut pool.nodes[start];
            n.pos = *start_pos;
            n.pidx = 0;
            n.cost = 0.0;
            n.total = vdist(start_pos, end_pos) * H_SCALE;
            n.id = start_ref;
            n.flags = DT_NODE_OPEN;
        }
        open.push(&pool.nodes, start);
        let mut last_best = start;
        let mut last_best_cost = pool.nodes[start].total;
        let mut out_of_nodes = false;

        while !open.empty() {
            let best = open.pop(&pool.nodes);
            pool.nodes[best].flags &= !DT_NODE_OPEN;
            pool.nodes[best].flags |= DT_NODE_CLOSED;
            if pool.nodes[best].id == end_ref {
                last_best = best;
                break;
            }
            let best_ref = pool.nodes[best].id;
            let (best_tile, best_ip) = nav.tile_and_poly_unsafe(best_ref);
            let best_poly = &best_tile.polys[best_ip];
            let parent_ref = pool
                .at_idx(pool.nodes[best].pidx)
                .map(|p| pool.nodes[p].id)
                .unwrap_or(0);

            let mut i = best_poly.first_link;
            while i != DT_NULL_LINK {
                let link = best_tile.links[i as usize];
                i = link.next;
                let nref = link.r;
                if nref == 0 || nref == parent_ref {
                    continue;
                }
                let Some((nti, npi)) = nav.get_tile_and_poly_by_ref(nref) else {
                    continue;
                };
                let ntile = nav.tile_at(nti);
                let npoly = &ntile.polys[npi];
                if !filter.pass_filter(npoly) {
                    continue;
                }
                let cross_side = if link.side != 0xff { link.side >> 1 } else { 0 };
                let Some(nn) = pool.get_node(nref, cross_side) else {
                    out_of_nodes = true;
                    continue;
                };
                if pool.nodes[nn].flags == 0 {
                    // getEdgeMidPoint; on failure the node keeps whatever pos it had (C++ too)
                    if let Some((l, r)) =
                        Self::portal_points(best_ref, best_tile, best_poly, nref, ntile, npoly)
                    {
                        pool.nodes[nn].pos = [
                            (l[0] + r[0]) * 0.5,
                            (l[1] + r[1]) * 0.5,
                            (l[2] + r[2]) * 0.5,
                        ];
                    }
                }
                let bpos = pool.nodes[best].pos;
                let npos = pool.nodes[nn].pos;
                let (cost, heuristic);
                if nref == end_ref {
                    let cur_cost = filter.get_cost(&bpos, &npos, best_poly);
                    let end_cost = filter.get_cost(&npos, end_pos, npoly);
                    cost = pool.nodes[best].cost + cur_cost + end_cost;
                    heuristic = 0.0;
                } else {
                    let cur_cost = filter.get_cost(&bpos, &npos, best_poly);
                    cost = pool.nodes[best].cost + cur_cost;
                    heuristic = vdist(&npos, end_pos) * H_SCALE;
                }
                let total = cost + heuristic;
                let nflags = pool.nodes[nn].flags;
                if nflags & DT_NODE_OPEN != 0 && total >= pool.nodes[nn].total {
                    continue;
                }
                if nflags & DT_NODE_CLOSED != 0 && total >= pool.nodes[nn].total {
                    continue;
                }
                {
                    let n = &mut pool.nodes[nn];
                    n.pidx = best as u32 + 1;
                    n.id = nref;
                    n.flags &= !DT_NODE_CLOSED;
                    n.cost = cost;
                    n.total = total;
                }
                if pool.nodes[nn].flags & DT_NODE_OPEN != 0 {
                    open.modify(&pool.nodes, nn);
                } else {
                    pool.nodes[nn].flags |= DT_NODE_OPEN;
                    open.push(&pool.nodes, nn);
                }
                if heuristic < last_best_cost {
                    last_best_cost = heuristic;
                    last_best = nn;
                }
            }
        }

        // getPathToNode
        let mut length = 0;
        let mut cur = Some(last_best);
        while let Some(c) = cur {
            length += 1;
            cur = pool.at_idx(pool.nodes[c].pidx);
        }
        let mut cur = Some(last_best);
        let mut write_count = length;
        while write_count > max_path {
            cur = cur.and_then(|c| pool.at_idx(pool.nodes[c].pidx));
            write_count -= 1;
        }
        let mut path = vec![0; write_count];
        for i in (0..write_count).rev() {
            let Some(c) = cur else { break };
            path[i] = pool.nodes[c].id;
            cur = pool.at_idx(pool.nodes[c].pidx);
        }
        let mut status = if length > max_path {
            DT_SUCCESS | DT_BUFFER_TOO_SMALL
        } else {
            DT_SUCCESS
        };
        if pool.nodes[last_best].id != end_ref {
            status |= DT_PARTIAL_RESULT;
        }
        if out_of_nodes {
            status |= DT_OUT_OF_NODES;
        }
        (status, path)
    }

    fn append_vertex(pos: &V3, flags: u8, r: PolyRef, sp: &mut StraightPath, max: usize) -> Status {
        if let Some(last) = sp.points.last()
            && vequal(last, pos)
        {
            *sp.flags.last_mut().expect("same length") = flags;
            *sp.refs.last_mut().expect("same length") = r;
            return DT_IN_PROGRESS;
        }
        sp.points.push(*pos);
        sp.flags.push(flags);
        sp.refs.push(r);
        if sp.points.len() >= max {
            return DT_SUCCESS | DT_BUFFER_TOO_SMALL;
        }
        if flags == DT_STRAIGHTPATH_END {
            return DT_SUCCESS;
        }
        DT_IN_PROGRESS
    }

    #[allow(clippy::too_many_arguments)]
    fn append_portals(
        nav: &NavMesh,
        start_idx: usize,
        end_idx: usize,
        end_pos: &V3,
        path: &[PolyRef],
        sp: &mut StraightPath,
        max: usize,
        options: i32,
    ) -> Status {
        let start_pos = *sp.points.last().expect("start point appended");
        for i in start_idx..end_idx {
            let from = path[i];
            let Some((fi, fpi)) = nav.get_tile_and_poly_by_ref(from) else {
                return DT_FAILURE | DT_INVALID_PARAM;
            };
            let to = path[i + 1];
            let Some((ti, tpi)) = nav.get_tile_and_poly_by_ref(to) else {
                return DT_FAILURE | DT_INVALID_PARAM;
            };
            let (ft, tt) = (nav.tile_at(fi), nav.tile_at(ti));
            let (fp, tp) = (&ft.polys[fpi], &tt.polys[tpi]);
            let Some((left, right)) = Self::portal_points(from, ft, fp, to, tt, tp) else {
                break;
            };
            if options & DT_STRAIGHTPATH_AREA_CROSSINGS != 0 && fp.area() == tp.area() {
                continue;
            }
            if let Some((_s, t)) = intersect_seg_seg_2d(&start_pos, end_pos, &left, &right) {
                let pt = vlerp(&left, &right, t);
                let stat = Self::append_vertex(&pt, 0, path[i + 1], sp, max);
                if stat != DT_IN_PROGRESS {
                    return stat;
                }
            }
        }
        DT_IN_PROGRESS
    }

    /// findStraightPath
    pub fn find_straight_path(
        &self,
        nav: &NavMesh,
        start_pos: &V3,
        end_pos: &V3,
        path: &[PolyRef],
        max: usize,
        options: i32,
    ) -> (Status, StraightPath) {
        let mut sp = StraightPath::default();
        if !visfinite(start_pos)
            || !visfinite(end_pos)
            || path.is_empty()
            || path[0] == 0
            || max == 0
        {
            return (DT_FAILURE | DT_INVALID_PARAM, sp);
        }
        let Ok(closest_start) = self.closest_point_on_poly_boundary(nav, path[0], start_pos) else {
            return (DT_FAILURE | DT_INVALID_PARAM, sp);
        };
        let Ok(mut closest_end) =
            self.closest_point_on_poly_boundary(nav, path[path.len() - 1], end_pos)
        else {
            return (DT_FAILURE | DT_INVALID_PARAM, sp);
        };
        let stat =
            Self::append_vertex(&closest_start, DT_STRAIGHTPATH_START, path[0], &mut sp, max);
        if stat != DT_IN_PROGRESS {
            return (stat, sp);
        }
        let n = path.len();
        let crossings =
            options & (DT_STRAIGHTPATH_AREA_CROSSINGS | DT_STRAIGHTPATH_ALL_CROSSINGS) != 0;
        if n > 1 {
            let mut apex = closest_start;
            let mut portal_left = apex;
            let mut portal_right = apex;
            let (mut apex_index, mut left_index, mut right_index) = (0usize, 0usize, 0usize);
            let (mut left_type, mut right_type) = (0u8, 0u8);
            let (mut left_ref, mut right_ref) = (path[0], path[0]);
            let mut i = 0usize;
            while i < n {
                let (left, right, to_type);
                if i + 1 < n {
                    match Self::portal_points_by_ref(nav, path[i], path[i + 1]) {
                        Some((l, r, _from_type, tt)) => {
                            left = l;
                            right = r;
                            to_type = tt;
                        }
                        None => {
                            let Ok(ce) = self.closest_point_on_poly_boundary(nav, path[i], end_pos)
                            else {
                                return (DT_FAILURE | DT_INVALID_PARAM, sp);
                            };
                            closest_end = ce;
                            if crossings {
                                Self::append_portals(
                                    nav,
                                    apex_index,
                                    i,
                                    &closest_end,
                                    path,
                                    &mut sp,
                                    max,
                                    options,
                                );
                            }
                            Self::append_vertex(&closest_end, 0, path[i], &mut sp, max);
                            let full = if sp.points.len() >= max {
                                DT_BUFFER_TOO_SMALL
                            } else {
                                0
                            };
                            return (DT_SUCCESS | DT_PARTIAL_RESULT | full, sp);
                        }
                    }
                    if i == 0 {
                        let (d, _) = distance_pt_seg_sqr_2d(&apex, &left, &right);
                        if d < 0.001 * 0.001 {
                            i += 1;
                            continue;
                        }
                    }
                } else {
                    left = closest_end;
                    right = closest_end;
                    to_type = DT_POLYTYPE_GROUND;
                }

                // right vertex
                if tri_area_2d(&apex, &portal_right, &right) <= 0.0 {
                    if vequal(&apex, &portal_right)
                        || tri_area_2d(&apex, &portal_left, &right) > 0.0
                    {
                        portal_right = right;
                        right_ref = if i + 1 < n { path[i + 1] } else { 0 };
                        right_type = to_type;
                        right_index = i;
                    } else {
                        if crossings {
                            let stat = Self::append_portals(
                                nav,
                                apex_index,
                                left_index,
                                &portal_left,
                                path,
                                &mut sp,
                                max,
                                options,
                            );
                            if stat != DT_IN_PROGRESS {
                                return (stat, sp);
                            }
                        }
                        apex = portal_left;
                        apex_index = left_index;
                        let flags = if left_ref == 0 {
                            DT_STRAIGHTPATH_END
                        } else if left_type == DT_POLYTYPE_OFFMESH_CONNECTION {
                            DT_STRAIGHTPATH_OFFMESH_CONNECTION
                        } else {
                            0
                        };
                        let stat = Self::append_vertex(&apex, flags, left_ref, &mut sp, max);
                        if stat != DT_IN_PROGRESS {
                            return (stat, sp);
                        }
                        portal_left = apex;
                        portal_right = apex;
                        left_index = apex_index;
                        right_index = apex_index;
                        i = apex_index + 1;
                        continue;
                    }
                }

                // left vertex
                if tri_area_2d(&apex, &portal_left, &left) >= 0.0 {
                    if vequal(&apex, &portal_left) || tri_area_2d(&apex, &portal_right, &left) < 0.0
                    {
                        portal_left = left;
                        left_ref = if i + 1 < n { path[i + 1] } else { 0 };
                        left_type = to_type;
                        left_index = i;
                    } else {
                        if crossings {
                            let stat = Self::append_portals(
                                nav,
                                apex_index,
                                right_index,
                                &portal_right,
                                path,
                                &mut sp,
                                max,
                                options,
                            );
                            if stat != DT_IN_PROGRESS {
                                return (stat, sp);
                            }
                        }
                        apex = portal_right;
                        apex_index = right_index;
                        let flags = if right_ref == 0 {
                            DT_STRAIGHTPATH_END
                        } else if right_type == DT_POLYTYPE_OFFMESH_CONNECTION {
                            DT_STRAIGHTPATH_OFFMESH_CONNECTION
                        } else {
                            0
                        };
                        let stat = Self::append_vertex(&apex, flags, right_ref, &mut sp, max);
                        if stat != DT_IN_PROGRESS {
                            return (stat, sp);
                        }
                        portal_left = apex;
                        portal_right = apex;
                        left_index = apex_index;
                        right_index = apex_index;
                        i = apex_index + 1;
                        continue;
                    }
                }
                i += 1;
            }
            if crossings {
                let stat = Self::append_portals(
                    nav,
                    apex_index,
                    n - 1,
                    &closest_end,
                    path,
                    &mut sp,
                    max,
                    options,
                );
                if stat != DT_IN_PROGRESS {
                    return (stat, sp);
                }
            }
        }
        Self::append_vertex(&closest_end, DT_STRAIGHTPATH_END, 0, &mut sp, max);
        let full = if sp.points.len() >= max {
            DT_BUFFER_TOO_SMALL
        } else {
            0
        };
        (DT_SUCCESS | full, sp)
    }

    /// findRandomPointAroundCircle with the caller's random source.
    pub fn find_random_point_around_circle(
        &mut self,
        nav: &NavMesh,
        start_ref: PolyRef,
        center: &V3,
        max_radius: f32,
        filter: &QueryFilter,
        frand: &mut dyn FnMut() -> f32,
    ) -> Result<(PolyRef, V3), Status> {
        if !nav.is_valid_poly_ref(start_ref)
            || !visfinite(center)
            || max_radius < 0.0
            || !max_radius.is_finite()
        {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        let (st, sp) = nav.tile_and_poly_unsafe(start_ref);
        if !filter.pass_filter(&st.polys[sp]) {
            return Err(DT_FAILURE | DT_INVALID_PARAM);
        }
        let (pool, open) = self.parts();
        pool.clear();
        open.clear();
        let start = pool.get_node(start_ref, 0).expect("empty pool has room");
        {
            let n = &mut pool.nodes[start];
            n.pos = *center;
            n.pidx = 0;
            n.cost = 0.0;
            n.total = 0.0;
            n.id = start_ref;
            n.flags = DT_NODE_OPEN;
        }
        open.push(&pool.nodes, start);
        let mut status = DT_SUCCESS;
        let radius_sqr = max_radius * max_radius;
        let mut area_sum = 0.0f32;
        let mut random: Option<(PolyRef, usize, usize)> = None;

        while !open.empty() {
            let best = open.pop(&pool.nodes);
            pool.nodes[best].flags &= !DT_NODE_OPEN;
            pool.nodes[best].flags |= DT_NODE_CLOSED;
            let best_ref = pool.nodes[best].id;
            let (best_tile, best_ip) = nav.tile_and_poly_unsafe(best_ref);
            let best_poly = &best_tile.polys[best_ip];
            if best_poly.poly_type() == DT_POLYTYPE_GROUND {
                let mut poly_area = 0.0f32;
                for j in 2..best_poly.vert_count as usize {
                    let va = best_tile.vert(best_poly.verts[0]);
                    let vb = best_tile.vert(best_poly.verts[j - 1]);
                    let vc = best_tile.vert(best_poly.verts[j]);
                    poly_area += tri_area_2d(&va, &vb, &vc);
                }
                area_sum += poly_area;
                let u = frand();
                if u * area_sum <= poly_area {
                    let (_, it, ip) = nav.decode_poly_id(best_ref);
                    random = Some((best_ref, it as usize, ip as usize));
                }
            }
            let parent_ref = pool
                .at_idx(pool.nodes[best].pidx)
                .map(|p| pool.nodes[p].id)
                .unwrap_or(0);
            let mut i = best_poly.first_link;
            while i != DT_NULL_LINK {
                let link = best_tile.links[i as usize];
                i = link.next;
                let nref = link.r;
                if nref == 0 || nref == parent_ref {
                    continue;
                }
                let (ntile, npi) = nav.tile_and_poly_unsafe(nref);
                let npoly = &ntile.polys[npi];
                if !filter.pass_filter(npoly) {
                    continue;
                }
                let Some((va, vb)) =
                    Self::portal_points(best_ref, best_tile, best_poly, nref, ntile, npoly)
                else {
                    continue;
                };
                let (dist_sqr, _) = distance_pt_seg_sqr_2d(center, &va, &vb);
                if dist_sqr > radius_sqr {
                    continue;
                }
                let Some(nn) = pool.get_node(nref, 0) else {
                    status |= DT_OUT_OF_NODES;
                    continue;
                };
                if pool.nodes[nn].flags & DT_NODE_CLOSED != 0 {
                    continue;
                }
                if pool.nodes[nn].flags == 0 {
                    pool.nodes[nn].pos = vlerp(&va, &vb, 0.5);
                }
                let total =
                    pool.nodes[best].total + vdist(&pool.nodes[best].pos, &pool.nodes[nn].pos);
                if pool.nodes[nn].flags & DT_NODE_OPEN != 0 && total >= pool.nodes[nn].total {
                    continue;
                }
                {
                    let n = &mut pool.nodes[nn];
                    n.id = nref;
                    n.flags &= !DT_NODE_CLOSED;
                    n.pidx = best as u32 + 1;
                    n.total = total;
                }
                if pool.nodes[nn].flags & DT_NODE_OPEN != 0 {
                    open.modify(&pool.nodes, nn);
                } else {
                    pool.nodes[nn].flags = DT_NODE_OPEN;
                    open.push(&pool.nodes, nn);
                }
            }
        }

        let Some((random_ref, rt, rp)) = random else {
            return Err(DT_FAILURE);
        };
        let tile = nav.tile_at(rt);
        let poly = &tile.polys[rp];
        let nv = poly.vert_count as usize;
        let mut verts = [0.0f32; DT_VERTS_PER_POLYGON * 3];
        for j in 0..nv {
            verts[j * 3..j * 3 + 3].copy_from_slice(&tile.vert(poly.verts[j]));
        }
        let s = frand();
        let t = frand();
        let mut areas = [0.0f32; DT_VERTS_PER_POLYGON];
        let mut pt = random_point_in_convex_poly(&verts, nv, &mut areas, s, t);
        let h = self.get_poly_height(nav, random_ref, &pt);
        // Kept C++ bug: it tests `status` (always success here), not the getPolyHeight result,
        // so a failed height leaves h = 0.
        if status_failed(status) {
            return Err(h.err().unwrap_or(DT_FAILURE));
        }
        pt[1] = h.unwrap_or(0.0);
        Ok((random_ref, pt))
    }
}
