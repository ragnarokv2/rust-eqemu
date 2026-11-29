//! Client-facing login packets: login_types.h layouts, client.cpp and world_server_manager.cpp builders.
//! Pure functions; the session state machine lives in main.rs.

use crate::crypto;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Titanium,
    Sod,
    Larion,
}

pub const ERROR_NONE: i32 = 101;
pub const ERROR_UNKNOWN: i32 = 102;
pub const ERROR_BAD_CREDENTIALS: i32 = 105;
pub const ERROR_ACTIVE_CHARACTER: i32 = 111;
pub const ERROR_SERVER_UNAVAILABLE: i32 = 326;
pub const ERROR_ACCOUNT_SUSPENDED: i32 = 337;
pub const ERROR_ACCOUNT_BANNED: i32 = 338;
pub const ERROR_WORLD_MAX_CAPACITY: i32 = 339;

/// RegularOpcodeManager: "OP_Name=0x0001" lines.
pub struct Opcodes(HashMap<String, u16>);

impl Opcodes {
    pub fn parse(text: &str) -> Self {
        let mut m = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim();
                let n = v
                    .strip_prefix("0x")
                    .map_or_else(|| v.parse().ok(), |h| u16::from_str_radix(h, 16).ok());
                if let Some(n) = n {
                    m.insert(k.trim().to_string(), n);
                }
            }
        }
        Opcodes(m)
    }
    pub fn op(&self, name: &str) -> u16 {
        self.0.get(name).copied().unwrap_or(0)
    }
    pub fn name(&self, op: u16) -> Option<&str> {
        if op == 0 {
            return None;
        }
        self.0
            .iter()
            .find(|(_, v)| **v == op)
            .map(|(k, _)| k.as_str())
    }
}

/// EQApplicationPacket on the wire: u16 opcode (little endian) + payload.
pub fn app(op: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = op.to_le_bytes().to_vec();
    v.extend_from_slice(payload);
    v
}

/// LoginBaseMessage (10 bytes)
pub fn base_header(sequence: i32, compressed: u8, encrypt_type: u8, unk3: [u8; 4]) -> [u8; 10] {
    let mut h = [0u8; 10];
    h[..4].copy_from_slice(&sequence.to_le_bytes());
    h[4] = compressed;
    h[5] = encrypt_type;
    h[6..].copy_from_slice(&unk3);
    h
}

/// LoginHandShakeReply (17 bytes), sent as OP_ChatMessage after OP_SessionReady.
pub fn handshake_reply() -> Vec<u8> {
    let mut v = base_header(2, 0, 0, [0; 4]).to_vec();
    v.push(1); // success
    v.extend(ERROR_NONE.to_le_bytes());
    v.extend([0, 0]); // str[1], unknown[1]
    v
}

/// PlayerLoginReply (58 bytes). Default() is the zeroed struct C++ uses for a failed login.
#[derive(Default)]
pub struct PlayerLoginReply {
    pub success: bool,
    pub error_str_id: i32,
    pub lsid: i32,
    pub key: String,
    pub show_player_count: bool,
    pub offer_min_days: i32,
    pub offer_min_views: i32,
    pub web_offer_min_days: i32,
    pub web_offer_min_views: i32,
}

impl PlayerLoginReply {
    pub fn to_bytes(&self) -> [u8; 58] {
        let mut b = [0u8; 58];
        b[0] = self.success as u8;
        b[1..5].copy_from_slice(&self.error_str_id.to_le_bytes());
        b[8..12].copy_from_slice(&self.lsid.to_le_bytes());
        let k = self.key.as_bytes();
        let n = k.len().min(10);
        b[12..12 + n].copy_from_slice(&k[..n]);
        b[27] = self.show_player_count as u8;
        b[28..32].copy_from_slice(&self.offer_min_days.to_le_bytes());
        b[32..36].copy_from_slice(&self.offer_min_views.to_le_bytes());
        // offer_cooldown_minutes, web_offer_number = 0
        b[44..48].copy_from_slice(&self.web_offer_min_days.to_le_bytes());
        b[48..52].copy_from_slice(&self.web_offer_min_views.to_le_bytes());
        b
    }
}

/// OP_LoginAccepted payload: unencrypted header + DES(PlayerLoginReply) in an 80 byte buffer.
pub fn login_accepted(header: [u8; 10], reply: &PlayerLoginReply) -> Vec<u8> {
    let mut enc = crypto::des_encrypt(&reply.to_bytes());
    enc.resize(80, 0);
    [&header[..], &enc].concat()
}

pub enum Creds {
    Token,
    /// the password is the raw bytes (hashed as sent, like the C++)
    Password {
        user: String,
        pass: Vec<u8>,
    },
}

/// Client::HandleLogin parsing. `payload` excludes the opcode. Err holds the C++ log reason.
pub fn parse_login(payload: &[u8]) -> Result<([u8; 10], Creds), &'static str> {
    let size = payload.len() + 2; // EQApplicationPacket::Size() counts the opcode
    if size < 20 {
        return Err("Login received but it is too small, discarding");
    }
    let data_size = size - 12;
    if !data_size.is_multiple_of(8) {
        return Err("Login received packet that would cause a block corruption, discarding");
    }
    let out = crypto::des_decrypt(&payload[10..10 + data_size])
        .ok_or("Failed to decrypt eqcrypt block")?;
    // offsets count bytes: cstr's String is longer than the bytes after a non-ASCII byte
    let ulen = out.iter().position(|&c| c == 0).unwrap_or(out.len());
    let user = cstr(&out);
    if ulen >= out.len() {
        return Err("Corrupt buffer sent to server, preventing buffer overflow");
    }
    let mut header = [0u8; 10];
    header.copy_from_slice(&payload[..10]);
    if out[0] == 0 && out[1] == 0 {
        return Ok((header, Creds::Token));
    }
    let p = &out[1 + ulen..];
    let pass = p[..p.iter().position(|&c| c == 0).unwrap_or(p.len())].to_vec();
    Ok((header, Creds::Password { user, pass }))
}

/// Null terminated string inside a fixed buffer (never reads past the slice).
pub fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end].iter().map(|&c| c as char).collect()
}

/// Client::SendExpansionPacketData for SoD+ (OP_LoginExpansionPacketData).
pub fn expansion_packet(expansion: i32) -> Vec<u8> {
    const LOOKUP: [i32; 19] = [
        3007, 3008, 3009, 3010, 3012, 3014, 3031, 3033, 3036, 3040, 3045, 3046, 3047, 3514, 3516,
        3518, 3520, 3522, 3524,
    ];
    let mut b = Vec::with_capacity(679);
    b.extend(0i32.to_le_bytes());
    b.extend(1i32.to_le_bytes());
    b.extend(0i16.to_le_bytes());
    b.extend(19i32.to_le_bytes());
    for (i, id) in LOOKUP.iter().enumerate() {
        b.extend((i as i32).to_le_bytes());
        b.extend(((expansion & (1 << i) == 1 << i) as i32).to_le_bytes());
        b.push(0);
        b.extend(id.to_le_bytes());
        b.extend(0x179Ei32.to_le_bytes());
        b.extend((-1i32).to_le_bytes());
        b.push(0);
        b.push(0);
        b.extend(0i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend((-1i32).to_le_bytes());
    }
    b
}

/// The Titanium branch of SendExpansionPacketData edits the login reply instead of sending a packet.
pub fn titanium_expansion_fields(reply: &mut PlayerLoginReply, expansion: i32) {
    const BIT_DOD: i32 = 0x200;
    const BIT_POR: i32 = 0x400;
    let owned = (expansion << 1) | 1;
    reply.offer_min_days = if expansion >= BIT_POR {
        ((BIT_DOD << 2) | 1) - 2
    } else {
        owned
    };
    reply.web_offer_min_views = ((BIT_DOD << 2) | 1) - 2;
}

pub struct ServerEntry {
    pub ip: String,
    pub list_type: i32,
    pub id: u32,
    pub long_name: String,
    pub status: i32,
    pub zones: i32,
    pub players: u32,
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend(s.chars().map(|c| c as u32 as u8)); // latin1 round trip of cstr()
    b.push(0);
}

/// WorldServerManager::CreateServerListPacket + WorldServer::SerializeForClientServerList
pub fn server_list(sequence: u32, servers: &[ServerEntry], version: Version) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(sequence.to_le_bytes());
    b.extend([0, 0, 0, 0, 0, 0]);
    b.push(1);
    b.extend(ERROR_NONE.to_le_bytes());
    b.push(0);
    b.extend((servers.len() as u32).to_le_bytes());
    for s in servers {
        put_str(&mut b, &s.ip);
        if version == Version::Larion {
            b.extend(9000u32.to_le_bytes());
        }
        let flags: i32 = match s.list_type {
            1 => 16, // Legends
            2 => 8,  // Preferred
            _ => 1,  // Standard
        };
        b.extend(flags.to_le_bytes());
        if version == Version::Larion {
            b.extend(1u32.to_le_bytes());
        }
        b.extend(s.id.to_le_bytes());
        put_str(&mut b, &s.long_name);
        put_str(&mut b, "us");
        put_str(&mut b, "en");
        let st: i32 = if s.status < 0 {
            if s.zones == 0 { 1 } else { 4 }
        } else {
            0
        };
        b.extend(st.to_le_bytes());
        b.extend(s.players.to_le_bytes());
    }
    b
}

/// PlayEverquestResponse (20 bytes)
pub fn play_response(sequence: u32, response: i8, server_number: u32) -> Vec<u8> {
    let error: i32 = match response {
        1 => ERROR_NONE,
        0 => ERROR_SERVER_UNAVAILABLE,
        -1 => ERROR_ACCOUNT_SUSPENDED,
        -2 => ERROR_ACCOUNT_BANNED,
        -3 => ERROR_WORLD_MAX_CAPACITY,
        -4 => ERROR_ACTIVE_CHARACTER,
        _ => ERROR_UNKNOWN,
    };
    let mut b = base_header(sequence as i32, 0, 0, [0; 4]).to_vec();
    b.push((response > 0) as u8);
    b.extend(error.to_le_bytes());
    b.push(0);
    b.extend(server_number.to_le_bytes());
    b
}

/// Read a little endian u32 at `at`, zero filling past the end (C++ reads whatever follows).
pub fn le32_lossy(p: &[u8], at: usize) -> u32 {
    let mut b = [0u8; 4];
    for (i, x) in b.iter_mut().enumerate() {
        *x = p.get(at + i).copied().unwrap_or(0);
    }
    u32::from_le_bytes(b)
}

pub fn is_rfc1918(ip: &str) -> bool {
    ip.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|a| a.is_private())
}

pub fn random_key() -> String {
    use rand::Rng;
    const SEL: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut r = rand::rng();
    (0..10)
        .map(|_| SEL[r.random_range(0..36)] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Sizes from a g++ build of the real loginserver/login_types.h (see README).
    #[test]
    fn struct_sizes_match_cpp() {
        assert_eq!(base_header(0, 0, 0, [0; 4]).len(), 10); // LoginBaseMessage
        assert_eq!(handshake_reply().len(), 17); // LoginHandShakeReply
        assert_eq!(PlayerLoginReply::default().to_bytes().len(), 58); // PlayerLoginReply
        assert_eq!(play_response(0, 1, 0).len(), 20); // PlayEverquestResponse
        assert_eq!(
            login_accepted([0; 10], &PlayerLoginReply::default()).len(),
            90
        );
        assert_eq!(expansion_packet(0).len(), 14 + 19 * 35);
    }

    #[test]
    fn handshake_bytes() {
        assert_eq!(
            handshake_reply(),
            vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 101, 0, 0, 0, 0, 0]
        );
    }

    fn login_payload(plain: &[u8], extra: usize) -> Vec<u8> {
        let mut p = base_header(3, 0, 2, [0; 4]).to_vec();
        p.extend(crypto::des_encrypt(plain));
        p.extend(vec![0; extra]);
        p
    }

    #[test]
    fn non_ascii_user_and_password_are_raw_bytes() {
        // Client::HandleLogin: the password starts after the username's bytes and stays raw
        let (_, c) = parse_login(&login_payload(b"\xe9\0secret\0", 0)).unwrap();
        assert!(matches!(c, Creds::Password { ref pass, .. } if pass == b"secret"));
        let (_, c) = parse_login(&login_payload(b"bob\0\xe9pw\0", 0)).unwrap();
        assert!(matches!(c, Creds::Password { ref pass, .. } if pass == b"\xe9pw"));
    }

    #[test]
    fn login_parse_and_reject() {
        // C++ decrypts size - 12 bytes where size counts the 2 opcode bytes: exactly the bytes after the header
        let (h, c) = parse_login(&login_payload(b"bob\0pw\0", 0)).unwrap();
        assert_eq!(h[0], 3);
        assert!(
            matches!(c, Creds::Password { ref user, ref pass } if user == "bob" && pass == b"pw")
        );
        assert!(matches!(
            parse_login(&login_payload(b"\0\0tok", 0)).unwrap().1,
            Creds::Token
        ));
        assert!(parse_login(&login_payload(b"bob\0pw\0", 3)).is_err()); // not block aligned
        assert!(parse_login(&[0; 17]).is_err()); // too small
        // user with no terminator fills the buffer
        assert!(parse_login(&login_payload(b"abcdefgh", 0)).is_err());
    }

    #[test]
    fn login_reply_layout() {
        let r = PlayerLoginReply {
            success: true,
            error_str_id: 101,
            lsid: 7,
            key: "ABCDEFGHIJ".into(),
            show_player_count: true,
            offer_min_days: 99,
            offer_min_views: -1,
            web_offer_min_days: 99,
            web_offer_min_views: -1,
        };
        let b = r.to_bytes();
        assert_eq!(&b[..5], &[1, 101, 0, 0, 0]);
        assert_eq!(&b[8..12], &7i32.to_le_bytes());
        assert_eq!(&b[12..23], b"ABCDEFGHIJ\0");
        assert_eq!(b[27], 1);
        assert_eq!(&b[28..36], &[99, 0, 0, 0, 255, 255, 255, 255]);
        let pkt = login_accepted([3, 0, 0, 0, 0, 2, 0, 0, 0, 0], &r);
        assert_eq!(&crypto::des_decrypt(&pkt[10..74]).unwrap()[..58], &b[..]);
        assert!(pkt[74..].iter().all(|&x| x == 0));
    }

    #[test]
    fn titanium_fields() {
        let mut r = PlayerLoginReply::default();
        titanium_expansion_fields(&mut r, 524287);
        assert_eq!((r.offer_min_days, r.web_offer_min_views), (2047, 2047));
        titanium_expansion_fields(&mut r, 3);
        assert_eq!(r.offer_min_days, 7);
    }

    #[test]
    fn server_list_layout() {
        let s = ServerEntry {
            ip: "127.0.0.1".into(),
            list_type: 3,
            id: 2,
            long_name: "NMS".into(),
            status: -2,
            zones: 0,
            players: 5,
        };
        let b = server_list(4, &[s], Version::Sod);
        let mut want = vec![4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 101, 0, 0, 0, 0, 1, 0, 0, 0];
        want.extend(b"127.0.0.1\0");
        want.extend([1, 0, 0, 0, 2, 0, 0, 0]);
        want.extend(b"NMS\0us\0en\0");
        want.extend([1, 0, 0, 0, 5, 0, 0, 0]);
        assert_eq!(b, want);
    }

    #[test]
    fn play_response_errors() {
        assert_eq!(&play_response(5, 1, 2)[10..15], &[1, 101, 0, 0, 0]);
        assert_eq!(&play_response(5, -2, 2)[10..15], &[0, 0x52, 1, 0, 0]);
        assert_eq!(&play_response(5, 0, 2)[16..], &[2, 0, 0, 0]);
    }

    #[test]
    fn opcode_file() {
        let o = Opcodes::parse("#x\nOP_Login=0x0002\nOP_ChatMessage=0x0017\n");
        assert_eq!(o.op("OP_Login"), 2);
        assert_eq!(o.name(0x17), Some("OP_ChatMessage"));
        assert_eq!(o.op("OP_Nope"), 0);
        assert_eq!(app(0x17, &[9]), vec![0x17, 0, 9]);
    }

    #[test]
    fn misc() {
        assert!(is_rfc1918("192.168.1.5") && is_rfc1918("10.1.1.1") && is_rfc1918("172.20.0.1"));
        assert!(!is_rfc1918("127.0.0.1") && !is_rfc1918("8.8.8.8"));
        let k = random_key();
        assert!(
            k.len() == 10
                && k.bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        );
        assert_eq!(le32_lossy(&[1, 2], 0), 0x0201);
    }
}
