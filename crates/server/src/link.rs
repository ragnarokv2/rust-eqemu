//! The world link of a zone that runs in world's process: two channels in place of the TCP connection.
//!
//! Both ends already work on framed servertalk messages handed over by an IO task (`rust_world::Ev` on
//! world's side, `rust_zone::servertalk::LinkEvent` on the zone's), so this task stands where the two
//! socket tasks stood and passes the same bytes on: no listener, no handshake, no keepalive. World sees a
//! connection that identified as "Zone"; the zone sees its "world" link connect.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eq_servertalk::{Backoff, FrameReader, MESSAGE, parse_message};
use rust_world::Ev;
use rust_world::world::ConnId;
use rust_zone::Events;
use rust_zone::servertalk::LinkEvent;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

/// The name the zone knows its world link by (`Server::connect_world`).
const WORLD: &str = "world";

/// Numbers the in-memory connections of one world.
#[derive(Clone)]
pub struct LocalLinks {
    world: UnboundedSender<Ev>,
    next: Arc<AtomicU64>,
}

impl LocalLinks {
    pub fn new(world: UnboundedSender<Ev>) -> LocalLinks {
        LocalLinks {
            world,
            next: Arc::new(AtomicU64::new(rust_world::LOCAL_CONN_BASE)),
        }
    }

    /// What a hosted zone calls for its world link (`rust_zone::host::WorldLink`): starts the link task
    /// on the calling zone's runtime, so the link ends with the zone's thread.
    pub fn zone_link(&self) -> rust_zone::host::WorldLink {
        let links = self.clone();
        Arc::new(move |zone: Events| {
            tokio::spawn(run(links.clone(), zone));
        })
    }

    /// False once world's loop is gone.
    pub fn world_alive(&self) -> bool {
        !self.world.is_closed()
    }
}

/// Tells world the connection closed, however the link task ends (the zone's thread may end in a panic).
struct Closed {
    world: UnboundedSender<Ev>,
    id: ConnId,
}

impl Drop for Closed {
    fn drop(&mut self) {
        let _ = self.world.send(Ev::TcpClosed { id: self.id });
    }
}

/// The messages in `bytes` (frames as `eq_servertalk::message` builds them).
fn messages(rd: &mut FrameReader, bytes: &[u8]) -> Vec<(u16, Vec<u8>)> {
    rd.push(bytes)
        .unwrap_or_default()
        .into_iter()
        .filter(|(kind, _)| *kind == MESSAGE)
        .filter_map(|(_, p)| parse_message(&p).map(|(op, d)| (op, d.to_vec())))
        .collect()
}

/// One zone's link: connect, pass messages both ways, and connect again when world drops the
/// connection (as the TCP client does, with the same growing waits).
async fn run(links: LocalLinks, zone: Events) {
    let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let mut backoff = Backoff::new();
    loop {
        let id = links.next.fetch_add(1, Ordering::Relaxed);
        // world writes its frames for the zone to `to_zone`, the zone its frames for world to `to_world`
        let (to_zone, mut from_world) = unbounded_channel::<Vec<u8>>();
        let (to_world, mut from_zone) = unbounded_channel::<Vec<u8>>();
        let (kill, mut killed) = oneshot::channel();
        let open = Ev::TcpOpen {
            id,
            peer,
            tx: to_zone,
            kill,
        };
        if links.world.send(open).is_err() {
            // world is gone: nothing to connect to, and the host is ending the zones
            return;
        }
        let closed = Closed {
            world: links.world.clone(),
            id,
        };
        let ident = Ev::TcpIdent {
            id,
            ident: b"Zone".to_vec(),
        };
        if links.world.send(ident).is_err()
            || zone.send((WORLD, LinkEvent::Connected(to_world))).is_err()
        {
            return;
        }
        let connected_at = eq_clock::real::now();
        let (mut rd_world, mut rd_zone) = (FrameReader::default(), FrameReader::default());
        loop {
            tokio::select! {
                // world's Disconnect(): what it sent before that is still delivered
                _ = &mut killed => {
                    while let Ok(f) = from_world.try_recv() {
                        for (op, d) in messages(&mut rd_world, &f) {
                            let _ = zone.send((WORLD, LinkEvent::Message(op, d)));
                        }
                    }
                    break;
                }
                f = from_world.recv() => {
                    let Some(f) = f else { break };
                    for (op, d) in messages(&mut rd_world, &f) {
                        if zone.send((WORLD, LinkEvent::Message(op, d))).is_err() {
                            return;
                        }
                    }
                }
                f = from_zone.recv() => {
                    // the zone dropped its end: its loop is over
                    let Some(f) = f else { return };
                    for (op, data) in messages(&mut rd_zone, &f) {
                        if links.world.send(Ev::TcpMsg { id, op, data }).is_err() {
                            return;
                        }
                    }
                }
            }
        }
        drop(closed);
        if zone.send((WORLD, LinkEvent::Disconnected)).is_err() {
            return;
        }
        eq_clock::real::sleep(backoff.next(Some(connected_at.elapsed()))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_servertalk::message;
    use std::time::Duration;

    async fn next<T>(rx: &mut tokio::sync::mpsc::UnboundedReceiver<T>) -> T {
        eq_clock::real::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("an event in time")
            .expect("the channel is open")
    }

    /// world sees open, ident "Zone", the zone's messages and the close; the zone sees connected, world's
    /// messages and, when world disconnects it, what world sent last and then the disconnect and a new link
    #[tokio::test(flavor = "current_thread")]
    async fn messages_pass_both_ways_and_a_disconnect_reconnects() {
        let (wtx, mut world) = unbounded_channel();
        let (ztx, mut zone) = unbounded_channel();
        let links = LocalLinks::new(wtx);
        (links.zone_link())(ztx);

        let Ev::TcpOpen { id, tx, kill, peer } = next(&mut world).await else {
            panic!("open first")
        };
        assert!(id >= rust_world::LOCAL_CONN_BASE && peer.ip().is_loopback());
        assert!(
            matches!(next(&mut world).await, Ev::TcpIdent { id: i, ident } if i == id && ident == b"Zone")
        );
        let (name, LinkEvent::Connected(to_world)) = next(&mut zone).await else {
            panic!("connected first")
        };
        assert_eq!(name, "world");

        to_world.send(message(0x1234, b"from zone")).unwrap();
        assert!(matches!(
            next(&mut world).await,
            Ev::TcpMsg { id: i, op: 0x1234, data } if i == id && data == b"from zone"
        ));
        tx.send(message(0x0042, b"from world")).unwrap();
        assert!(matches!(
            next(&mut zone).await,
            (_, LinkEvent::Message(0x0042, d)) if d == b"from world"
        ));

        // Disconnect() right after a send: the message arrives, then the link drops and comes back
        tx.send(message(0x0043, b"last words")).unwrap();
        drop(kill);
        assert!(matches!(
            next(&mut zone).await,
            (_, LinkEvent::Message(0x0043, d)) if d == b"last words"
        ));
        assert!(matches!(
            next(&mut zone).await,
            (_, LinkEvent::Disconnected)
        ));
        assert!(matches!(next(&mut world).await, Ev::TcpClosed { id: i } if i == id));
        let Ev::TcpOpen { id: id2, .. } = next(&mut world).await else {
            panic!("a new link")
        };
        assert_eq!(id2, id + 1);
        assert!(matches!(
            next(&mut zone).await,
            (_, LinkEvent::Connected(_))
        ));
    }

    /// a zone that ends (its event receiver and its sender dropped, as when its thread panics) closes
    /// the connection on world's side
    #[tokio::test(flavor = "current_thread")]
    async fn a_zone_that_ends_closes_its_connection() {
        let (wtx, mut world) = unbounded_channel();
        let (ztx, mut zone) = unbounded_channel();
        (LocalLinks::new(wtx).zone_link())(ztx);
        let Ev::TcpOpen { id, .. } = next(&mut world).await else {
            panic!("open first")
        };
        let _ = next(&mut world).await;
        let (_, LinkEvent::Connected(to_world)) = next(&mut zone).await else {
            panic!("connected first")
        };
        drop(to_world);
        drop(zone);
        assert!(matches!(next(&mut world).await, Ev::TcpClosed { id: i } if i == id));
    }
}
