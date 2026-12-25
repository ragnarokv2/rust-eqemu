//! Write-behind for the zone's database saves (nothing in the C++ corresponds to it).
//!
//! The zone loop is one task: a handler that awaits a MySQL write (each commit is an fsync) delays
//! every client. Saves whose result nobody reads back are queued here and run on background
//! tasks instead. Jobs of one character always run in submit order (the character picks the
//! shard), so the database sees the saves in the order the C++ would have made them.
//!
//! Anything that reads what a save wrote calls `flush(character_id)` first; that waits only for that
//! character's jobs. On the zone loop the wait is bounded and gives up when the database is away, and the
//! caller must not go on as if the rows were written; a task off the loop uses `hold_at`, which waits.
//! Where one character's saves only have to follow another's, `order` says so and nobody waits.
//!
//! While the database is away (or takes no writes) the jobs stay in the queue, in order, however long;
//! a statement it refuses is given up at once, loudly, and holds nothing up. The next flush on a zone
//! loop says so (once), and `Mark` says it to what must not follow a lost save. A job dropped as late
//! takes with it everything that session of the character saves after it (`new_session` ends that).
//!
//! In tests (`sync`) a job runs inline in `submit`, so a test sees the rows as soon as the
//! handler returns.
//!
//! The zones of one process (`rust-server`) share one queue (`DbWriter::shared`): its jobs run on the
//! host's runtime and pool, not on the zone's. A zone that crashes takes none of its queued saves with
//! it, and the saves of a character run in submit order across zones, so the zone a character arrives
//! in waits for the saves of the zone it left (`flush`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eq_metrics::{Counter, Histogram};

use tokio::sync::{Notify, mpsc};

use crate::api_service::{LogEvents, with_zone_log_events, zone_log_events};
use crate::db::Db;

type Job = Box<dyn Fn(Db) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A queued job: the character, the save, the submitting zone's latency histogram and websocket log
/// channel (a shared queue serves several zones), when it was queued (`None` in a shared queue),
/// whose jobs (up to which) it waits for before it runs (`order`), and how it is counted.
type Queued = (
    u32,
    Job,
    Option<Arc<eq_metrics::Histogram>>,
    Option<LogEvents>,
    Option<i64>,
    Option<After>,
    Note,
);
type Shard = mpsc::UnboundedSender<Queued>;

/// What a job waits for: the jobs of `first` up to `target`. `unless_lost`: it does not run when one of
/// them that was queued after that many was lost.
struct After {
    first: u32,
    target: u64,
    unless_lost: Option<u64>,
}

/// How many jobs a character had queued when this was taken: what is asked about is the jobs queued
/// since, not an older save of theirs that happens to be given up meanwhile.
#[derive(Clone)]
pub struct Mark {
    pending: Arc<Pending>,
    cid: u32,
    from: u64,
}

impl Mark {
    /// Whether a job of the character queued since has been given up, refused or dropped.
    pub fn lost(&self) -> bool {
        self.pending.lost_in(self.cid, self.from, u64::MAX)
    }

    /// A job was queued since the mark (none is for a locked character).
    pub fn queued(&self) -> bool {
        self.pending.submitted(self.cid) > self.from
    }

    /// Waits, through an outage too, for the first job queued since the mark: `Some(true)` it is written,
    /// `Some(false)` it was given up or none was queued (a locked character), `None` the process is going
    /// down and it is not known. Never on a zone loop.
    pub async fn next_written(&self) -> Option<bool> {
        if !self.queued() {
            return Some(false);
        }
        // shortcut: another thread's prune between `mark` and the submit renumbers the job and this answers
        // early; it takes MAX_IDLE idle characters, so number jobs at the mark if that is ever seen.
        let next = self.from + 1;
        self.pending
            .wait(&[(self.cid, next)], false, false)
            .await
            .ok()?;
        Some(!self.pending.lost_in(self.cid, self.from, next))
    }
}

const SHARDS: usize = 16;

/// How one queued job is told of in the metrics and the log.
struct Note {
    /// its number in the `waiting` maps: the lowest is the oldest
    id: u64,
    /// the function that queued it
    what: &'static str,
    /// the zone that queued it
    tally: Arc<Tally>,
}

/// The save counts of one zone, or of the whole queue.
#[derive(Default)]
pub struct Tally {
    /// jobs not finished: number -> when queued
    waiting: Mutex<BTreeMap<u64, Instant>>,
    /// jobs that wrote what they had to
    pub written: Arc<Counter>,
    /// jobs given up: what they held is not in the tables
    pub failed: Arc<Counter>,
    /// runs of a job after its first
    pub retried: Arc<Counter>,
    /// time of one job, retries included (the whole queue's; a zone's is `DbWriter::latency`)
    pub seconds: Arc<Histogram>,
    /// characters whose last save failed
    failing: AtomicU64,
}

impl Tally {
    fn waiting_map(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Instant>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn waiting(&self) -> u64 {
        self.waiting_map().len() as u64
    }

    /// How long the oldest job that is not finished has waited.
    pub fn oldest(&self) -> Option<Duration> {
        self.waiting_map()
            .first_key_value()
            .map(|(_, t)| t.elapsed())
    }

    pub fn failing(&self) -> u64 {
        self.failing.load(Relaxed)
    }
}

tokio::task_local! {
    /// The zone tally of the running job, for its retries.
    static ZONE_TALLY: Arc<Tally>;
}

/// An oldest waiting save older than this is warned about.
const SAVE_LATE: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 30_000 });

/// From this many characters' counts on, the counts of those with nothing waiting are dropped.
const MAX_IDLE: usize = 1024;

#[derive(Default)]
struct Pending {
    /// character id -> (jobs submitted, jobs finished)
    counts: Mutex<HashMap<u32, (u64, u64)>>,
    /// character id -> flushes asked for (tests check that a write waited for the queue)
    flushes: Mutex<HashMap<u32, u64>>,
    done: Notify,
    /// character id -> (which of its jobs were lost, counted from 1; how many of them a flush told)
    lost: Mutex<HashMap<u32, (Vec<u64>, usize)>>,
    /// characters whose session here is out of date: a save of theirs was dropped as late
    behind_the_db: Mutex<HashSet<u32>>,
    /// the queue length last warned about
    warned: Mutex<u64>,
    /// set when the process goes down (`close`): no flush waits past it
    deadline: Mutex<Option<tokio::time::Instant>>,
    outage: Mutex<Outage>,
    /// the save counts of the whole queue
    all: Arc<Tally>,
    /// character id -> the zone whose save of it was the last and failed
    failing: Mutex<HashMap<u32, Arc<Tally>>>,
    /// the next `Note::id`
    next_id: AtomicU64,
    /// no count that was dropped was higher: a character's numbering goes on from here, so that a
    /// `Mark` taken before the drop still holds
    floor: AtomicU64,
    /// drop idle counts when there are this many (0: `MAX_IDLE`)
    prune_at: AtomicU64,
    /// whether the late saves were warned about and have not recovered
    late: AtomicBool,
}

#[derive(Default)]
struct Outage {
    /// since when the database is away, `None` while it answers
    since: Option<std::time::Instant>,
    ended: Option<std::time::Instant>,
    /// outages so far
    count: u64,
}

/// A queue this much longer than at the last warning is warned about.
const QUEUE_STEP: u64 = if cfg!(test) { 5 } else { 1000 };

/// Time one attempt of a job gets: a query to a server that went silent never returns, and would hold
/// its shard for ever. An attempt cut here may have landed, as one whose reply was lost: a job is safe
/// to run twice.
const ATTEMPT_LIMIT: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 12 } else { 60 });

/// A flush that came back without the rows being written.
#[derive(Debug, PartialEq, Eq)]
pub struct NotWritten;

/// How long a flush on the zone loop waits, at most.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);
/// A run of a job that takes this long has the database asked whether it is still there (a host gone
/// silent fails nothing for many minutes). The run is not cut off: that could hand the pool a connection
/// in the middle of a transaction.
const SLOW_RUN: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// A zone with this many jobs waiting out an outage lets its players go: nothing more is taken on. A
/// job holds what it writes, a character save its profile (29 KB): under 300 MB in all.
pub const MAX_QUEUED: u64 = if cfg!(test) { 20 } else { 10_000 };

impl Pending {
    fn outage(&self) -> std::sync::MutexGuard<'_, Outage> {
        self.outage.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn submitted(&self, cid: u32) -> u64 {
        let c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        c.get(&cid).map_or(self.floor.load(Relaxed), |c| c.0)
    }

    /// The job of `cid` that runs now (one at a time per character) is lost.
    fn lose(&self, cid: u32) {
        let seq = self.running(cid);
        let mut l = self.lost.lock().unwrap_or_else(|e| e.into_inner());
        l.entry(cid).or_default().0.push(seq);
    }

    /// The (submitted, done) counts of `cid`, to count a new job in.
    fn count<'a>(&self, c: &'a mut HashMap<u32, (u64, u64)>, cid: u32) -> &'a mut (u64, u64) {
        // entered before the drop, and kept by it: `Mark::next_written` asks about this job as from + 1
        let at = self.floor.load(Relaxed);
        c.entry(cid).or_insert((at, at));
        if c.len() > (self.prune_at.load(Relaxed) as usize).max(MAX_IDLE) {
            let mut floor = at;
            c.retain(|k, (submitted, done)| {
                let busy = done < submitted || *k == cid;
                if !busy {
                    floor = floor.max(*submitted);
                }
                busy
            });
            let mut flushes = self.flushes.lock().unwrap_or_else(|e| e.into_inner());
            flushes.retain(|k, _| c.contains_key(k));
            self.floor.store(floor, Relaxed);
            // not again before as many more: a queue full of busy ones is not walked each time
            self.prune_at.store(2 * c.len() as u64, Relaxed);
        }
        let floor = self.floor.load(Relaxed);
        c.entry(cid).or_insert((floor, floor))
    }

    /// A job of `cid` is over. Before it counts as done: who waited for it sees these.
    fn tell(&self, cid: u32, note: &Note, written: bool, marker: bool) {
        for t in [&self.all, &note.tally] {
            t.waiting_map().remove(&note.id);
        }
        if marker {
            return;
        }
        for t in [&self.all, &note.tally] {
            if written { &t.written } else { &t.failed }.inc();
        }
        if cid >= FIRST_OTHER_KEY {
            return;
        }
        let mut f = self.failing.lock().unwrap_or_else(|e| e.into_inner());
        let before = if written {
            f.remove(&cid)
        } else {
            note.tally.failing.fetch_add(1, Relaxed);
            f.insert(cid, note.tally.clone())
        };
        if let Some(t) = before {
            t.failing.fetch_sub(1, Relaxed);
        }
        self.all.failing.store(f.len() as u64, Relaxed);
    }

    /// The line to log when the queue starts to be late, and when it has caught up.
    fn late_line(&self) -> Option<String> {
        let oldest = self.all.oldest().unwrap_or_default();
        let late = self.late.load(Relaxed);
        // caught up only well under the limit, so an age around it does not log in turns
        let now_late = oldest > if late { SAVE_LATE / 2 } else { SAVE_LATE };
        if now_late == late {
            return None;
        }
        self.late.store(now_late, Relaxed);
        let (s, n) = (oldest.as_secs(), self.all.waiting());
        Some(if now_late {
            format!(
                "Saves are falling behind: the oldest waiting save is {s} s old, {n} job(s) wait"
            )
        } else {
            format!("Saves have caught up: the oldest waiting save is {s} s old, {n} job(s) wait")
        })
    }

    /// The number of the job of `cid` that runs now.
    fn running(&self, cid: u32) -> u64 {
        let c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        c.get(&cid).map_or(0, |c| c.1) + 1
    }

    /// A save of `cid` is dropped as late: what this session holds in memory is older than the tables.
    fn drop_session(&self, cid: u32) {
        let mut b = self.behind_the_db.lock().unwrap_or_else(|e| e.into_inner());
        b.insert(cid);
    }

    fn dropped_late(&self, cid: u32) -> bool {
        let b = self.behind_the_db.lock().unwrap_or_else(|e| e.into_inner());
        b.contains(&cid)
    }

    /// Whether a job of `cid` numbered above `from` and up to `to` was lost.
    fn lost_in(&self, cid: u32, from: u64, to: u64) -> bool {
        let l = self.lost.lock().unwrap_or_else(|e| e.into_inner());
        l.get(&cid)
            .is_some_and(|l| l.0.iter().any(|&s| s > from && s <= to))
    }

    fn lost(&self, cid: u32) -> u64 {
        let l = self.lost.lock().unwrap_or_else(|e| e.into_inner());
        l.get(&cid).map_or(0, |l| l.0.len() as u64)
    }

    /// `Err` once for what was lost of `cid` since the last flush that was asked.
    fn report(&self, cid: u32) -> Result<(), NotWritten> {
        let mut l = self.lost.lock().unwrap_or_else(|e| e.into_inner());
        match l.get_mut(&cid) {
            Some(l) if l.0.len() > l.1 => {
                l.1 = l.0.len();
                Err(NotWritten)
            }
            _ => Ok(()),
        }
    }

    /// Whether a queue of `waiting` jobs is one more step long than the last one told of.
    fn grew(&self, waiting: u64) -> bool {
        let mut w = self.warned.lock().unwrap_or_else(|e| e.into_inner());
        if waiting < *w / 2 {
            *w = 0;
        }
        let grew = waiting >= *w + QUEUE_STEP;
        if grew {
            *w = waiting;
        }
        grew
    }

    fn is_away(&self) -> bool {
        self.outage().since.is_some()
    }

    fn away(&self) {
        let mut o = self.outage();
        if o.since.is_none() {
            o.since = Some(std::time::Instant::now());
            o.count += 1;
            drop(o);
            crate::log!(
                Error,
                "The database is unavailable: saves are held in memory until it is back"
            );
            // the flushes on zone loops give up
            self.done.notify_waiters();
        }
    }

    fn back(&self) {
        let mut o = self.outage();
        if let Some(since) = o.since.take() {
            o.ended = Some(std::time::Instant::now());
            drop(o);
            crate::log!(
                Warning,
                "The database is back after {:?}: writing the held saves",
                since.elapsed()
            );
        }
    }

    fn busy(&self, targets: &[(u32, u64)]) -> bool {
        let c = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        targets
            .iter()
            .any(|(k, t)| c.get(k).is_some_and(|c| c.1 < *t))
    }

    /// Waits until the `targets` jobs are done. `tick`: on a zone loop, so at most `PATIENCE` and not
    /// at all while the database is away. Never past a `close`. `order`: a job waiting for another
    /// character's waits for as long as it takes.
    async fn wait(
        &self,
        targets: &[(u32, u64)],
        tick: bool,
        order: bool,
    ) -> Result<(), NotWritten> {
        let patience = tick.then(|| tokio::time::Instant::now() + PATIENCE);
        loop {
            let notified = self.done.notified();
            tokio::pin!(notified);
            // enable before the check so a finish in between is not missed
            notified.as_mut().enable();
            if !self.busy(targets) {
                return Ok(());
            }
            if tick && self.is_away() {
                return Err(NotWritten);
            }
            // read after `enable`: a `close` from here on wakes this wait
            let closing = *self.deadline.lock().unwrap_or_else(|e| e.into_inner());
            let end = closing.filter(|_| !order).into_iter().chain(patience).min();
            match end {
                Some(end) => {
                    if tokio::time::timeout_at(end, notified).await.is_err() {
                        return Err(NotWritten);
                    }
                }
                None => notified.await,
            }
        }
    }
}

/// How long a process that is going down waits for its queued saves. With the other steps of a shutdown
/// it stays under the 90 s after which a service manager kills (and then nothing says what was lost).
pub const SHUTDOWN_FLUSH: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 1 } else { 40 });

/// Queue keys from here up are not characters (groups, merchants, respawn times).
const FIRST_OTHER_KEY: u32 = 0x2000_0000;

#[derive(Clone)]
pub struct DbWriter {
    /// which saves were queued, in order (tests)
    #[cfg(test)]
    pub journal: Arc<Mutex<Vec<&'static str>>>,
    db: Db,
    sync: bool,
    shards: Arc<Mutex<Vec<Shard>>>,
    pending: Arc<Pending>,
    /// characters whose saves are dropped (`lock_character`)
    locked: Arc<Mutex<HashSet<u32>>>,
    /// time of each job this handle submits (metrics; None = off)
    latency: Option<Arc<eq_metrics::Histogram>>,
    /// the save counts of the jobs this handle and its clones submit
    tally: Arc<Tally>,
    /// where the jobs run; `None`: on the runtime of the first `submit`
    runtime: Option<tokio::runtime::Handle>,
}

impl DbWriter {
    pub fn new(db: Db) -> DbWriter {
        DbWriter {
            #[cfg(test)]
            journal: Default::default(),
            db,
            sync: false,
            shards: Arc::default(),
            pending: Arc::default(),
            locked: Arc::default(),
            latency: None,
            tally: Arc::default(),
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

    /// From here on this handle and its clones are counted apart, as one zone of a shared queue.
    pub fn count_apart(&mut self) {
        self.tally = Arc::default();
    }

    /// The save counts of this handle's zone.
    pub fn zone_tally(&self) -> &Arc<Tally> {
        &self.tally
    }

    /// The save counts of the whole queue.
    pub fn all_tally(&self) -> &Arc<Tally> {
        &self.pending.all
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

    pub fn is_locked(&self, character_id: u32) -> bool {
        self.locked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&character_id)
    }

    /// Queue `job` behind the earlier jobs of `character_id`.
    pub async fn submit<F, Fut>(&self, character_id: u32, job: F)
    where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.queue(character_id, job, true, None).await
    }

    /// What `then` queues from here on is written after what `first` has queued by now: two characters'
    /// saves that must reach the tables in that order (the receiver before the giver, so that a crash
    /// duplicates at worst). The queue keeps it; nobody waits.
    pub async fn order(&self, first: u32, then: u32) {
        self.count_order(first);
        if self.sync || first == then {
            return;
        }
        let after = self
            .pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&first)
            .filter(|c| c.1 < c.0)
            .map(|c| After {
                first,
                target: c.0,
                unless_lost: None,
            });
        if after.is_some() {
            self.queue(then, |_| async {}, false, after).await;
        }
    }

    fn count_order(&self, first: u32) {
        *self
            .pending
            .flushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(first)
            .or_default() += 1;
    }

    pub fn mark(&self, character_id: u32) -> Mark {
        Mark {
            pending: self.pending.clone(),
            cid: character_id,
            from: self.submitted(character_id),
        }
    }

    /// A save that may be one half of a move to somebody else. `moving`: the other has it written, so
    /// this is not dropped for being late. `behind`: as `moving`, and it runs after what the receiver
    /// (`behind`'s character) has queued by now, and not at all when one of what they queued between the
    /// mark and now was lost. One method for all three, so that a caller's future holds the job once.
    pub async fn submit_item<F, Fut>(
        &self,
        character_id: u32,
        job: F,
        moving: bool,
        behind: Option<Mark>,
    ) where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let guard = !moving && behind.is_none();
        let after = behind.map(|first| {
            self.count_order(first.cid);
            After {
                first: first.cid,
                target: self.submitted(first.cid),
                unless_lost: Some(first.from),
            }
        });
        self.queue(character_id, job, guard, after).await
    }

    /// `submit` for a write that is right however late it runs (a delete by id): it is made also when
    /// the character has entered a zone since.
    pub async fn submit_always<F, Fut>(&self, character_id: u32, job: F)
    where
        F: Fn(Db) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.queue(character_id, job, false, None).await
    }

    /// `guard`: the job is a character's state, which a zone entered since makes out of date (`LATE_SECS`).
    async fn queue<F, Fut>(&self, character_id: u32, job: F, guard: bool, after: Option<After>)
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
            let e = self.pending.count(&mut c, character_id);
            (e.0, e.1) = (e.0 + 1, e.1 + 1);
            return;
        }
        let what = std::any::type_name::<F>();
        let job: Job = Box::new(move |db| Box::pin(job(db)));
        let mut shards = self.shards.lock().unwrap_or_else(|e| e.into_inner());
        if shards.is_empty() {
            for _ in 0..SHARDS {
                let (tx, mut rx) = mpsc::unbounded_channel::<Queued>();
                let (db, pending) = (self.db.clone(), self.pending.clone());
                let shard = async move {
                    while let Some((cid, job, latency, events, queued_at, after, note)) =
                        rx.recv().await
                    {
                        // every wait is for jobs queued before this one, so there is no cycle
                        let mut skip = false;
                        // the empty job of `order`: it saves nothing
                        let marker = after.as_ref().is_some_and(|a| a.unless_lost.is_none());
                        if let Some(a) = after {
                            let _ = pending.wait(&[(a.first, a.target)], false, true).await;
                            skip = a
                                .unless_lost
                                .is_some_and(|from| pending.lost_in(a.first, from, a.target));
                        }
                        // a panicking job must not end the shard: its character's later jobs and
                        // every flush() would wait forever
                        let (job, db2) = (std::sync::Arc::new(job), db.clone());
                        let t0 = std::time::Instant::now();
                        let outage = pending.clone();
                        let zone = note.tally.clone();
                        let run = with_zone_log_events(events.clone(), async move {
                            if skip {
                                crate::log!(
                                    Error,
                                    "queued save for character [{cid}] is not made: what the other character of the exchange receives was not written"
                                );
                                return false;
                            }
                            run_with_retry(&db2, cid, &job, queued_at, &outage).await
                        });
                        let run = tokio::spawn(ZONE_TALLY.scope(zone, run));
                        let written = match run.await {
                            Ok(written) => written,
                            Err(e) => {
                                with_zone_log_events(events.clone(), async {
                                    crate::log!(
                                        Error,
                                        "write-behind job of character {cid} failed: {e}"
                                    );
                                })
                                .await;
                                false
                            }
                        };
                        // before the job counts as finished: who waits for it sees the loss
                        if !written {
                            pending.lose(cid);
                        }
                        if !written && !marker {
                            let what = note.what.replace("::{{closure}}", "");
                            let what = what.replace("rust_zone::", "");
                            let who = if cid < FIRST_OTHER_KEY {
                                "character"
                            } else {
                                "queue"
                            };
                            with_zone_log_events(events, async move {
                                crate::log!(Error, "save for {who} [{cid}] was not stored: {what}");
                            })
                            .await;
                        }
                        let took = t0.elapsed();
                        if let Some(h) = &latency {
                            h.observe(took);
                        }
                        pending.all.seconds.observe(took);
                        pending.tell(cid, &note, written, marker);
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
            // not tied to any job: a queue that is stuck finishes none
            let (pending, alive) = (self.pending.clone(), Arc::downgrade(&self.shards));
            let watch = async move {
                while alive.strong_count() > 0 {
                    tokio::time::sleep(SAVE_LATE / 10).await;
                    if let Some(line) = pending.late_line() {
                        crate::log!(Warning, "{line}");
                    }
                }
            };
            match &self.runtime {
                Some(rt) => drop(rt.spawn(watch)),
                None => drop(tokio::spawn(watch)),
            }
        }
        let shard = character_id as usize % SHARDS;
        let queued_at = (guard && !self.is_shared()).then(eq_db_repos::now);
        // counted and sent under the one lock: a job of another zone that waits for the jobs counted so far
        // must not come before one of them in their shard, where it would wait for ever
        let note = {
            let mut c = self
                .pending
                .counts
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.pending.count(&mut c, character_id).0 += 1;
            let id = self.pending.next_id.fetch_add(1, Relaxed);
            let now = Instant::now();
            for t in [&self.pending.all, &self.tally] {
                t.waiting_map().insert(id, now);
            }
            Note {
                id,
                what,
                tally: self.tally.clone(),
            }
        };
        let queued = shards[shard].send((
            character_id,
            job,
            self.latency.clone(),
            zone_log_events(),
            queued_at,
            after,
            note,
        ));
        if queued.is_err() {
            crate::log!(
                Error,
                "save for [{character_id}] was not stored: its queue has ended"
            );
        }
        drop(shards);
        let waiting = self.queued();
        if self.pending.grew(waiting) {
            crate::log!(Warning, "The save queue is growing: {waiting} jobs wait");
        }
    }

    /// `Some(n)` while the database is away: the n-th outage of this queue.
    pub fn outage(&self) -> Option<u64> {
        let o = self.pending.outage();
        o.since.map(|_| o.count)
    }

    /// Whether the database is away now or was within the last `past`.
    pub fn outage_within(&self, past: std::time::Duration) -> bool {
        let o = self.pending.outage();
        o.since.is_some() || o.ended.is_some_and(|e| e.elapsed() < past)
    }

    /// On a zone loop: wait until every job submitted so far for `character_id` has finished. An error:
    /// they are not written (the database is away, or too slow), or one was lost since the last flush
    /// that was asked, and nothing may be built on them.
    pub async fn flush(&self, character_id: u32) -> Result<(), NotWritten> {
        self.flush_at(character_id, "other").await
    }

    /// `flush`, with the place named in the slow-wait log.
    pub async fn flush_at(&self, character_id: u32, site: &'static str) -> Result<(), NotWritten> {
        self.wait_at(character_id, site).await?;
        if character_id < FIRST_OTHER_KEY {
            self.pending.report(character_id)?;
        }
        Ok(())
    }

    /// `flush_at` for a caller that has its own way to see whether its write landed: a loss stays for the
    /// next flush to tell. An error: the jobs are not over.
    pub async fn wait_at(&self, character_id: u32, site: &'static str) -> Result<(), NotWritten> {
        self.wait_for(self.targets_of(character_id), site, true)
            .await
    }

    /// Whether what `mark`'s character queued since the mark is in the tables: waits, and none of it was given
    /// up. A caller that moved something to them takes it from the giver only then.
    pub async fn landed(&self, mark: &Mark, site: &'static str) -> bool {
        self.wait_at(mark.cid, site).await.is_ok() && !mark.lost()
    }

    /// `flush_at` for a task off the zone loop: it waits out an outage, and fails only when the process
    /// is going down.
    pub async fn hold_at(&self, character_id: u32, site: &'static str) -> Result<(), NotWritten> {
        self.wait_for(self.targets_of(character_id), site, false)
            .await
    }

    /// The jobs submitted so far for `character_id`; later ones do not count (so a busy queue cannot
    /// keep a flush waiting).
    fn targets_of(&self, character_id: u32) -> Vec<(u32, u64)> {
        *self
            .pending
            .flushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(character_id)
            .or_default() += 1;
        let c = self
            .pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        c.get(&character_id)
            .map(|c| (character_id, c.0))
            .into_iter()
            .collect()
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

    /// Whether a job of `character_id` is still to run.
    pub fn pending(&self, character_id: u32) -> bool {
        self.pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&character_id)
            .is_some_and(|c| c.1 < c.0)
    }

    /// The jobs of `character_id` that are not in the tables: refused, given up, dropped or panicked.
    pub fn lost(&self, character_id: u32) -> u64 {
        self.pending.lost(character_id)
    }

    /// `flush` before the next zone is asked for a character: a slow save is waited for. On a shared queue a
    /// database that is not taking its saves (a job given up since `lost_before`) is not waited out job by
    /// job past `patience`. False: something of the character is not written.
    pub async fn flush_handover(
        &self,
        character_id: u32,
        lost_before: u64,
        patience: std::time::Duration,
    ) -> bool {
        // (off the zone loop: waits through an outage, fails only when the process is going down)
        let flush = self.hold_at(character_id, "zone request (background)");
        tokio::pin!(flush);
        let t0 = std::time::Instant::now();
        let held = loop {
            if let Ok(held) =
                tokio::time::timeout(std::time::Duration::from_millis(100), &mut flush).await
            {
                break held;
            }
            // only a shared queue may give up: there the next zone waits for the jobs left (`flush`), and
            // between processes nothing would keep them from landing after it has read the character
            if self.is_shared()
                && t0.elapsed() >= patience
                && self.lost(character_id) != lost_before
            {
                return false;
            }
        };
        held.is_ok() && self.lost(character_id) == lost_before
    }

    /// `flush` of every character (reads of other characters' rows).
    pub async fn flush_all(&self) -> Result<(), NotWritten> {
        self.wait_for(self.targets(), "flush_all", true).await
    }

    /// `hold_at` of everything: a shutdown, or a zone-in after an outage.
    pub async fn hold_all(&self) -> Result<(), NotWritten> {
        self.wait_for(self.targets(), "hold_all", false).await
    }

    fn targets(&self) -> Vec<(u32, u64)> {
        self.pending
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, c)| (*k, c.0))
            .collect()
    }

    async fn wait_for(
        &self,
        targets: Vec<(u32, u64)>,
        site: &'static str,
        tick: bool,
    ) -> Result<(), NotWritten> {
        let t0 = std::time::Instant::now();
        let done = self.pending.wait(&targets, tick, false).await;
        let ms = t0.elapsed().as_millis();
        if ms >= 100 {
            crate::log!(
                Warning,
                "write queue flush [{site}] waited {ms} ms for {} character(s), {} job(s) queued",
                targets.len(),
                self.queued()
            );
        }
        done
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

    /// Whether a save of this session of `character_id` was dropped as late: nothing that moves items
    /// or coin between characters is to be made from what it holds.
    pub fn dropped_late(&self, character_id: u32) -> bool {
        self.pending.dropped_late(character_id)
    }

    /// `character_id` is read from the tables again: what the new session saves is current.
    pub fn new_session(&self, character_id: u32) {
        let b = self.pending.behind_the_db.lock();
        b.unwrap_or_else(|e| e.into_inner()).remove(&character_id);
    }

    /// The jobs submitted so far for `character_id` (tests check that a save was made).
    pub fn submitted(&self, character_id: u32) -> u64 {
        self.pending.submitted(character_id)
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
pub(crate) const TRIES: u32 = 5;
pub(crate) const BACKOFF_MS: u64 = 200;
const BACKOFF_MAX_MS: u64 = 5000;
/// A job of a zone process this many seconds late (an outage, a queue far behind) first asks whether its
/// character has entered a zone since it was queued: in another zone process by then, its rows are newer.
/// (The zones of one process share the queue, which keeps a character's saves in order.)
const LATE_SECS: i64 = 5;

/// Runs a job; when a query of it failed (db::ok counts them) the job runs again after a wait, also
/// when only the reply to a COMMIT was lost. So every job must be safe to run twice: replace,
/// delete + insert, set, or an id for a relative change (the shared platinum's). While the database is
/// away the job waits for it, however long. A statement the database refuses is not tried again. A job
/// that fails in another way `TRIES` times is given up too. Both are logged with the character id.
async fn run_with_retry(
    db: &Db,
    cid: u32,
    job: &Job,
    queued_at: Option<i64>,
    pending: &Pending,
) -> bool {
    let t0 = std::time::Instant::now();
    let written = run_with_retry_inner(db, cid, job, queued_at, pending).await;
    let ms = t0.elapsed().as_millis();
    if ms >= 300 {
        crate::log!(Warning, "queued save for character [{cid}] took {ms} ms");
    }
    written
}

async fn run_with_retry_inner(
    db: &Db,
    cid: u32,
    job: &Job,
    queued_at: Option<i64>,
    pending: &Pending,
) -> bool {
    if queued_at.is_some() && pending.dropped_late(cid) {
        crate::log!(
            Error,
            "queued save for character [{cid}] is dropped: an earlier save of this session was dropped as late"
        );
        return false;
    }
    let (mut attempt, mut wait) = (0, BACKOFF_MS);
    let mut waited = Waited {
        pending,
        away: false,
    };
    loop {
        let since =
            queued_at.filter(|&q| cid < FIRST_OTHER_KEY && eq_db_repos::now() > q + LATE_SECS);
        let mut moved = false;
        let fails = {
            let run = crate::db::WRITE_FAILS.scope(Default::default(), async {
                let one = async {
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
                };
                // dropping it here is safe: a connection cut in a query is not used again, and a
                // transaction left open is rolled back
                if tokio::time::timeout(ATTEMPT_LIMIT, one).await.is_err() {
                    crate::db::note_fail();
                    crate::log!(
                        Error,
                        "queued save for character [{cid}] got no answer in {ATTEMPT_LIMIT:?}: cut"
                    );
                }
                crate::db::WRITE_FAILS.with(|c| c.get())
            });
            tokio::pin!(run);
            loop {
                tokio::select! {
                    fails = &mut run => break fails,
                    _ = tokio::time::sleep(SLOW_RUN) => {
                        if db.unreachable().await {
                            waited.away = true;
                            pending.away();
                        }
                    }
                }
            }
        };
        if moved {
            pending.drop_session(cid);
            pending.back();
            crate::log!(
                Error,
                "queued save for character [{cid}] is dropped: it waited, and the character has entered a zone since"
            );
            return false;
        }
        if fails.all == 0 {
            if fails.dropped > 0 {
                pending.drop_session(cid);
            }
            return fails.dropped == 0;
        }
        // asked before `unreachable`, whose own connection may fail for good too
        if fails.closed {
            crate::log!(
                Error,
                "queued save for character [{cid}] is lost: the database pool is closed"
            );
            return false;
        }
        // an outage does not use up the tries: the save waits
        let away = fails.away > 0 || db.unreachable().await;
        if away {
            if !waited.away {
                crate::log!(
                    Error,
                    "queued save for character [{cid}] waits for the database"
                );
            }
            waited.away = true;
            pending.away();
        } else {
            if waited.away {
                pending.back();
            }
            if fails.refused == fails.all {
                crate::log!(
                    Error,
                    "queued save for character [{cid}] is refused by the database and is lost ({} statement(s))",
                    fails.refused
                );
                return false;
            }
            attempt += 1;
            if attempt == TRIES {
                crate::log!(
                    Error,
                    "queued save for character [{cid}] failed {TRIES} times and is lost ({} failed queries in the last try)",
                    fails.all
                );
                return false;
            }
            crate::log!(
                Error,
                "queued save for character [{cid}] failed ({} queries), try {attempt} of {TRIES}, again in {wait} ms",
                fails.all
            );
        }
        pending.all.retried.inc();
        let _ = ZONE_TALLY.try_with(|t| t.retried.inc());
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        // an outage is asked about often: what waited is written as soon as the database is back
        wait = (wait * 2).min(if away { 1000 } else { BACKOFF_MAX_MS });
    }
}

/// A job that saw the database away says it is back when it ends, however it ends (a panic too): the
/// others may not have asked it.
struct Waited<'a> {
    pending: &'a Pending,
    away: bool,
}

impl Drop for Waited<'_> {
    fn drop(&mut self) {
        if self.away {
            self.pending.back();
        }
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
    /// No server is needed. The job's connection has no options, so the outage ping goes through the
    /// closed pool too: it used to be asked every second for good.
    #[tokio::test]
    async fn a_save_on_a_closed_pool_is_given_up_at_once() {
        use super::*;
        let pool = mysql_async::Pool::new(mysql_async::Opts::default());
        pool.clone().disconnect().await.unwrap();
        let db = Db::with_prefix(pool, "zz_rustzone_closed_");
        let job: Job = Box::new(|db| {
            Box::pin(async move {
                let c = db.conn().await.map(drop);
                crate::db::ok::<()>(c, "a save");
            })
        });
        // the inventory save looks at its connection itself
        let inventory: Job = Box::new(|db| {
            let ops = Default::default();
            Box::pin(crate::inventory::write_inventory(db, 7, ops, false))
        });
        let pending = Pending::default();
        for job in [job, inventory] {
            let run = run_with_retry(&db, 7, &job, None, &pending);
            let done = tokio::time::timeout(std::time::Duration::from_secs(10), run).await;
            assert_eq!(done, Ok(false));
        }
    }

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
        w.hold_at(9, "test").await.unwrap();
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
        w.hold_at(3, "test").await.unwrap();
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
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            flushing.hold_at(7, "test"),
        )
        .await
        .expect("the flush ends")
        .expect_err("unwritten");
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
            run_with_retry(&db, 7, &job, Some(now - 60), &Pending::default()).await;
            assert_eq!(ran.load(Ordering::SeqCst), 0, "queued before the entry: dropped");
            run_with_retry(&db, 8, &job, Some(now - 60), &Pending::default()).await;
            assert_eq!(ran.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    /// A zone change: CompleteConnect stamps the entry, so what the zone left behind still has waiting is
    /// dropped, the character's rows and the account's shared bank.
    #[tokio::test]
    async fn a_zone_change_drops_the_old_zones_late_saves() {
        let tables = [
            ("character_data", ""),
            ("inventory", ""),
            ("sharedbank", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            use crate::inventory::{InvOp, write_inventory};
            let now = eq_db_repos::now();
            let (t, bank) = (db.t("character_data"), db.t("sharedbank"));
            // both of account 1, in no zone for two minutes
            db.raw(&format!(
                "INSERT INTO {t} (id, account_id, name, last_login) VALUES (7, 1, 'a', {0}), (8, 1, 'b', {0})",
                now - 120
            ))
            .await;
            let seed = format!(
                "REPLACE INTO {bank} (account_id, slot_id, item_id, ornament_icon, ornament_idfile, \
                 ornament_hero_model) VALUES (1, 2500, 1001, 0, 0, 0)"
            );
            let banked = async || db.raw(&format!("SELECT slot_id FROM {bank}")).await.len();
            let ran = Arc::new(AtomicU32::new(0));
            let r = ran.clone();
            let own: Job = Box::new(move |_| {
                let r = r.clone();
                Box::pin(async move {
                    r.fetch_add(1, Ordering::SeqCst);
                })
            });
            // of 8, the same account: takes the item out of the shared bank
            let other: Job = Box::new(|db| {
                let ops = Arc::new(vec![InvOp::Slot(2500, None)]);
                Box::pin(write_inventory(db, 8, ops, true))
            });
            let old_zones_saves = async || {
                run_with_retry(&db, 7, &own, Some(now - 10), &Pending::default()).await;
                run_with_retry(&db, 8, &other, Some(now - 10), &Pending::default()).await;
            };
            db.raw(&seed).await;
            assert_eq!(banked().await, 1);
            old_zones_saves().await;
            assert_eq!((ran.load(Ordering::SeqCst), banked().await), (1, 0), "no entry since");

            let (mut s, _rx) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
            ));
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            let c = s.cl(id).unwrap();
            (c.character_id, c.account_id) = (7, 1);
            assert!(!c.ingame, "a zone change, not a login");
            s.complete_connect(id).await;

            db.raw(&seed).await;
            old_zones_saves().await;
            assert_eq!((ran.load(Ordering::SeqCst), banked().await), (1, 1), "both dropped");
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
            w.hold_at(7, "test").await.unwrap();
            assert_eq!(state.load(Ordering::SeqCst), 0);
            assert_eq!(delete.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    /// A job that fails while `away` and then writes `what` into `done`.
    fn held(
        away: Arc<std::sync::atomic::AtomicBool>,
        done: Arc<Mutex<Vec<u32>>>,
        what: u32,
    ) -> impl Fn(Db) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static {
        move |_| {
            let (away, done) = (away.clone(), done.clone());
            Box::pin(async move {
                if away.load(Ordering::SeqCst) {
                    crate::db::note_fail();
                } else {
                    done.lock().unwrap().push(what);
                }
            })
        }
    }

    fn outage() -> (
        Arc<std::sync::atomic::AtomicBool>,
        Arc<Mutex<Vec<u32>>>,
        DbWriter,
    ) {
        (
            Arc::new(true.into()),
            Arc::default(),
            DbWriter::new(nowhere()),
        )
    }

    async fn gone_away(w: &DbWriter) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while w.outage().is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the outage is seen");
    }

    /// During an outage a flush on the zone loop fails at once and one off the loop waits; both find the
    /// rows written after it, in the order they were queued.
    #[tokio::test]
    async fn the_zone_loop_does_not_wait_out_an_outage() {
        let (away, done, w) = outage();
        for i in 1..=3 {
            w.submit(7, held(away.clone(), done.clone(), i)).await;
        }
        gone_away(&w).await;
        let t = std::time::Instant::now();
        assert_eq!(w.flush(7).await, Err(NotWritten));
        assert_eq!(w.flush_all().await, Err(NotWritten));
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
        let held = w.clone();
        let holding = tokio::spawn(async move { held.hold_at(7, "test").await });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!holding.is_finished(), "the login waits");
        assert_eq!(w.outage(), Some(1));
        away.store(false, Ordering::SeqCst);
        assert_eq!(holding.await.unwrap(), Ok(()));
        assert_eq!(*done.lock().unwrap(), [1, 2, 3]);
        assert_eq!(w.outage(), None);
        assert!(w.outage_within(std::time::Duration::from_secs(60)));
        assert_eq!(w.flush(7).await, Ok(()));
    }

    /// `order`: the second character's save follows the first one's, waiting or not.
    #[tokio::test]
    async fn a_save_ordered_after_another_characters_waits_for_it() {
        let (away, done, w) = outage();
        // the second character's own jobs would succeed: only the order holds them back
        let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
        w.submit(1, held(away.clone(), done.clone(), 1)).await;
        w.order(1, 2).await;
        w.submit(2, held(open, done.clone(), 2)).await;
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(*done.lock().unwrap(), Vec::<u32>::new());
        away.store(false, Ordering::SeqCst);
        w.hold_all().await.unwrap();
        assert_eq!(*done.lock().unwrap(), [1, 2]);
    }

    /// A statement the database answers with a refusal is not tried again and holds nothing up.
    #[tokio::test]
    async fn a_refused_statement_is_given_up_at_once() {
        crate::itest::with_scratch(&[("variables", "")], |db| async move {
            let w = DbWriter::new(db.clone());
            let runs = Arc::new(AtomicU32::new(0));
            let r = runs.clone();
            let t = std::time::Instant::now();
            w.submit(7, move |db| {
                let r = r.clone();
                async move {
                    r.fetch_add(1, Ordering::SeqCst);
                    db.raw(&format!("UPDATE {} SET nope = 1", db.t("variables")))
                        .await;
                }
            })
            .await;
            w.submit(7, |_| async {}).await;
            w.hold_at(7, "test").await.unwrap();
            assert_eq!(runs.load(Ordering::SeqCst), 1);
            assert!(t.elapsed() < std::time::Duration::from_secs(2));
            assert_eq!(w.outage(), None, "a refusal is no outage");
        })
        .await;
    }

    /// A server that answers but takes no writes (read only, a full disk) is an outage: the save waits.
    #[tokio::test]
    async fn a_read_only_server_is_waited_for() {
        crate::itest::with_scratch(&[("variables", "")], |db| async move {
            let w = DbWriter::new(db);
            let runs = Arc::new(AtomicU32::new(0));
            let r = runs.clone();
            w.submit(7, move |_| {
                let r = r.clone();
                async move {
                    // more runs than a job that fails is given
                    if r.fetch_add(1, Ordering::SeqCst) <= TRIES {
                        crate::db::note_err(&mysql_async::Error::Server(
                            mysql_async::ServerError {
                                code: 1290,
                                message: "read only".into(),
                                state: "HY000".into(),
                            },
                        ));
                    }
                }
            })
            .await;
            w.hold_at(7, "test").await.unwrap();
            assert_eq!(runs.load(Ordering::SeqCst), TRIES + 2);
        })
        .await;
    }

    /// A host that stops answering fails no query: a job that runs long asks whether it is there.
    #[tokio::test]
    async fn a_silent_database_is_noticed_while_a_job_hangs() {
        crate::itest::with_scratch(&[("variables", "")], |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let w = DbWriter::new(through);
            faults.silent.store(true, Ordering::SeqCst);
            w.submit(7, |db| async move {
                db.raw("SELECT 1").await;
            })
            .await;
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                while w.outage().is_none() {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            })
            .await
            .expect("noticed");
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
        w.hold_at(5, "test").await.unwrap();
        w.hold_at(6, "test").await.unwrap();
        assert_eq!(n.load(Ordering::SeqCst), 1);
        w.unlock_character(5);
        w.submit(5, job(n.clone())).await;
        w.hold_at(5, "test").await.unwrap();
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
        w.hold_at(7, "test").await.unwrap();
        assert_eq!(*log.lock().unwrap(), (0..20).collect::<Vec<_>>());
        assert_eq!(w.queued(), 0);
        // nothing pending for another character: flush returns at once
        w.hold_at(8, "test").await.unwrap();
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
            .expect("flush of the panicking character returns")
            .expect_err("its save is lost");
        tokio::time::timeout(std::time::Duration::from_secs(5), w.flush_all())
            .await
            .expect("flush_all returns")
            .unwrap();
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
        w.hold_at(3, "test").await.unwrap();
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
            w.hold_at(3, "test").await.unwrap();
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
        w.hold_at(3, "test").await.unwrap();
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
                .expect("the saves of zone A are written")
                .unwrap();
            assert_eq!(*log.lock().unwrap(), vec![0, 1, 2]);
            let l = log.clone();
            w.submit(7, move |_| {
                let l = l.clone();
                async move { l.lock().unwrap().push(3) }
            })
            .await;
            w.hold_all().await.unwrap();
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
        a.hold_all().await.unwrap();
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
        w.hold_at(1, "test").await.unwrap();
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
        w.hold_all().await.unwrap();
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
        w.hold_all().await.unwrap();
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

    /// A job the database refused: the next flush says so, once, and a move's other half is not made.
    #[tokio::test]
    async fn a_lost_save_is_told_to_the_next_flush_and_stops_what_follows_it() {
        let w = DbWriter::new(Db::none());
        let ran = Arc::new(AtomicU32::new(0));
        let job = |n: Arc<AtomicU32>| {
            move |_| {
                let n = n.clone();
                async move {
                    n.fetch_add(1, Ordering::SeqCst);
                }
            }
        };
        let mark = w.mark(7);
        w.submit_item(8, job(ran.clone()), false, Some(mark.clone()))
            .await;
        w.submit(7, |_| async { crate::db::note_refused() }).await;
        w.submit_item(8, job(ran.clone()), false, Some(mark)).await;
        w.hold_at(8, "test").await.unwrap();
        assert_eq!(ran.load(Ordering::SeqCst), 1, "only the one queued before");
        assert_eq!(
            w.wait_at(7, "test").await,
            Ok(()),
            "over, and not told here"
        );
        assert_eq!(w.flush(7).await, Err(NotWritten));
        assert_eq!(w.flush(7).await, Ok(()));
        assert_eq!(w.flush(8).await, Err(NotWritten), "its half is not made");
    }

    /// A query to a server that went silent is cut, and the job runs again once it answers.
    #[tokio::test]
    async fn a_job_that_gets_no_answer_is_cut_and_tried_again() {
        crate::itest::with_scratch(&[], |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let w = DbWriter::shared(through, tokio::runtime::Handle::current());
            let done = Arc::new(AtomicU32::new(0));
            let n = done.clone();
            faults.silent.store(true, Ordering::SeqCst);
            w.submit(7, move |db| {
                let n = n.clone();
                async move {
                    if db.raw_ok("SELECT 1").await.is_some() {
                        n.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
            .await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            faults.silent.store(false, Ordering::SeqCst);
            let held = tokio::time::timeout(ATTEMPT_LIMIT * 3, w.hold_at(7, "test")).await;
            assert_eq!(held, Ok(Ok(())));
            assert_eq!(done.load(Ordering::SeqCst), 1);
        })
        .await;
    }

    /// The hand over to the next zone waits for a slow save, but not for one job after another of a
    /// database that takes none of them; and it says when something is not written.
    #[tokio::test]
    async fn the_hand_over_gives_up_on_a_failing_database_and_not_on_a_slow_one() {
        use std::time::{Duration, Instant};
        let w = DbWriter::shared(Db::none(), tokio::runtime::Handle::current());
        let patience = Duration::from_millis(100);
        let lost = w.lost(3);
        for _ in 0..3 {
            w.submit(3, |_| async { crate::db::note_fail() }).await;
        }
        let t0 = Instant::now();
        assert!(!w.flush_handover(3, lost, patience).await);
        // one job's tries (3 s), not the three jobs' (9 s)
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());

        let slow = Duration::from_millis(600);
        let lost = w.lost(4);
        w.submit(4, move |_| tokio::time::sleep(slow)).await;
        let t0 = Instant::now();
        assert!(w.flush_handover(4, lost, patience).await);
        assert!(t0.elapsed() >= slow, "waited for: {:?}", t0.elapsed());
    }

    /// With a process for each zone nothing but this wait keeps a late save from landing after the next
    /// zone read the character: it is waited out, also past `patience`.
    #[tokio::test]
    async fn the_hand_over_of_an_own_queue_waits_for_every_job() {
        use std::time::Duration;
        let w = DbWriter::new(Db::none());
        let lost = w.lost(3);
        let (go, gate) = tokio::sync::watch::channel(false);
        w.submit(3, |_| async { crate::db::note_fail() }).await;
        w.submit(3, move |_| {
            let mut gate = gate.clone();
            async move {
                let _ = gate.wait_for(|g| *g).await;
            }
        })
        .await;
        let flush = w.flush_handover(3, lost, Duration::from_millis(100));
        tokio::pin!(flush);
        let early = tokio::time::timeout(Duration::from_secs(4), &mut flush).await;
        assert!(early.is_err(), "a job is still pending");
        go.send(true).unwrap();
        assert!(!flush.await);
    }

    #[test]
    fn a_growing_queue_is_told_of_at_each_step() {
        let p = Pending::default();
        let told: Vec<u64> = [1, 4, 5, 6, 9, 10, 4, 5, 2, 7]
            .into_iter()
            .filter(|&n| p.grew(n))
            .collect();
        assert_eq!(told, [5, 10, 5]);
    }

    fn counted(
        ran: &Arc<std::sync::atomic::AtomicU32>,
    ) -> impl Fn(Db) -> std::future::Ready<()> + use<> {
        let ran = ran.clone();
        move |_| {
            ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::ready(())
        }
    }

    /// Bank slot -> cursor is dropped as late: the cursor -> bag move queued behind it was made from it,
    /// and written alone it would double the item.
    #[tokio::test]
    async fn what_is_queued_behind_a_late_save_is_dropped_with_it() {
        use std::sync::atomic::Ordering::SeqCst;
        let w = DbWriter::new(Db::none());
        let ran = Arc::new(std::sync::atomic::AtomicU32::new(0));
        w.submit(7, |_| async { crate::db::note_dropped() }).await;
        w.submit(7, counted(&ran)).await;
        let _ = w.hold_at(7, "test").await;
        assert_eq!(ran.load(SeqCst), 0);
        // the same session still holds the old state
        w.submit(7, counted(&ran)).await;
        let _ = w.hold_at(7, "test").await;
        assert_eq!(ran.load(SeqCst), 0);
        // read from the tables again, it saves again
        w.new_session(7);
        w.submit(7, counted(&ran)).await;
        let _ = w.hold_at(7, "test").await;
        assert_eq!(ran.load(SeqCst), 1);
    }

    /// A mark asks about what is queued after it: an older save that is given up later is not what the
    /// other half of an exchange waits for.
    #[tokio::test]
    async fn a_mark_does_not_count_a_save_queued_before_it() {
        use std::sync::atomic::Ordering::SeqCst;
        let w = DbWriter::new(Db::none());
        let ran = Arc::new(std::sync::atomic::AtomicU32::new(0));
        w.submit(7, |_| async { crate::db::note_refused() }).await;
        let mark = w.mark(7);
        w.submit(7, |_| async {}).await;
        w.submit_item(8, counted(&ran), false, Some(mark.clone()))
            .await;
        let _ = w.hold_at(8, "test").await;
        assert_eq!(ran.load(SeqCst), 1);
        assert!(!mark.lost());
    }

    /// A job that marked the database away and then panics does not leave it marked: every zone would
    /// refuse its flushes until another job saw an outage.
    #[tokio::test]
    async fn a_job_that_panics_after_an_outage_releases_it() {
        use std::sync::atomic::Ordering::SeqCst;
        let w = DbWriter::new(nowhere());
        let tries = Arc::new(std::sync::atomic::AtomicU32::new(0));
        w.submit(7, move |_| {
            let again = tries.fetch_add(1, SeqCst) > 0;
            async move {
                assert!(!again, "boom");
                crate::db::note_fail();
            }
        })
        .await;
        let _ = w.hold_at(7, "test").await;
        assert_eq!(w.outage(), None);
    }

    type Lines = Arc<Mutex<Vec<String>>>;

    fn capture() -> (Lines, Option<Lines>) {
        let sink = Arc::new(Mutex::new(Vec::<String>::new()));
        let before = eq_log::instance().capture_console(Some(sink.clone()));
        (sink, before)
    }

    /// Jobs waiting, the oldest one's age, writes, failures and retries are counted for the zone that
    /// queued the job and for the queue.
    #[tokio::test]
    async fn saves_are_counted_per_zone_and_in_all() {
        let mut a = DbWriter::shared(Db::none(), tokio::runtime::Handle::current());
        let mut b = a.clone();
        a.count_apart();
        b.count_apart();
        let (go, gone) = tokio::sync::watch::channel(false);
        a.submit(1, move |_| {
            let mut gone = gone.clone();
            async move {
                let _ = gone.wait_for(|g| *g).await;
            }
        })
        .await;
        // waits behind the first job of its character
        b.submit(1, failing).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let all = a.all_tally().clone();
        assert_eq!((a.zone_tally().waiting(), b.zone_tally().waiting()), (1, 1));
        assert_eq!(all.waiting(), 2);
        assert!(all.oldest().unwrap() >= Duration::from_millis(20));
        go.send(true).unwrap();
        a.hold_all().await.unwrap();
        assert_eq!((all.waiting(), all.oldest()), (0, None));
        let counts = |t: &Tally| {
            (
                t.written.get(),
                t.failed.get(),
                t.retried.get(),
                t.failing(),
            )
        };
        assert_eq!(counts(a.zone_tally()), (1, 0, 0, 0));
        assert_eq!(counts(b.zone_tally()), (0, 1, u64::from(TRIES) - 1, 1));
        assert_eq!(counts(&all), (1, 1, u64::from(TRIES) - 1, 1));
        assert_eq!(all.seconds.count(), 2);
        // a later save of the character that is written, from either zone, ends its being unsaved
        a.submit(1, |_| async {}).await;
        a.hold_all().await.unwrap();
        assert_eq!((b.zone_tally().failing(), all.failing()), (0, 0));
    }

    /// A save given up names the character and what was to be stored.
    #[tokio::test]
    async fn a_lost_save_says_whose_and_what() {
        async fn save_of_the_test(_: Db) {
            panic!("broke")
        }
        // the capture is the process's: a test that sets its own meanwhile costs a try
        let mut lines = Vec::new();
        for _ in 0..10 {
            let (sink, before) = capture();
            let w = DbWriter::new(Db::none());
            w.submit(4321, save_of_the_test).await;
            w.hold_all().await.unwrap();
            eq_log::instance().capture_console(before);
            lines = sink.lock().unwrap().clone();
            if lines.iter().any(|l| l.contains("was not stored")) {
                break;
            }
        }
        assert!(
            lines
                .iter()
                .any(|l| l.contains("save for character [4321] was not stored: ")
                    && l.contains("save_of_the_test")),
            "{lines:?}"
        );
    }

    /// Late saves are told of once, and their catching up once.
    #[test]
    fn late_saves_are_warned_about_once_and_their_recovery_once() {
        let p = Pending::default();
        let waits = |age: Duration| {
            let mut w = p.all.waiting_map();
            w.clear();
            w.insert(0, Instant::now().checked_sub(age).unwrap());
        };
        assert_eq!(p.late_line(), None);
        waits(SAVE_LATE * 3 / 4);
        assert_eq!(p.late_line(), None, "not late yet");
        waits(SAVE_LATE * 2);
        let line = p.late_line().unwrap();
        assert!(line.starts_with("Saves are falling behind"), "{line}");
        assert_eq!(p.late_line(), None, "told once");
        waits(SAVE_LATE * 3 / 4);
        assert_eq!(p.late_line(), None, "not well under the limit yet");
        p.all.waiting_map().clear();
        let line = p.late_line().unwrap();
        assert!(line.starts_with("Saves have caught up"), "{line}");
        assert_eq!(p.late_line(), None, "told once");
    }

    /// The warning comes from a queue that finishes nothing.
    #[tokio::test]
    async fn a_stuck_queue_is_warned_about() {
        let w = DbWriter::shared(Db::none(), tokio::runtime::Handle::current());
        let (go, gone) = tokio::sync::watch::channel(false);
        w.submit(1, move |_| {
            let mut gone = gone.clone();
            async move {
                let _ = gone.wait_for(|g| *g).await;
            }
        })
        .await;
        // the capture is the process's: a test that sets its own meanwhile costs a try (the line is
        // made again by another queue)
        let mut seen = false;
        for _ in 0..3 {
            let (sink, before) = capture();
            w.pending.late.store(false, Relaxed);
            tokio::time::sleep(SAVE_LATE * 3 / 2).await;
            eq_log::instance().capture_console(before);
            let lines = sink.lock().unwrap();
            seen = lines.iter().any(|l| l.contains("Saves are falling behind"));
            if seen {
                break;
            }
        }
        go.send(true).unwrap();
        assert!(seen);
    }

    /// The counts of characters with nothing waiting are not kept for ever, and dropping them does not
    /// hide a later loss from a `Mark` taken before.
    #[tokio::test]
    async fn the_counts_of_characters_long_gone_are_dropped() {
        let mut w = DbWriter::new(Db::none());
        w.set_sync(true);
        for _ in 0..3 {
            w.submit(1, |_| async {}).await;
        }
        let mark = w.mark(1);
        for cid in 2..10_000 {
            w.submit(cid, |_| async {}).await;
            w.hold_at(cid, "test").await.unwrap();
        }
        let kept = w.pending.counts.lock().unwrap().len();
        assert!(kept <= MAX_IDLE, "{kept}");
        assert!(w.pending.flushes.lock().unwrap().len() <= MAX_IDLE);
        assert!(!w.pending.counts.lock().unwrap().contains_key(&1));
        w.set_sync(false);
        w.submit(1, failing).await;
        w.hold_at(1, "test").await.unwrap();
        assert!(mark.lost());
    }

    /// The submit that drops the idle counts keeps its own: the job a mark asks about is still the next.
    #[tokio::test]
    async fn a_mark_names_its_job_when_that_submit_drops_the_idle_counts() {
        let mut w = DbWriter::new(Db::none());
        w.set_sync(true);
        // one character far ahead, and as many idle counts as are kept
        for _ in 0..3 {
            w.submit(2, |_| async {}).await;
        }
        for cid in 3..=MAX_IDLE as u32 + 1 {
            w.submit(cid, |_| async {}).await;
        }
        let mark = w.mark(1);
        w.set_sync(false);
        w.submit(1, failing).await;
        assert_eq!(mark.next_written().await, Some(false));
    }

    /// Dropping the idle counts leaves those of a character whose save still runs: a flush of theirs waits for it.
    #[tokio::test]
    async fn a_waiting_save_keeps_its_count_when_the_idle_ones_are_dropped() {
        let mut w = DbWriter::new(Db::none());
        let go = Arc::new(tokio::sync::Notify::new());
        let written = Arc::new(AtomicU64::new(0));
        let (g, done) = (go.clone(), written.clone());
        w.submit(1, move |_| {
            let (g, done) = (g.clone(), done.clone());
            async move {
                g.notified().await;
                done.store(1, Relaxed);
            }
        })
        .await;
        w.set_sync(true);
        for cid in 2..5_000 {
            w.submit(cid, |_| async {}).await;
        }
        assert!(w.pending.floor.load(Relaxed) > 0, "nothing was dropped");
        assert!(w.pending.counts.lock().unwrap().contains_key(&1));
        let flush = w.flush_at(1, "test");
        tokio::pin!(flush);
        let early = tokio::time::timeout(std::time::Duration::from_millis(50), &mut flush).await;
        assert!(early.is_err(), "the flush did not wait for the save");
        go.notify_one();
        flush.await.unwrap();
        assert_eq!(written.load(Relaxed), 1);
    }

    /// What the queue's bookkeeping costs the zone thread and a job: `cargo test --release -p rust-zone --lib
    /// queue_cost -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "a measurement"]
    async fn queue_cost() {
        const N: u32 = 500_000;
        let (mut s, _rx) = crate::itest::server(1, Db::none(), vec![]);
        s.writer.set_sync(false);
        s.cfg.metrics_port = 1;
        s.enable_metrics_if_configured();
        let m = s.metrics.clone().unwrap();
        for run in 0..3 {
            let t0 = std::time::Instant::now();
            for i in 0..N {
                // 200 players, and never more than a few hundred waiting
                s.writer.submit(i % 200 + 1, |_| async {}).await;
                if i % 200 == 199 {
                    s.writer.hold_all().await.unwrap();
                }
            }
            println!("run {run}: {:?} a job", t0.elapsed() / N);
            let t0 = std::time::Instant::now();
            for _ in 0..N {
                m.update(&s);
            }
            println!(
                "run {run}: {:?} a tick (ZoneMetrics::update)",
                t0.elapsed() / N
            );
        }
    }
}
