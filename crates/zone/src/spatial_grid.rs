//! A uniform grid over the x/y of a set of mobs, for the scans that ask "who is within `r` of here".
//!
//! The C++ answers these with a walk of the entity list (or a close-mob list) and a distance test per mob;
//! this answers with the mobs of the few cells the test box touches, and the caller keeps its own tests
//! and its own order. The answer is a superset of what the test accepts (never fewer mobs than the walk
//! would have tested), in ascending id order (the order of the entity maps), so a scan that filters
//! the answer gives exactly what the full walk gives.
//!
//! The grid is built from the positions at one moment and holds no reference to the mobs: use it only
//! while no mob it holds moves (a scan that raises no script events, or rebuild it after one that might).

use std::collections::HashMap;

/// the most cells a query walks by coordinate; a larger box walks the occupied cells instead
const MAX_BOX_CELLS: i64 = 4096;
/// coordinates are cut to this cell index, so the cast to `i32` cannot wrap
const CELL_LIMIT: f32 = 1.0e9;

pub struct SpatialGrid {
    inv_cell: f32,
    cells: HashMap<(i32, i32), Vec<u16>>,
    /// mobs whose x or y is not a finite number: every test on them is a comparison with NaN or a huge
    /// value, so the grid cannot place them and every query returns them
    loose: Vec<u16>,
}

impl SpatialGrid {
    /// `cell` is the edge of a cell; near the common range of the scans it asks for (a larger one
    /// gathers more mobs per query, a smaller one walks more cells).
    pub fn new(cell: f32) -> Self {
        let cell = if cell.is_finite() && cell >= 1.0 {
            cell
        } else {
            1.0
        };
        SpatialGrid {
            inv_cell: 1.0 / cell,
            cells: HashMap::new(),
            loose: Vec::new(),
        }
    }

    pub fn from_positions(cell: f32, mobs: impl IntoIterator<Item = (u16, [f32; 4])>) -> Self {
        let mut g = Self::new(cell);
        for (id, p) in mobs {
            g.insert(id, p);
        }
        g
    }

    pub fn insert(&mut self, id: u16, pos: [f32; 4]) {
        if !(pos[0].is_finite() && pos[1].is_finite()) {
            self.loose.push(id);
            return;
        }
        let key = (self.cell_of(pos[0]), self.cell_of(pos[1]));
        self.cells.entry(key).or_default().push(id);
    }

    fn cell_of(&self, v: f32) -> i32 {
        (v * self.inv_cell).floor().clamp(-CELL_LIMIT, CELL_LIMIT) as i32
    }

    /// Every mob `m` with `(m.x - at.x).abs() <= r && (m.y - at.y).abs() <= r` (as f32 arithmetic, the
    /// test of `WillAggro::pass`; any mob nearer than `r` in 2D or 3D passes it), and possibly others, in
    /// ascending id order. A negative `r` or a NaN `at` / `r` asks for no box: the answer is every mob.
    pub fn near(&self, at: [f32; 4], r: f32) -> Vec<u16> {
        let mut out = Vec::new();
        self.near_into(at, r, &mut out);
        out
    }

    pub fn near_into(&self, at: [f32; 4], r: f32, out: &mut Vec<u16>) {
        out.clear();
        if !(at[0].is_finite() && at[1].is_finite() && r.is_finite()) || r < 0.0 {
            self.all_into(out);
            return;
        }
        // a margin for the rounding of `m - at` in f32 (the test subtracts, the grid divides)
        let pad = |v: f32| 1.0 + 1.0e-4 * v.abs().max(r);
        let (px, py) = (pad(at[0]), pad(at[1]));
        let (x0, x1) = (self.cell_of(at[0] - r - px), self.cell_of(at[0] + r + px));
        let (y0, y1) = (self.cell_of(at[1] - r - py), self.cell_of(at[1] + r + py));
        let span = (i64::from(x1) - i64::from(x0) + 1) * (i64::from(y1) - i64::from(y0) + 1);
        if span > MAX_BOX_CELLS {
            for (&(cx, cy), ids) in &self.cells {
                if (x0..=x1).contains(&cx) && (y0..=y1).contains(&cy) {
                    out.extend_from_slice(ids);
                }
            }
        } else {
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    if let Some(ids) = self.cells.get(&(cx, cy)) {
                        out.extend_from_slice(ids);
                    }
                }
            }
        }
        out.extend_from_slice(&self.loose);
        out.sort_unstable();
    }

    fn all_into(&self, out: &mut Vec<u16>) {
        for ids in self.cells.values() {
            out.extend_from_slice(ids);
        }
        out.extend_from_slice(&self.loose);
        out.sort_unstable();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 40) as f32) / (1u64 << 24) as f32
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
    }

    /// the full walk: the ids (ascending) the box test of the scans accepts
    fn walk(mobs: &[(u16, [f32; 4])], at: [f32; 4], r: f32) -> Vec<u16> {
        mobs.iter()
            .filter(|(_, p)| {
                let (dx, dy) = ((p[0] - at[0]).abs(), (p[1] - at[1]).abs());
                !(dx > r || dy > r)
            })
            .map(|&(id, _)| id)
            .collect()
    }

    fn check(mobs: &[(u16, [f32; 4])], g: &SpatialGrid, at: [f32; 4], r: f32) {
        let got = g.near(at, r);
        assert!(got.windows(2).all(|w| w[0] < w[1]), "ascending, no repeats");
        let want = walk(mobs, at, r);
        // what a scan does with the answer: its own test, in the answer's order
        let kept: Vec<u16> = got.iter().copied().filter(|id| want.contains(id)).collect();
        assert_eq!(kept, want, "at {at:?} r {r}");
    }

    /// The grid never drops a mob the full walk accepts, and keeps the walk's order: random positions,
    /// ranges and cell sizes, with mobs on cell edges, far away, and with NaN / infinite coordinates.
    #[test]
    fn near_returns_what_the_full_walk_accepts_in_the_walks_order() {
        let mut rng = Lcg(0x5eed);
        for round in 0..300 {
            let extent = [50.0, 600.0, 4000.0, 40000.0][round % 4];
            let cell = [1.0, 7.5, 70.0, 100.0, 600.0][round % 5];
            let n = 1 + (rng.next() * 400.0) as usize;
            let mut mobs: Vec<(u16, [f32; 4])> = (0..n)
                .map(|i| {
                    let mut p = [
                        rng.range(-extent, extent),
                        rng.range(-extent, extent),
                        rng.range(-50.0, 50.0),
                        0.0,
                    ];
                    match i % 37 {
                        // on a cell edge
                        1 => p[0] = (p[0] / cell).round() * cell,
                        2 => p[1] = (p[1] / cell).round() * cell,
                        // not placeable
                        3 => p[0] = f32::NAN,
                        4 => p[1] = f32::INFINITY,
                        5 => p[0] = f32::NEG_INFINITY,
                        // very far away
                        6 => p[0] = 3.0e30,
                        7 => p[1] = -3.0e38,
                        _ => {}
                    }
                    (i as u16 * 3 + 1, p)
                })
                .collect();
            // ids need not come from 0, and the grid may be filled in any order
            mobs.sort_by_key(|&(id, _)| id);
            let mut shuffled = mobs.clone();
            shuffled.reverse();
            let g = SpatialGrid::from_positions(cell, shuffled);
            for q in 0..60 {
                let at = if q % 6 == 0 {
                    // exactly on a mob: a zero range still finds it
                    mobs[(rng.next() * n as f32) as usize % n].1
                } else {
                    [
                        rng.range(-extent * 1.2, extent * 1.2),
                        rng.range(-extent * 1.2, extent * 1.2),
                        0.0,
                        0.0,
                    ]
                };
                let r = match q % 7 {
                    0 => 0.0,
                    1 => cell,
                    2 => -1.0,
                    3 => f32::NAN,
                    4 => rng.range(0.0, extent * 3.0),
                    _ => rng.range(0.0, 250.0),
                };
                check(&mobs, &g, at, r);
            }
            // the range of a mob to itself and a box that holds the whole map
            check(&mobs, &g, [0.0; 4], f32::MAX);
            check(&mobs, &g, [f32::NAN, 0.0, 0.0, 0.0], 70.0);
        }
    }

    /// The point of the grid: with the mobs spread over a map the answer is a small part of the list.
    #[test]
    fn near_gathers_only_the_cells_around_the_point() {
        let mut rng = Lcg(9);
        let mobs: Vec<(u16, [f32; 4])> = (0..1000)
            .map(|i| {
                (
                    i + 1,
                    [rng.range(0.0, 3000.0), rng.range(0.0, 3000.0), 0.0, 0.0],
                )
            })
            .collect();
        let g = SpatialGrid::from_positions(70.0, mobs.iter().copied());
        let got = g.near([1500.0, 1500.0, 0.0, 0.0], 70.0);
        assert!(got.len() < 50, "{} of 1000", got.len());
        assert!(g.near([1500.0, 1500.0, 0.0, 0.0], 1.0e9).len() == 1000);
    }
}
