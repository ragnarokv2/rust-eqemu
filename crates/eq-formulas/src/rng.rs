//! The random source the formulas draw from: `EQ::Random` (common/random.h) as an injected trait, so a
//! caller picks the generator and tests can replay the exact draws the C++ made.

/// The two primitive draws of `EQ::Random`. `int` and `real` get `low <= high` (the provided methods
/// swap first, as the C++ does).
pub trait EqRandom {
    /// A uniform integer in `[low, high]`.
    fn int_range(&mut self, low: i32, high: i32) -> i32;
    /// A uniform real in `[low, high)`.
    fn real_range(&mut self, low: f64, high: f64) -> f64;

    /// `Random::Int`
    fn int(&mut self, low: i32, high: i32) -> i32 {
        if low > high {
            self.int_range(high, low)
        } else {
            self.int_range(low, high)
        }
    }
    /// `Random::Real`
    fn real(&mut self, low: f64, high: f64) -> f64 {
        if low > high {
            self.real_range(high, low)
        } else {
            self.real_range(low, high)
        }
    }
    /// `Random::Roll(int)`: true with `required` percent.
    fn roll(&mut self, required: i32) -> bool {
        self.int(0, 99) < required
    }
    /// `Random::Roll(double)`: true with probability `required`.
    fn roll_f(&mut self, required: f64) -> bool {
        self.real(0.0, 1.0) <= required
    }
    /// `Random::Roll0`: `[0, max)`, 0 when `max <= 1`.
    fn roll0(&mut self, max: i32) -> i32 {
        if max - 1 > 0 { self.int(0, max - 1) } else { 0 }
    }
}
