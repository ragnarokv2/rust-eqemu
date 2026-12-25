//! The zone's database (ZoneDatabase `database` and `content_db`). Queries go through the generated
//! eq-db-repos tables. Like DBcore::QueryDatabase, a failed query never stops the zone: it is
//! logged and the caller sees what the C++ sees for an empty result (NewEntity, an empty list, 0).

use std::collections::{BTreeMap, HashMap};
use std::panic::Location;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use eq_db_repos::repo::query_raw;
use eq_db_repos::tables::variables::Variables;
use eq_db_repos::{Entity, Repo};
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Pool};

use crate::config::DbCfg;
use crate::log;

pub type R<T> = Result<T, mysql_async::Error>;

#[derive(Clone)]
pub struct Db {
    /// None only in tests that run without a database: every query fails at once.
    pub pool: Option<Pool>,
    /// Table name prefix: empty in the server; the tests point every table at zz_rustzone_* copies.
    prefix: String,
    /// how the pool connects (None for test pools, which then share theirs when detached)
    opts: Option<mysql_async::Opts>,
    /// `content_db`: the schema of a separate content database on the same server (None: the
    /// content tables are in this database, `content_db.SetMySQL(database)`)
    content: Option<std::sync::Arc<str>>,
}

/// The failed queries of one run of a write-behind job, by what the failure says (writer.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fails {
    pub all: u32,
    /// the server answered and will not do it: running it again gives the same
    pub refused: u32,
    /// the server takes no writes now (full disk, read only, shutting down)
    pub away: u32,
    /// writes the job left out on purpose: not a failure, but not written either
    pub dropped: u32,
    /// the pool is closed: nothing is to wait for
    pub closed: bool,
}

tokio::task_local! {
    /// Failed queries seen by the running write-behind job (writer.rs retries a job that fails).
    pub static WRITE_FAILS: std::cell::Cell<Fails>;
}

tokio::task_local! {
    /// Set around a write-behind job that runs late: when it was queued, in unix seconds (writer.rs).
    pub static LATE_SINCE: i64;
}

tokio::task_local! {
    /// Failed queries of the running zone entry read task (zone_entry.rs): a count of its own, so a
    /// query that fails elsewhere in the zone while it reads is not laid at its door. A query on a
    /// table that does not exist is not counted (`note_err`).
    pub static ENTRY_FAILS: std::cell::Cell<u32>;
}

tokio::task_local! {
    /// Set by [`waiting`]: this task may wait for a database connection. True once a wait gave up.
    static CONNECT_WAIT: std::cell::Cell<bool>;
}

/// How long a connection the server has no room for is asked for again.
const CONNECT_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs `work` with [`Db::conn`] waiting out a server that takes no more connections (errors 1040, 1203
/// and a user's own limit, 1226). True when a wait gave up: a query of `work` went without. Never for what the zone loop awaits
/// with players in the zone: a wait there stops them all.
pub async fn waiting<T>(work: impl std::future::Future<Output = T>) -> (T, bool) {
    // boxed: a boot's future is large
    let work = Box::pin(work);
    CONNECT_WAIT
        .scope(std::cell::Cell::new(false), async {
            let v = work.await;
            (v, CONNECT_WAIT.with(std::cell::Cell::get))
        })
        .await
}

/// Whether the running task is inside [`waiting`]: for work it hands to another thread.
pub fn may_wait() -> bool {
    CONNECT_WAIT.try_with(|_| ()).is_ok()
}

/// A connection of the pool. Inside [`waiting`] it is asked for again, after 50 ms and doubling to
/// 500 ms, while the server has no room for one; after one wait gave up, no later one waits.
async fn pool_conn(p: &Pool) -> R<Conn> {
    let t0 = std::time::Instant::now();
    let mut pause = std::time::Duration::from_millis(50);
    loop {
        let c = p.get_conn().await;
        let full = matches!(&c, Err(mysql_async::Error::Server(s)) if matches!(s.code, 1040 | 1203 | 1226));
        if !full || CONNECT_WAIT.try_with(std::cell::Cell::get) != Ok(false) {
            return c;
        }
        if t0.elapsed() >= CONNECT_WAIT_LIMIT {
            CONNECT_WAIT.with(|gave_up| gave_up.set(true));
            log!(
                Error,
                "No database connection in {CONNECT_WAIT_LIMIT:?}: the server takes no more (max_connections)"
            );
            return c;
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(std::time::Duration::from_millis(500));
    }
}

/// Per caller of [`Db::conn`]: when its last refusal line was written, and the refusals since.
static REFUSALS: Mutex<BTreeMap<&Location, (Option<Instant>, u64)>> = Mutex::new(BTreeMap::new());

/// Counts a refusal of `caller`'s connection: how many to write now, None within a minute of its last line.
fn refusals_to_log(caller: &'static Location, now: Instant) -> Option<u64> {
    let mut map = REFUSALS.lock().unwrap_or_else(PoisonError::into_inner);
    let (logged, n) = map.entry(caller).or_default();
    *n += 1;
    if logged.is_some_and(|t| now.duration_since(t).as_secs() < 60) {
        return None;
    }
    *logged = Some(now);
    Some(std::mem::take(n))
}

/// How long [`Db::unreachable`] waits for an answer.
const PING_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// MySQL's ER_NO_SUCH_TABLE.
const NO_SUCH_TABLE: u16 = 1146;

/// The query failed because its table does not exist: nothing is stored there, and nothing can be
/// saved over it either (a database without the table of a feature, a test's scratch tables).
pub fn is_missing_table(e: &mysql_async::Error) -> bool {
    matches!(e, mysql_async::Error::Server(s) if s.code == NO_SUCH_TABLE)
}

/// `is_missing_table` for an error that was kept as its text.
pub fn is_missing_table_text(e: &str) -> bool {
    e.contains("ERROR 1146 ")
}

/// A query failed with `e`: `note_fail`, but a table that does not exist is not held against the
/// zone entry reads (they are still what the database holds) and does not make the write-behind
/// queue run the job again: the table is not there at the next try either, and the tries (3 s of
/// them) hold back the saves of that character that wait behind the job.
pub fn note_err(e: &mysql_async::Error) {
    if is_missing_table(e) {
        QUERY_FAILS.with(|c| c.set(c.get() + 1));
    } else {
        note(kind(e));
    }
}

/// What a failed query says about the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// an answer that will not change: a bad value, a missing column, a constraint, a trigger
    Refused,
    /// no writes are taken now
    Away,
    /// it may work at the next try (a deadlock, a dropped connection: `Db::unreachable` says more)
    Again,
    /// the pool is closed (`disconnect`, or its recycler task was dropped, as when the runtime it runs on
    /// ends): unlike a database that is away, it never comes back
    Closed,
}

pub fn kind(e: &mysql_async::Error) -> Kind {
    use mysql_async::{DriverError::PoolDisconnected, Error::Driver};
    if matches!(e, Driver(PoolDisconnected)) {
        return Kind::Closed;
    }
    let mysql_async::Error::Server(s) = e else {
        return Kind::Again;
    };
    match s.code {
        // disk or table full, out of memory or connections, shutting down, read only
        1021 | 1037 | 1038 | 1040 | 1041 | 1053 | 1114 | 1203 | 1226 | 1290 | 1836 | 1927 => {
            Kind::Away
        }
        // record changed, commit error, lock wait, lock table full, deadlock, query interrupted or timed out
        1020 | 1180 | 1205 | 1206 | 1213 | 1317 | 1969 => Kind::Again,
        _ => Kind::Refused,
    }
}

thread_local! {
    /// Failed queries on this thread so far (a zone is one thread).
    static QUERY_FAILS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A query failed: counted for the write-behind job that ran it (writer.rs retries a job that fails) and
/// for this thread.
pub fn note_fail() {
    note(Kind::Again);
}

/// A failure that running the job again cannot mend.
pub(crate) fn note_refused() {
    note(Kind::Refused);
}

/// The running job leaves its writes unmade (see `Fails::dropped`).
pub(crate) fn note_dropped() {
    let _ = WRITE_FAILS.try_with(|c| {
        let mut f = c.get();
        f.dropped += 1;
        c.set(f);
    });
}

fn note(kind: Kind) {
    let _ = WRITE_FAILS.try_with(|c| {
        let mut f = c.get();
        f.all += 1;
        f.refused += u32::from(kind == Kind::Refused);
        f.away += u32::from(kind == Kind::Away);
        f.closed |= kind == Kind::Closed;
        c.set(f);
    });
    let _ = ENTRY_FAILS.try_with(|c| c.set(c.get() + 1));
    QUERY_FAILS.with(|c| c.set(c.get() + 1));
}

/// A connection that could not be had: counted like a failed query, but not for a write-behind job
/// (whose own queries say whether it failed).
fn note_no_conn() {
    let _ = ENTRY_FAILS.try_with(|c| c.set(c.get() + 1));
    QUERY_FAILS.with(|c| c.set(c.get() + 1));
}

/// Counts on this thread the failures another thread met while it read for this one.
pub fn add_query_fails(n: u64) {
    QUERY_FAILS.with(|c| c.set(c.get() + n));
}

/// How many queries have failed on this thread: a count that moved across a read says the result may be
/// the empty default of a failed query and not what the tables hold.
pub fn query_fails() -> u64 {
    QUERY_FAILS.with(|c| c.get())
}

/// The Ok value, or (logged) the default the C++ gets from a failed query.
pub fn ok<T: Default>(r: R<T>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        note_err(&e);
        log!(Error, "MySQL query failed ({what}): {e}");
        T::default()
    })
}

/// Runs `read`, and says whether a query of it failed (a missing table is not one: it holds
/// nothing): its result is then not what the tables hold.
pub async fn unread<T>(read: impl std::future::Future<Output = T>) -> (T, bool) {
    ENTRY_FAILS
        .scope(std::cell::Cell::new(0), async {
            let v = read.await;
            (v, ENTRY_FAILS.with(|c| c.get()) != 0)
        })
        .await
}

impl Db {
    /// The pool of a process: how many connections it keeps (`min`), the most it opens (`max`) and how long it
    /// keeps an idle one above the minimum. mysql_async's own default closes a connection above the minimum the
    /// moment it comes back, so every burst of parallel reads (a zone-in has about 11) opened fresh connections
    /// and dropped them again: in the soak (50 bots) each of 5363 "database connection took N ms to get" was a
    /// connect and an authentication. The defaults here keep them for two minutes.
    pub fn pool_opts(c: &DbCfg) -> mysql_async::PoolOpts {
        const MIN: usize = 10;
        const MAX: usize = 100;
        const IDLE_SECS: u64 = 120;
        let min = if c.pool_min == 0 { MIN } else { c.pool_min };
        let max = if c.pool_max == 0 { MAX } else { c.pool_max }
            .max(min)
            .max(1);
        let idle = if c.pool_idle_secs == 0 {
            IDLE_SECS
        } else {
            c.pool_idle_secs
        };
        mysql_async::PoolOpts::default()
            .with_constraints(mysql_async::PoolConstraints::new(min, max).unwrap_or_default())
            // No COM_RESET_CONNECTION on every check-in: it cost a reset and a SET NAMES round trip per
            // use and emptied the prepared statement cache, so every query was prepared again (in the
            // soak 38% of the statements were SET NAMES). The library still rolls back an open
            // transaction on check-in, and nothing here sets session state (SET TRANSACTION without
            // SESSION covers only the next transaction).
            .with_reset_connection(false)
            .with_inactive_connection_ttl(std::time::Duration::from_secs(idle))
            .with_ttl_check_interval(std::time::Duration::from_secs((idle / 4).clamp(5, 30)))
    }

    /// The connection options of the configured database.
    pub fn connect_opts(c: &DbCfg) -> mysql_async::Opts {
        eq_db_repos::conn::opts(&c.host, c.port, &c.user, &c.pass, &c.name)
            .wait_timeout(None)
            .pool_opts(Self::pool_opts(c))
            .into()
    }

    pub fn connect(c: &DbCfg) -> Db {
        let opts = eq_db_repos::conn::opts(&c.host, c.port, &c.user, &c.pass, &c.name)
            .wait_timeout(None)
            .pool_opts(Self::pool_opts(c));
        Db {
            pool: Some(Pool::new(opts.clone())),
            prefix: String::new(),
            opts: Some(opts.into()),
            content: None,
        }
    }

    /// Scratch-table constructor; `test-support` lets downstream test suites use it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_prefix(pool: Pool, prefix: &str) -> Db {
        assert!(
            prefix.starts_with("zz_rustzone_")
                || prefix.starts_with("zz_rustitems_")
                || prefix.starts_with("zz_rusttrade_")
                || prefix.starts_with("zz_rustevolve_")
                || prefix == format!("zz_{}_", std::process::id())
        );
        Db {
            pool: Some(pool),
            prefix: prefix.into(),
            opts: None,
            content: None,
        }
    }

    /// Test pools: how a detached copy connects
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_opts(mut self, opts: mysql_async::Opts) -> Db {
        self.opts = Some(opts);
        self
    }

    /// No database at all: every query fails at once, as with the server down.
    #[cfg(any(test, feature = "test-support"))]
    pub fn none() -> Db {
        Db {
            pool: None,
            prefix: "zz_rustzone_".into(),
            opts: None,
            content: None,
        }
    }

    /// The same database through a pool of its own: for a thread (the quest engine's) that blocks on
    /// its own runtime while this one is blocked itself.
    pub fn detached(&self) -> Db {
        Db {
            pool: match (&self.opts, &self.pool) {
                (Some(o), _) => Some(Pool::new(o.clone())),
                (None, p) => p.clone(),
            },
            prefix: self.prefix.clone(),
            opts: self.opts.clone(),
            content: self.content.clone(),
        }
    }

    /// A connection that is not the pool's: its holder's alone until it is disconnected.
    pub async fn new_conn(&self) -> R<Conn> {
        match &self.opts {
            Some(o) => Conn::new(o.clone()).await,
            None => self.conn().await,
        }
    }

    /// The real name of a table (the scratch copy in tests), in the content schema for a content
    /// table when one is set (`content_db`).
    pub fn t(&self, table: &str) -> String {
        eq_db_repos::content_table(
            self.content.as_deref(),
            table,
            format!("{}{table}", self.prefix),
        )
    }

    /// WorldBoot::LoadDatabaseConnections / the zone's `content_db.Connect`: the content tables
    /// are read from `schema` on the same server. A content database the main connection cannot
    /// reach (another host, port or user) or an unusable name is refused: content stays in this
    /// database, and the reason is returned.
    pub fn with_content(mut self, main: &DbCfg, content: &DbCfg) -> Result<Db, (Db, String)> {
        // port 0: the MySQL default
        let port = |p: u16| if p == 0 { 3306 } else { p };
        // shortcut: a content database on another host, port or user is not opened: the content
        // tables are read from the main database; upgrade: a second pool and the content reads
        // routed to it
        if (
            content.host.as_str(),
            port(content.port),
            content.user.as_str(),
        ) != (main.host.as_str(), port(main.port), main.user.as_str())
        {
            return Err((
                self,
                format!(
                    "content_database [{}] is on another host, port or user than the main database, which this server cannot open: the content tables are read from the main database instead",
                    content.name
                ),
            ));
        }
        if !eq_db_repos::plain_schema_name(&content.name) {
            return Err((
                self,
                format!(
                    "content_database name [{}] is not a plain name",
                    content.name
                ),
            ));
        }
        self.content = Some(content.name.as_str().into());
        Ok(self)
    }

    /// The table's name without a schema (the scratch copy in tests): for INFORMATION_SCHEMA.
    pub fn bare(&self, table: &str) -> String {
        format!("{}{table}", self.prefix)
    }

    /// The schema a table is in, as SQL: the content schema as a string for a routed content
    /// table, else `DATABASE()`.
    pub fn schema_sql(&self, table: &str) -> String {
        match self.content.as_deref() {
            Some(sc) if eq_db_repos::CONTENT_TABLES.contains(&table) => format!("'{sc}'"),
            _ => "DATABASE()".into(),
        }
    }

    /// The content schema, when one is set.
    pub fn content_schema(&self) -> Option<&str> {
        self.content.as_deref()
    }

    /// no pool at all (a unit test's database)
    pub fn is_none(&self) -> bool {
        self.pool.is_none()
    }

    pub fn repo<T: Entity>(&self) -> Repo<T> {
        Repo::with_table(self.t(T::TABLE))
    }

    /// The server does not answer now (it is down, silent, or takes no more connections). Asked on a
    /// connection made for it: an idle one to a host that went silent still looks open. False without
    /// a pool.
    pub async fn unreachable(&self) -> bool {
        if self.pool.is_none() {
            return false;
        }
        let ping = async { self.own_conn().await?.ping().await };
        !matches!(tokio::time::timeout(PING_LIMIT, ping).await, Ok(Ok(())))
    }

    /// A connection outside the pool, for one that is held while other work needs the pool. A test
    /// database without connect options gives one of its pool.
    pub async fn own_conn(&self) -> R<Conn> {
        match &self.opts {
            Some(o) => Conn::new(o.clone()).await,
            None => self.conn().await,
        }
    }

    /// A connection of the pool. Some callers take none as nothing to do, without a word: a refusal is
    /// logged here with the caller's file and line, once a minute each.
    #[track_caller]
    pub fn conn(&self) -> impl Future<Output = R<Conn>> {
        let caller = Location::caller();
        async move {
            let c = self.quiet_conn().await;
            if let Err(e) = &c
                && let Some(n) = refusals_to_log(caller, Instant::now())
            {
                log!(
                    Error,
                    "No database connection at {caller} ({n} refused): {e}"
                );
            }
            c
        }
    }

    /// [`Db::conn`] for a caller that logs the failure itself.
    async fn quiet_conn(&self) -> R<Conn> {
        match &self.pool {
            Some(p) => {
                let t0 = std::time::Instant::now();
                let c = pool_conn(p).await;
                // a connection that took this long to get is a pool that is used up (or a new
                // connection that is slow): the zone loop waits like everyone else
                let ms = t0.elapsed().as_millis();
                if ms >= 50 {
                    crate::log!(Warning, "database connection took {ms} ms to get");
                }
                if c.is_err() {
                    // some readers take no connection as nothing to read, without a word
                    note_no_conn();
                }
                c
            }
            None => {
                note_no_conn();
                Err(mysql_async::DriverError::PoolDisconnected.into())
            }
        }
    }

    /// Database::LoadVariables (first load: every row; the C++ keys them lower case).
    pub async fn load_variables(&self) -> HashMap<String, String> {
        let r: R<Vec<Variables>> = async {
            let mut c = self.quiet_conn().await?;
            self.repo::<Variables>()
                .get_where(&mut c, "UNIX_TIMESTAMP(`ts`) >= 0")
                .await
        }
        .await;
        let l = ok(r, "LoadVariables");
        log!(
            Info,
            "Loaded [{}] Variable{}",
            l.len(),
            if l.len() != 1 { "s" } else { "" }
        );
        l.into_iter()
            .map(|e| (e.varname.to_lowercase(), e.value))
            .collect()
    }

    /// `CHECKSUM TABLE` of each of `tables`, in their order: what tells whether any of them changed since
    /// they were last read (the content the zones of one process share, see `host::ContentCache`). `None`
    /// when there is no database, the query fails or a table does not exist: nothing can be said then.
    /// The server scans the tables for it, which costs far less than reading and parsing their rows.
    pub async fn table_checksums(&self, tables: &[&str]) -> Option<Vec<u64>> {
        if self.pool.is_none() || tables.is_empty() {
            return None;
        }
        let names: Vec<String> = tables.iter().map(|t| format!("`{}`", self.t(t))).collect();
        let rows = self
            .raw_ok(&format!("CHECKSUM TABLE {}", names.join(", ")))
            .await?;
        if rows.len() != tables.len() {
            return None;
        }
        // (Table, Checksum); the checksum is NULL for a table that does not exist
        rows.iter()
            .map(|r| {
                let c = r.get(1)?.as_ref()?;
                std::str::from_utf8(c).ok()?.parse::<u64>().ok()
            })
            .collect()
    }

    /// A write the player has already paid for, tried three times while it cannot have been made: no
    /// connection, or the server undid it (deadlock, lock wait). So `x = x + n` is safe here.
    pub async fn exec_paid(&self, sql: &str) {
        let started = std::time::Instant::now();
        let mut attempt = 1;
        loop {
            let (e, unmade) = match self.quiet_conn().await {
                Err(e) => (e, true),
                Ok(mut c) => match eq_db_repos::repo::query_affected(&mut c, sql).await {
                    Ok(_) => return,
                    Err(e) => {
                        let unmade =
                            matches!(e, mysql_async::Error::Server(_)) && kind(&e) == Kind::Again;
                        (e, unmade)
                    }
                },
            };
            // a slow failure (a lock wait runs out after 50 s) is not tried again: the zone waits
            if !unmade || attempt == 3 || started.elapsed().as_secs() >= 1 {
                return ok(Err(e), sql);
            }
            attempt += 1;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// Runs a write: false (logged) when it failed. Without a database at all, as in the unit
    /// tests, there is nothing to write.
    pub async fn wrote(&self, sql: &str) -> bool {
        self.raw_ok(sql).await.is_some() || self.is_none()
    }

    /// One raw text-protocol query (rows as byte cells, NULL = None), logged on failure.
    pub async fn raw(&self, sql: &str) -> Vec<Vec<Option<Vec<u8>>>> {
        self.raw_ok(sql).await.unwrap_or_default()
    }

    /// `raw`, with None when the query fails (`!results.Success()`).
    pub async fn raw_ok(&self, sql: &str) -> Option<Vec<Vec<Option<Vec<u8>>>>> {
        let r: R<Vec<mysql_async::Row>> = async {
            let mut c = self.quiet_conn().await?;
            query_raw(&mut c, sql).await
        }
        .await;
        let rows = match r {
            Ok(rows) => rows,
            Err(e) => {
                // (a table that does not exist: `note_err`)
                note_err(&e);
                log!(Error, "MySQL query failed ({sql}): {e}");
                return None;
            }
        };
        Some(
            rows.into_iter()
                .map(|row| {
                    row.unwrap()
                        .into_iter()
                        .map(|v| match v {
                            mysql_async::Value::NULL => None,
                            mysql_async::Value::Bytes(b) => Some(b),
                            other => Some(other.as_sql(true).into_bytes()),
                        })
                        .collect()
                })
                .collect(),
        )
    }
}

/// A text cell as the C++ sees `row[i]` (NULL = None).
pub fn cell(row: &[Option<Vec<u8>>], i: usize) -> Option<String> {
    row.get(i)
        .and_then(|c| c.as_deref())
        .map(eq_db_repos::latin1_decode)
}

/// `Strings::ToUnsignedInt(row[i])` (a NULL cell is 0 as well)
pub fn cell_u32(row: &[Option<Vec<u8>>], i: usize) -> u32 {
    row.get(i)
        .and_then(|c| c.as_deref())
        .map_or(0, eq_db_repos::cparse::strtoul)
}

#[cfg(test)]
mod unreachable_tests {
    /// The pool holds an open connection to a server that went silent: it is unreachable all the same.
    #[tokio::test]
    async fn a_server_that_went_silent_is_unreachable() {
        crate::itest::with_scratch(&[], |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            assert!(through.raw_ok("SELECT 1").await.is_some());
            assert!(!through.unreachable().await);
            faults
                .silent
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let gone =
                tokio::time::timeout(std::time::Duration::from_secs(10), through.unreachable())
                    .await;
            assert_eq!(gone, Ok(true));
        })
        .await;
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    /// No server is needed: a closed pool never asks one.
    #[tokio::test]
    async fn a_closed_pool_is_told_apart_from_an_outage() {
        let pool = mysql_async::Pool::new(mysql_async::Opts::default());
        pool.clone().disconnect().await.unwrap();
        let e = pool.get_conn().await.err().unwrap();
        assert_eq!(kind(&e), Kind::Closed);
    }

    /// Only a server with no room is waited for, only inside `waiting`, and only once.
    #[tokio::test]
    async fn a_full_server_is_waited_for_off_the_loop_only() {
        use std::sync::atomic::Ordering::SeqCst;
        let code = |r: R<Conn>| match r {
            Err(mysql_async::Error::Server(s)) => s.code,
            r => panic!("{:?}", r.map(|_| ())),
        };
        // on the zone loop: fails at once
        let (db, asked) = crate::itest::full_db(1040, usize::MAX).await;
        assert_eq!(code(db.conn().await), 1040);
        assert_eq!(asked.load(SeqCst), 1);
        // asked again while full (1040, 1203 and 1226), not for any other error
        for full in [1040, 1203, 1226] {
            let (db, asked) = crate::itest::full_db(full, 2).await;
            let (r, gave_up) = waiting(db.conn()).await;
            assert_eq!((code(r), gave_up, asked.load(SeqCst)), (1045, false, 3));
        }
        // given up after the limit; the next query of the same work does not wait again
        let (db, asked) = crate::itest::full_db(1040, usize::MAX).await;
        let (_, gave_up) = waiting(async {
            assert_eq!(code(db.conn().await), 1040);
            let before = asked.load(SeqCst);
            assert!(before > 3);
            assert_eq!(code(db.conn().await), 1040);
            assert_eq!(asked.load(SeqCst), before + 1);
        })
        .await;
        assert!(gave_up);
    }

    #[tokio::test]
    async fn a_refused_connection_is_logged_for_its_caller_once_a_minute() {
        let db = Db::none();
        let at = line!() + 1;
        db.conn().await.err();
        let lines = || REFUSALS.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            lines()
                .keys()
                .any(|l| (l.file(), l.line()) == (file!(), at))
        );
        let (here, t) = (Location::caller(), Instant::now());
        let after = |secs| t + std::time::Duration::from_secs(secs);
        assert_eq!(refusals_to_log(here, t), Some(1));
        assert_eq!(refusals_to_log(here, after(59)), None);
        assert_eq!(refusals_to_log(here, after(60)), Some(2));
    }

    #[test]
    fn the_pool_keeps_idle_connections_and_takes_its_size_from_the_config() {
        // unset: the upstream-sized pool, but an idle connection is kept (the library's default closes it at once)
        let p = Db::pool_opts(&DbCfg::default());
        assert_eq!((p.constraints().min(), p.constraints().max()), (10, 100));
        assert!(!p.reset_connection());
        assert_eq!(
            p.inactive_connection_ttl(),
            std::time::Duration::from_secs(120)
        );
        // set in server.database
        let c: serde_json::Value = serde_json::json!({
            "pool_min": 24, "pool_max": "48", "pool_idle_seconds": 300
        });
        let cfg = crate::config::Config::from_json(
            &serde_json::json!({ "server": { "database": c } }),
            std::path::Path::new("."),
        );
        let p = Db::pool_opts(&cfg.db);
        assert_eq!((p.constraints().min(), p.constraints().max()), (24, 48));
        assert_eq!(
            p.inactive_connection_ttl(),
            std::time::Duration::from_secs(300)
        );
        // a maximum under the minimum is raised to it
        let p = Db::pool_opts(&DbCfg {
            pool_min: 30,
            pool_max: 5,
            ..Default::default()
        });
        assert_eq!((p.constraints().min(), p.constraints().max()), (30, 30));
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;

    fn cfg(host: &str, user: &str, name: &str) -> DbCfg {
        DbCfg {
            host: host.into(),
            port: 3306,
            user: user.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    /// The zone's content_db: without a content database every table keeps its name; with one on
    /// the same server the content tables are read from its schema; one on another server is
    /// refused and nothing changes. Before, a content database was only warned about.
    #[test]
    fn content_tables_are_named_in_the_content_schema() {
        let main = cfg("db", "eq", "peq");
        let db = Db::none();
        assert_eq!(db.t("items"), "zz_rustzone_items");
        let db = db
            .with_content(&main, &cfg("db", "eq", "content"))
            .ok()
            .unwrap();
        assert_eq!(db.t("items"), "`content`.`zz_rustzone_items`");
        assert_eq!(db.t("character_data"), "zz_rustzone_character_data");
        assert_eq!(
            (db.bare("npc_types"), db.schema_sql("npc_types")),
            ("zz_rustzone_npc_types".to_string(), "'content'".to_string())
        );
        assert_eq!(db.detached().t("spawn2"), "`content`.`zz_rustzone_spawn2`");
        let other = Db::none().with_content(&main, &cfg("elsewhere", "eq", "content"));
        let Err((db, why)) = other else {
            panic!("another server is refused")
        };
        assert!(why.contains("another host"));
        assert_eq!(db.t("items"), "zz_rustzone_items");
        assert!(
            Db::none()
                .with_content(&main, &cfg("db", "eq", "bad-name"))
                .is_err()
        );
    }

    /// A content read through the qualified name: the scratch copy of `zone`, named in this very
    /// schema as the content schema, is found.
    #[tokio::test]
    async fn content_reads_go_through_the_schema() {
        crate::itest::with_scratch(&[("zone", "zoneidnumber = 2")], |db| async move {
            use mysql_async::prelude::Queryable;
            let schema: Option<String> = db
                .conn()
                .await
                .unwrap()
                .query_first("SELECT DATABASE()")
                .await
                .unwrap();
            let main = cfg("h", "u", "main");
            let db = db
                .with_content(&main, &cfg("h", "u", &schema.unwrap()))
                .ok()
                .unwrap();
            let rows = db
                .raw(&format!(
                    "SELECT short_name FROM {} WHERE zoneidnumber = 2",
                    db.t("zone")
                ))
                .await;
            assert_eq!(rows.len(), 1);
        })
        .await;
    }
}
