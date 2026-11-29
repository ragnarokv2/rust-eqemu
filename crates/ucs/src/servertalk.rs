//! ucs as a servertalk CLIENT of world (common/net/servertalk_client_connection.cpp), non-legacy framing:
//! [u32 length][u8 type][payload]; a message payload is [u32 length][u16 opcode][data].

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;

pub const SERVER_HELLO: u8 = 2;
pub const CLIENT_DOWNGRADE_HANDSHAKE: u8 = 4;
pub const MESSAGE: u8 = 5;

pub const OP_KEEPALIVE: u16 = 0x0001;
pub const OP_UCS_MAIL_MESSAGE: u16 = 0x4003;
pub const OP_UCS_MESSAGE: u16 = 0x4004;
pub const OP_DISCORD_WEBHOOK_MESSAGE: u16 = 0x4008;
pub const OP_SERVER_RELOAD_REQUEST: u16 = 0x4100;
pub const OP_PLAYER_EVENT: u16 = 0x5100;

// shortcut: the C++ buffers any frame length; we drop a world that announces more than 16 MiB.
const MAX_FRAME: usize = 16 << 20;

#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    /// Append bytes; return complete (type, payload) frames. Err = oversized frame, drop the link.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, ()> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        let mut cur = 0;
        while self.buf.len() - cur >= 5 {
            let len = u32::from_le_bytes([self.buf[cur], self.buf[cur + 1], self.buf[cur + 2], self.buf[cur + 3]]) as usize;
            if len > MAX_FRAME {
                return Err(());
            }
            if cur + 5 + len > self.buf.len() {
                break;
            }
            out.push((self.buf[cur + 4], self.buf[cur + 5..cur + 5 + len].to_vec()));
            cur += 5 + len;
        }
        self.buf.drain(..cur);
        Ok(out)
    }
}

pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = (payload.len() as u32).to_le_bytes().to_vec();
    v.push(kind);
    v.extend_from_slice(payload);
    v
}

/// SendHandshake: identifier\0credentials\0 as a downgrade-security handshake.
pub fn handshake(ident: &str, key: &str) -> Vec<u8> {
    let mut p = ident.as_bytes().to_vec();
    p.push(0);
    p.extend_from_slice(key.as_bytes());
    p.push(0);
    frame(CLIENT_DOWNGRADE_HANDSHAKE, &p)
}

/// ServertalkClient::Send framing (world -> ucs uses the same layout); used by the fake world in tests.
#[cfg(test)]
pub fn message(opcode: u16, data: &[u8]) -> Vec<u8> {
    let data: &[u8] = if data.is_empty() { &[0] } else { data };
    let mut p = (data.len() as u32).to_le_bytes().to_vec();
    p.extend(opcode.to_le_bytes());
    p.extend_from_slice(data);
    frame(MESSAGE, &p)
}

/// ProcessMessage: (opcode, data). None for a zero length or truncated message (C++ ignores / logs those).
pub fn parse_message(p: &[u8]) -> Option<(u16, &[u8])> {
    if p.len() < 6 {
        return None;
    }
    let len = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize;
    let op = u16::from_le_bytes([p[4], p[5]]);
    if len == 0 || len > p.len() - 6 {
        return None;
    }
    Some((op, &p[6..6 + len]))
}

/// The world link: connect, handshake, forward (opcode, data) messages; retry every 100 ms when down
/// (the C++ m_timer(100) calls Connect() whenever there is no connection).
pub async fn run(host: String, port: u16, key: String, tx: UnboundedSender<(u16, Vec<u8>)>) {
    let mut was_down_logged = false;
    loop {
        let mut s = match tokio::net::TcpStream::connect((host.as_str(), port)).await {
            Ok(s) => s,
            Err(e) => {
                if !was_down_logged {
                    println!("[world] Error connecting to {host}:{port} ({e}), attempting to reconnect...");
                    was_down_logged = true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        was_down_logged = false;
        println!("[world] Connected to {host}:{port}");
        let hs = handshake("UCS", &key);
        if s.write_all(&hs).await.is_err() {
            continue;
        }
        let mut rd = FrameReader::default();
        let mut buf = vec![0u8; 65536];
        'conn: loop {
            let n = match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let Ok(frames) = rd.push(&buf[..n]) else {
                println!("[world] oversized frame from world, dropping the link");
                break;
            };
            for (kind, p) in frames {
                match kind {
                    // ProcessHello sends the handshake again
                    SERVER_HELLO => {
                        if s.write_all(&hs).await.is_err() {
                            break 'conn;
                        }
                    }
                    MESSAGE => match parse_message(&p) {
                        Some((op, d)) => {
                            if tx.send((op, d.to_vec())).is_err() {
                                return;
                            }
                        }
                        None => println!("[world] Error parsing message from server"),
                    },
                    _ => {}
                }
            }
        }
        println!("[world] Connection lost to {host}:{port}, attempting to reconnect...");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_layout_matches_cpp() {
        // PutString(0,"UCS"), PutString(4,key), PutUInt8(4+len,0): the gap byte is zero-filled
        assert_eq!(handshake("UCS", "k3y"), [&8u32.to_le_bytes()[..], &[4], b"UCS\0k3y\0"].concat());
        assert_eq!(handshake("UCS", ""), [&5u32.to_le_bytes()[..], &[4], b"UCS\0\0"].concat());
    }

    #[test]
    fn frames_split_and_join() {
        let m = message(OP_UCS_MESSAGE, b"Bob\0;1 hi\0");
        let mut r = FrameReader::default();
        assert!(r.push(&m[..3]).unwrap().is_empty());
        let mut both = m[3..].to_vec();
        both.extend(message(OP_KEEPALIVE, &[]));
        let f = r.push(&both).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(parse_message(&f[0].1), Some((OP_UCS_MESSAGE, &b"Bob\0;1 hi\0"[..])));
        assert_eq!(parse_message(&f[1].1), Some((OP_KEEPALIVE, &[0u8][..])));
        assert_eq!(parse_message(&[1, 0, 0, 0, 4, 0]), None);
        assert_eq!(parse_message(&[0xff, 0xff, 0xff, 0xff, 4, 0, 1]), None);
        assert!(r.push(&[0xff, 0xff, 0xff, 0x7f, 5]).is_err());
    }
}
