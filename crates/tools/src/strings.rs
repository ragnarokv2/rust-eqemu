//! common/strings.cpp conversions with the exact MSVC behaviour the C++ relies on
//! (32-bit `long`, exceptions turned into the fallback 0). Inputs are C strings:
//! anything after a NUL byte is ignored, like `std::string(const char*)`.

fn cstr(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |n| &s[..n])
}

/// Strings::IsNumber: every byte is a digit, except bytes equal to a leading '-'.
pub fn is_number(s: &[u8]) -> bool {
    let s = cstr(s);
    s.iter()
        .all(|&c| (c == b'-' && s[0] == b'-') || c.is_ascii_digit())
}

/// strtol/strtoul style prefix parse after IsNumber passed: sign, digits.
/// None = no digits (invalid_argument) or magnitude overflow of u32 (out_of_range).
fn parse_prefix(s: &[u8]) -> Option<(bool, u64)> {
    let (neg, rest) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        _ => (false, s),
    };
    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let mut v: u64 = 0;
    for &c in &rest[..digits] {
        v = v * 10 + u64::from(c - b'0');
        if v > u64::from(u32::MAX) + 1 {
            return Some((neg, u64::MAX)); // already out of every range we check
        }
    }
    Some((neg, v))
}

/// Strings::ToInt (std::stoi, fallback 0).
pub fn to_int(s: &[u8]) -> i32 {
    let s = cstr(s);
    if !is_number(s) {
        return 0;
    }
    match parse_prefix(s) {
        Some((true, v)) if v <= 1 << 31 => (v as i64).wrapping_neg() as i32,
        Some((false, v)) if v < 1 << 31 => v as i32,
        _ => 0,
    }
}

/// Strings::ToUnsignedInt (std::stoul on 32-bit unsigned long: "-1" is 4294967295).
pub fn to_uint(s: &[u8]) -> u32 {
    let s = cstr(s);
    if !is_number(s) {
        return 0;
    }
    match parse_prefix(s) {
        Some((neg, v)) if v <= u64::from(u32::MAX) => {
            if neg {
                (v as u32).wrapping_neg()
            } else {
                v as u32
            }
        }
        _ => 0,
    }
}

/// Strings::ToFloat (IsFloat via strtof, then std::stof, fallback 0).
// shortcut: hex floats ("0x1p3") and strtof's ERANGE on underflow are not modelled; DB float text never uses them.
pub fn to_float(s: &[u8]) -> f32 {
    let s = cstr(s);
    let Ok(text) = std::str::from_utf8(s) else {
        return 0.0;
    };
    let t = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    match t.parse::<f32>() {
        // stof throws out_of_range when strtof overflows to HUGE_VAL.
        Ok(v) if v.is_infinite() && !t.to_ascii_lowercase().contains("inf") => 0.0,
        Ok(v) => v,
        Err(_) => 0.0,
    }
}

/// Strings::ToBool: substring matches (case sensitive) or a non-zero number.
pub fn to_bool(s: &[u8]) -> bool {
    let s = cstr(s);
    let has = |n: &[u8]| s.windows(n.len()).any(|w| w == n);
    // "yes", "enabled" are covered by "y" and "enable".
    has(b"true") || has(b"y") || has(b"on") || has(b"enable") || (is_number(s) && to_int(s) != 0)
}

/// strn0cpy: strncpy (zero padded) then force the last byte to 0.
pub fn strn0cpy(dest: &mut [u8], src: &[u8]) {
    if dest.is_empty() {
        return;
    }
    let src = cstr(src);
    let n = src.len().min(dest.len());
    dest[..n].copy_from_slice(&src[..n]);
    dest[n..].fill(0);
    let last = dest.len() - 1;
    dest[last] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints_match_stoi_stoul() {
        assert_eq!(to_int(b"42"), 42);
        assert_eq!(to_int(b"-42"), -42);
        assert_eq!(to_int(b""), 0);
        assert_eq!(to_int(b"-"), 0);
        assert_eq!(to_int(b"--1"), 0);
        assert_eq!(to_int(b"-12-3"), -12);
        assert_eq!(to_int(b"1.5"), 0);
        assert_eq!(to_int(b"2147483647"), i32::MAX);
        assert_eq!(to_int(b"2147483648"), 0);
        assert_eq!(to_int(b"-2147483648"), i32::MIN);
        assert_eq!(to_int(b"99999999999999999999"), 0);
        assert_eq!(to_uint(b"-1"), u32::MAX);
        assert_eq!(to_uint(b"4294967295"), u32::MAX);
        assert_eq!(to_uint(b"4294967296"), 0);
        assert_eq!(to_uint(b"abc"), 0);
    }

    #[test]
    fn floats_and_bools() {
        assert_eq!(to_float(b"1.5"), 1.5);
        assert_eq!(to_float(b" 2"), 2.0);
        assert_eq!(to_float(b"2 "), 0.0);
        assert_eq!(to_float(b""), 0.0);
        assert_eq!(to_float(b"1e39"), 0.0);
        assert!(to_bool(b"true") && to_bool(b"yes") && to_bool(b"1") && to_bool(b"-3"));
        assert!(!to_bool(b"false") && !to_bool(b"0") && !to_bool(b""));
    }

    #[test]
    fn strn0cpy_pads_and_terminates() {
        let mut d = [0xAAu8; 5];
        strn0cpy(&mut d, b"ab");
        assert_eq!(d, [b'a', b'b', 0, 0, 0]);
        strn0cpy(&mut d, b"abcdefg");
        assert_eq!(d, [b'a', b'b', b'c', b'd', 0]);
        strn0cpy(&mut d, b"x\0yz");
        assert_eq!(d, [b'x', 0, 0, 0, 0]);
    }
}
