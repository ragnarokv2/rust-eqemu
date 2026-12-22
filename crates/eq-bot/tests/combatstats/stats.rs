//! The tests of the "combatstats" scenarios: two-proportion z-test, chi-square on histograms, Welch's test on means,
//! and the smallest difference a test can see (80 % power). No dependencies; checked against known values below.

/// Every comparison is made at this level: a run of a dozen tests with a dozen numbers each should not fail by
/// chance, so it is far below the usual 0.05.
pub const ALPHA: f64 = 0.001;
/// z for ALPHA two sided (3.29) plus z for 80 % power (0.84).
const Z_DETECT: f64 = 3.2905 + 0.8416;

/// ln Gamma (Lanczos, g = 7).
fn ln_gamma(x: f64) -> f64 {
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = x - 1.0;
    let mut a = C[0];
    let t = x + 7.5;
    for (i, c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Upper regularised incomplete gamma Q(a, x) (series below a+1, continued fraction above).
fn gamma_q(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 1.0;
    }
    if x < a + 1.0 {
        let (mut sum, mut term, mut n) = (1.0 / a, 1.0 / a, a);
        for _ in 0..500 {
            n += 1.0;
            term *= x / n;
            sum += term;
            if term.abs() < sum.abs() * 1e-15 {
                break;
            }
        }
        1.0 - sum * (-x + a * x.ln() - ln_gamma(a)).exp()
    } else {
        let tiny = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / tiny;
        let mut d = 1.0 / b;
        let mut h = d;
        for i in 1..500 {
            let an = -(i as f64) * (i as f64 - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < tiny {
                d = tiny;
            }
            c = b + an / c;
            if c.abs() < tiny {
                c = tiny;
            }
            d = 1.0 / d;
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 1e-15 {
                break;
            }
        }
        (-x + a * x.ln() - ln_gamma(a)).exp() * h
    }
}

/// P(chi-square with `df` degrees of freedom >= x).
pub fn chi2_sf(x: f64, df: f64) -> f64 {
    gamma_q(df / 2.0, x / 2.0)
}

/// Two sided normal tail P(|Z| >= |z|).
pub fn normal_p(z: f64) -> f64 {
    // |Z| >= z is chi-square with 1 degree of freedom >= z^2
    chi2_sf(z * z, 1.0)
}

/// Two-proportion z-test (pooled): k1 of n1 against k2 of n2. Returns (z, two sided p). With nothing to
/// compare (no samples, or the pooled rate 0 or 1: both sides equal) p is 1.
pub fn two_prop(k1: u64, n1: u64, k2: u64, n2: u64) -> (f64, f64) {
    if n1 == 0 || n2 == 0 {
        return (0.0, 1.0);
    }
    let (n1f, n2f) = (n1 as f64, n2 as f64);
    let p = (k1 + k2) as f64 / (n1f + n2f);
    let se = (p * (1.0 - p) * (1.0 / n1f + 1.0 / n2f)).sqrt();
    if se == 0.0 {
        return (0.0, 1.0);
    }
    let z = (k1 as f64 / n1f - k2 as f64 / n2f) / se;
    (z, normal_p(z))
}

/// The smallest difference of two rates around `p` that a two-proportion test at ALPHA finds 80 % of the time.
pub fn detectable_diff(p: f64, n1: u64, n2: u64) -> f64 {
    if n1 == 0 || n2 == 0 {
        return f64::NAN;
    }
    let p = p.clamp(0.01, 0.99);
    Z_DETECT * (p * (1.0 - p) * (1.0 / n1 as f64 + 1.0 / n2 as f64)).sqrt()
}

/// Chi-square test of homogeneity of two histograms over the same bins. Bins are pooled from the left until
/// both stacks together have at least 10 samples in the pool (expected counts of 5 or more each), a last small
/// pool joins the one before. Returns (chi2, degrees of freedom, p); one pooled bin or an empty side is (0, 0, 1).
pub fn chi2_hist(a: &[u64], b: &[u64]) -> (f64, usize, f64) {
    assert_eq!(a.len(), b.len());
    let (na, nb): (u64, u64) = (a.iter().sum(), b.iter().sum());
    if na == 0 || nb == 0 {
        return (0.0, 0, 1.0);
    }
    let mut pools: Vec<(u64, u64)> = vec![];
    let (mut ca, mut cb) = (0u64, 0u64);
    for (x, y) in a.iter().zip(b) {
        ca += x;
        cb += y;
        if ca + cb >= 10 {
            pools.push((ca, cb));
            (ca, cb) = (0, 0);
        }
    }
    if ca + cb > 0 {
        match pools.last_mut() {
            Some(l) => {
                l.0 += ca;
                l.1 += cb;
            }
            None => pools.push((ca, cb)),
        }
    }
    if pools.len() < 2 {
        return (0.0, 0, 1.0);
    }
    let n = (na + nb) as f64;
    let mut chi = 0.0;
    for (x, y) in &pools {
        let col = (x + y) as f64;
        let (ea, eb) = (col * na as f64 / n, col * nb as f64 / n);
        chi += (*x as f64 - ea).powi(2) / ea + (*y as f64 - eb).powi(2) / eb;
    }
    let df = pools.len() - 1;
    (chi, df, chi2_sf(chi, df as f64))
}

/// Mean, variance (n - 1) and count of a sample.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moments {
    pub n: u64,
    pub mean: f64,
    pub var: f64,
}

pub fn moments(v: &[f64]) -> Moments {
    let n = v.len() as u64;
    if n == 0 {
        return Moments::default();
    }
    let mean = v.iter().sum::<f64>() / n as f64;
    let var = if n > 1 {
        v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64
    } else {
        0.0
    };
    Moments { n, mean, var }
}

/// Welch's test on two means (normal approximation of the t distribution: the samples are in the hundreds).
/// Returns (z, p); p is 1 when either side has fewer than 30 samples or neither varies.
pub fn welch(a: Moments, b: Moments) -> (f64, f64) {
    if a.n < 30 || b.n < 30 {
        return (0.0, 1.0);
    }
    let se = (a.var / a.n as f64 + b.var / b.n as f64).sqrt();
    if se == 0.0 {
        return (0.0, if a.mean == b.mean { 1.0 } else { 0.0 });
    }
    let z = (a.mean - b.mean) / se;
    (z, normal_p(z))
}

/// The exact permutation test on two means: of all ways to split the pooled values into groups of these sizes, the
/// share whose means are at least as far apart. For a number each pair of fighters gives once, where the swings
/// inside a pair move together and counting them as trials of their own finds differences that are not there.
/// shortcut: one bit per value, so at most 24 of them; sample the splits if a scenario ever has more.
pub fn permutation(a: &[f64], b: &[f64]) -> f64 {
    let all: Vec<f64> = a.iter().chain(b).copied().collect();
    assert!(all.len() <= 24, "permutation: {} values", all.len());
    let total: f64 = all.iter().sum();
    let apart = |sum: f64| (sum / a.len() as f64 - (total - sum) / b.len() as f64).abs();
    let seen = apart(a.iter().sum()) - 1e-9;
    let (mut far, mut splits) = (0u32, 0u32);
    for mask in 0u32..1 << all.len() {
        if mask.count_ones() as usize != a.len() {
            continue;
        }
        let sum = (0..all.len())
            .filter(|i| mask >> i & 1 == 1)
            .map(|i| all[i])
            .sum();
        splits += 1;
        far += u32::from(apart(sum) >= seen);
    }
    far as f64 / splits as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_normal_and_chi_square_tails_match_known_values() {
        assert!((normal_p(1.959_964) - 0.05).abs() < 1e-5);
        assert!((normal_p(3.290_527) - 0.001).abs() < 1e-5);
        // chi-square: df 1 at 3.841 is 0.05, df 5 at 15.086 is 0.01, df 10 at 29.588 is 0.001
        assert!((chi2_sf(3.841_459, 1.0) - 0.05).abs() < 1e-5);
        assert!((chi2_sf(15.086_272, 5.0) - 0.01).abs() < 1e-6);
        assert!((chi2_sf(29.588_298, 10.0) - 0.001).abs() < 1e-6);
        assert_eq!(chi2_sf(0.0, 3.0), 1.0);
    }

    #[test]
    fn two_proportions() {
        // 50 % against 50 %: no difference
        assert!(two_prop(500, 1000, 500, 1000).1 > 0.99);
        // 50 % against 56 % with 1000 each: z = 2.7, p = 0.007: not below ALPHA
        let (z, p) = two_prop(500, 1000, 560, 1000);
        assert!((z + 2.68).abs() < 0.02 && p > ALPHA && p < 0.01, "{z} {p}");
        // 50 % against 60 %: z = 4.5
        assert!(two_prop(500, 1000, 600, 1000).1 < ALPHA);
        // nothing to compare
        assert_eq!(two_prop(0, 100, 0, 100).1, 1.0);
        assert_eq!(two_prop(100, 100, 100, 100).1, 1.0);
        assert_eq!(two_prop(0, 0, 5, 10).1, 1.0);
    }

    #[test]
    fn what_a_test_can_see() {
        // 1000 each around 50 %: 4.13 * sqrt(2 * 0.25 / 1000) = 0.0924
        assert!((detectable_diff(0.5, 1000, 1000) - 0.0924).abs() < 0.001);
        // a diff of that size is found about 4 times in 5: just above it passes the test
        let k2 = 500 + (0.0924f64 * 1000.0) as u64 + 20;
        assert!(two_prop(500, 1000, k2, 1000).1 < ALPHA);
    }

    #[test]
    fn histograms() {
        let same = [10, 40, 80, 40, 10];
        assert!(chi2_hist(&same, &same).2 > 0.99);
        // a shifted histogram of the same size
        let shifted = [0, 10, 40, 80, 50];
        assert!(chi2_hist(&same, &shifted).2 < ALPHA);
        // small bins pool: only the tail differs by one sample
        let (_, df, p) = chi2_hist(&[100, 100, 1, 0], &[100, 100, 0, 1]);
        assert!(df >= 1 && p > 0.5);
        assert_eq!(chi2_hist(&[0, 0], &[5, 5]).2, 1.0);
    }

    #[test]
    fn pairs_are_split_every_way() {
        let a: Vec<f64> = (0..9).map(|i| i as f64).collect();
        let b: Vec<f64> = (0..9).map(|i| i as f64 + 10.0).collect();
        assert_eq!(permutation(&a, &a), 1.0);
        // wholly apart: only this split and its mirror are as far, 2 of C(18, 9) = 48620
        assert!((permutation(&a, &b) - 2.0 / 48620.0).abs() < 1e-12);
        // one pair of nine far off is not a difference
        let mut c = a.clone();
        c[0] = 100.0;
        assert!(permutation(&a, &c) > ALPHA);
    }

    #[test]
    fn means() {
        let a: Vec<f64> = (0..400).map(|i| (i % 20) as f64).collect();
        let b: Vec<f64> = (0..400).map(|i| (i % 20) as f64 + 3.0).collect();
        assert!(welch(moments(&a), moments(&a)).1 > 0.99);
        assert!(welch(moments(&a), moments(&b)).1 < ALPHA);
        assert_eq!(welch(moments(&a[..10]), moments(&b)).1, 1.0);
    }
}
