//! Fake servertalk peers for the integration tests (localhost, ephemeral ports only).
#![allow(dead_code)]

use std::time::Duration;

use eq_servertalk::{FrameReader, MESSAGE, handshake, message, parse_message};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const KEY: &str = "testkey";

pub struct Peer {
    pub s: TcpStream,
    fr: FrameReader,
    pending: std::collections::VecDeque<(u8, Vec<u8>)>,
}

impl Peer {
    pub async fn connect(port: u16, ident: &str, key: &str) -> Peer {
        let mut s = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        s.write_all(&handshake(ident, key)).await.unwrap();
        Peer::from(s)
    }

    pub fn from(s: TcpStream) -> Peer {
        Peer {
            s,
            fr: FrameReader::default(),
            pending: Default::default(),
        }
    }

    pub async fn send(&mut self, op: u16, data: &[u8]) {
        self.s.write_all(&message(op, data)).await.unwrap();
    }

    /// next frame (any type); None on timeout or close
    pub async fn frame(&mut self, ms: u64) -> Option<(u8, Vec<u8>)> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
        loop {
            if let Some(f) = self.pending.pop_front() {
                return Some(f);
            }
            let mut buf = [0u8; 65536];
            let n = tokio::time::timeout_at(deadline, self.s.read(&mut buf))
                .await
                .ok()?
                .ok()?;
            if n == 0 {
                return None;
            }
            self.pending.extend(self.fr.push(&buf[..n]).ok()?);
        }
    }

    /// next message with this opcode (others are skipped)
    pub async fn expect(&mut self, op: u16) -> Vec<u8> {
        self.try_expect(op, 10000)
            .await
            .unwrap_or_else(|| panic!("no message {op:#06x}"))
    }

    pub async fn try_expect(&mut self, op: u16, ms: u64) -> Option<Vec<u8>> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let (kind, p) = self.frame(left.as_millis() as u64).await?;
            if kind != MESSAGE {
                continue;
            }
            if let Some((o, d)) = parse_message(&p)
                && o == op
            {
                return Some(d.to_vec());
            }
        }
    }

    /// true when the server closed the connection
    pub async fn closed(&mut self, ms: u64) -> bool {
        let mut buf = [0u8; 64];
        matches!(
            tokio::time::timeout(Duration::from_millis(ms), self.s.read(&mut buf)).await,
            Ok(Ok(0)) | Ok(Err(_))
        )
    }
}

pub fn cstr(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

pub fn put(b: &mut [u8], at: usize, s: &[u8]) {
    b[at..at + s.len()].copy_from_slice(s);
}

pub fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
