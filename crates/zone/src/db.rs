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
}

tokio::task_local! {
    /// Failed queries seen by the running write-behind job (writer.rs retries a job that fails).
    pub static WRITE_FAILS: std::cell::Cell<u32>;
}

thread_local! {
    /// Failed queries on this thread so far (a zone is one thread).
    static QUERY_FAILS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A query failed: counted for the write-behind job that ran it (writer.rs retries a job that fails) and
/// for this thread.
pub fn note_fail() {
    let _ = WRITE_FAILS.try_with(|c| c.set(c.get() + 1));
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
        note_fail();
        log!(Error, "MySQL query failed ({what}): {e}");
        T::default()
    })
}

impl Db {
    /// The connection options of the configured database.
    pub fn connect_opts(c: &DbCfg) -> mysql_async::Opts {
        eq_db_repos::conn::opts(&c.host, c.port, &c.user, &c.pass, &c.name)
            .wait_timeout(None)
            .into()
    }

    pub fn connect(c: &DbCfg) -> Db {
        let opts =
            eq_db_repos::conn::opts(&c.host, c.port, &c.user, &c.pass, &c.name).wait_timeout(None);
        Db {
            pool: Some(Pool::new(opts.clone())),
            prefix: String::new(),
            opts: Some(opts.into()),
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
        }
    }

    /// The real name of a table (the scratch copy in tests).
    pub fn t(&self, table: &str) -> String {
        format!("{}{table}", self.prefix)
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
                    QUERY_FAILS.with(|c| c.set(c.get() + 1));
                }
                c
            }
            None => {
                QUERY_FAILS.with(|c| c.set(c.get() + 1));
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
                note_fail();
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
