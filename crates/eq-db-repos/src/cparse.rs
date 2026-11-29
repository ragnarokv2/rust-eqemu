//! The C number parsers the generated C++ reads rows with. The server is a Windows (MinGW) build,
//! so `long` is 32 bits: `atoi`/`strtoul` clamp at the 32-bit limits, `strtoll`/`strtoull` at 64.

fn skip_ws(s: &[u8]) -> &[u8] {
    let n = s
        .iter()
        .take_while(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .count();
    &s[n..]
}

/// Sign and the magnitude of the leading decimal digits, `None` if the magnitude overflows u64.
fn sign_digits(s: &[u8]) -> (bool, Option<u64>) {
    let s = skip_ws(s);
    let (neg, s) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: Option<u64> = Some(0);
    for &c in s.iter().take_while(|c| c.is_ascii_digit()) {
        v = v
            .and_then(|v| v.checked_mul(10))
            .and_then(|v| v.checked_add(u64::from(c - b'0')));
    }
    (neg, v)
}

fn signed(s: &[u8], min: i64, max: i64) -> i64 {
    match sign_digits(s) {
        (false, Some(v)) => i64::try_from(v).map_or(max, |v| v.min(max)),
        (true, Some(v)) => i64::try_from(v).map_or(min, |v| (-v).max(min)),
        (false, None) => max,
        (true, None) => min,
    }
}

fn unsigned(s: &[u8], max: u64) -> u64 {
    match sign_digits(s) {
        (_, Some(v)) if v > max => max,
        (_, None) => max,
        (false, Some(v)) => v,
        (true, Some(v)) => v.wrapping_neg() & max,
    }
}

pub fn atoi(s: &[u8]) -> i32 {
    signed(s, i32::MIN.into(), i32::MAX.into()) as i32
}

pub fn strtoll(s: &[u8]) -> i64 {
    signed(s, i64::MIN, i64::MAX)
}

pub fn strtoul(s: &[u8]) -> u32 {
    unsigned(s, u32::MAX.into()) as u32
}

pub fn strtoull(s: &[u8]) -> u64 {
    unsigned(s, u64::MAX)
}

/// The longest prefix that is a decimal float (`[+-]digits[.digits][e[+-]digits]`), parsed.
fn float_prefix(s: &[u8]) -> f64 {
    let s = skip_ws(s);
    let digits = |i: usize| s[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let int = digits(i);
    i += int;
    let mut frac = 0;
    if s.get(i) == Some(&b'.') {
        frac = digits(i + 1);
        i += 1 + frac;
    }
    if int + frac == 0 {
        return 0.0;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + usize::from(matches!(s.get(i + 1), Some(b'+' | b'-')));
        let e = digits(j);
        if e > 0 {
            i = j + e;
        }
    }
    std::str::from_utf8(&s[..i])
        .ok()
        .and_then(|t| t.trim_end_matches('.').parse().ok())
        .unwrap_or(0.0)
}

pub fn strtof(s: &[u8]) -> f32 {
    float_prefix(s) as f32
}

pub fn strtod(s: &[u8]) -> f64 {
    float_prefix(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_semantics() {
        assert_eq!(atoi(b"  -12abc"), -12);
        assert_eq!(atoi(b"99999999999"), i32::MAX);
        assert_eq!(atoi(b"x"), 0);
        assert_eq!(strtoll(b"1700000000.000000"), 1_700_000_000);
        assert_eq!(strtoll(b"-99999999999999999999"), i64::MIN);
        assert_eq!(strtoul(b"-1"), u32::MAX);
        assert_eq!(strtoul(b"4294967296"), u32::MAX);
        assert_eq!(strtoull(b"18446744073709551615"), u64::MAX);
        assert_eq!(strtoull(b"-1"), u64::MAX);
        assert_eq!(strtof(b"1.5"), 1.5);
        assert_eq!(strtof(b"-0.25e1x"), -2.5);
        assert_eq!(strtof(b"3."), 3.0);
        assert_eq!(strtof(b"1e"), 1.0);
        assert_eq!(strtod(b".5"), 0.5);
        assert_eq!(strtod(b"abc"), 0.0);
    }
}
