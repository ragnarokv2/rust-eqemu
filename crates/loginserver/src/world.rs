//! The world<->login structs from common/servertalk.h. The servertalk framing (the non-legacy
//! servertalk_server_connection.cpp path) is the shared eq-servertalk crate, re-exported here.

use crate::login::cstr;
pub use eq_servertalk::*;

pub const OP_LS_STATUS: u16 = 0x1001;
pub const OP_NEW_LS_INFO: u16 = 0x1008;
pub const OP_LS_ACCOUNT_UPDATE: u16 = 0x100A;
pub const OP_LS_CLIENT_AUTH: u16 = 0x100B;
pub const OP_USER_TO_WORLD_RESP_LEG: u16 = 0xAB01;
pub const OP_USER_TO_WORLD_REQ: u16 = 0xAB02;
pub const OP_USER_TO_WORLD_RESP: u16 = 0xAB03;

pub const NEW_LS_INFO_SIZE: usize = 653;

#[derive(Debug, Clone, Default)]
pub struct NewLsInfo {
    pub long_name: String,
    pub short_name: String,
    pub remote_ip: String,
    pub local_ip: String,
    pub account: String,
    pub password: String,
    pub protocol_version: String,
    pub server_version: String,
    pub process_type: u8,
}

/// LoginserverNewWorldRequest. Fields are read only within their arrays (C++ strlen can run off them).
pub fn parse_new_ls_info(p: &[u8]) -> Option<NewLsInfo> {
    if p.len() < NEW_LS_INFO_SIZE {
        return None;
    }
    let mut at = 0;
    let mut f = |n: usize| {
        let s = cstr(&p[at..at + n]);
        at += n;
        s
    };
    let mut r = NewLsInfo {
        long_name: f(201),
        short_name: f(50),
        remote_ip: f(125),
        local_ip: f(125),
        account: f(31),
        password: f(31),
        protocol_version: f(25),
        server_version: f(64),
        process_type: p[652],
    };
    if r.remote_ip.is_empty() && !r.local_ip.is_empty() && r.local_ip != "127.0.0.1" {
        r.remote_ip = r.local_ip.clone();
    }
    Some(r)
}

/// LoginserverWorldStatusUpdate: (status, players, zones)
pub fn parse_status(p: &[u8]) -> Option<(i32, i32, i32)> {
    if p.len() < 12 {
        return None;
    }
    let g = |i: usize| i32::from_le_bytes(p[i..i + 4].try_into().unwrap_or_default());
    Some((g(0), g(4), g(8)))
}

fn put_fixed(b: &mut Vec<u8>, s: &str, n: usize) {
    let mut f: Vec<u8> = s.chars().map(|c| c as u32 as u8).take(n).collect();
    f.resize(n, 0);
    b.extend(f);
}

/// UsertoWorldRequest (144 bytes)
pub fn user_to_world_request(account_id: u32, world_id: u32, loginserver: &str) -> Vec<u8> {
    let mut b = account_id.to_le_bytes().to_vec();
    b.extend(world_id.to_le_bytes());
    b.extend([0u8; 8 + 64]); // FromID, ToID, IPAddr
    put_fixed(&mut b, loginserver, 64);
    b
}

/// UsertoWorldResponse (81 bytes): (lsaccountid, response, login)
pub fn parse_user_to_world_response(p: &[u8]) -> Option<(u32, i8, String)> {
    if p.len() < 81 {
        return None;
    }
    Some((
        u32::from_le_bytes(p[..4].try_into().ok()?),
        p[8] as i8,
        cstr(&p[17..81]),
    ))
}

/// ClientAuth (136 bytes), cereal binary = packed field order
pub fn client_auth(
    account_id: u32,
    loginserver: &str,
    account: &str,
    key: &str,
    ip: [u8; 4],
    local: bool,
) -> Vec<u8> {
    let mut b = account_id.to_le_bytes().to_vec();
    put_fixed(&mut b, loginserver, 64);
    put_fixed(&mut b, account, 30);
    put_fixed(&mut b, key, 30);
    b.push(0); // lsadmin
    b.extend(0i16.to_le_bytes()); // is_world_admin
    b.extend(ip); // inet_addr: octets in network order
    b.push(local as u8);
    b
}

/// LoginserverAccountUpdate (249 bytes): (user_account_name, user_account_password, user_email)
pub fn parse_account_update(p: &[u8]) -> Option<(String, String, String)> {
    if p.len() < 249 {
        return None;
    }
    Some((cstr(&p[66..97]), cstr(&p[97..148]), cstr(&p[148..249])))
}

const ALLOWED: &str = ":[](){}.!@#$%^&*-=+<>/\\|'\"";
const TRIM: &[char] = &['\t', '\n', '\x0b', '\x0c', '\r', ' '];

/// SanitizeWorldServerName (strings_misc.cpp): drop odd characters, trim, star out bad words.
pub fn sanitize_world_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .filter(|&c| c.is_ascii_alphanumeric() || TRIM.contains(&c) || ALLOWED.contains(c))
        .collect();
    s = s.trim_matches(TRIM).to_string();
    let pieces: Vec<String> = s.split(' ').map(str::to_string).collect();
    for piece in pieces {
        let lower = piece.to_ascii_lowercase();
        for word in include_str!("bad_words.txt").lines() {
            if lower == word {
                s = s.replace(&piece, &"*".repeat(word.len()));
                continue;
            }
            if let Some(pos) = lower.find(word)
                && piece.len() > 4
                && word.len() > 4
            {
                s = s.replace(&piece[pos..pos + word.len()], &"*".repeat(word.len()));
            }
        }
    }
    s
}

/// FormatWorldServerName
pub fn format_world_name(
    name: &str,
    list_type: i32,
    dev_test_bottom: bool,
    special_bottom: bool,
) -> String {
    let mut s = name.trim_matches(TRIM).to_string();
    let mut moved = false;
    if list_type == 3 {
        if dev_test_bottom {
            let l = s.to_ascii_lowercase();
            for (k, tag) in [("dev", "|D|"), ("test", "|T|"), ("installer", "|I|")] {
                if l.contains(k) {
                    s = format!("{tag} {s}");
                    moved = true;
                    break;
                }
            }
        }
        if special_bottom
            && !moved
            && s.chars()
                .next()
                .is_some_and(|c| ALLOWED.contains(c) && c != '|')
        {
            s = format!("|*| {s}");
        }
    }
    s.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Sizes from a g++ build of the structs as declared in common/servertalk.h (pack 1).
    #[test]
    fn struct_sizes_match_cpp() {
        assert_eq!(user_to_world_request(1, 2, "local").len(), 144);
        assert_eq!(
            client_auth(1, "local", "bob", "KEY", [127, 0, 0, 1], true).len(),
            136
        );
        assert!(parse_user_to_world_response(&[0; 80]).is_none());
        assert!(parse_user_to_world_response(&[0; 81]).is_some());
        assert!(parse_new_ls_info(&[0; 652]).is_none());
        assert!(parse_status(&[0; 11]).is_none());
        assert!(parse_account_update(&[0; 248]).is_none());
    }

    #[test]
    fn new_ls_info_fields() {
        let mut p = vec![0u8; NEW_LS_INFO_SIZE];
        p[..3].copy_from_slice(b"NMS");
        p[201..207].copy_from_slice(b"nmsdev");
        p[376..385].copy_from_slice(b"10.0.0.10");
        p[..201].iter_mut().skip(3).for_each(|b| *b = b'x'); // unterminated: stays in its array
        let r = parse_new_ls_info(&p).unwrap();
        assert_eq!(r.long_name.len(), 201);
        assert_eq!(r.short_name, "nmsdev");
        assert_eq!(r.remote_ip, "10.0.0.10"); // copied from local
    }

    #[test]
    fn client_auth_layout() {
        let b = client_auth(7, "local", "bob", "ABCDEFGHIJ", [192, 168, 1, 2], true);
        assert_eq!(&b[..4], &7u32.to_le_bytes());
        assert_eq!(&b[4..9], b"local");
        assert_eq!(&b[68..71], b"bob");
        assert_eq!(&b[98..108], b"ABCDEFGHIJ");
        assert_eq!(&b[131..135], &[192, 168, 1, 2]);
        assert_eq!(b[135], 1);
        let r = user_to_world_request(7, 2, "local");
        assert_eq!(&r[80..85], b"local");
    }

    #[test]
    fn names() {
        assert_eq!(
            sanitize_world_name("  NMS ~Local~ Dev\u{7f} "),
            "NMS Local Dev"
        );
        assert_eq!(sanitize_world_name("my ass server"), "my *** server");
        assert_eq!(
            format_world_name(" NMS Dev ", 3, true, false),
            "|D| NMS Dev"
        );
        assert_eq!(format_world_name("[x]", 3, false, true), "|*| [x]");
        assert_eq!(format_world_name("NMS Dev", 1, true, true), "NMS Dev");
    }
}
