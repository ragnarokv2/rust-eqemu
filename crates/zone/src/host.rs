//! A zone as a thread of a process that hosts several (`rust-server`): what the host hands the zone
//! and what the zone reports back. Not in the C++, where every zone is a process of its own.
//!
//! The zone still is one `Server` with its own event loop, database pool and UDP port; the host only
//! replaces what a process gets from the operating system: the shutdown signal, the world connection
//! (an in-memory link when world runs in the same process) and the restart after the zone ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};

use crate::{Events, Server};

/// Opens the zone's world link in place of the TCP connection: called on the zone's runtime with the
/// sender of the zone's link events, it reports `Connected`, `Message` and `Disconnected` under the
/// name `"world"` exactly as `servertalk::run_link` does.
pub type WorldLink = Arc<dyn Fn(Events) + Send + Sync>;

/// What the host gives a hosted zone.
#[derive(Clone)]
pub struct Hosted {
    /// `true` (or the sender gone) ends the zone loop with the usual shutdown: clients saved and
    /// kicked, the write-behind queue flushed
    pub shutdown: tokio::sync::watch::Receiver<bool>,
    /// `None`: connect to world over TCP as `rust-zone` does
    pub world_link: Option<WorldLink>,
    pub status: Arc<Status>,
}

/// Where a hosted zone is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    /// loading the configuration and the content; not in the loop yet
    Starting = 0,
    /// in the loop with no zone: world can boot one here
    Sleeping = 1,
    /// a zone is loaded
    Booted = 2,
    /// the loop ended and the saves are written
    Stopped = 3,
}

impl State {
    fn from_u8(v: u8) -> State {
        match v {
            1 => State::Sleeping,
            2 => State::Booted,
            3 => State::Stopped,
            _ => State::Starting,
        }
    }
}

/// What the host reads of a zone thread without touching its `Server`: written by the zone loop on
/// every pass, read by the host from its own thread.
pub struct Status {
    state: AtomicU8,
    zone_id: AtomicU32,
    instance_id: AtomicU32,
    clients: AtomicU32,
    port: AtomicU16,
    /// loop passes so far: a count that stops moving is a loop that is stuck in a handler
    passes: AtomicU64,
    /// called when the state changes, from the zone's thread: the host wakes and looks
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Status {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Arc<Status> {
        Arc::new(Status {
            state: AtomicU8::new(State::Starting as u8),
            zone_id: AtomicU32::new(0),
            instance_id: AtomicU32::new(0),
            clients: AtomicU32::new(0),
            port: AtomicU16::new(0),
            passes: AtomicU64::new(0),
            changed: Box::new(changed),
        })
    }

    pub fn state(&self) -> State {
        State::from_u8(self.state.load(Ordering::Relaxed))
    }

    /// The loaded zone's id and instance, (0, 0) when none is.
    pub fn zone(&self) -> (u32, u32) {
        (
            self.zone_id.load(Ordering::Relaxed),
            self.instance_id.load(Ordering::Relaxed),
        )
    }

    pub fn clients(&self) -> u32 {
        self.clients.load(Ordering::Relaxed)
    }

    /// The UDP port the zone's clients connect to, 0 until world assigned one.
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn passes(&self) -> u64 {
        self.passes.load(Ordering::Relaxed)
    }

    pub fn set_state(&self, s: State) {
        if self.state.swap(s as u8, Ordering::Relaxed) != s as u8 {
            (self.changed)();
        }
    }

    /// One loop pass of `s`.
    pub(crate) fn report(&self, s: &Server) {
        let (id, inst) = s
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        self.zone_id.store(id, Ordering::Relaxed);
        self.instance_id.store(inst, Ordering::Relaxed);
        self.clients.store(s.numclients, Ordering::Relaxed);
        self.port.store(s.cfg.zone_port, Ordering::Relaxed);
        self.passes.fetch_add(1, Ordering::Relaxed);
        self.set_state(if s.is_zone_loaded() {
            State::Booted
        } else {
            State::Sleeping
        });
    }
}

/// What ends the zone loop from outside: the process's signals, or the host's word for a hosted zone.
/// Resolves with the signal number, 0 for the host.
pub(crate) fn shutdown(hosted: Option<&Hosted>) -> impl Future<Output = i32> + use<> {
    let rx = hosted.map(|h| h.shutdown.clone());
    async move {
        let Some(mut rx) = rx else {
            return eq_servertalk::shutdown_signal().await;
        };
        loop {
            if *rx.borrow() || rx.changed().await.is_err() {
                return 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn a_state_change_wakes_the_host_once() {
        let n = Arc::new(AtomicU32::new(0));
        let m = n.clone();
        let st = Status::new(move || {
            m.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(st.state(), State::Starting);
        st.set_state(State::Sleeping);
        st.set_state(State::Sleeping);
        assert_eq!(
            (st.state(), n.load(Ordering::Relaxed)),
            (State::Sleeping, 1)
        );
        st.set_state(State::Booted);
        assert_eq!((st.state(), n.load(Ordering::Relaxed)), (State::Booted, 2));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_host_ends_a_hosted_zone_by_word_or_by_going_away() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let h = Hosted {
            shutdown: rx,
            world_link: None,
            status: Status::new(|| {}),
        };
        let f = shutdown(Some(&h));
        tokio::pin!(f);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), &mut f)
                .await
                .is_err()
        );
        tx.send(true).unwrap();
        assert_eq!(f.await, 0);
        // a host that is gone is a shutdown too
        let (tx, rx) = tokio::sync::watch::channel(false);
        let h = Hosted { shutdown: rx, ..h };
        drop(tx);
        assert_eq!(shutdown(Some(&h)).await, 0);
    }
}
