//! SQL text exactly as the C++ repositories build it (Strings::Escape, std::to_string, FROM_UNIXTIME).
//! Statements are bytes: player strings are not guaranteed UTF-8 and C++ passes them through raw.

pub type Stmt = Vec<u8>;

/// Table name prefix. The binary always uses the real names; only tests point at zz_rustqs_* copies.
#[derive(Clone, Copy)]
pub struct Tables(&'static str);

impl Tables {
    pub const REAL: Tables = Tables("");
    #[cfg(test)]
    pub const SCRATCH: Tables = Tables("zz_rustqs_");
    pub fn name(&self, base: &str) -> String {
        // a scratch prefix (tests only) gets the pid so concurrent test runs never share tables
        match self.0 {
            "" => base.to_string(),
            p => format!("{p}{}_{base}", std::process::id()),
        }
    }
}

/// Strings::Escape (note "\x00" is emitted as the four characters `\x00`, as in C++).
pub fn esc(s: &[u8]) -> Vec<u8> {
    let mut r = Vec::with_capacity(s.len());
    for &c in s {
        match c {
            0 => r.extend(b"\\x00"),
            b'\n' => r.extend(b"\\n"),
            b'\r' => r.extend(b"\\r"),
            b'\\' => r.extend(b"\\\\"),
            b'\'' => r.extend(b"\\'"),
            b'"' => r.extend(b"\\\""),
            0x1a => r.extend(b"\\x1a"),
            _ => r.push(c),
        }
    }
    r
}

/// '<escaped>'
pub fn q(s: &[u8]) -> Vec<u8> {
    [&b"'"[..], &esc(s), b"'"].concat()
}

/// "FROM_UNIXTIME(" + (t > 0 ? to_string(t) : "null") + ")"
pub fn ts(t: i64) -> Vec<u8> {
    if t > 0 {
        format!("FROM_UNIXTIME({t})")
    } else {
        "FROM_UNIXTIME(null)".into()
    }
    .into_bytes()
}

/// std::to_string(float) is "%f" of the promoted double.
pub fn f(x: f32) -> Vec<u8> {
    format!("{:.6}", x as f64).into_bytes()
}

pub fn n(x: impl ToString) -> Vec<u8> {
    x.to_string().into_bytes()
}

/// Repository::InsertMany / ReplaceMany: "{verb} INTO t (a, b)  VALUES (..),(..)" (the double space is C++'s).
pub fn many(verb: &str, table: &str, cols: &[&str], rows: &[Vec<Vec<u8>>]) -> Stmt {
    let mut s = format!("{verb} INTO {table} ({})  VALUES ", cols.join(", ")).into_bytes();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            s.push(b',');
        }
        s.push(b'(');
        s.extend(row.join(&b","[..]));
        s.push(b')');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_like_cpp() {
        assert_eq!(
            esc(b"a'b\"c\\d\ne\rf\0g\x1a"),
            b"a\\'b\\\"c\\\\d\\ne\\rf\\x00g\\x1a".to_vec()
        );
        assert_eq!(ts(0), b"FROM_UNIXTIME(null)");
        assert_eq!(ts(5), b"FROM_UNIXTIME(5)");
        assert_eq!(f(1.5), b"1.500000");
        assert_eq!(f(-0.1), b"-0.100000");
        let s = many(
            "INSERT",
            "t",
            &["a", "b"],
            &[vec![n(1), q(b"x")], vec![n(2), q(b"y")]],
        );
        assert_eq!(s, b"INSERT INTO t (a, b)  VALUES (1,'x'),(2,'y')");
    }
}
