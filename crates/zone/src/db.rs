//! The zone's database (ZoneDatabase `database` and `content_db`). Queries go through the generated
//! eq-db-repos tables. Like DBcore::QueryDatabase, a failed query never stops the zone: it is
//! logged and the caller sees what the C++ sees for an empty result (NewEntity, an empty list, 0).

use std::collections::HashMap;

use eq_db_repos::repo::query_raw;
use eq_db_repos::tables::variables::Variables;
use eq_db_repos::{Entity, Repo};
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

tokio::task_local! {
    /// Failed queries seen by the running write-behind job (writer.rs retries a job that fails).
    pub static WRITE_FAILS: std::cell::Cell<u32>;
}

tokio::task_local! {
    /// Failed queries of the running zone entry read task (zone_entry.rs): a count of its own, so a
    /// query that fails elsewhere in the zone while it reads is not laid at its door. A query on a
    /// table that does not exist is not counted (`note_err`).
    pub static ENTRY_FAILS: std::cell::Cell<u32>;
}

tokio::task_local! {
    /// The failed queries of the reads `reads` runs: (any, a missing table too; a passing one).
    static READ_FAILS: std::cell::Cell<(bool, bool)>;
}

/// A failure a second try can pass: the connection, a deadlock, a server that is busy or going
/// down. What else the server says about a statement (no such table or column, a value too long)
/// is there at the next try too, and a lock wait timeout has been waited for already.
pub fn is_passing(e: &mysql_async::Error) -> bool {
    match e {
        mysql_async::Error::Server(s) => matches!(
            s.code,
            1021 | 1037 | 1038 | 1040 | 1041 | 1053 | 1203 | 1213 | 1226 | 1317 | 1927
        ),
        _ => true,
    }
}

/// The server refused the statement for a passing reason: nothing of it happened.
pub fn is_rejected(e: &mysql_async::Error) -> bool {
    matches!(e, mysql_async::Error::Server(_)) && is_passing(e)
}

fn note_read(passing: bool) {
    let _ = READ_FAILS.try_with(|c| c.set((true, c.get().1 || passing)));
}

/// Runs `read`: `None` when every query of it answered, else whether another try can help. A
/// query on a missing table is a failed one here.
pub async fn reads<T>(read: impl std::future::Future<Output = T>) -> (T, Option<bool>) {
    READ_FAILS
        .scope(std::cell::Cell::new((false, false)), async {
            let v = read.await;
            let (failed, passing) = READ_FAILS.with(|c| c.get());
            (v, failed.then_some(passing))
        })
        .await
}

/// `read_whole!(op)`: what `op` read (made anew for each try) and whether it is the whole of it,
/// after up to three tries while it fails for a passing reason.
macro_rules! read_whole {
    ($op:expr) => {{
        let mut attempt = 1;
        loop {
            let (v, failed) = $crate::db::reads($op).await;
            if failed != Some(true) || attempt == 3 {
                break (v, failed.is_none());
            }
            attempt += 1;
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }};
}
pub(crate) use read_whole;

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
    note_read(!is_missing_table(e) && is_passing(e));
    if is_missing_table(e) {
        QUERY_FAILS.with(|c| c.set(c.get() + 1));
    } else {
        note_fail();
    }
}

thread_local! {
    /// Failed queries on this thread so far (a zone is one thread).
    static QUERY_FAILS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A query failed: counted for the write-behind job that ran it (writer.rs retries a job that fails) and
/// for this thread.
pub fn note_fail() {
    let _ = WRITE_FAILS.try_with(|c| c.set(c.get() + 1));
    let _ = ENTRY_FAILS.try_with(|c| c.set(c.get() + 1));
    QUERY_FAILS.with(|c| c.set(c.get() + 1));
}

/// A connection that could not be had: counted like a failed query, but not for a write-behind job
/// (whose own queries say whether it failed).
fn note_no_conn() {
    note_read(true);
    let _ = ENTRY_FAILS.try_with(|c| c.set(c.get() + 1));
    QUERY_FAILS.with(|c| c.set(c.get() + 1));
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

/// `retry!(what, op)` runs `op` (an `R<T>` future, made anew for each try) up to three times while
/// it fails for a passing reason: a deadlock or a dropped connection. `Some` its value; `None`
/// when the last try failed, which is counted (`note_err`) and logged. Only for a write that is
/// safe to repeat: after a lost reply it may have been applied. No further try after a second has
/// passed (the zone loop waits). (A macro: an async closure here is not `Send`.)
macro_rules! retry {
    ($what:expr, $op:expr) => {
        $crate::db::retry_if!($what, $crate::db::is_passing, $op)
    };
}
pub(crate) use retry;

/// `retry!` for a write that must not happen twice (`x = x + n`, a new row): tried again only
/// when the server refused the statement, which certainly changed nothing.
macro_rules! retry_rejected {
    ($what:expr, $op:expr) => {
        $crate::db::retry_if!($what, $crate::db::is_rejected, $op)
    };
}
pub(crate) use retry_rejected;

macro_rules! retry_if {
    ($what:expr, $again:expr, $op:expr) => {{
        let started = std::time::Instant::now();
        let mut attempt = 1;
        loop {
            match $op.await {
                Ok(v) => break Some(v),
                Err(e) if attempt < 3 && $again(&e) && started.elapsed().as_secs() < 1 => {
                    attempt += 1;
                    // jitter: two that deadlocked must not meet again
                    let pause = 200 + ::rand::random::<u64>() % 200;
                    tokio::time::sleep(std::time::Duration::from_millis(pause)).await;
                }
                Err(e) => {
                    $crate::db::note_err(&e);
                    $crate::log!(Error, "MySQL query failed ({}): {e}", $what);
                    break None;
                }
            }
        }
    }};
}
pub(crate) use retry_if;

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
            // soak 38% of the statements were SET NAMES). The library rolls back on check-in only
            // a transaction its `start_transaction` began: a plain `START TRANSACTION` must be ended
            // (or the connection dropped) by whoever sent it. Nothing here sets session state (SET
            // TRANSACTION without SESSION covers only the next transaction).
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

    /// `self` behind a door that refuses the first connection made through it.
    #[cfg(test)]
    pub(crate) async fn refused_once(&self) -> Db {
        let real = self.opts.clone().expect("a database");
        let to = format!("{}:{}", real.ip_or_hostname(), real.tcp_port());
        let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = door.local_addr().unwrap().port();
        tokio::spawn(async move {
            drop(door.accept().await);
            while let Ok((mut from, _)) = door.accept().await {
                let to = to.clone();
                tokio::spawn(async move {
                    let mut server = tokio::net::TcpStream::connect(to).await?;
                    tokio::io::copy_bidirectional(&mut from, &mut server).await
                });
            }
        });
        let opts = mysql_async::OptsBuilder::from_opts(real)
            .ip_or_hostname("127.0.0.1")
            .tcp_port(port)
            .prefer_socket(false);
        Db {
            pool: Some(Pool::new(opts)),
            ..self.clone()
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

    pub async fn conn(&self) -> R<Conn> {
        match &self.pool {
            Some(p) => {
                let t0 = std::time::Instant::now();
                let c = p.get_conn().await;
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
            let mut c = self.conn().await?;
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

    /// A write that is safe to repeat (it sets, replaces or deletes), tried three times: the rows it
    /// changed, None (logged) when it failed.
    pub async fn exec(&self, sql: &str) -> Option<u64> {
        retry!(sql, async {
            let mut c = self.conn().await?;
            eq_db_repos::repo::query_affected(&mut c, sql).await
        })
    }

    /// `conn` for a write that must not happen twice: no statement has gone out yet, so any
    /// passing failure to connect is tried again.
    pub async fn conn_retried(&self) -> R<Conn> {
        let started = std::time::Instant::now();
        let mut attempt = 1;
        loop {
            match self.conn().await {
                Err(e) if attempt < 3 && is_passing(&e) && started.elapsed().as_secs() < 1 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
                r => return r,
            }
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
            let mut c = self.conn().await?;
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
mod retry_tests {
    fn refused(code: u16) -> mysql_async::Error {
        mysql_async::Error::Server(mysql_async::ServerError {
            code,
            message: "test".into(),
            state: "HY000".into(),
        })
    }

    /// Runs a write that fails once with `e`, and says how often it ran and whether it got through.
    async fn once(rejected_only: bool, e: mysql_async::Error) -> (u32, bool) {
        let (mut tries, mut e) = (0, Some(e));
        let mut run = async || {
            tries += 1;
            e.take().map_or(Ok(()), Err)
        };
        let got = if rejected_only {
            retry_rejected!("test", run())
        } else {
            retry!("test", run())
        };
        (tries, got.is_some())
    }

    #[tokio::test]
    async fn what_is_tried_again() {
        let lost = || mysql_async::Error::from(std::io::Error::other("the reply was lost"));
        // a deadlock: nothing happened, the second try gets through
        assert_eq!(once(false, refused(1213)).await, (2, true));
        assert_eq!(once(true, refused(1213)).await, (2, true));
        // a lost reply: only a write that is safe to repeat
        assert_eq!(once(false, lost()).await, (2, true));
        assert_eq!(once(true, lost()).await, (1, false));
        // an unknown column, a value too long, a lock wait already waited for
        for code in [1054, 1406, 1205] {
            assert_eq!(once(false, refused(code)).await, (1, false), "{code}");
        }
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;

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
