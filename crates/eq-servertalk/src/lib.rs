//! Servertalk, non-legacy framing (common/net/servertalk_{client,server}_connection.cpp):
//! a frame is [u32 length][u8 type][payload]; a message payload is [u32 length][u16 opcode][data].
//! The non-legacy C++ path has no encryption, so there is none here. Each program keeps its own
//! connection loop (they differ, see the workspace README); the bytes and parsing are shared.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

pub const CLIENT_HELLO: u8 = 1;
pub const SERVER_HELLO: u8 = 2;
pub const CLIENT_HANDSHAKE: u8 = 3;
pub const CLIENT_DOWNGRADE_HANDSHAKE: u8 = 4;
pub const MESSAGE: u8 = 5;

/// The wait before a servertalk client connects again. The C++ ServertalkClient calls Connect() every
/// 100 ms whenever it has no connection; here a link that keeps failing or keeps being dropped right
/// after it connected (a second world fighting for the loginserver slot did that 2,100 times) waits
/// longer each time: 100 ms, 200 ms, 400 ms ... up to `CAP`. A connection that lasted `STABLE` (or
/// more) starts the sequence over, so the first retry after a real outage is still 100 ms.
#[derive(Clone, Debug)]
pub struct Backoff {
    delay: std::time::Duration,
}

impl Backoff {
    pub const BASE: std::time::Duration = std::time::Duration::from_millis(100);
    pub const CAP: std::time::Duration = std::time::Duration::from_secs(5);
    pub const STABLE: std::time::Duration = std::time::Duration::from_secs(10);

    pub fn new() -> Backoff {
        Backoff { delay: Self::BASE }
    }

    /// The wait after an attempt: `up` is how long the connection lasted, None when connecting failed.
    pub fn next(&mut self, up: Option<std::time::Duration>) -> std::time::Duration {
        if up.is_some_and(|u| u >= Self::STABLE) {
            self.delay = Self::BASE;
        }
        let wait = self.delay;
        self.delay = (self.delay * 2).min(Self::CAP);
        wait
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

/// shortcut: the C++ buffers any frame length; we drop a peer that announces more than 16 MiB.
pub const MAX_FRAME: usize = 16 << 20;

#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    /// Append bytes; return complete (type, payload) frames.
    /// Err(announced length) = oversized frame, drop the peer.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, usize> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        let mut cur = 0;
        while self.buf.len() - cur >= 5 {
            let len =
                u32::from_le_bytes(self.buf[cur..cur + 4].try_into().unwrap_or_default()) as usize;
            if len > MAX_FRAME {
                return Err(len);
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

/// ServertalkServerConnection::ProcessHello's reply.
pub fn server_hello() -> Vec<u8> {
    frame(SERVER_HELLO, &[0])
}

/// ServertalkClient::SendHandshake: "ident\0credentials\0" as a downgrade (plaintext) handshake.
/// PutString(0, ident), PutString(len+1, credentials), PutUInt8(end, 0): the gap byte is zero-filled.
pub fn handshake(ident: &str, credentials: &str) -> Vec<u8> {
    let p = [ident.as_bytes(), &[0], credentials.as_bytes(), &[0]].concat();
    frame(CLIENT_DOWNGRADE_HANDSHAKE, &p)
}

/// Servertalk{Client,ServerConnection}::Send: zero length (and the legacy-colliding length) is padded to one byte.
pub fn message(opcode: u16, data: &[u8]) -> Vec<u8> {
    let data: &[u8] = if data.is_empty() || data.len() == 43061256 {
        &[0]
    } else {
        data
    };
    let mut p = (data.len() as u32).to_le_bytes().to_vec();
    p.extend(opcode.to_le_bytes());
    p.extend_from_slice(data);
    frame(MESSAGE, &p)
}

/// ProcessMessage: (opcode, data). None for a zero length or truncated message.
pub fn parse_message(p: &[u8]) -> Option<(u16, &[u8])> {
    if p.len() < 6 {
        return None;
    }
    let len = u32::from_le_bytes(p[..4].try_into().ok()?) as usize;
    let op = u16::from_le_bytes([p[4], p[5]]);
    if len == 0 || 6 + len > p.len() {
        return None;
    }
    Some((op, &p[6..6 + len]))
}

fn cstr(b: &[u8]) -> Vec<u8> {
    b.iter().take_while(|&&c| c != 0).copied().collect()
}

/// ProcessHandshake: identifier and credentials. None means C++ would throw and disconnect.
pub fn parse_handshake(p: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if p.is_empty() {
        return None;
    }
    let ident = cstr(p);
    let at = ident.len() + 1;
    if p.len() < at + 1 {
        return None;
    }
    Some((ident, cstr(&p[at..])))
}

#[derive(Debug, PartialEq)]
pub enum Handshake {
    /// The identifier ("World", "Zone", ...); the caller decides what to route.
    Accepted(Vec<u8>),
    Malformed,
    BadCredentials,
}

/// ServertalkServerConnection::ProcessHandshake: both failures drop the connection.
pub fn check_handshake(p: &[u8], credentials: &[u8]) -> Handshake {
    match parse_handshake(p) {
        None => Handshake::Malformed,
        Some((_, c)) if c != credentials => Handshake::BadCredentials,
        Some((ident, _)) => Handshake::Accepted(ident),
    }
}

/// Write queued frames to the socket until the channel closes (Ok) or a write fails (Err).
pub fn spawn_writer(
    mut w: tokio::net::tcp::OwnedWriteHalf,
) -> (
    UnboundedSender<Vec<u8>>,
    tokio::task::JoinHandle<std::io::Result<()>>,
) {
    let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
    let h = tokio::spawn(async move {
        while let Some(b) = rx.recv().await {
            if b.is_empty() {
                // the end marker of `close_writer`: everything queued before it is written
                break;
            }
            w.write_all(&b).await?;
        }
        Ok(())
    });
    (tx, h)
}

/// Ends a writer after the messages already queued are on the wire (up to one second), as a C++ `Disconnect` that
/// follows a `SendPacket` does; aborting the task instead loses a message sent just before the close.
pub async fn close_writer(
    tx: &UnboundedSender<Vec<u8>>,
    mut writer: tokio::task::JoinHandle<std::io::Result<()>>,
) {
    let _ = tx.send(Vec::new());
    if tokio::time::timeout(std::time::Duration::from_secs(1), &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
}

/// The signal that asks a server to stop, as upstream's `CatchSignal` (zone/main.cpp, world/main.cpp) takes it:
/// SIGINT (Ctrl-C) everywhere and, on Unix, SIGTERM (`docker stop`, systemd, eqlaunch) and SIGHUP too.
/// Resolves with the signal number. Create it once, before the main loop (a signal that arrives while no
/// listener exists is the default action: the process ends without saving), and poll that one future.
pub async fn shutdown_signal() -> i32 {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut hup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) else {
            let _ = tokio::signal::ctrl_c().await;
            return 2;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => 2,
            _ = term.recv() => 15,
            _ = hup.recv() => 1,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        2
    }
}

#[cfg(all(test, unix))]
mod signal_tests {
    use super::shutdown_signal;

    /// each of the three signals ends the wait with its number (raised on this process; the handlers
    /// replace the default action, so the test process survives)
    #[tokio::test(flavor = "current_thread")]
    async fn sigterm_sighup_and_sigint_are_caught() {
        for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            let wait = shutdown_signal();
            tokio::pin!(wait);
            // the future registers its handlers when first polled
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(50), &mut wait)
                    .await
                    .is_err()
            );
            // SAFETY: raise(3) of a signal the process has a handler for
            unsafe { libc::raise(sig) };
            let got = tokio::time::timeout(std::time::Duration::from_secs(5), wait)
                .await
                .expect("the signal ends the wait");
            assert_eq!(got, sig);
        }
    }
}

#[cfg(test)]
mod tests {
    //! The framing tests of the four copies this replaced (loginserver world.rs, ucs servertalk.rs,
    //! queryserv wire.rs, tools servertalk.rs), each with its own opcodes and identifiers.
    use super::*;

    #[test]
    fn the_reconnect_wait_grows_while_the_link_keeps_failing_and_starts_over_after_a_stable_one() {
        use std::time::Duration as D;
        let mut b = Backoff::new();
        let ms = |d: D| d.as_millis();
        let waits: Vec<u128> = (0..9).map(|_| ms(b.next(None))).collect();
        assert_eq!(waits, [100, 200, 400, 800, 1600, 3200, 5000, 5000, 5000]);
        // dropped right after it connected: still growing
        assert_eq!(ms(b.next(Some(D::from_millis(50)))), 5000);
        // a connection that lasted: the next wait is the base again, then it grows
        assert_eq!(ms(b.next(Some(D::from_secs(60)))), 100);
        assert_eq!(ms(b.next(None)), 200);
    }

    #[test]
    fn login_frames_split_and_join() {
        const OP_LS_STATUS: u16 = 0x1001;
        let mut r = FrameReader::default();
        let a = frame(4, b"World\0\0");
        let b = message(OP_LS_STATUS, &[1; 12]);
        let all = [a.clone(), b.clone()].concat();
        assert!(r.push(&all[..3]).unwrap().is_empty());
        let got = r.push(&all[3..]).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], (4, b"World\0\0".to_vec()));
        let (op, data) = parse_message(&got[1].1).unwrap();
        assert_eq!((op, data.len()), (OP_LS_STATUS, 12));
        assert!(r.push(&[0xff, 0xff, 0xff, 0x7f, 5]).is_err());
        assert_eq!(message(1, &[]), vec![7, 0, 0, 0, 5, 1, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn login_handshake_parse() {
        // ServertalkClient::SendHandshake with identifier "World" and empty credentials
        assert_eq!(
            parse_handshake(b"World\0\0"),
            Some((b"World".to_vec(), vec![]))
        );
        assert_eq!(
            parse_handshake(b"World\0key\0"),
            Some((b"World".to_vec(), b"key".to_vec()))
        );
        assert_eq!(parse_handshake(b"World"), None);
        assert_eq!(parse_handshake(b""), None);
        assert!(parse_message(&[5, 0, 0, 0, 1, 0, 1]).is_none());
    }

    #[test]
    fn ucs_handshake_layout_matches_cpp() {
        // PutString(0,"UCS"), PutString(4,key), PutUInt8(4+len,0): the gap byte is zero-filled
        assert_eq!(
            handshake("UCS", "k3y"),
            [&8u32.to_le_bytes()[..], &[4], b"UCS\0k3y\0"].concat()
        );
        assert_eq!(
            handshake("UCS", ""),
            [&5u32.to_le_bytes()[..], &[4], b"UCS\0\0"].concat()
        );
    }

    #[test]
    fn ucs_frames_split_and_join() {
        const OP_KEEPALIVE: u16 = 0x0001;
        const OP_UCS_MESSAGE: u16 = 0x4004;
        let m = message(OP_UCS_MESSAGE, b"Bob\0;1 hi\0");
        let mut r = FrameReader::default();
        assert!(r.push(&m[..3]).unwrap().is_empty());
        let mut both = m[3..].to_vec();
        both.extend(message(OP_KEEPALIVE, &[]));
        let f = r.push(&both).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(
            parse_message(&f[0].1),
            Some((OP_UCS_MESSAGE, &b"Bob\0;1 hi\0"[..]))
        );
        assert_eq!(parse_message(&f[1].1), Some((OP_KEEPALIVE, &[0u8][..])));
        assert_eq!(parse_message(&[1, 0, 0, 0, 4, 0]), None);
        assert_eq!(parse_message(&[0xff, 0xff, 0xff, 0xff, 4, 0, 1]), None);
        assert!(r.push(&[0xff, 0xff, 0xff, 0x7f, 5]).is_err());
    }

    #[test]
    fn qs_frames_split_and_join() {
        const OP_PLAYER_EVENT: u16 = 0x5100;
        let mut r = FrameReader::default();
        let a = frame(4, b"Zone\0\0");
        let b = message(OP_PLAYER_EVENT, &[1; 12]);
        let all = [a.clone(), b.clone()].concat();
        assert!(r.push(&all[..3]).unwrap().is_empty());
        let got = r.push(&all[3..]).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], (4, b"Zone\0\0".to_vec()));
        let (op, data) = parse_message(&got[1].1).unwrap();
        assert_eq!((op, data.len()), (OP_PLAYER_EVENT, 12));
        assert!(r.push(&[0xff, 0xff, 0xff, 0x7f, 5]).is_err());
        assert_eq!(message(1, &[]), vec![7, 0, 0, 0, 5, 1, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn qs_handshakes() {
        // ServertalkClient::SendHandshake("QueryServ", "key"): type 4, "QueryServ\0key\0"
        assert_eq!(handshake("QueryServ", "key"), frame(4, b"QueryServ\0key\0"));
        assert_eq!(
            parse_handshake(b"Zone\0key\0"),
            Some((b"Zone".to_vec(), b"key".to_vec()))
        );
        assert_eq!(
            parse_handshake(b"Zone\0\0"),
            Some((b"Zone".to_vec(), vec![]))
        );
        assert_eq!(parse_handshake(b"Zone"), None);
        assert_eq!(parse_handshake(b""), None);
        assert!(parse_message(&[5, 0, 0, 0, 1, 0, 1]).is_none());
    }

    #[test]
    fn eqlaunch_handshake_bytes() {
        assert_eq!(
            handshake("Launcher", "k"),
            b"\x0b\0\0\0\x04Launcher\0k\0".to_vec()
        );
    }

    #[test]
    fn check_handshake_outcomes() {
        // the loginserver expects empty credentials, queryserv the world key
        assert_eq!(
            check_handshake(b"World\0\0", b""),
            Handshake::Accepted(b"World".to_vec())
        );
        assert_eq!(
            check_handshake(b"World\0x\0", b""),
            Handshake::BadCredentials
        );
        assert_eq!(
            check_handshake(b"Zone\0key\0", b"key"),
            Handshake::Accepted(b"Zone".to_vec())
        );
        assert_eq!(
            check_handshake(b"Zone\0nope\0", b"key"),
            Handshake::BadCredentials
        );
        assert_eq!(check_handshake(b"Zone", b"key"), Handshake::Malformed);
        assert_eq!(
            FrameReader::default().push(&[0xff, 0xff, 0xff, 0x7f, 5]),
            Err(0x7fffffff)
        );
    }

    /// Random and truncated bytes into every parser a peer's bytes reach: nothing panics.
    #[test]
    fn hostile_bytes_never_panic_the_parsers() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let valid = [
            message(0x4002, b"hello"),
            handshake("Zone", "key"),
            server_hello(),
        ]
        .concat();
        for _ in 0..20000 {
            let n = (next() % 64) as usize;
            let mut d: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            if next() % 2 == 0 {
                d = valid[..(next() as usize % (valid.len() + 1))].to_vec();
                if let Some(b) = d.get_mut(next() as usize % 8) {
                    *b = next() as u8;
                }
            }
            let _ = parse_message(&d);
            let _ = parse_handshake(&d);
            let _ = check_handshake(&d, b"key");
            let mut r = FrameReader::default();
            for c in d.chunks(1 + (next() % 7) as usize) {
                let _ = r.push(c);
            }
        }
    }
}
