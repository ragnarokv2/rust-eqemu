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

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use tokio::sync::{Notify, mpsc};

use crate::db::Db;

type Job = Box<dyn Fn(Db) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

type Shard = mpsc::UnboundedSender<(u32, Job)>;

const SHARDS: usize = 16;

#[derive(Default)]
struct Pending {
    /// character id -> (jobs submitted, jobs finished)
    counts: Mutex<HashMap<u32, (u64, u64)>>,
    done: Notify,
}

#[derive(Clone)]
pub struct DbWriter {
    db: Db,
    sync: bool,
    shards: Arc<Mutex<Vec<Shard>>>,
    pending: Arc<Pending>,
    /// characters whose saves are dropped (`lock_character`)
    locked: Arc<Mutex<std::collections::HashSet<u32>>>,
    /// time of each job (metrics; None = off)
    latency: Option<Arc<eq_metrics::Histogram>>,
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
        }
    }

    /// Time every job into `h`. Call before the first `submit` (the shard tasks copy it).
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
                let (tx, mut rx) = mpsc::unbounded_channel::<(u32, Job)>();
                let (db, pending, latency) =
                    (self.db.clone(), self.pending.clone(), self.latency.clone());
                tokio::spawn(async move {
                    while let Some((cid, job)) = rx.recv().await {
                        // a panicking job must not end the shard: its character's later jobs and
                        // every flush() would wait forever
                        let (job, db2) = (std::sync::Arc::new(job), db.clone());
                        let t0 = latency.is_some().then(std::time::Instant::now);
                        if let Err(e) =
                            tokio::spawn(async move { run_with_retry(&db2, cid, &job).await }).await
                        {
                            crate::log!(Error, "write-behind job of character {cid} failed: {e}");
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
                });
                shards.push(tx);
            }
        }
        let shard = character_id as usize % SHARDS;
        let _ = shards[shard].send((character_id, job));
    }

    /// Wait until every job submitted so far for `character_id` has finished.
    pub async fn flush(&self, character_id: u32) {
        self.flush_at(character_id, "other").await;
    }

    /// `flush`, with the place named in the slow-wait log.
    pub async fn flush_at(&self, character_id: u32, site: &'static str) {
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
            notified.await;
        }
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

/// Attempts of one queued job, and the wait before the next one (doubling).
const TRIES: u32 = 5;
const BACKOFF_MS: u64 = 200;

/// Runs a job; when a query of it failed (db::ok counts them) the job runs again after a wait.
/// The saves are idempotent (replace, delete + insert, set). A job that still fails is logged
/// at error level with the character id; its data is then lost.
async fn run_with_retry(db: &Db, cid: u32, job: &Job) {
    let t0 = std::time::Instant::now();
    run_with_retry_inner(db, cid, job).await;
    let ms = t0.elapsed().as_millis();
    if ms >= 300 {
        crate::log!(Warning, "queued save for character [{cid}] took {ms} ms");
    }
}

async fn run_with_retry_inner(db: &Db, cid: u32, job: &Job) {
    for attempt in 1..=TRIES {
        let fails = crate::db::WRITE_FAILS
            .scope(std::cell::Cell::new(0), async {
                job(db.clone()).await;
                crate::db::WRITE_FAILS.with(|c| c.get())
            })
            .await;
        if fails == 0 {
            return;
        }
        if attempt == TRIES {
            crate::log!(
                Error,
                "queued save for character [{cid}] failed {TRIES} times and is lost ({fails} failed queries in the last try)"
            );
            return;
        }
        let wait = BACKOFF_MS << (attempt - 1);
        crate::log!(
            Error,
            "queued save for character [{cid}] failed ({fails} queries), try {attempt} of {TRIES}, again in {wait} ms"
        );
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
    }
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
    }
}
