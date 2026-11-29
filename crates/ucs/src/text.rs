//! Byte-string helpers with std::string semantics, so the parsers below can follow the C++ line by line.
//! EQ text is single-byte (latin1); we keep it as bytes and only convert at the database and log edges.

pub type B = Vec<u8>;
pub const NPOS: usize = usize::MAX;

/// Concatenate byte-ish pieces: cat(&[b"Channel ", name, b" not found."]).
pub fn cat(parts: &[&[u8]]) -> B {
    parts.concat()
}

pub fn find_first_of(s: &[u8], set: &[u8], from: usize) -> usize {
    if from >= s.len() {
        return NPOS;
    }
    s[from..]
        .iter()
        .position(|c| set.contains(c))
        .map_or(NPOS, |i| i + from)
}

pub fn find_first_not_of(s: &[u8], set: &[u8], from: usize) -> usize {
    if from >= s.len() {
        return NPOS;
    }
    s[from..]
        .iter()
        .position(|c| !set.contains(c))
        .map_or(NPOS, |i| i + from)
}

pub fn find_last_of(s: &[u8], set: &[u8]) -> usize {
    s.iter().rposition(|c| set.contains(c)).unwrap_or(NPOS)
}

pub fn find(s: &[u8], needle: &[u8], from: usize) -> usize {
    if from > s.len() || needle.len() > s.len() - from {
        return NPOS;
    }
    if needle.is_empty() {
        return from;
    }
    s[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map_or(NPOS, |i| i + from)
}

/// std::string::substr. None where C++ throws std::out_of_range (pos > size); callers stop there.
pub fn substr(s: &[u8], pos: usize, n: usize) -> Option<&[u8]> {
    if pos > s.len() {
        return None;
    }
    Some(&s[pos..pos.saturating_add(n).min(s.len())])
}

pub fn tail(s: &[u8], pos: usize) -> Option<&[u8]> {
    substr(s, pos, NPOS)
}

/// s[i] on a std::string: index size() yields the terminator, which we extend to any i past the end.
pub fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle, 0) != NPOS
}

pub fn lower(s: &[u8]) -> B {
    s.to_ascii_lowercase()
}

/// CapitaliseName: first char upper, the rest lower (C locale).
pub fn capitalise(s: &[u8]) -> B {
    s.iter()
        .enumerate()
        .map(|(i, c)| {
            if i == 0 {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

pub fn remove_apostrophes(s: &[u8]) -> B {
    s.iter()
        .map(|&c| if c == b'\'' { b'_' } else { c })
        .collect()
}

/// Strings::ToInt: IsNumber() gate, then std::stoi; any failure gives 0.
pub fn to_int(s: &[u8]) -> i32 {
    let first = s.first().copied();
    // IsNumber skips every char equal to s[0] when s[0] is '-', so "-5-" passes
    if !s
        .iter()
        .all(|&c| (first == Some(b'-') && c == b'-') || c.is_ascii_digit())
    {
        return 0;
    }
    let (neg, rest) = match s.split_first() {
        Some((b'-', r)) => (true, r),
        _ => (false, s),
    };
    let end = rest
        .iter()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if end == 0 {
        return 0;
    }
    let mut v: i64 = 0;
    for d in &rest[..end] {
        v = v * 10 + (d - b'0') as i64;
        if v > 1 << 32 {
            return 0;
        }
    }
    i32::try_from(if neg { -v } else { v }).unwrap_or(0)
}

/// Bytes up to the first NUL (a C string read from a buffer; end of buffer also terminates).
pub fn cstr(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// Bytes as latin1 text, for SQL parameters and logs.
pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Database text back to bytes; characters outside latin1 become '?'.
pub fn from_latin1(s: &str) -> B {
    s.chars()
        .map(|c| u8::try_from(c as u32).unwrap_or(b'?'))
        .collect()
}

/// Strings::Split(str, char): a trailing empty piece is dropped.
pub fn split_char(s: &[u8], d: u8) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = s.split(|&c| c == d).collect();
    if v.last().is_some_and(|l| l.is_empty()) {
        v.pop();
    }
    v
}

/// Strings::Split(str, string delimiter): keeps every piece.
pub fn split_str<'a>(s: &'a [u8], d: &[u8]) -> Vec<&'a [u8]> {
    let mut out = vec![];
    let mut start = 0;
    loop {
        let p = find(s, d, start);
        if p == NPOS {
            out.push(&s[start..]);
            return out;
        }
        out.push(&s[start..p]);
        start = p + d.len();
    }
}

pub fn join(v: &[B], glue: &[u8]) -> B {
    v.join(glue)
}

/// The client generations that need item links rewritten (body length of the link between 0x12 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkFormat {
    L45,
    L50,
    L55,
    RoF2,
}

/// ServerToClient{45,50,55}SayLink (chatchannel.cpp).
pub fn server_to_client_links(f: LinkFormat, m: &[u8]) -> B {
    if f == LinkFormat::RoF2 || !m.contains(&0x12) {
        return m.to_vec();
    }
    let mut out = B::new();
    for (i, seg) in split_char(m, 0x12).into_iter().enumerate() {
        if i & 1 == 0 || seg.len() <= 56 {
            out.extend_from_slice(seg);
            continue;
        }
        out.push(0x12);
        match f {
            LinkFormat::L55 => out.extend_from_slice(&seg[..41]),
            _ => {
                out.extend_from_slice(&seg[..31]);
                out.extend_from_slice(&seg[36..41]);
            }
        }
        out.push(if seg[41] == b'0' { seg[42] } else { b'F' });
        out.extend_from_slice(&seg[if f == LinkFormat::L45 { 48 } else { 43 }..]);
        out.push(0x12);
    }
    out
}

/// Client{45,50,55}ToServerSayLink (worldserver.cpp).
pub fn client_to_server_links(f: LinkFormat, m: &[u8]) -> B {
    if f == LinkFormat::RoF2 || !m.contains(&0x12) {
        return m.to_vec();
    }
    let min = match f {
        LinkFormat::L45 => 45,
        LinkFormat::L50 => 50,
        _ => 55,
    };
    let mut out = B::new();
    for (i, seg) in split_char(m, 0x12).into_iter().enumerate() {
        if i & 1 == 0 || seg.len() <= min {
            out.extend_from_slice(seg);
            continue;
        }
        out.push(0x12);
        match f {
            LinkFormat::L55 => {
                out.extend_from_slice(&seg[..41]);
                out.push(b'0');
                out.extend_from_slice(&seg[41..]);
            }
            _ => {
                out.extend_from_slice(&seg[..31]);
                out.extend_from_slice(b"00000");
                out.extend_from_slice(&seg[31..36]);
                out.push(b'0');
                if f == LinkFormat::L45 {
                    out.push(seg[36]);
                    out.extend_from_slice(b"00000");
                    out.extend_from_slice(&seg[37..]);
                } else {
                    out.extend_from_slice(&seg[36..]);
                }
            }
        }
        out.push(0x12);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_int_matches_strings_toint() {
        assert_eq!(to_int(b"42"), 42);
        assert_eq!(to_int(b"-7"), -7);
        assert_eq!(to_int(b"-5-"), -5); // IsNumber quirk, stoi stops at the second '-'
        assert_eq!(to_int(b""), 0); // stoi throws
        assert_eq!(to_int(b"-"), 0);
        assert_eq!(to_int(b"12abc"), 0); // IsNumber fails
        assert_eq!(to_int(b"1 2"), 0);
        assert_eq!(to_int(b"99999999999"), 0); // out of range
        assert_eq!(to_int(b"2147483647"), i32::MAX);
        assert_eq!(to_int(b"-2147483648"), i32::MIN);
    }

    #[test]
    fn string_ops_follow_std_string() {
        assert_eq!(substr(b"abc", 3, 5), Some(&b""[..]));
        assert_eq!(substr(b"abc", 4, 1), None);
        assert_eq!(find_first_of(b"a, b", b", ", 0), 1);
        assert_eq!(find_first_not_of(b"a, b", b", ", 1), 3);
        assert_eq!(find_first_of(b"abc", b"x", 10), NPOS);
        assert_eq!(find_last_of(b"SOE.EQ.x.Bob", b"."), 8);
        assert_eq!(capitalise(b"hELLO"), b"Hello");
        assert_eq!(split_char(b"a\x12b\x12", 0x12), vec![&b"a"[..], b"b"]);
        assert_eq!(split_char(b"\x12b", 0x12), vec![&b""[..], b"b"]);
        assert_eq!(split_str(b"a, b, ", b", "), vec![&b"a"[..], b"b", b""]);
        assert_eq!(at(b"", 0), 0);
        assert_eq!(from_latin1(&latin1(&[0xe9, b'a'])), vec![0xe9, b'a']);
    }

    // A 56 char RoF2 link body, laid out per the index comments in chatchannel.cpp.
    fn rof2_body() -> B {
        let mut v = b"0".to_vec();
        for f in [
            b"AAAAA", b"BBBBB", b"CCCCC", b"DDDDD", b"EEEEE", b"FFFFF", b"GGGGG",
        ] {
            v.extend_from_slice(f);
        }
        v.extend_from_slice(b"1"); // 36
        v.extend_from_slice(b"2222"); // 37..41
        v.extend_from_slice(b"03"); // 41..43
        v.extend_from_slice(b"44444"); // 43..48
        v.extend_from_slice(b"HASHHASH"); // 48..56
        assert_eq!(v.len(), 56);
        v
    }

    #[test]
    fn saylinks_round_trip_like_cpp() {
        // the C++ only rewrites bodies strictly longer than the RoF2 size, so pad by one char of link text
        let mut body = rof2_body();
        body.extend_from_slice(b"Sword");
        let msg = cat(&[b"see ", &[0x12], &body, &[0x12], b" ok"]);
        let t = server_to_client_links(LinkFormat::L45, &msg);
        // 0..31 + 36..41 + seg[42] (seg[41]=='0') + 48..
        let expect45 = cat(&[&body[..31], &body[36..41], b"3", &body[48..]]);
        assert_eq!(t, cat(&[b"see ", &[0x12], &expect45, &[0x12], b" ok"]));
        let t50 = server_to_client_links(LinkFormat::L50, &msg);
        assert_eq!(
            t50,
            cat(&[
                b"see ",
                &[0x12],
                &body[..31],
                &body[36..41],
                b"3",
                &body[43..],
                &[0x12],
                b" ok"
            ])
        );
        let t55 = server_to_client_links(LinkFormat::L55, &msg);
        assert_eq!(
            t55,
            cat(&[
                b"see ",
                &[0x12],
                &body[..41],
                b"3",
                &body[43..],
                &[0x12],
                b" ok"
            ])
        );
        // seg[41] != '0' becomes 'F'
        let mut b2 = body.clone();
        b2[41] = b'1';
        let m2 = cat(&[&[0x12], &b2, &[0x12]]);
        assert_eq!(server_to_client_links(LinkFormat::L55, &m2)[42], b'F');
        // short bodies and RoF2 pass through
        assert_eq!(
            server_to_client_links(LinkFormat::L45, b"\x12short\x12"),
            b"short"
        );
        assert_eq!(server_to_client_links(LinkFormat::RoF2, &msg), msg);
        // client 55 -> server inserts a '0' at 41
        let c55 = cat(&[&[0x12], &t55[5..t55.len() - 4], &[0x12]]);
        let back = client_to_server_links(LinkFormat::L55, &c55);
        assert_eq!(back.len(), c55.len() + 1);
        assert_eq!(back[1 + 41], b'0');
    }

    #[test]
    fn client45_to_server_layout() {
        let seg: B = (0..50u8).map(|i| b'a' + (i % 26)).collect();
        let m = cat(&[&[0x12], &seg, &[0x12]]);
        let out = client_to_server_links(LinkFormat::L45, &m);
        let expect = cat(&[
            &[0x12],
            &seg[..31],
            b"00000",
            &seg[31..36],
            b"0",
            &seg[36..37],
            b"00000",
            &seg[37..],
            &[0x12],
        ]);
        assert_eq!(out, expect);
        let out50 = client_to_server_links(LinkFormat::L50, &cat(&[&[0x12], &seg, b"x", &[0x12]]));
        assert_eq!(out50.len(), 1 + 51 + 6 + 1);
    }
}
