//! Write-behind for the zone's database saves (nothing in the C++ corresponds to it).
//!
//! The zone loop is one task: a handler that awaits a MySQL write (each commit is an fsync) delays
//! every client. Saves whose result nobody reads back are queued here and run on background
//! tasks instead. Jobs of one character always run in submit order (the character picks the
//! shard), so the database sees the saves in the order the C++ would have made them.
//!
//! Anything that reads what a save wrote (the zone-in load, the hand over to another zone) calls
//! `flush(character_id)` first; that waits only for that character's jobs.
//!
//! In tests (`sync`) a job runs inline in `submit`, so a test sees the rows as soon as the
//! handler returns.
//!
//! The zones of one process (`rust-server`) share one queue (`DbWriter::shared`): its jobs run on the
//! host's runtime and pool, not on the zone's. A zone that crashes takes none of its queued saves with
//! it, and the saves of a character run in submit order across zones, so the zone a character arrives
//! in waits for the saves of the zone it left (`flush`).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use tokio::sync::{Notify, mpsc};

use crate::api_service::{LogEvents, with_zone_log_events, zone_log_events};
use crate::db::Db;

type Job = Box<dyn Fn(Db) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A queued job: the character, the save, the submitting zone's latency histogram and websocket log
/// channel (a shared queue serves several zones), and when it was queued (`None` in a shared queue).
type Queued = (
    u32,
    Job,
    Option<Arc<eq_metrics::Histogram>>,
    Option<LogEvents>,
    Option<i64>,
);
type Shard = mpsc::UnboundedSender<Queued>;

const SHARDS: usize = 16;

#[derive(Default)]
struct Pending {
    /// character id -> (jobs submitted, jobs finished)
    counts: Mutex<HashMap<u32, (u64, u64)>>,
    /// character id -> flushes asked for (tests check that a write waited for the queue)
    flushes: Mutex<HashMap<u32, u64>>,
    done: Notify,
    /// set when the process goes down (`close`): no flush waits past it
    deadline: Mutex<Option<tokio::time::Instant>>,
}

/// How long a process that is going down waits for its queued saves. With the other steps of a shutdown
/// it stays under the 90 s after which a service manager kills (and then nothing says what was lost).
pub const SHUTDOWN_FLUSH: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 1 } else { 40 });

/// Queue keys from here up are not characters (groups, merchants, respawn times).
const FIRST_OTHER_KEY: u32 = 0x2000_0000;

#[derive(Clone)]
pub struct DbWriter {
    db: Db,
    sync: bool,
    shards: Arc<Mutex<Vec<Shard>>>,
    pending: Arc<Pending>,
    /// characters whose saves are dropped (`lock_character`)
    locked: Arc<Mutex<std::collections::HashSet<u32>>>,
    /// time of each job this handle submits (metrics; None = off)
    latency: Option<Arc<eq_metrics::Histogram>>,
    /// where the jobs run; `None`: on the runtime of the first `submit`
    runtime: Option<tokio::runtime::Handle>,
}

impl DbWriter {
    pub fn new(db: Db) -> DbWriter {
        DbWriter {
            db,
            sync: false,
            shards: Arc::default(),
            pending: Arc::default(),
            locked: Arc::default(),
            latency: None,
            runtime: None,
        }
    }

    /// A queue for the zones of one process: every zone gets a clone. The jobs run on `runtime` with
    /// `db`, which must be a pool of that runtime's own (a connection made on one runtime hangs when
    /// another one drives it), so they go on when the zone that queued them is gone.
    pub fn shared(db: Db, runtime: tokio::runtime::Handle) -> DbWriter {
        DbWriter {
            runtime: Some(runtime),
            ..DbWriter::new(db)
        }
    }

    /// Whether other zones queue here too: a character's saves may then come from the zone it left.
    pub fn is_shared(&self) -> bool {
        self.runtime.is_some()
    }

    /// Time every job this handle submits into `h`.
    pub fn set_latency(&mut self, h: Arc<eq_metrics::Histogram>) {
        self.latency = Some(h);
    }

    /// Jobs run inside `submit` (tests).
    pub fn set_sync(&mut self, sync: bool) {
        self.sync = sync;
    }

    pub fn is_sync(&self) -> bool {
        self.sync
    }

    /// Drop every later save of `character_id` until `unlock_character` (a fork that rewrote the
    /// character's rows keeps the old in-memory character from writing them back). Jobs already
    /// queued still run: `flush` first.
    pub fn lock_character(&self, character_id: u32) {
        self.locked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(character_id);
    }

    pub fn unlock_character(&self, character_id: u32) {
        self.locked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&character_id);
    }

    /// Queue `job` behind the earlier jobs of `character_id`.
    pub async fn submit<F, Fut>(&self, character_id: u32, job: F)
    where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.queue(character_id, job, true).await
    }

    /// `submit` for a write that is right however late it runs (a delete by id): it is made also when
    /// the character has entered a zone since.
    pub async fn submit_always<F, Fut>(&self, character_id: u32, job: F)
    where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.queue(character_id, job, false).await
    }

    /// `guard`: the job is a character's state, which a zone entered since makes out of date (`LATE_SECS`).
    async fn queue<F, Fut>(&self, character_id: u32, job: F, guard: bool)
    where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if self
            .locked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&character_id)
        {
            return;
        }
        if self.sync {
            job(self.db.clone()).await;
            // counted as submitted and finished, so a test can see that a save was made
            let mut c = self
                .pending
                .counts
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let e = c.entry(character_id).or_default();
            (e.0, e.1) = (e.0 + 1, e.1 + 1);
            return;
        }
        {
            let mut c = self
                .pending
                .counts
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            c.entry(character_id).or_default().0 += 1;
        }
        let job: Job = Box::new(move |db| Box::pin(job(db)));
        let mut shards = self.shards.lock().unwrap_or_else(|e| e.into_inner());
        if shards.is_empty() {
            for _ in 0..SHARDS {
                let (tx, mut rx) = mpsc::unbounded_channel::<Queued>();
                let (db, pending) = (self.db.clone(), self.pending.clone());
                let shard = async move {
                    while let Some((cid, job, latency, events, queued_at)) = rx.recv().await {
                        // a panicking job must not end the shard: its character's later jobs and
                        // every flush() would wait forever
                        let (job, db2) = (std::sync::Arc::new(job), db.clone());
                        let t0 = latency.is_some().then(std::time::Instant::now);
                        let run = tokio::spawn(with_zone_log_events(events.clone(), async move {
                            run_with_retry(&db2, cid, &job, queued_at).await
                        }));
                        if let Err(e) = run.await {
                            with_zone_log_events(events, async {
                                crate::log!(
                                    Error,
                                    "write-behind job of character {cid} failed: {e}"
                                );
                            })
                            .await;
                        }
                        if let (Some(t0), Some(h)) = (t0, &latency) {
                            h.observe(t0.elapsed());
                        }
                        {
                            let mut c = pending.counts.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(e) = c.get_mut(&cid) {
                                e.1 += 1;
                            }
                        }
                        pending.done.notify_waiters();
                    }
                };
                match &self.runtime {
                    Some(rt) => drop(rt.spawn(shard)),
                    None => drop(tokio::spawn(shard)),
                }
                shards.push(tx);
            }
        }
        let shard = character_id as usize % SHARDS;
        let queued_at = (guard && !self.is_shared()).then(eq_db_repos::now);
        let _ = shards[shard].send((
            character_id,
            job,
            self.latency.clone(),
            zone_log_events(),
            queued_at,
        ));
    }

    /// Wait until every job submitted so far for `character_id` has finished.
    pub async fn flush(&self, character_id: u32) {
        self.flush_at(character_id, "other").await;
    }

    /// `flush`, with the place named in the slow-wait log.
    pub async fn flush_at(&self, character_id: u32, site: &'static str) {
        *self
            .pending
            .flushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(character_id)
            .or_default() += 1;
        // wait for the jobs submitted so far; later ones do not count (so a busy queue cannot
        // keep a flush waiting)
        let target = self
            .pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&character_id)
            .map(|c| (character_id, c.0));
        self.wait_for(target.into_iter().collect(), site).await;
    }

    /// The process is going down: no flush, one already waiting included, waits longer than `wait` from
    /// now. The earlier end of two calls holds.
    pub fn close(&self, wait: std::time::Duration) {
        let end = tokio::time::Instant::now() + wait;
        {
            let mut d = self
                .pending
                .deadline
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if d.is_none_or(|d| end < d) {
                *d = Some(end);
            }
        }
        self.pending.done.notify_waiters();
    }

    /// Whose saves are not written yet, for the log of a shutdown that gives them up. `None`: all are.
    pub fn unwritten(&self) -> Option<String> {
        let mut ids: Vec<u32> = self
            .pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, (submitted, done))| submitted > done)
            .map(|(k, _)| *k)
            .collect();
        if ids.is_empty() {
            return None;
        }
        ids.sort_unstable();
        let others = ids.split_off(ids.partition_point(|&k| k < FIRST_OTHER_KEY));
        Some(format!(
            "of characters {ids:?} and [{}] other queue(s) (groups, merchants, respawns)",
            others.len()
        ))
    }

    /// Wait for everything submitted so far (shutdown, reads of other characters' rows).
    pub async fn flush_all(&self) {
        let targets: Vec<(u32, u64)> = self
            .pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, c)| (*k, c.0))
            .collect();
        self.wait_for(targets, "flush_all").await;
    }

    async fn wait_for(&self, targets: Vec<(u32, u64)>, site: &'static str) {
        let t0 = std::time::Instant::now();
        self.wait_for_inner(&targets).await;
        let ms = t0.elapsed().as_millis();
        if ms >= 100 {
            crate::log!(
                Warning,
                "write queue flush [{site}] waited {ms} ms for {} character(s), {} job(s) queued",
                targets.len(),
                self.queued()
            );
        }
    }

    async fn wait_for_inner(&self, targets: &[(u32, u64)]) {
        loop {
            let notified = self.pending.done.notified();
            tokio::pin!(notified);
            // enable before the check so a finish in between is not missed
            notified.as_mut().enable();
            let busy = {
                let c = self
                    .pending
                    .counts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                targets
                    .iter()
                    .any(|(k, t)| c.get(k).is_some_and(|c| c.1 < *t))
            };
            if !busy {
                return;
            }
            // read after `enable`: a `close` from here on wakes this wait
            let deadline = *self
                .pending
                .deadline
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match deadline {
                Some(end) => {
                    if tokio::time::timeout_at(end, notified).await.is_err() {
                        return;
                    }
                }
                None => notified.await,
            }
        }
    }

    /// The flushes asked for `character_id` so far.
    pub fn flushes(&self, character_id: u32) -> u64 {
        self.pending
            .flushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&character_id)
            .copied()
            .unwrap_or(0)
    }

    /// The jobs submitted so far for `character_id` (tests check that a save was made).
    pub fn submitted(&self, character_id: u32) -> u64 {
        self.pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&character_id)
            .map_or(0, |c| c.0)
    }

    /// Jobs not finished yet, over all characters (the soak report shows it).
    pub fn queued(&self) -> u64 {
        self.pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|(s, d)| s - d)
            .sum()
    }
}

/// Attempts of one queued job, and the wait before the next one (doubling, up to `BACKOFF_MAX_MS`).
const TRIES: u32 = 5;
const BACKOFF_MS: u64 = 200;
const BACKOFF_MAX_MS: u64 = 5000;
/// A job of a zone process this many seconds late (an outage, a queue far behind) first asks whether its
/// character has entered a zone since it was queued: in another zone process by then, its rows are newer.
/// (The zones of one process share the queue, which keeps a character's saves in order.)
const LATE_SECS: i64 = 5;

/// Runs a job; when a query of it failed (db::ok counts them) the job runs again after a wait, also
/// when only the reply to a COMMIT was lost. So every job must be safe to run twice: replace,
/// delete + insert, set, or an id for a relative change (the shared platinum's). While the database
/// cannot be reached
/// the job waits for it, however long; a job that still fails `TRIES` times with the database there
/// is logged at error level with the character id, and its data is then lost.
async fn run_with_retry(db: &Db, cid: u32, job: &Job, queued_at: Option<i64>) {
    let t0 = std::time::Instant::now();
    run_with_retry_inner(db, cid, job, queued_at).await;
    let ms = t0.elapsed().as_millis();
    if ms >= 300 {
        crate::log!(Warning, "queued save for character [{cid}] took {ms} ms");
    }
}

async fn run_with_retry_inner(db: &Db, cid: u32, job: &Job, queued_at: Option<i64>) {
    let (mut attempt, mut wait) = (0, BACKOFF_MS);
    loop {
        let since =
            queued_at.filter(|&q| cid < FIRST_OTHER_KEY && eq_db_repos::now() > q + LATE_SECS);
        let mut moved = false;
        let fails = crate::db::WRITE_FAILS
            .scope(std::cell::Cell::new(0), async {
                match since {
                    None => job(db.clone()).await,
                    Some(since) => match entered_since(db, cid, since).await {
                        Ok(false) => crate::db::LATE_SINCE.scope(since, job(db.clone())).await,
                        Ok(true) => moved = true,
                        // no such table: nothing to ask (a test's scratch tables)
                        Err(e) if crate::db::is_missing_table(&e) => job(db.clone()).await,
                        Err(e) => crate::db::ok::<()>(Err(e), "a late save's last login"),
                    },
                }
                crate::db::WRITE_FAILS.with(|c| c.get())
            })
            .await;
        if moved {
            crate::log!(
                Error,
                "queued save for character [{cid}] is dropped: it waited, and the character has entered a zone since"
            );
            return;
        }
        if fails == 0 {
            return;
        }
        // an outage does not use up the tries: the save waits, and so does whoever flushes it
        if db.unreachable().await {
            crate::log!(
                Error,
                "queued save for character [{cid}] waits for the database, again in {wait} ms"
            );
        } else {
            attempt += 1;
            if attempt == TRIES {
                crate::log!(
                    Error,
                    "queued save for character [{cid}] failed {TRIES} times and is lost ({fails} failed queries in the last try)"
                );
                return;
            }
            crate::log!(
                Error,
                "queued save for character [{cid}] failed ({fails} queries), try {attempt} of {TRIES}, again in {wait} ms"
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        wait = (wait * 2).min(BACKOFF_MAX_MS);
    }
}

async fn entered_since(db: &Db, cid: u32, since: i64) -> crate::db::R<bool> {
    let mut c = db.conn().await?;
    db.entered_a_zone_since(&mut c, cid, since, false).await
}

/// SaveCharacterCurrency, queued (the profile is copied).
pub async fn save_currency(w: &DbWriter, cid: u32, pp: &crate::structs::emu::PlayerProfile_Struct) {
    let pp = std::sync::Arc::new(*pp);
    w.submit(cid, move |db| {
        let mut pp = Box::new(*pp);
        async move {
            db.save_character_currency(cid, &mut pp).await;
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn each_job_is_timed_when_a_latency_histogram_is_set() {
        let h = Arc::new(eq_metrics::Histogram::default());
        let mut w = DbWriter::new(Db::none());
        w.set_latency(h.clone());
        for _ in 0..3 {
            w.submit(9, |_| async {}).await;
        }
        w.flush(9).await;
        assert_eq!(h.count(), 3);
    }

    /// A save made while the database is away is not given up after `TRIES`: it waits until the
    /// database is there again.
    #[tokio::test]
    async fn a_save_outlasts_more_than_its_tries_of_an_unreachable_database() {
        let db = Db::connect(&crate::config::DbCfg {
            host: "127.0.0.1".into(),
            port: 1,
            user: "nobody".into(),
            name: "none".into(),
            ..Default::default()
        });
        // a shared queue: its jobs ask nothing about a character before a late run
        let w = DbWriter::shared(db, tokio::runtime::Handle::current());
        let (runs, saved) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (r, s) = (runs.clone(), saved.clone());
        // fails for two runs more than a job is given, then the database is back
        w.submit(3, move |_| {
            let (r, s) = (r.clone(), s.clone());
            async move {
                if r.fetch_add(1, Ordering::SeqCst) < TRIES + 1 {
                    crate::db::note_fail();
                } else {
                    s.fetch_add(1, Ordering::SeqCst);
                }
            }
        })
        .await;
        w.flush(3).await;
        assert_eq!(saved.load(Ordering::SeqCst), 1);
        assert_eq!(runs.load(Ordering::SeqCst), TRIES + 2);
    }

    fn nowhere() -> Db {
        Db::connect(&crate::config::DbCfg {
            host: "127.0.0.1".into(),
            port: 1,
            user: "nobody".into(),
            name: "none".into(),
            ..Default::default()
        })
    }

    async fn failing(_: Db) {
        crate::db::note_fail()
    }

    /// A process going down: a flush that waits for the database ends with the limit, and what is not
    /// written is named.
    #[tokio::test]
    async fn a_closed_queue_ends_the_waits_and_names_what_is_not_written() {
        let w = DbWriter::new(nowhere());
        assert_eq!(w.unwritten(), None);
        w.submit(9, failing).await;
        w.submit(7, failing).await;
        w.submit(0x4000_0000, failing).await;
        // waiting before the limit is set, as a handler may be when the signal comes
        let (flushing, closing) = (w.clone(), w.clone());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            closing.close(std::time::Duration::from_millis(100));
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), flushing.flush(7))
            .await
            .expect("the flush ends");
        assert_eq!(
            w.unwritten().unwrap(),
            "of characters [7, 9] and [1] other queue(s) (groups, merchants, respawns)"
        );
    }

    /// A zone told to stop while the database is away ends within the limit, its save unwritten.
    #[tokio::test]
    async fn a_zone_told_to_stop_during_an_outage_ends() {
        let (mut s, rx) = crate::itest::server(1, nowhere(), vec![]);
        s.writer.set_sync(false);
        s.writer.submit(7, failing).await;
        let (stop, stopped) = tokio::sync::watch::channel(false);
        s.hosted = Some(crate::host::Hosted {
            shutdown: stopped,
            world_link: None,
            status: crate::host::Status::new(|| {}),
            content: None,
            saves: None,
            handoffs: None,
        });
        let zone = tokio::spawn(crate::serve(s, rx, ".".into(), 0));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        stop.send(true).unwrap();
        let code = tokio::time::timeout(std::time::Duration::from_secs(10), zone).await;
        assert_eq!(code.expect("the zone ends").unwrap(), 0);
    }

    /// A save of a zone process that waited does not land over a character that has entered a zone
    /// since (another process's rows are newer by then); one that did not is written.
    #[tokio::test]
    async fn a_late_save_is_dropped_when_the_character_has_entered_a_zone_since() {
        crate::itest::with_scratch(&[("character_data", "")], |db| async move {
            let now = eq_db_repos::now();
            let t = db.t("character_data");
            // 7 entered a zone 10 s ago, 8 not for two minutes
            db.raw(&format!(
                "INSERT INTO {t} (id, account_id, name, last_login) VALUES (7, 1, 'a', {}), (8, 2, 'b', {})",
                now - 10,
                now - 120
            ))
            .await;
            let ran = Arc::new(AtomicU32::new(0));
            let r = ran.clone();
            let job: Job = Box::new(move |_| {
                let r = r.clone();
                Box::pin(async move {
                    r.fetch_add(1, Ordering::SeqCst);
                })
            });
            run_with_retry(&db, 7, &job, Some(now - 60)).await;
            assert_eq!(ran.load(Ordering::SeqCst), 0, "queued before the entry: dropped");
            run_with_retry(&db, 8, &job, Some(now - 60)).await;
            assert_eq!(ran.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    /// Behind a job that holds the queue for longer than `LATE_SECS`: a character's state is dropped when
    /// the character has entered a zone since, a delete by id is made all the same.
    #[tokio::test]
    async fn a_late_delete_by_id_is_made_wherever_the_character_is() {
        crate::itest::with_scratch(&[("character_data", "")], |db| async move {
            let t = db.t("character_data");
            db.raw(&format!(
                "INSERT INTO {t} (id, account_id, name, last_login) VALUES (7, 1, 'a', {})",
                eq_db_repos::now() + 60
            ))
            .await;
            let w = DbWriter::new(db.clone());
            let (state, delete) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
            w.submit(7, |_| {
                tokio::time::sleep(std::time::Duration::from_secs(LATE_SECS as u64 + 2))
            })
            .await;
            let job = |n: Arc<AtomicU32>| {
                move |_| {
                    let n = n.clone();
                    async move {
                        n.fetch_add(1, Ordering::SeqCst);
                    }
                }
            };
            w.submit(7, job(state.clone())).await;
            w.submit_always(7, job(delete.clone())).await;
            w.flush(7).await;
            assert_eq!(state.load(Ordering::SeqCst), 0);
            assert_eq!(delete.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn a_locked_character_drops_its_saves_until_unlocked() {
        let w = DbWriter::new(Db::none());
        let n = Arc::new(AtomicU32::new(0));
        let job = |n: Arc<AtomicU32>| {
            move |_| {
                let n = n.clone();
                async move {
                    n.fetch_add(1, Ordering::SeqCst);
                }
            }
        };
        w.lock_character(5);
        w.submit(5, job(n.clone())).await;
        w.submit(6, job(n.clone())).await;
        w.flush(5).await;
        w.flush(6).await;
        assert_eq!(n.load(Ordering::SeqCst), 1);
        w.unlock_character(5);
        w.submit(5, job(n.clone())).await;
        w.flush(5).await;
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn jobs_of_one_character_run_in_order_and_flush_waits() {
        let w = DbWriter::new(Db::none());
        let log = Arc::new(Mutex::new(vec![]));
        for i in 0..20u32 {
            let l = log.clone();
            w.submit(7, move |_| {
                let l = l.clone();
                async move {
                    if i % 3 == 0 {
                        tokio::task::yield_now().await;
                    }
                    l.lock().unwrap().push(i);
                }
            })
            .await;
        }
        w.flush(7).await;
        assert_eq!(*log.lock().unwrap(), (0..20).collect::<Vec<_>>());
        assert_eq!(w.queued(), 0);
        // nothing pending for another character: flush returns at once
        w.flush(8).await;
    }

    /// What the one shared queue costs the zone threads that submit to it (`rust-server`): time per `submit`
    /// with 1 zone thread against 3, each with characters of its own. The jobs run on a thread of their own,
    /// as the host's save queue does.
    /// `cargo test -p rust-zone --release --lib -- --ignored --nocapture shared_queue_submit_cost`
    #[test]
    #[ignore = "manual benchmark"]
    fn shared_queue_submit_cost() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (tx, stop) = tokio::sync::oneshot::channel::<()>();
        let handle = rt.handle().clone();
        let host = std::thread::spawn(move || {
            rt.block_on(async {
                let _ = stop.await;
            })
        });
        let w = DbWriter::shared(Db::none(), handle);
        const JOBS: u32 = 20_000;
        let run = |zones: u32| {
            let t0 = std::time::Instant::now();
            let hs: Vec<_> = (0..zones)
                .map(|z| {
                    let w = w.clone();
                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .unwrap();
                        rt.block_on(async {
                            for n in 0..JOBS {
                                w.submit(z * 1000 + n % 50, |_| async {}).await;
                            }
                        });
                    })
                })
                .collect();
            for h in hs {
                h.join().unwrap();
            }
            t0.elapsed().as_secs_f64() * 1e6 / f64::from(JOBS)
        };
        let (one, many) = (run(1), run(3));
        eprintln!(
            "per submit, 1 zone: {one:.2} us; 3 zones at once: {many:.2} us (each zone's own)"
        );
        let _ = tx.send(());
        let _ = host.join();
    }

    #[tokio::test]
    async fn a_panicking_job_does_not_stop_the_shard_or_hang_flush() {
        let w = DbWriter::new(Db::none());
        let ran = Arc::new(AtomicU32::new(0));
        // characters 3 and 7 share a shard (id % 4)
        w.submit(3, |_| async { panic!("bad row") }).await;
        let r = ran.clone();
        w.submit(7, move |_| {
            let r = r.clone();
            async move {
                r.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;
        tokio::time::timeout(std::time::Duration::from_secs(5), w.flush(3))
            .await
            .expect("flush of the panicking character returns");
        tokio::time::timeout(std::time::Duration::from_secs(5), w.flush_all())
            .await
            .expect("flush_all returns");
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert_eq!(w.queued(), 0);
    }

    #[tokio::test]
    async fn a_failing_job_is_retried_with_backoff_then_succeeds() {
        let w = DbWriter::new(Db::none());
        let tries = Arc::new(AtomicU32::new(0));
        let t = tries.clone();
        w.submit(3, move |_| {
            let t = t.clone();
            async move {
                // the first two tries fail a query (counted like db::ok does)
                if t.fetch_add(1, Ordering::SeqCst) < 2 {
                    crate::db::note_fail();
                }
            }
        })
        .await;
        w.flush(3).await;
        assert_eq!(tries.load(Ordering::SeqCst), 3);
    }

    /// The same for a queued statement (`Db::raw`): one on a table the database does not have is run once,
    /// and the character's next zone entry does not wait 3 s behind it.
    #[tokio::test]
    async fn a_queued_statement_on_a_missing_table_is_run_once() {
        crate::itest::with_scratch(&[], |db| async move {
            let w = DbWriter::new(db.clone());
            let tries = Arc::new(AtomicU32::new(0));
            let t = tries.clone();
            let sql = format!("REPLACE INTO {} VALUES (1)", db.t("no_such_table_here"));
            w.submit(3, move |db| {
                let (t, sql) = (t.clone(), sql.clone());
                async move {
                    t.fetch_add(1, Ordering::SeqCst);
                    db.raw(&sql).await;
                }
            })
            .await;
            w.flush(3).await;
            assert_eq!(tries.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    /// A query on a table that does not exist fails at every try: the job is not run again (five tries
    /// take 3 s, in which the character's other saves wait behind it).
    #[tokio::test]
    async fn a_job_whose_table_is_missing_is_not_run_again() {
        let w = DbWriter::new(Db::none());
        let tries = Arc::new(AtomicU32::new(0));
        let t = tries.clone();
        w.submit(3, move |_| {
            let t = t.clone();
            async move {
                t.fetch_add(1, Ordering::SeqCst);
                crate::db::note_err(&mysql_async::Error::Server(mysql_async::ServerError {
                    code: 1146,
                    message: "Table 'peq.character_stats_record' doesn't exist".into(),
                    state: "42S02".into(),
                }));
            }
        })
        .await;
        w.flush(3).await;
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }

    /// The queue of a process with several zones: the jobs run on the host's runtime, so the saves a
    /// zone queued are written after its own runtime is gone (the zone crashed), and another zone waits
    /// for them with `flush` (the character arrives there).
    #[test]
    fn a_shared_queue_outlives_the_zone_that_filled_it() {
        let host = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let shared = DbWriter::shared(Db::none(), host.handle().clone());
        assert!(shared.is_shared() && !DbWriter::new(Db::none()).is_shared());
        let log = Arc::new(Mutex::new(vec![]));
        let (go, gate) = tokio::sync::watch::channel(false);

        // zone A queues three saves of character 7 that cannot finish yet, and dies
        let (w, l) = (shared.clone(), log.clone());
        std::thread::spawn(move || {
            let zone = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            zone.block_on(async {
                for i in 0..3u32 {
                    let (l, gate) = (l.clone(), gate.clone());
                    w.submit(7, move |_| {
                        let (l, mut gate) = (l.clone(), gate.clone());
                        async move {
                            while !*gate.borrow_and_update() {
                                gate.changed().await.unwrap();
                            }
                            l.lock().unwrap().push(i);
                        }
                    })
                    .await;
                }
            });
            // the zone's runtime is dropped here with everything it ran
        })
        .join()
        .unwrap();
        assert_eq!(shared.queued(), 3);

        // zone B: the character arrives; its saves from zone A are waited for, then B's own follow
        let zone_b = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        zone_b.block_on(async {
            let w = shared.clone();
            let waited = tokio::time::timeout(std::time::Duration::from_millis(50), w.flush(7));
            assert!(
                waited.await.is_err(),
                "the saves of zone A are not written yet"
            );
            go.send(true).unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), w.flush(7))
                .await
                .expect("the saves of zone A are written");
            assert_eq!(*log.lock().unwrap(), vec![0, 1, 2]);
            let l = log.clone();
            w.submit(7, move |_| {
                let l = l.clone();
                async move { l.lock().unwrap().push(3) }
            })
            .await;
            w.flush_all().await;
            assert_eq!(*log.lock().unwrap(), vec![0, 1, 2, 3]);
            assert_eq!(w.queued(), 0);
        });
    }

    /// Each zone times the jobs it queued itself, also on a shared queue.
    #[tokio::test]
    async fn a_shared_queue_times_each_zones_own_jobs() {
        let mut a = DbWriter::shared(Db::none(), tokio::runtime::Handle::current());
        let mut b = a.clone();
        let (ha, hb) = (
            Arc::new(eq_metrics::Histogram::default()),
            Arc::new(eq_metrics::Histogram::default()),
        );
        a.set_latency(ha.clone());
        a.submit(1, |_| async {}).await;
        b.set_latency(hb.clone());
        b.submit(1, |_| async {}).await;
        b.submit(2, |_| async {}).await;
        a.flush_all().await;
        assert_eq!((ha.count(), hb.count()), (1, 2));
    }

    #[tokio::test]
    async fn sync_mode_runs_inline() {
        let mut w = DbWriter::new(Db::none());
        w.set_sync(true);
        let n = Arc::new(AtomicU32::new(0));
        let n2 = n.clone();
        w.submit(1, move |_| {
            let n2 = n2.clone();
            async move {
                n2.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;
        assert_eq!(n.load(Ordering::SeqCst), 1);
        // counted, so a test can see a save was made; nothing is left to flush
        assert_eq!((w.submitted(1), w.submitted(2), w.queued()), (1, 0, 0));
        w.flush(1).await;
    }

    /// The jobs of the shared queue run on its thread: their lines go to the websocket subscribers of the
    /// zone that queued them, a failed save's and a panicked job's alike.
    #[tokio::test]
    async fn a_shared_jobs_lines_reach_the_zone_that_queued_it() {
        let saves = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let w = DbWriter::shared(Db::none(), saves.handle().clone());
        let (s, _rx) = crate::itest::server(0, Db::none(), vec![]);
        s.follow_log();
        let mut lines = s.subscribe_log();
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        w.submit(9_100_007, move |_| {
            let failed = failed.clone();
            async move {
                if !failed.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    crate::db::note_fail();
                }
            }
        })
        .await;
        w.submit(9_100_008, |_| async { panic!("the test's job broke") })
            .await;
        w.flush_all().await;
        let heard: Vec<String> = std::iter::from_fn(|| lines.try_recv().ok())
            .map(|(_, frame)| frame)
            .collect();
        for want in [
            "queued save for character [9100007] failed",
            "write-behind job of character 9100008 failed",
        ] {
            assert!(heard.iter().any(|l| l.contains(want)), "{want}: {heard:?}");
        }
        saves.shutdown_background();
    }

    /// Two zones' jobs are in flight on the save thread at once (two shards), their backoffs overlapping:
    /// each zone hears its own job's lines only, before and after the wait.
    #[tokio::test]
    async fn two_zones_jobs_in_flight_keep_their_lines_apart() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let saves = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let w = DbWriter::shared(Db::none(), saves.handle().clone());
        let both = Arc::new(tokio::sync::Barrier::new(2));
        let mut zones = vec![];
        for (cid, other) in [(9_100_001u32, 9_100_002u32), (9_100_002, 9_100_001)] {
            let (s, _rx) = crate::itest::server(0, Db::none(), vec![]);
            s.follow_log();
            zones.push((cid, other, s.subscribe_log()));
            let (both, failed) = (both.clone(), Arc::new(AtomicBool::new(false)));
            w.submit(cid, move |_| {
                let (both, failed) = (both.clone(), failed.clone());
                async move {
                    if !failed.swap(true, Relaxed) {
                        // neither goes on before both jobs run
                        both.wait().await;
                        crate::db::note_fail();
                    } else {
                        crate::log!(Error, "second try of [{cid}]");
                    }
                }
            })
            .await;
        }
        w.flush_all().await;
        for (cid, other, mut lines) in zones {
            let heard: Vec<String> = std::iter::from_fn(|| lines.try_recv().ok())
                .map(|(_, frame)| frame)
                .collect();
            for want in [
                format!("queued save for character [{cid}] failed"),
                format!("second try of [{cid}]"),
            ] {
                assert!(heard.iter().any(|l| l.contains(&want)), "{want}: {heard:?}");
            }
            assert!(
                !heard.iter().any(|l| l.contains(&format!("[{other}]"))),
                "{cid} heard the other zone: {heard:?}"
            );
        }
        saves.shutdown_background();
    }
}
