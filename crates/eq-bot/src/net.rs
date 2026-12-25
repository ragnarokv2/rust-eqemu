//! The client side of the EQ reliable-UDP stream: eq-stream's `Connection` in client mode driven by a
//! task that owns the socket. Session request/response, CRC, sequencing, acks, combined and
//! fragmented packets and the keepalive are all eq-stream's; this adds the socket and the timer.

use std::net::SocketAddr;
use std::time::Duration;

use eq_stream::{Connection, Status};
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Every application packet a bot sends or receives, for the differential harness.
#[derive(Clone, Debug)]
pub struct Captured {
    /// "login", "world" or "zone"
    pub link: &'static str,
    pub sent: bool,
    pub wire: u16,
    /// the body after the 2 byte opcode
    pub body: Vec<u8>,
    /// when the bot saw it (the statistical scenarios group swings of one tick)
    pub at: eq_clock::Instant,
}
pub type Capture = std::sync::Arc<std::sync::Mutex<Vec<Captured>>>;

/// One server session. Dropping it closes the session (OP_SessionDisconnect).
pub struct Link {
    tx: UnboundedSender<Vec<u8>>,
    rx: UnboundedReceiver<Vec<u8>>,
    pub server: SocketAddr,
    cap: Option<(Capture, &'static str)>,
}

impl Link {
    /// Open a session to `server` (an address from the bot's config, never anything else).
    pub async fn connect(server: SocketAddr, timeout: Duration) -> Result<Link, String> {
        Self::connect_cap(server, timeout, None).await
    }

    /// `connect`, recording every packet into `cap` under the label.
    pub async fn connect_cap(
        server: SocketAddr,
        timeout: Duration,
        cap: Option<(Capture, &'static str)>,
    ) -> Result<Link, String> {
        let bind = if server.ip().is_loopback() {
            "127.0.0.1:0"
        } else {
            "0.0.0.0:0"
        };
        let open = || async move {
            let sock = UdpSocket::bind(bind).await?;
            sock.connect(server).await?;
            Ok::<_, std::io::Error>(sock)
        };
        let mut sock = open().await.map_err(|e| e.to_string())?;
        let mut conn = Connection::new_client(rand::random(), eq_clock::real::now());
        let mut buf = vec![0u8; 4096];
        let end = eq_clock::real::now() + timeout;
        while conn.status != Status::Connected {
            for d in conn.outgoing.drain(..) {
                let _ = sock.send(&d).await;
            }
            if eq_clock::real::now() >= end {
                return Err(format!("no session with {server}"));
            }
            // the stream gives up on an unanswered request after 5 s; a zone that boots longer is asked again,
            // from a new port: the server keeps an address's first connect code and refuses another
            if conn.status == Status::Disconnecting {
                sock = open().await.map_err(|e| e.to_string())?;
                conn = Connection::new_client(rand::random(), eq_clock::real::now());
                continue;
            }
            if let Ok(Ok(n)) =
                eq_clock::real::timeout(Duration::from_millis(20), sock.recv(&mut buf)).await
            {
                conn.process_packet(&buf[..n], eq_clock::real::now());
            }
            conn.tick(eq_clock::real::now());
        }
        let (tx, cmd_rx) = unbounded_channel();
        let (app_tx, rx) = unbounded_channel();
        tokio::spawn(run(sock, conn, cmd_rx, app_tx));
        Ok(Link {
            tx,
            rx,
            server,
            cap,
        })
    }

    /// Queue an application packet: the wire opcode (little endian) then the body.
    pub fn send(&self, wire_op: u16, body: &[u8]) {
        self.record(true, wire_op, body);
        let mut app = wire_op.to_le_bytes().to_vec();
        app.extend_from_slice(body);
        let _ = self.tx.send(app);
    }

    /// The next application packet as (wire opcode, body); None when the session ended.
    pub async fn recv(&mut self) -> Option<(u16, Vec<u8>)> {
        let a = self.rx.recv().await?;
        if a.len() < 2 {
            return Some((0, vec![]));
        }
        let (w, b) = (u16::from_le_bytes([a[0], a[1]]), a[2..].to_vec());
        self.record(false, w, &b);
        Some((w, b))
    }

    fn record(&self, sent: bool, wire: u16, body: &[u8]) {
        if let Some((c, link)) = &self.cap
            && let Ok(mut v) = c.lock()
        {
            v.push(Captured {
                link,
                sent,
                wire,
                body: body.to_vec(),
                at: eq_clock::Instant::now(),
            });
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // an empty packet asks the task to send the disconnect and stop
        let _ = self.tx.send(vec![]);
    }
}

async fn run(
    sock: UdpSocket,
    mut conn: Connection,
    mut cmd: UnboundedReceiver<Vec<u8>>,
    app: UnboundedSender<Vec<u8>>,
) {
    let mut buf = vec![0u8; 4096];
    let mut tick = eq_clock::real::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            r = sock.recv(&mut buf) => {
                if let Ok(n) = r {
                    conn.process_packet(&buf[..n], eq_clock::real::now());
                }
            }
            c = cmd.recv() => match c {
                Some(p) if !p.is_empty() => conn.queue_packet(&p, eq_clock::real::now()),
                _ => conn.close(eq_clock::real::now()),
            },
            _ = tick.tick() => {}
        }
        let alive = conn.tick(eq_clock::real::now());
        while let Some(p) = conn.incoming.pop_front() {
            if app.send(p).is_err() {
                conn.close(eq_clock::real::now());
            }
        }
        for d in conn.outgoing.drain(..) {
            let _ = sock.send(&d).await;
        }
        if !alive {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_stream::Opts;

    /// A zone that takes longer than the stream's 5 s to boot still gets its client.
    #[tokio::test]
    async fn connect_waits_for_a_slow_server() {
        let port = UdpSocket::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let link = tokio::spawn(Link::connect(port, Duration::from_secs(10)));
        crate::time::sleep(Duration::from_millis(5500)).await;
        let sock = UdpSocket::bind(port).await.unwrap();
        let mut buf = vec![0u8; 4096];
        let (n, from) = sock.recv_from(&mut buf).await.unwrap();
        let now = eq_clock::real::now();
        let mut c = Connection::new_server(&buf[..n], 1, now, Opts::default()).unwrap();
        c.process_packet(&buf[..n], now);
        for d in c.outgoing.drain(..) {
            sock.send_to(&d, from).await.unwrap();
        }
        assert!(link.await.unwrap().is_ok());
    }

    /// A slow zone with its port already open keeps one session per address, as the server does, so the retry has
    /// to come from a new port. (Before: the same port with a new connect code, "no session with".)
    #[tokio::test]
    async fn connect_retries_from_a_new_port() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server = sock.local_addr().unwrap();
        let zone = tokio::spawn(async move {
            crate::time::sleep(Duration::from_millis(5500)).await;
            let mut sessions = std::collections::HashMap::new();
            let mut buf = vec![0u8; 4096];
            loop {
                let (n, from) = sock.recv_from(&mut buf).await.unwrap();
                let now = eq_clock::real::now();
                let c = sessions.entry(from).or_insert_with(|| {
                    Connection::new_server(&buf[..n], 1, now, Opts::default()).unwrap()
                });
                c.process_packet(&buf[..n], now);
                for d in c.outgoing.drain(..) {
                    let _ = sock.send_to(&d, from).await;
                }
            }
        });
        let link = Link::connect(server, Duration::from_secs(10)).await;
        assert!(link.is_ok(), "{:?}", link.err());
        zone.abort();
    }

    /// A client and a server Connection wired through a lossy/reordering "wire".
    struct Pair {
        c: Connection,
        s: Connection,
        now: std::time::Instant,
    }

    impl Pair {
        fn new() -> Pair {
            let now = eq_clock::real::now();
            let mut c = Connection::new_client(0x0102_0304, now);
            let req = c.outgoing.remove(0);
            let s = Connection::new_server(&req, 0xfeed_beef, now, Opts::default()).unwrap();
            let mut p = Pair { c, s, now };
            // the C++ server answers the request with OP_SessionResponse when its manager sees it
            p.s.process_packet(&req, now);
            p.deliver(false, false);
            assert_eq!(p.c.status, Status::Connected);
            p
        }

        /// Move datagrams both ways for a while; `reverse` reorders each batch, `lose_first` drops
        /// the first client datagram once.
        fn deliver(&mut self, reverse: bool, lose_first: bool) {
            let mut lose = lose_first;
            for _ in 0..60 {
                self.now += Duration::from_millis(100);
                self.c.tick(self.now);
                self.s.tick(self.now);
                let mut to_s = std::mem::take(&mut self.c.outgoing);
                let mut to_c = std::mem::take(&mut self.s.outgoing);
                if reverse {
                    to_s.reverse();
                    to_c.reverse();
                }
                for d in to_s {
                    if std::mem::take(&mut lose) {
                        continue;
                    }
                    self.s.process_packet(&d, self.now);
                }
                for d in to_c {
                    self.c.process_packet(&d, self.now);
                }
            }
        }
    }

    #[test]
    fn session_established_packets_acked_no_resends() {
        let mut p = Pair::new();
        for i in 0..5u8 {
            p.c.queue_packet(&[0x34, 0x12, i], p.now);
        }
        p.deliver(false, false);
        let got: Vec<_> = p.s.incoming.drain(..).collect();
        assert_eq!(
            got,
            (0..5u8).map(|i| vec![0x34, 0x12, i]).collect::<Vec<_>>()
        );
        // acked: ticking for seconds produces no resend, only keepalives at most
        p.now += Duration::from_secs(3);
        p.c.tick(p.now);
        assert!(p.c.outgoing.is_empty(), "nothing left to resend");
    }

    #[test]
    fn out_of_order_datagrams_arrive_in_order() {
        let mut p = Pair::new();
        for i in 0..8u8 {
            p.c.queue_packet(&[1, 0, i], p.now);
            p.c.tick(p.now);
        }
        let held: Vec<_> = p.c.outgoing.drain(..).rev().collect();
        for d in held {
            p.s.process_packet(&d, p.now);
        }
        p.deliver(false, false);
        let got: Vec<u8> = p.s.incoming.drain(..).map(|a| a[2]).collect();
        assert_eq!(got, (0..8u8).collect::<Vec<_>>());
    }

    #[test]
    fn lost_datagram_is_resent() {
        let mut p = Pair::new();
        p.c.queue_packet(&[1, 0, 9], p.now);
        p.deliver(false, true);
        assert_eq!(p.s.incoming.pop_front(), Some(vec![1, 0, 9]));
    }

    #[test]
    fn large_packet_is_fragmented_and_reassembled() {
        let mut p = Pair::new();
        let mut app = vec![9, 0];
        app.extend((0..5000u32).map(|i| (i % 251) as u8));
        p.c.queue_packet(&app, p.now);
        p.c.tick(p.now);
        assert!(p.c.outgoing.len() > 5, "split into fragments");
        let held: Vec<_> = p.c.outgoing.drain(..).rev().collect();
        for d in held {
            p.s.process_packet(&d, p.now);
        }
        p.deliver(false, false);
        assert_eq!(p.s.incoming.pop_front(), Some(app));
    }
}
