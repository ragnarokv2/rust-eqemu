//! LSPX (`AccountManagement::CheckExternalLoginserverUserCredentials`, account_management.cpp): with
//! the environment variable `LSPX` set, the loginserver asks the external EQEmu loginserver
//! (`eqemu_loginserver_address`, default `login.eqemulator.net:5999`) whether a user and password
//! of the `eqemu` loginserver are valid: a UDP login as a client, answered with the account id.
//! The health check logs in the same way against this loginserver itself.
//! Differs: the lookup and the 1500 ms deadline are one tokio timeout around the whole exchange.

use crate::crypto;
use crate::proto::{Connection, Status};
use std::time::Duration;

/// `REQUEST_TIMEOUT_MS`
pub const REQUEST_TIMEOUT_MS: u64 = 1500;

/// The login exchange of both callers: session, `OP_SessionReady`, on `OP_ChatMessage` the
/// `OP_Login` with the DES block `user\0pass\0`, and the decrypted block of the `OP_LoginAccepted`
/// (whole 8 byte blocks of the answer after its 12 byte header). None on a timeout.
pub async fn login_probe(
    target: std::net::SocketAddr,
    user: &str,
    pass: &[u8],
    timeout: Duration,
) -> Option<Vec<u8>> {
    let local = if target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let sock = tokio::net::UdpSocket::bind(local).await.ok()?;
    sock.connect(target).await.ok()?;
    let start = eq_clock::real::now();
    let mut c = Connection::new_client(rand::random(), start);
    let mut sent_ready = false;
    let mut buf = [0u8; 2048];
    while start.elapsed() < timeout {
        for d in c.outgoing.drain(..) {
            let _ = sock.send(&d).await;
        }
        if let Ok(Ok(n)) =
            eq_clock::real::timeout(Duration::from_millis(16), sock.recv(&mut buf)).await
        {
            c.process_packet(&buf[..n], eq_clock::real::now());
        }
        let now = eq_clock::real::now();
        if c.status == Status::Connected && !sent_ready {
            sent_ready = true;
            c.queue_packet(&[1, 0, 2, 0, 0, 0], now); // OP_SessionReady, sequence 2
        }
        while let Some(p) = c.incoming.pop_front() {
            match p.get(..2) {
                Some([0x17, 0]) => {
                    // OP_ChatMessage: send OP_Login
                    let mut plain = user.as_bytes().to_vec();
                    plain.push(0);
                    plain.extend_from_slice(pass);
                    plain.push(0);
                    let mut l = vec![2, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    l.extend(crypto::des_encrypt(&plain));
                    c.queue_packet(&l, now);
                }
                Some([0x18, 0]) if p.len() >= 12 => {
                    let enc = &p[12..12 + (p.len() - 12) / 8 * 8];
                    let answer = crypto::des_decrypt(enc);
                    // the server drops the session at once instead of keeping it until it goes stale
                    c.close(eq_clock::real::now());
                    for d in c.outgoing.drain(..) {
                        let _ = sock.send(&d).await;
                    }
                    return answer;
                }
                _ => {}
            }
        }
        c.tick(now);
        if c.status == Status::Disconnected {
            return None;
        }
    }
    None
}

/// The account id the external loginserver answers with: `response_error <= 101 ? dbid : 0`
/// (error at byte 1, dbid at byte 8 of the decrypted answer).
pub fn account_id_of(answer: &[u8]) -> u32 {
    let (Some(e), Some(id)) = (answer.get(1..3), answer.get(8..12)) else {
        return 0;
    };
    if u16::from_le_bytes([e[0], e[1]]) <= 101 {
        u32::from_le_bytes([id[0], id[1], id[2], id[3]])
    } else {
        0
    }
}

/// `CheckExternalLoginserverUserCredentials`: the external account id, 0 when the credentials are
/// refused, the address is not `host:port`, or nothing answers in time.
pub async fn check_external(address: &str, user: &str, pass: &[u8]) -> u32 {
    let parts: Vec<&str> = address.split(':').collect();
    let [host, port] = parts[..] else {
        return 0;
    };
    let Ok(port) = port.parse::<u16>() else {
        return 0;
    };
    let t = Duration::from_millis(REQUEST_TIMEOUT_MS);
    let work = async {
        let addr = tokio::net::lookup_host((host, port)).await.ok()?.next()?;
        login_probe(addr, user, pass, t).await
    };
    match eq_clock::real::timeout(t, work).await {
        Ok(Some(a)) => account_id_of(&a),
        _ => {
            log!("[lspx] Deadline exceeded [{REQUEST_TIMEOUT_MS}]");
            0
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::proto;

    /// a fake external loginserver: answers every login with `error` and `dbid`
    pub(crate) async fn fake_external(error: u16, dbid: u32) -> std::net::SocketAddr {
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        tokio::spawn(async move {
            let mut conns: std::collections::HashMap<std::net::SocketAddr, (Connection, bool)> =
                Default::default();
            let mut buf = [0u8; 2048];
            loop {
                if let Ok(Ok((n, from))) =
                    eq_clock::real::timeout(Duration::from_millis(16), sock.recv_from(&mut buf))
                        .await
                {
                    let now = eq_clock::real::now();
                    if !conns.contains_key(&from)
                        && let Some(c) =
                            Connection::new_server(&buf[..n], 9, now, proto::Opts::default())
                    {
                        conns.insert(from, (c, false));
                    }
                    if let Some((c, _)) = conns.get_mut(&from) {
                        c.process_packet(&buf[..n], now);
                    }
                }
                let now = eq_clock::real::now();
                for (to, (c, asked)) in conns.iter_mut() {
                    while let Some(p) = c.incoming.pop_front() {
                        match p.get(..2) {
                            Some([1, 0]) if !*asked => {
                                *asked = true;
                                c.queue_packet(&[0x17, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], now);
                            }
                            Some([2, 0]) => {
                                let mut block = vec![0u8; 16];
                                block[1..3].copy_from_slice(&error.to_le_bytes());
                                block[8..12].copy_from_slice(&dbid.to_le_bytes());
                                let mut r = vec![0x18, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                                r.extend(crypto::des_encrypt(&block));
                                c.queue_packet(&r, now);
                            }
                            _ => {}
                        }
                    }
                    c.tick(now);
                    for d in c.outgoing.drain(..) {
                        let _ = sock.send_to(&d, *to).await;
                    }
                }
            }
        });
        addr
    }

    #[tokio::test]
    async fn the_external_account_id_comes_back_for_a_good_login() {
        let a = fake_external(101, 4242).await;
        let got = check_external(&a.to_string(), "someone", b"secret").await;
        assert_eq!(got, 4242);
    }

    #[tokio::test]
    async fn an_error_above_101_is_no_account() {
        let a = fake_external(102, 4242).await;
        assert_eq!(check_external(&a.to_string(), "someone", b"bad").await, 0);
    }

    #[tokio::test]
    async fn nothing_answering_or_a_bad_address_is_no_account() {
        assert_eq!(check_external("not an address", "u", b"p").await, 0);
        assert_eq!(check_external("host:notaport", "u", b"p").await, 0);
        let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let a = silent.local_addr().unwrap();
        assert_eq!(check_external(&a.to_string(), "u", b"p").await, 0);
    }

    #[test]
    fn answer_layout() {
        let mut b = vec![0u8; 16];
        b[8..12].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(account_id_of(&b), 7);
        b[1] = 102;
        assert_eq!(account_id_of(&b), 0);
        assert_eq!(account_id_of(&[1, 2]), 0);
    }
}
