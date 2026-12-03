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
    /// the content the host's zones share; `None`: every zone reads its own, as `rust-zone` does
    pub content: Option<Arc<ContentCache>>,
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

/// How long a cached value is taken without asking the database whether its tables changed: the zones a
/// host starts together (its spares) validate once between them.
const RECHECK: std::time::Duration = std::time::Duration::from_secs(2);

struct Entry {
    value: Arc<dyn std::any::Any + Send + Sync>,
    /// `Db::table_checksums` of the tables the value was read from, taken before the read
    sums: Vec<u64>,
    checked: std::time::Instant,
}

type Cell = Arc<tokio::sync::Mutex<Option<Entry>>>;

/// The content the zones of one process share: what every zone reads from the same tables and never
/// changes afterwards (the spells, the rules, the zone table, the combat tables, the AA tables). A zone
/// process reads all of it at its start; a zone thread takes the copy another one read, when the tables
/// are still what they were. Each value is one allocation behind an `Arc`, so twenty zones hold one copy.
///
/// A value is trusted only as long as `CHECKSUM TABLE` of its tables says nothing changed, asked at every
/// use (at most once per `RECHECK`): a zone that starts after an edit to the database reads the tables
/// again, as a fresh zone process would, and the zones that already run keep what they have until they
/// are told to reload (`#reload`), as before. With no database, or a table that cannot be checksummed,
/// nothing is cached and every zone reads for itself.
pub struct ContentCache {
    cells: std::sync::Mutex<std::collections::HashMap<&'static str, Cell>>,
    recheck: std::time::Duration,
    /// the items the zones have read between them
    pub items: Arc<crate::item_data::ItemPool>,
}

/// A value that has to be read: the holder reads it and calls `put`. While it is held, the other zones
/// that want the same value wait, so the tables are read once.
pub struct Slot {
    cell: tokio::sync::OwnedMutexGuard<Option<Entry>>,
    /// the checksums taken before the read; `None`: they could not be taken, the value is not kept
    sums: Option<Vec<u64>>,
}

impl Slot {
    /// Keeps `value` for the zones that ask next and returns it shared.
    pub fn put<T: Send + Sync + 'static>(mut self, value: T) -> Arc<T> {
        let value = Arc::new(value);
        if let Some(sums) = self.sums.take() {
            *self.cell = Some(Entry {
                value: value.clone(),
                sums,
                checked: std::time::Instant::now(),
            });
        }
        value
    }
}

impl ContentCache {
    pub fn new() -> Arc<ContentCache> {
        ContentCache::with_recheck(RECHECK)
    }

    fn with_recheck(recheck: std::time::Duration) -> Arc<ContentCache> {
        Arc::new(ContentCache {
            cells: Default::default(),
            recheck,
            items: Default::default(),
        })
    }

    /// The value kept under `key` when `tables` (what it was read from) have not changed since, else the
    /// slot to fill. `key` names one type of value: a value of another type under it is read again.
    pub async fn get<T: Send + Sync + 'static>(
        &self,
        key: &'static str,
        db: &crate::db::Db,
        tables: &[&str],
    ) -> Result<Arc<T>, Slot> {
        let cell = {
            let mut cells = self.cells.lock().unwrap_or_else(|e| e.into_inner());
            cells.entry(key).or_default().clone()
        };
        let mut cell = cell.lock_owned().await;
        let held = |e: &Entry| e.value.clone().downcast::<T>().ok();
        if let Some(e) = cell.as_ref()
            && e.checked.elapsed() < self.recheck
            && let Some(v) = held(e)
        {
            return Ok(v);
        }
        let sums = db.table_checksums(tables).await;
        if let (Some(e), Some(now)) = (cell.as_mut(), sums.as_ref())
            && e.sums == *now
            && let Some(v) = held(e)
        {
            e.checked = std::time::Instant::now();
            return Ok(v);
        }
        Err(Slot { cell, sums })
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
            content: None,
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

    /// What tells a zone that its read may hold the empty default of a failed query (it is not shared
    /// then): the thread's count of failed queries moves, also for a reader that only finds no connection.
    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_query_is_counted_on_its_thread() {
        let db = crate::db::Db::none();
        let before = crate::db::query_fails();
        assert!(db.conn().await.is_err());
        let after_conn = crate::db::query_fails();
        assert!(after_conn > before);
        assert!(db.raw_ok("SELECT 1").await.is_none());
        assert!(crate::db::query_fails() > after_conn);
        // another thread (another zone) has its own count
        let other = std::thread::spawn(crate::db::query_fails).join().unwrap();
        assert_eq!(other, 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn without_a_database_nothing_is_shared() {
        let cache = ContentCache::new();
        let db = crate::db::Db::none();
        let Err(slot) = cache.get::<u32>("k", &db, &["variables"]).await else {
            panic!("nothing was read yet");
        };
        assert_eq!(*slot.put(7u32), 7);
        // the tables could not be checksummed, so the value was not kept: the next zone reads too
        assert!(cache.get::<u32>("k", &db, &["variables"]).await.is_err());
    }

    /// Against the database of EQEMU_SERVER_DIR (skips without): a value is shared while its tables are
    /// what they were and read again after an edit.
    #[tokio::test(flavor = "current_thread")]
    async fn a_value_is_shared_until_its_tables_change() {
        crate::itest::with_scratch(&[("variables", "")], |db| async move {
            let sums = db.table_checksums(&["variables"]).await;
            assert!(sums.is_some(), "CHECKSUM TABLE of an existing table");
            assert!(db.table_checksums(&["no_such_table"]).await.is_none());
            assert!(
                db.table_checksums(&["variables", "no_such_table"])
                    .await
                    .is_none()
            );

            // every use asks the database
            let cache = ContentCache::with_recheck(std::time::Duration::ZERO);
            let Err(slot) = cache.get::<u32>("k", &db, &["variables"]).await else {
                panic!("nothing was read yet");
            };
            // a second zone that asks while the first one reads waits for it and takes its value
            let (c2, d2) = (cache.clone(), db.clone());
            let second =
                tokio::spawn(async move { c2.get::<u32>("k", &d2, &["variables"]).await.ok() });
            tokio::task::yield_now().await;
            assert!(!second.is_finished());
            let first = slot.put(41u32);
            let second = second
                .await
                .unwrap()
                .expect("the value the first zone read");
            assert!(Arc::ptr_eq(&first, &second));
            // another key is another value
            assert!(
                cache
                    .get::<u32>("other", &db, &["variables"])
                    .await
                    .is_err()
            );
            // a value of another type under the key is not this one
            assert!(cache.get::<u64>("k", &db, &["variables"]).await.is_err());
            assert!(cache.get::<u32>("k", &db, &["variables"]).await.is_ok());

            // an edit to the table: the next zone reads again, and its value replaces the old one
            let mut c = db.conn().await.unwrap();
            mysql_async::prelude::Queryable::query_drop(
                &mut c,
                format!(
                    "INSERT INTO {} (varname, value) VALUES ('shared', '1')",
                    db.t("variables")
                ),
            )
            .await
            .unwrap();
            drop(c);
            assert_ne!(db.table_checksums(&["variables"]).await, sums);
            let Err(slot) = cache.get::<u32>("k", &db, &["variables"]).await else {
                panic!("the table changed");
            };
            slot.put(42u32);
            assert_eq!(
                cache
                    .get::<u32>("k", &db, &["variables"])
                    .await
                    .ok()
                    .as_deref(),
                Some(&42)
            );

            // within the recheck window the database is not asked: an edit goes unseen for that long
            let lazy = ContentCache::with_recheck(std::time::Duration::from_secs(3600));
            let Err(slot) = lazy.get::<u32>("k", &db, &["variables"]).await else {
                panic!("nothing was read yet");
            };
            slot.put(1u32);
            let mut c = db.conn().await.unwrap();
            mysql_async::prelude::Queryable::query_drop(
                &mut c,
                format!("DELETE FROM {}", db.t("variables")),
            )
            .await
            .unwrap();
            drop(c);
            assert!(lazy.get::<u32>("k", &db, &["variables"]).await.is_ok());
        })
        .await;
    }
}
