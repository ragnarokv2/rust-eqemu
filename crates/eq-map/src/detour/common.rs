//! DetourCommon: the vector helpers and geometry tests, same float expressions.

pub(crate) type V3 = [f32; 3];

pub(crate) fn v(s: &[f32], i: usize) -> V3 {
    [s[i * 3], s[i * 3 + 1], s[i * 3 + 2]]
}
pub(crate) fn vsub(a: &V3, b: &V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn vadd(a: &V3, b: &V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn vlerp(a: &V3, b: &V3, t: f32) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
pub(crate) fn vmin(mn: &mut V3, v: &V3) {
    for i in 0..3 {
        mn[i] = if mn[i] < v[i] { mn[i] } else { v[i] };
    }
}
pub(crate) fn vmax(mx: &mut V3, v: &V3) {
    for i in 0..3 {
        mx[i] = if mx[i] > v[i] { mx[i] } else { v[i] };
    }
}
pub(crate) fn vlen_sqr(v: &V3) -> f32 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}
pub(crate) fn vdist(a: &V3, b: &V3) -> f32 {
    vdist_sqr(a, b).sqrt()
}
pub(crate) fn vdist_sqr(a: &V3, b: &V3) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    dx * dx + dy * dy + dz * dz
}
pub(crate) fn vequal(a: &V3, b: &V3) -> bool {
    let thr = (1.0f32 / 16384.0) * (1.0f32 / 16384.0);
    vdist_sqr(a, b) < thr
}
pub(crate) fn visfinite(v: &V3) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}
pub(crate) fn visfinite_2d(v: &V3) -> bool {
    v[0].is_finite() && v[2].is_finite()
}
pub(crate) fn tri_area_2d(a: &V3, b: &V3, c: &V3) -> f32 {
    let abx = b[0] - a[0];
    let abz = b[2] - a[2];
    let acx = c[0] - a[0];
    let acz = c[2] - a[2];
    acx * abz - abx * acz
}
pub(crate) fn clamp(v: f32, mn: f32, mx: f32) -> f32 {
    if v < mn {
        mn
    } else if v > mx {
        mx
    } else {
        v
    }
}
pub(crate) fn dmax(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}
pub(crate) fn dmin(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
pub(crate) fn overlap_quant_bounds(
    amin: &[u16; 3],
    amax: &[u16; 3],
    bmin: &[u16; 3],
    bmax: &[u16; 3],
) -> bool {
    !(amin[0] > bmax[0]
        || amax[0] < bmin[0]
        || amin[1] > bmax[1]
        || amax[1] < bmin[1]
        || amin[2] > bmax[2]
        || amax[2] < bmin[2])
}
pub(crate) fn overlap_bounds(amin: &V3, amax: &V3, bmin: &V3, bmax: &V3) -> bool {
    !(amin[0] > bmax[0]
        || amax[0] < bmin[0]
        || amin[1] > bmax[1]
        || amax[1] < bmin[1]
        || amin[2] > bmax[2]
        || amax[2] < bmin[2])
}

/// dtDistancePtSegSqr2D: (distance squared, t)
pub(crate) fn distance_pt_seg_sqr_2d(pt: &V3, p: &V3, q: &V3) -> (f32, f32) {
    let pqx = q[0] - p[0];
    let pqz = q[2] - p[2];
    let mut dx = pt[0] - p[0];
    let mut dz = pt[2] - p[2];
    let d = pqx * pqx + pqz * pqz;
    let mut t = pqx * dx + pqz * dz;
    if d > 0.0 {
        t /= d;
    }
    if t < 0.0 {
        t = 0.0;
    } else if t > 1.0 {
        t = 1.0;
    }
    dx = p[0] + t * pqx - pt[0];
    dz = p[2] + t * pqz - pt[2];
    (dx * dx + dz * dz, t)
}

pub(crate) fn closest_height_point_triangle(p: &V3, a: &V3, b: &V3, c: &V3) -> Option<f32> {
    const EPS: f32 = 1e-6;
    let v0 = vsub(c, a);
    let v1 = vsub(b, a);
    let v2 = vsub(p, a);
    let mut denom = v0[0] * v1[2] - v0[2] * v1[0];
    if denom.abs() < EPS {
        return None;
    }
    let mut u = v1[2] * v2[0] - v1[0] * v2[2];
    let mut vv = v0[0] * v2[2] - v0[2] * v2[0];
    if denom < 0.0 {
        denom = -denom;
        u = -u;
        vv = -vv;
    }
    if u >= 0.0 && vv >= 0.0 && (u + vv) <= denom {
        return Some(a[1] + (v0[1] * u + v1[1] * vv) / denom);
    }
    None
}

/// dtPointInPolygon on nverts vertices of `verts` (xz plane).
pub(crate) fn point_in_polygon(pt: &V3, verts: &[f32], nverts: usize) -> bool {
    let mut c = false;
    let mut j = nverts.wrapping_sub(1);
    for i in 0..nverts {
        let vi = v(verts, i);
        let vj = v(verts, j);
        if ((vi[2] > pt[2]) != (vj[2] > pt[2]))
            && (pt[0] < (vj[0] - vi[0]) * (pt[2] - vi[2]) / (vj[2] - vi[2]) + vi[0])
        {
            c = !c;
        }
        j = i;
    }
    c
}

pub(crate) fn distance_pt_poly_edges_sqr(
    pt: &V3,
    verts: &[f32],
    nverts: usize,
    ed: &mut [f32],
    et: &mut [f32],
) -> bool {
    let mut c = false;
    let mut j = nverts.wrapping_sub(1);
    for i in 0..nverts {
        let vi = v(verts, i);
        let vj = v(verts, j);
        if ((vi[2] > pt[2]) != (vj[2] > pt[2]))
            && (pt[0] < (vj[0] - vi[0]) * (pt[2] - vi[2]) / (vj[2] - vi[2]) + vi[0])
        {
            c = !c;
        }
        let (d, t) = distance_pt_seg_sqr_2d(pt, &vj, &vi);
        ed[j] = d;
        et[j] = t;
        j = i;
    }
    c
}

pub(crate) fn intersect_seg_seg_2d(ap: &V3, aq: &V3, bp: &V3, bq: &V3) -> Option<(f32, f32)> {
    let u = vsub(aq, ap);
    let vv = vsub(bq, bp);
    let w = vsub(ap, bp);
    let perp = |a: &V3, b: &V3| a[0] * b[2] - a[2] * b[0];
    let d = perp(&u, &vv);
    if d.abs() < 1e-6 {
        return None;
    }
    Some((perp(&vv, &w) / d, perp(&u, &w) / d))
}

pub(crate) fn random_point_in_convex_poly(
    pts: &[f32],
    npts: usize,
    areas: &mut [f32],
    s: f32,
    t: f32,
) -> V3 {
    let mut areasum = 0.0f32;
    for i in 2..npts {
        areas[i] = tri_area_2d(&v(pts, 0), &v(pts, i - 1), &v(pts, i));
        areasum += dmax(0.001, areas[i]);
    }
    let thr = s * areasum;
    let mut acc = 0.0f32;
    let mut u = 1.0f32;
    let mut tri = npts - 1;
    for (i, &dacc) in areas.iter().enumerate().take(npts).skip(2) {
        if thr >= acc && thr < (acc + dacc) {
            u = (thr - acc) / dacc;
            tri = i;
            break;
        }
        acc += dacc;
    }
    let vv = t.sqrt();
    let a = 1.0 - vv;
    let b = (1.0 - u) * vv;
    let c = u * vv;
    let pa = v(pts, 0);
    let pb = v(pts, tri - 1);
    let pc = v(pts, tri);
    [
        a * pa[0] + b * pb[0] + c * pc[0],
        a * pa[1] + b * pb[1] + c * pc[1],
        a * pa[2] + b * pb[2] + c * pc[2],
    ]
}
