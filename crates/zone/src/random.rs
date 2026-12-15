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

/// std::mt19937 (the engine of `EQ::Random`, common/random.h).
pub struct Mt19937 {
    mt: [u32; 624],
    idx: usize,
}

impl Mt19937 {
    /// `std::mt19937::seed(value)` (the C++ passes the 32 bit seed it got from `std::random_device`).
    pub fn new(seed: u32) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            mt[i] = 1812433253u32
                .wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        Mt19937 { mt, idx: 624 }
    }

    /// One 32 bit output (`operator()`).
    pub fn next_u32(&mut self) -> u32 {
        if self.idx >= 624 {
            for i in 0..624 {
                let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
                let mut v = self.mt[(i + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= 0x9908_b0df;
                }
                self.mt[i] = v;
            }
            self.idx = 0;
        }
        let mut y = self.mt[self.idx];
        self.idx += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }
}

/// A seed the differential harness sets for the zones it starts next (-1: none). Test use only.
static SEED_OVERRIDE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

/// Differential harness only: the zones started after this call draw from `seed` (None: back to `EQBOT_RNG_SEED`
/// or the OS).
pub fn set_seed(seed: Option<u32>) {
    SEED_OVERRIDE.store(
        seed.map_or(-1, i64::from),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// `EQBOT_RNG_SEED` (test and differential-harness use only, like the C++ test patch
/// `crates/eq-bot/diff/eqbot-rng-seed.patch`): every generator starts from this seed. Unset, the OS gives it.
fn seed_from_env() -> u32 {
    let o = SEED_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
    if o >= 0 {
        return o as u32;
    }
    match std::env::var("EQBOT_RNG_SEED") {
        // strtoull then the cast to uint32_t, like the patch
        Ok(v) => v.trim().parse::<u64>().unwrap_or(0) as u32,
        Err(_) => rand::random(),
    }
}

/// `EQBOT_RNG_TRACE=<file>`: every draw is appended to the file as `RNG i <low> <high> <result>` /
/// `RNG r ...` (the C++ patch prints the same to stderr, with the generator's address after `RNG`).
fn trace(line: std::fmt::Arguments) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> =
        std::sync::OnceLock::new();
    let f = FILE.get_or_init(|| {
        let path = std::env::var_os("EQBOT_RNG_TRACE")?;
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        Some(std::sync::Mutex::new(f))
    });
    if let Some(f) = f {
        let mut f = f.lock().unwrap();
        let _ = writeln!(f, "RNG {line}");
        // EQBOT_RNG_CALLERS=1: the three callers outside this file, like the C++ patch's backtrace
        if std::env::var_os("EQBOT_RNG_CALLERS").is_some() {
            let bt = std::backtrace::Backtrace::force_capture().to_string();
            let callers: Vec<&str> = bt
                .lines()
                .filter(|l| {
                    l.trim_start().contains(": ")
                        && !l.contains("random::")
                        && !l.contains("FormulaRandom")
                })
                .filter(|l| l.contains("rust_zone::") || l.contains("rust_world::"))
                .take(3)
                .map(str::trim)
                .collect();
            let _ = writeln!(f, "  @ {}", callers.join(" <- "));
        }
    }
}

/// The server's generator: `EQ::Random`, an `std::mt19937` with libstdc++'s `uniform_int_distribution` and
/// `uniform_real_distribution`, so a seeded run draws what the C++ draws (the same numbers for the same calls).
pub struct StdRandom(Mt19937);

impl StdRandom {
    pub fn seeded(seed: u32) -> Self {
        StdRandom(Mt19937::new(seed))
    }
}

impl Default for StdRandom {
    fn default() -> Self {
        StdRandom::seeded(seed_from_env())
    }
}

impl ZoneRandom for StdRandom {
    fn int(&mut self, mut low: i32, mut high: i32) -> i32 {
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        let urange = (high as u32).wrapping_sub(low as u32);
        // libstdc++ (bits/uniform_int_dist.h): the engine's range is 2^32-1, so a smaller range is
        // Lemire's nearly divisionless method, an equal one is the raw output
        let off = if urange == u32::MAX {
            self.0.next_u32()
        } else {
            let range = urange + 1;
            let mut product = u64::from(self.0.next_u32()) * u64::from(range);
            if (product as u32) < range {
                let threshold = range.wrapping_neg() % range;
                while (product as u32) < threshold {
                    product = u64::from(self.0.next_u32()) * u64::from(range);
                }
            }
            (product >> 32) as u32
        };
        let r = (low as u32).wrapping_add(off) as i32;
        trace(format_args!("i {low} {high} {r}"));
        r
    }

    fn real(&mut self, mut low: f64, mut high: f64) -> f64 {
        if low > high {
            std::mem::swap(&mut low, &mut high);
        }
        // std::generate_canonical<double, 53>: two 32 bit outputs, summed in double like libstdc++
        let r32 = 4294967296.0f64;
        let mut sum = 0.0f64;
        let mut tmp = 1.0f64;
        for _ in 0..2 {
            sum += f64::from(self.0.next_u32()) * tmp;
            tmp *= r32;
        }
        let mut canon = sum / tmp;
        if canon >= 1.0 {
            canon = f64::from_bits(1.0f64.to_bits() - 1);
        }
        let r = canon * (high - low) + low;
        trace(format_args!("r {low:.17e} {high:.17e} {r:.17e}"));
        r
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

/// A test generator that returns the low end of every range and writes each `(low, high)` of an `int` call to a log the
/// test keeps: the draws a code path makes, in order (the C++ draws a number whether or not its result matters).
#[cfg(test)]
pub(crate) struct Recorded(pub std::sync::Arc<std::sync::Mutex<Vec<(i32, i32)>>>);

#[cfg(test)]
impl ZoneRandom for Recorded {
    fn int(&mut self, low: i32, high: i32) -> i32 {
        self.0.lock().unwrap().push((low, high));
        low
    }

    fn real(&mut self, low: f64, high: f64) -> f64 {
        self.0.lock().unwrap().push((low as i32, high as i32));
        low
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values printed by libstdc++ (g++ 13, `std::mt19937` + `uniform_int_distribution<int>` /
    /// `uniform_real_distribution<double>` with the same seeds), so a seeded run draws what the C++ draws.
    #[test]
    fn it_draws_what_libstdcxx_draws() {
        let mut g = Mt19937::new(12345);
        assert_eq!(
            [g.next_u32(), g.next_u32(), g.next_u32()],
            [3992670690, 3823185381, 1358822685]
        );
        // one generator for all the ranges, 6 draws each (the C++ program did the same)
        let mut r = StdRandom::seeded(12345);
        let mut ints = |lo, hi, want: [i32; 6]| {
            assert_eq!([(); 6].map(|_| r.int(lo, hi)), want, "{lo}..{hi}");
        };
        ints(0, 99, [92, 89, 31, 13, 18, 3]);
        ints(1, 6, [2, 5, 4, 4, 4, 6]);
        ints(5, 5, [5; 6]);
        ints(0, 1, [1, 0, 1, 1, 1, 0]);
        ints(-3, 3, [-3, -1, -3, -1, -1, 2]);
        ints(
            0,
            1_000_000,
            [656411, 627094, 809813, 907925, 872176, 556397],
        );
        ints(
            1,
            2_000_000_000,
            [
                1929295197, 1679838507, 1447370694, 100975914, 1284950655, 1612469690,
            ],
        );
        ints(
            0,
            i32::MAX,
            [
                1540719904, 1998911479, 1004161217, 781747582, 699187774, 1483799362,
            ],
        );
        ints(
            i32::MIN,
            i32::MAX,
            [
                -259224433,
                -1592081801,
                986507083,
                1428877198,
                2121776499,
                -780164783,
            ],
        );
        let mut r = StdRandom::seeded(777);
        assert_eq!(r.real(0.0, 1.0), 0.64644975567997054);
        assert_eq!(r.real(0.0, 1.0), 0.20072624979129913);
        let mut r = StdRandom::seeded(1);
        assert_eq!(r.int(0, 99), 41);
        assert_eq!(r.real(0.0, 1.0), 0.72032448952020722);
        assert_eq!(r.int(1, 20), 19);
        // 200000 rounds of mixed calls (a range that rejects, a degenerate one that still draws): one hash
        let mut r = StdRandom::seeded(4242);
        let mut h: u64 = 1469598103934665603;
        let mut mix = |v: u64| h = (h ^ v).wrapping_mul(1099511628211);
        for _ in 0..200_000 {
            mix(r.int(0, 2_000_000_000) as u32 as u64);
            mix(r.int(-50, 5000) as u32 as u64);
            mix(r.int(7, 7) as u32 as u64);
            mix(r.real(0.0, 1.0).to_bits());
            mix(r.real(4.0, 4.0).to_bits());
        }
        assert_eq!(h, 5418136496631186817);
        assert_eq!(r.0.next_u32(), 1488043149);
    }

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
