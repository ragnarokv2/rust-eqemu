//! The loginserver side of the RoF2 login: OP_SessionReady, DES-encrypted OP_Login, server list,
//! OP_PlayEverquestRequest. Layouts mirror what crates/loginserver reads and writes (and the C++
//! loginserver's login_types.h). RoF2 uses the "SoD" login opcode set.

use std::time::Duration;

use des::Des;
use des::cipher::generic_array::GenericArray;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};

use crate::net::Link;
use crate::wire::{Cur, cstr_fixed};

pub const OP_SESSION_READY: u16 = 0x0001;
pub const OP_LOGIN: u16 = 0x0002;
pub const OP_SERVER_LIST_REQUEST: u16 = 0x0004;
pub const OP_PLAY_REQUEST: u16 = 0x000d;
pub const OP_PLAY_RESPONSE: u16 = 0x0022;
pub const OP_HANDSHAKE_REPLY: u16 = 0x0017; // OP_ChatMessage
pub const OP_LOGIN_ACCEPTED: u16 = 0x0018;
pub const OP_SERVER_LIST_RESPONSE: u16 = 0x0019;

/// eqcrypt_block: DES-CBC, zero key and IV, a trailing partial block zero padded.
pub fn des_encrypt(data: &[u8]) -> Vec<u8> {
    let c = Des::new(&GenericArray::from([0u8; 8]));
    let mut buf = data.to_vec();
    buf.resize(data.len().div_ceil(8) * 8, 0);
    let mut prev = [0u8; 8];
    for ch in buf.chunks_mut(8) {
        ch.iter_mut().zip(prev).for_each(|(b, p)| *b ^= p);
        c.encrypt_block(GenericArray::from_mut_slice(ch));
        prev.copy_from_slice(ch);
    }
    buf
}

pub fn des_decrypt(data: &[u8]) -> Option<Vec<u8>> {
    if !data.len().is_multiple_of(8) {
        return None;
    }
    let c = Des::new(&GenericArray::from([0u8; 8]));
    let mut out = data.to_vec();
    let mut prev = [0u8; 8];
    for (ch, orig) in out.chunks_mut(8).zip(data.chunks(8)) {
        c.decrypt_block(GenericArray::from_mut_slice(ch));
        ch.iter_mut().zip(prev).for_each(|(b, p)| *b ^= p);
        prev.copy_from_slice(orig);
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerEntry {
    pub ip: String,
    pub id: u32,
    pub name: String,
    pub status: i32,
    pub players: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoginAccepted {
    pub lsid: u32,
    pub key: String,
}

/// OP_ServerListResponse: header (seq u32, 6 bytes, success u8, error i32, u8), count, entries
/// (ip, flags, id, name, country, language, status, players).
pub fn parse_server_list(d: &[u8]) -> Option<Vec<ServerEntry>> {
    let mut c = Cur::new(d);
    c.skip(4 + 6 + 1 + 4 + 1)?;
    let n = c.u32()?;
    let mut v = vec![];
    for _ in 0..n.min(100) {
        let ip = c.cstr()?;
        c.skip(4)?;
        let id = c.u32()?;
        let name = c.cstr()?;
        c.cstr()?;
        c.cstr()?;
        let status = c.u32()? as i32;
        let players = c.u32()?;
        v.push(ServerEntry {
            ip,
            id,
            name,
            status,
            players,
        });
    }
    Some(v)
}

/// OP_LoginAccepted: 10 byte header, DES(PlayerLoginReply) in an 80 byte buffer.
/// Err carries the login server's error string id.
pub fn parse_login_accepted(d: &[u8]) -> Result<LoginAccepted, String> {
    let r = d
        .get(10..74)
        .and_then(des_decrypt)
        .ok_or("short OP_LoginAccepted")?;
    if r[0] == 0 {
        let e = i32::from_le_bytes([r[1], r[2], r[3], r[4]]);
        return Err(format!("login refused (error string id {e})"));
    }
    Ok(LoginAccepted {
        lsid: u32::from_le_bytes([r[8], r[9], r[10], r[11]]),
        key: cstr_fixed(&r[12..22]),
    })
}

async fn expect(l: &mut Link, op: u16, t: Duration) -> Result<Vec<u8>, String> {
    let end = tokio::time::Instant::now() + t;
    loop {
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, l.recv()).await {
            Err(_) => return Err(format!("no login packet {op:#06x} within {t:?}")),
            Ok(None) => return Err("login server closed the session".into()),
            Ok(Some((o, d))) if o == op => return Ok(d),
            Ok(Some(_)) => {}
        }
    }
}

/// The result of the login server half: the account's session key and the server list.
pub struct LoginResult {
    pub accepted: LoginAccepted,
    pub servers: Vec<ServerEntry>,
}

pub async fn login(
    l: &mut Link,
    user: &str,
    pass: &str,
    t: Duration,
) -> Result<LoginResult, String> {
    l.send(OP_SESSION_READY, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    expect(l, OP_HANDSHAKE_REPLY, t).await?;
    let mut p = vec![3, 0, 0, 0, 0, 2, 0, 0, 0, 0];
    p.extend(des_encrypt(format!("{user}\0{pass}\0").as_bytes()));
    l.send(OP_LOGIN, &p);
    let accepted = parse_login_accepted(&expect(l, OP_LOGIN_ACCEPTED, t).await?)?;
    let mut req = 4u32.to_le_bytes().to_vec();
    req.extend([0; 6]);
    l.send(OP_SERVER_LIST_REQUEST, &req);
    let servers = parse_server_list(&expect(l, OP_SERVER_LIST_RESPONSE, t).await?)
        .ok_or("bad server list")?;
    Ok(LoginResult { accepted, servers })
}

/// Ask to play on `server_id`; Ok when the login server told the world to expect us.
pub async fn play(l: &mut Link, server_id: u32, t: Duration) -> Result<(), String> {
    let mut req = 5u32.to_le_bytes().to_vec();
    req.extend([0; 6]);
    req.extend(server_id.to_le_bytes());
    l.send(OP_PLAY_REQUEST, &req);
    let r = expect(l, OP_PLAY_RESPONSE, t).await?;
    match r.get(10) {
        Some(1) => Ok(()),
        _ => Err(format!(
            "play request refused (error {})",
            r.get(11..15)
                .map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn des_round_trip() {
        let c = des_encrypt(b"nobody\0secret\0");
        assert_eq!(c.len(), 16);
        assert_eq!(&des_decrypt(&c).unwrap()[..14], b"nobody\0secret\0");
        assert!(des_decrypt(&c[..7]).is_none());
    }

    #[test]
    fn login_accepted_and_server_list() {
        let mut reply = [0u8; 58];
        reply[0] = 1;
        reply[8..12].copy_from_slice(&4242u32.to_le_bytes());
        reply[12..22].copy_from_slice(b"TESTKEY123");
        let mut enc = des_encrypt(&reply);
        enc.resize(80, 0);
        let mut d = vec![0u8; 10];
        d.extend(enc);
        let a = parse_login_accepted(&d).unwrap();
        assert_eq!((a.lsid, a.key.as_str()), (4242, "TESTKEY123"));
        // success 0: a refusal
        d[10..74].copy_from_slice(&des_encrypt(&[0u8; 64]));
        assert!(parse_login_accepted(&d).is_err());

        // loginserver's server_list(): one world
        let mut l = 4u32.to_le_bytes().to_vec();
        l.extend([0; 6]);
        l.push(1);
        l.extend(0i32.to_le_bytes());
        l.push(0);
        l.extend(1u32.to_le_bytes());
        l.extend(b"127.0.0.1\0");
        l.extend(1i32.to_le_bytes());
        l.extend(2u32.to_le_bytes());
        l.extend(b"Test World\0us\0en\0");
        l.extend(0i32.to_le_bytes());
        l.extend(5u32.to_le_bytes());
        let s = parse_server_list(&l).unwrap();
        assert_eq!(
            s,
            vec![ServerEntry {
                ip: "127.0.0.1".into(),
                id: 2,
                name: "Test World".into(),
                status: 0,
                players: 5
            }]
        );
        assert!(parse_server_list(&l[..30]).is_none());
    }
}
