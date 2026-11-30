//! The common/strings.cpp conversions zone uses (same fallbacks and quirks).

/// Strings::IsNumber: digits only, except that every char equal to a leading '-' is skipped
/// (so "--5" passes and then fails in stoi). The empty string passes.
pub fn is_number(s: &str) -> bool {
    let first = s.as_bytes().first().copied();
    s.bytes()
        .all(|c| (first == Some(b'-') && c == b'-') || c.is_ascii_digit())
}

/// std::stoi / stoul prefix parse on a string IsNumber accepted: optional sign, digits.
fn stol(s: &str) -> Option<i64> {
    let (neg, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let v: i64 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// Strings::ToInt(s, 0)
pub fn to_int(s: &str) -> i32 {
    to_int_or(s, 0)
}

pub fn to_int_or(s: &str, fallback: i32) -> i32 {
    if !is_number(s) {
        return fallback;
    }
    stol(s)
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(fallback)
}

/// Strings::ToUnsignedInt(s, 0): stoul on MSVC (32-bit unsigned long) negates a leading '-'.
pub fn to_unsigned_int(s: &str) -> u32 {
    if !is_number(s) {
        return 0;
    }
    match stol(s) {
        Some(v) if v.unsigned_abs() <= u32::MAX as u64 => {
            if v < 0 {
                (v.unsigned_abs() as u32).wrapping_neg()
            } else {
                v as u32
            }
        }
        _ => 0,
    }
}

/// Strings::ToFloat(s, 0): the whole string must parse as strtof does.
pub fn to_float(s: &str) -> f32 {
    s.trim_start().parse().unwrap_or(0.0)
}

/// Strings::ToBool
pub fn to_bool(s: &str) -> bool {
    ["true", "y", "yes", "on", "enable", "enabled"]
        .iter()
        .any(|w| s.contains(w))
        || (is_number(s) && to_int(s) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_match_strings_cpp() {
        assert_eq!(to_int("42"), 42);
        assert_eq!(to_int("-7"), -7);
        assert_eq!(to_int("--5"), 0);
        assert_eq!(to_int(""), 0);
        assert_eq!(to_int("4x"), 0);
        assert_eq!(to_int("99999999999"), 0);
        assert_eq!(to_unsigned_int("-1"), u32::MAX);
        assert_eq!(to_unsigned_int("4294967295"), u32::MAX);
        assert_eq!(to_unsigned_int("4294967296"), 0);
        assert!(to_bool("true") && to_bool("1") && to_bool("yes") && !to_bool("0"));
        assert!(!to_bool("false"));
        assert_eq!(to_float("1.5000000000000"), 1.5);
        assert_eq!(to_float("x"), 0.0);
    }
}

/// Strings::SecondsToTime(duration): "1 Hour, 5 Minutes, and 3 Seconds" ("Unknown" when not positive)
pub fn seconds_to_time(duration: i64) -> String {
    if duration <= 0 {
        return "Unknown".into();
    }
    let (d, h, m, s) = (
        duration / 86400,
        duration % 86400 / 3600,
        duration % 3600 / 60,
        duration % 60,
    );
    let part = |n: i64, one: &str, many: &str| {
        (n != 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
    };
    let parts: Vec<String> = [
        part(d, "Day", "Days"),
        part(h, "Hour", "Hours"),
        part(m, "Minute", "Minutes"),
        part(s, "Second", "Seconds"),
    ]
    .into_iter()
    .flatten()
    .collect();
    match parts.as_slice() {
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [init @ .., last] => format!("{}, and {last}", init.join(", ")),
        [] => "Unknown".into(),
    }
}

#[cfg(test)]
mod seconds_to_time_tests {
    use super::seconds_to_time;

    #[test]
    fn joins_like_upstream() {
        assert_eq!(seconds_to_time(0), "Unknown");
        assert_eq!(seconds_to_time(1), "1 Second");
        assert_eq!(seconds_to_time(3600), "1 Hour");
        assert_eq!(seconds_to_time(3660), "1 Hour and 1 Minute");
        assert_eq!(
            seconds_to_time(90061),
            "1 Day, 1 Hour, 1 Minute, and 1 Second"
        );
        assert_eq!(seconds_to_time(86400 + 5), "1 Day and 5 Seconds");
    }
}
