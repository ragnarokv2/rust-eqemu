//! Port of zone/position.cpp: the distance / box / heading helpers, with the C++'s mix of float
//! and double arithmetic (and its unsigned-arithmetic quirks in IsWithinCircularArc).

use crate::vec::{Vec2, Vec3, Vec4};

const POSITION_EPS: f32 = 0.0001;

/// to_string(glm::vec4/3/2): `({:.3f}, ...)`
pub fn to_string4(p: &Vec4) -> String {
    format!("({:.3}, {:.3}, {:.3}, {:.3})", p.x, p.y, p.z, p.w)
}
pub fn to_string3(p: &Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}
pub fn to_string2(p: &Vec2) -> String {
    format!("({:.3}, {:.3})", p.x, p.y)
}

pub fn is_origin(p: &Vec3) -> bool {
    p.dot(*p) == 0.0
}
pub fn is_origin4(p: &Vec4) -> bool {
    is_origin(&p.xyz())
}

pub fn distance_squared2(a: &Vec2, b: &Vec2) -> f32 {
    let d = *a - *b;
    d.dot(d)
}
pub fn distance2(a: &Vec2, b: &Vec2) -> f32 {
    distance_squared2(a, b).sqrt()
}
pub fn distance_squared(a: &Vec3, b: &Vec3) -> f32 {
    let d = *a - *b;
    d.dot(d)
}
pub fn distance(a: &Vec3, b: &Vec3) -> f32 {
    distance_squared(a, b).sqrt()
}
pub fn distance_no_z(a: &Vec3, b: &Vec3) -> f32 {
    distance2(&a.xy(), &b.xy())
}
pub fn distance_squared_no_z(a: &Vec3, b: &Vec3) -> f32 {
    distance_squared2(&a.xy(), &b.xy())
}
pub fn distance_squared4(a: &Vec4, b: &Vec4) -> f32 {
    distance_squared(&a.xyz(), &b.xyz())
}
pub fn distance4(a: &Vec4, b: &Vec4) -> f32 {
    distance(&a.xyz(), &b.xyz())
}
pub fn distance_no_z4(a: &Vec4, b: &Vec4) -> f32 {
    distance2(&a.xy(), &b.xy())
}
pub fn distance_squared_no_z4(a: &Vec4, b: &Vec4) -> f32 {
    distance_squared2(&a.xy(), &b.xy())
}

fn within(v: f32, lo: f32, hi: f32) -> bool {
    v >= lo && v <= hi
}
/// std::min / std::max (NaN handling differs from f32::min/max)
fn mn(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}
fn mx(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

pub fn is_within_axis_aligned_box(p: &Vec3, a: &Vec3, b: &Vec3) -> bool {
    within(p.x, mn(a.x, b.x), mx(a.x, b.x))
        && within(p.y, mn(a.y, b.y), mx(a.y, b.y))
        && within(p.z, mn(a.z, b.z), mx(a.z, b.z))
}
pub fn is_within_axis_aligned_box2(p: &Vec2, a: &Vec2, b: &Vec2) -> bool {
    within(p.x, mn(a.x, b.x), mx(a.x, b.x)) && within(p.y, mn(a.y, b.y), mx(a.y, b.y))
}

pub fn get_reciprocal_heading4(p: &Vec4) -> f32 {
    get_reciprocal_heading(p.w)
}
pub fn get_reciprocal_heading(heading: f32) -> f32 {
    let h = (heading / 512.0) * 6.283184;
    let result = h + 3.141592;
    (result / 6.283184) * 512.0
}

pub fn is_heading_equal(h1: f32, h2: f32) -> bool {
    (h2 - h1).abs() < 0.01
}

pub fn is_position_equal2(a: &Vec2, b: &Vec2) -> bool {
    (a.x - b.x).abs() < POSITION_EPS && (a.y - b.y).abs() < POSITION_EPS
}
pub fn is_position_equal(a: &Vec3, b: &Vec3) -> bool {
    (a.x - b.x).abs() < POSITION_EPS
        && (a.y - b.y).abs() < POSITION_EPS
        && (a.z - b.z).abs() < POSITION_EPS
}
pub fn is_position_equal4(a: &Vec4, b: &Vec4) -> bool {
    is_position_equal(&a.xyz(), &b.xyz())
}
pub fn is_position_equal_within_certain_z(a: &Vec3, b: &Vec3, z_eps: f32) -> bool {
    (a.x - b.x).abs() < POSITION_EPS
        && (a.y - b.y).abs() < POSITION_EPS
        && (a.z - b.z).abs() < z_eps
}
pub fn is_position_equal_within_certain_z4(a: &Vec4, b: &Vec4, z_eps: f32) -> bool {
    is_position_equal_within_certain_z(&a.xyz(), &b.xyz(), z_eps)
}

pub fn is_position_within_simple_cylinder(
    p: &Vec3,
    center: &Vec3,
    radius: f32,
    height: f32,
) -> bool {
    let d = (p.z - center.z).abs();
    if d as f64 > height as f64 / 2.0 {
        return false;
    }
    // C++ `if (d > radius) return false;` (NaN passes)
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    let inside = !(distance2(&p.xy(), &center.xy()) > radius);
    inside
}
pub fn is_position_within_simple_cylinder4(
    p: &Vec4,
    center: &Vec4,
    radius: f32,
    height: f32,
) -> bool {
    is_position_within_simple_cylinder(&p.xyz(), &center.xyz(), radius, height)
}

pub fn calculate_heading_angle_between_positions(x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let x_diff = (x1 - x2).abs();
    let mut y_diff = (y1 - y2).abs();
    if (y_diff as f64) < 0.0000009999999974752427 {
        y_diff = 0.0000009999999974752427f64 as f32;
    }
    // atan2 in double, rounded once: the correctly rounded atan2f the C++ vectors hold. The
    // platform's own atan2f (glibc picks an implementation by CPU feature) can be a bit off.
    let angle = (f64::from(x_diff).atan2(f64::from(y_diff)) as f32) * 180.0 * 0.318_309_9_f32 /* C++: 0.3183099014828645f */;
    if y1 >= y2 {
        if x2 >= x1 {
            return (90.0 - angle + 90.0) * 511.5 * 0.0027777778;
        }
        if x2 <= x1 {
            return (angle + 180.0) * 511.5 * 0.0027777778;
        }
    }
    if y1 > y2 || x2 > x1 {
        angle * 511.5 * 0.0027777778
    } else {
        (90.0 - angle + 270.0) * 511.5 * 0.0027777778
    }
}

/// IsWithinCircularArc. Kept C++ quirks: `-arc_radius` is unsigned negation (2^32 - r) and
/// `radius * radius` / `radius_limit * radius_limit` wrap in 32 bits.
pub fn is_within_circular_arc(
    center: &Vec4,
    point: &Vec4,
    arc_offset: u32,
    arc_radius: u32,
    arc_radius_limit: u32,
) -> bool {
    let check_clockwise = |vx: f64, vy: f64, cx: f64, cy: f64| -vy * cx + vx * cy >= 0.0;
    let check_radius_limit = |cx: f64, cy: f64, radius: u32, limit: u32| {
        let w = cx * cx + cy * cy;
        w >= limit.wrapping_mul(limit) as f64 && w <= radius.wrapping_mul(radius) as f64
    };
    let deg_to_rad = |d: f32| -> f64 { (d / 180.0) as f64 * std::f64::consts::PI };
    let mut h = center.w / 512.0 * 360.0 + arc_offset as f32;
    let mut a = deg_to_rad(h);
    let neg_r = arc_radius.wrapping_neg() as f64;
    let vs_x = neg_r * a.cos();
    let vs_y = arc_radius as f64 * a.sin();
    h += 90.0;
    a = deg_to_rad(h);
    let ve_x = neg_r * a.cos();
    let ve_y = arc_radius as f64 * a.sin();
    let cx = (point.x - center.x) as f64;
    let cy = (point.y - center.y) as f64;
    check_clockwise(vs_x, vs_y, cx, cy)
        && check_radius_limit(cx, cy, arc_radius, arc_radius_limit)
        && !check_clockwise(ve_x, ve_y, cx, cy)
}

pub fn is_within_square(center: &Vec4, area: u32, position: &Vec4) -> bool {
    let l = (area as f64).sqrt().abs();
    if l <= 0.0 {
        return false;
    }
    let (x, y) = (position.x as f64, position.y as f64);
    let (cx, cy) = (center.x as f64, center.y as f64);
    x > cx - l && x < cx + l && y > cy - l && y < cy + l
}
