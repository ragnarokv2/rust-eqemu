//! EQ::Random (common/random.h): `zone->random`, behind a trait so tests can script the rolls the
//! C++ makes (spawn group picks, respawn variance, waypoint and roambox choices).

/// The calls the zone makes on `zone->random`.
pub trait ZoneRandom: Send + Sync {
    /// Int(low, high): uniform in [low, high]; swapped when low > high.
    fn int(&mut self, low: i32, high: i32) -> i32;
    /// Real(low, high): uniform in [low, high); swapped when low > high.
    fn real(&mut self, low: f64, high: f64) -> f64;
    /// Roll0(max): Int(0, max - 1), or 0 when max - 1 <= 0.
    fn roll0(&mut self, max: i32) -> i32 {
        if max - 1 > 0 { self.int(0, max - 1) } else { 0 }
    }
}

/// The server's generator (the C++ uses std::mt19937 seeded from std::random_device).
pub struct StdRandom(rand::rngs::StdRng);

impl Default for StdRandom {
    fn default() -> Self {
        use rand::SeedableRng;
        StdRandom(rand::rngs::StdRng::from_os_rng())
    }
}

impl ZoneRandom for StdRandom {
    fn int(&mut self, mut low: i32, mut high: i32) -> i32 {
        use rand::Rng;
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        self.0.random_range(low..=high)
    }

    fn real(&mut self, mut low: f64, mut high: f64) -> f64 {
        use rand::Rng;
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        // uniform_real_distribution(a, a) returns a; rand panics on an empty range
        let ordered = matches!(low.partial_cmp(&high), Some(std::cmp::Ordering::Less));
        if !ordered || !low.is_finite() || !high.is_finite() {
            return low;
        }
        self.0.random_range(low..high)
    }
}

/// A scripted generator for tests: each call returns the next value (ints clamped into range,
/// like a real draw would be); an empty script returns the low end.
#[derive(Default)]
pub struct Scripted {
    pub values: std::collections::VecDeque<f64>,
    /// every call, as ("int"|"real", low, high, result)
    pub calls: Vec<(&'static str, f64, f64, f64)>,
}

impl Scripted {
    pub fn new(v: &[f64]) -> Self {
        Scripted {
            values: v.iter().copied().collect(),
            calls: vec![],
        }
    }
}

impl ZoneRandom for Scripted {
    fn int(&mut self, mut low: i32, mut high: i32) -> i32 {
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        let v = self
            .values
            .pop_front()
            .map_or(low, |v| (v as i32).clamp(low, high));
        self.calls.push(("int", low as f64, high as f64, v as f64));
        v
    }

    fn real(&mut self, mut low: f64, mut high: f64) -> f64 {
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        let v = self.values.pop_front().unwrap_or(low);
        self.calls.push(("real", low, high, v));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_random_stays_in_range_and_swaps() {
        let mut r = StdRandom::default();
        for _ in 0..1000 {
            let v = r.int(5, 1);
            assert!((1..=5).contains(&v));
            let f = r.real(2.0, -2.0);
            assert!((-2.0..2.0).contains(&f));
        }
        assert_eq!(r.int(7, 7), 7);
        assert_eq!(r.real(3.0, 3.0), 3.0);
        assert_eq!(r.roll0(1), 0);
        assert_eq!(r.roll0(0), 0);
    }
}
