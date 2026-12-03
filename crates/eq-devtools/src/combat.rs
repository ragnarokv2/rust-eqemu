//! `utils/combat-sim`: a page that draws, ten times a second, one roll D1..D20 from an offense and a
//! mitigation and charts how often each came up. Here the same round, a given number of times.
//!
//! The page computes in JavaScript numbers and calls `parseInt` on them, which reads the number's
//! text: `parseInt(2e-7)` is 2. `round` does the same arithmetic, so that it gives the page's roll for
//! every input, the ones the page's author did not mean included.

/// JavaScript's `parseInt(x)` for a number `x`.
pub fn parse_int(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let a = x.abs();
    if a == 0.0 {
        return 0.0;
    }
    if !(1e-6..1e21).contains(&a) {
        // JavaScript writes these as `d.ddde+n`, and parseInt stops at the point or the `e`
        let digit = f64::from(format!("{a:e}").as_bytes()[0] - b'0');
        return if x < 0.0 { -digit } else { digit };
    }
    x.trunc()
}

/// The page's `getRandomInt(min, max)`, with `r` for `Math.random()`.
pub fn random_int(r: f64, min: f64, max: f64) -> f64 {
    let (min, max) = (min.ceil(), max.floor());
    (r * (max - min)).floor() + min
}

/// One round of the page: the roll, 1 to 20, for the two random numbers it draws (`r1` for the
/// offense, `r2` for the mitigation). `None` where the page's round fails and counts nothing (the
/// index is not a number, as when offense + mitigation + 10 is below 2).
pub fn round(offense: f64, mitigation: f64, r1: f64, r2: f64) -> Option<usize> {
    let o = random_int(r1, 0.0, offense + 5.0);
    let m = random_int(r2, 0.0, mitigation + 5.0);
    let avg = parse_int((offense + mitigation + 10.0) / 2.0);
    let mut index = parse_int((o - m) + avg / 2.0);
    if index < 0.0 {
        index = 0.0;
    }
    index = parse_int(index * 20.0 / avg);
    if index >= 20.0 {
        index = 19.0;
    }
    if index < 0.0 {
        index = 0.0;
    }
    (!index.is_nan()).then(|| index as usize + 1)
}

/// `rounds` rounds with `random` for `Math.random()`: how often each roll came up, and the rounds
/// that counted nothing.
pub fn run(
    offense: f64,
    mitigation: f64,
    rounds: u64,
    mut random: impl FnMut() -> f64,
) -> ([u64; 20], u64) {
    let (mut counts, mut none) = ([0u64; 20], 0u64);
    for _ in 0..rounds {
        let (r1, r2) = (random(), random());
        match round(offense, mitigation, r1, r2) {
            Some(roll) => counts[roll - 1] += 1,
            None => none += 1,
        }
    }
    (counts, none)
}

/// What the program prints: the chart's twenty bars as lines.
pub fn report(counts: &[u64; 20], none: u64) -> String {
    let mut out = String::new();
    for (i, n) in counts.iter().enumerate() {
        out += &format!("D{}\t{n}\n", i + 1);
    }
    if none != 0 {
        out += &format!("{none} rounds gave no roll\n");
    }
    out
}
