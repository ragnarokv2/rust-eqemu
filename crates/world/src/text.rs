//! C string helpers: names travel as latin1 bytes, like the C++ `char` arrays.

/// strn0cpy(dst, src, cap): the bytes of `src` up to its first NUL, at most cap-1 of them.
pub fn cpy(src: &[u8], cap: usize) -> Vec<u8> {
    src.iter()
        .take_while(|&&c| c != 0)
        .take(cap.saturating_sub(1))
        .copied()
        .collect()
}

/// The C string at the start of `b` (up to the first NUL or the end).
pub fn cstr_at(b: &[u8]) -> &[u8] {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    &b[..n]
}

/// strcasecmp(a, b) == 0
pub fn eq_nocase(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// strncasecmp(a, b, n) == 0 on C strings
pub fn prefix_nocase(a: &[u8], b: &[u8], n: usize) -> bool {
    let a = &a[..a.len().min(n)];
    let b = &b[..b.len().min(n)];
    a.eq_ignore_ascii_case(b)
}

pub fn lossy(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Latin1 bytes of a String built from latin1 (chars above U+00FF become '?').
pub fn bytes(s: &str) -> Vec<u8> {
    eq_db_repos::latin1_encode(s)
}

/// long2ip: the C++ IP (inet_addr byte order: first octet in the low byte) as dotted text.
pub fn long2ip(ip: u32) -> String {
    let o = ip.to_le_bytes();
    format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3])
}

/// ResolveIP / inet_addr of dotted text (0 when it is not an IPv4 address).
pub fn ip2long(s: &str) -> u32 {
    s.parse::<std::net::Ipv4Addr>()
        .map(|a| u32::from_le_bytes(a.octets()))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(cpy(b"abcdef\0zz", 4), b"abc");
        assert_eq!(cpy(b"ab", 30), b"ab");
        assert_eq!(cstr_at(b"ab\0cd"), b"ab");
        assert!(eq_nocase(b"Bob", b"bOB"));
        assert!(prefix_nocase(b"Bobby", b"bob", 3));
        assert!(!prefix_nocase(b"Bo", b"bob", 3));
        assert_eq!(long2ip(0x0100007f), "127.0.0.1");
        assert_eq!(ip2long("192.168.1.20"), 0x1401A8C0);
    }
}
