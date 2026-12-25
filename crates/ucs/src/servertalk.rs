//! ucs as a servertalk CLIENT of world (common/net/servertalk_client_connection.cpp). The framing is the
//! shared eq-servertalk crate, re-exported here; this file keeps ucs's receive-only world link.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;

pub use eq_servertalk::*;

pub const OP_KEEPALIVE: u16 = 0x0001;
pub const OP_UCS_MAIL_MESSAGE: u16 = 0x4003;
pub const OP_UCS_MESSAGE: u16 = 0x4004;
pub const OP_DISCORD_WEBHOOK_MESSAGE: u16 = 0x4008;
pub const OP_SERVER_RELOAD_REQUEST: u16 = 0x4100;
pub const OP_PLAYER_EVENT: u16 = 0x5100;

/// The world link: connect, handshake, forward (opcode, data) messages; retry every 100 ms when down
/// (the C++ m_timer(100) calls Connect() whenever there is no connection).
pub async fn run(host: String, port: u16, key: String, tx: UnboundedSender<(u16, Vec<u8>)>) {
    let mut was_down_logged = false;
    let mut backoff = eq_servertalk::Backoff::new();
    loop {
        let mut s = match tokio::net::TcpStream::connect((host.as_str(), port)).await {
            Ok(s) => s,
            Err(e) => {
                if !was_down_logged {
                    eq_log::error!(
                        "[world] Error connecting to {host}:{port} ({e}), attempting to reconnect..."
                    );
                    was_down_logged = true;
                }
                eq_clock::real::sleep(backoff.next(None)).await;
                continue;
            }
        };
        let connected_at = eq_clock::real::now();
        was_down_logged = false;
        eq_log::info!("[world] Connected to {host}:{port}");
        let hs = handshake("UCS", &key);
        if s.write_all(&hs).await.is_err() {
            eq_clock::real::sleep(backoff.next(Some(connected_at.elapsed()))).await;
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
                eq_log::error!("[world] oversized frame from world, dropping the link");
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
                        None => eq_log::error!("[world] Error parsing message from server"),
                    },
                    _ => {}
                }
            }
        }
        eq_log::info!("[world] Connection lost to {host}:{port}, attempting to reconnect...");
        eq_clock::real::sleep(backoff.next(Some(connected_at.elapsed()))).await;
    }
}
