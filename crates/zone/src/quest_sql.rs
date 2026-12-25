//! The server side of the scripts' `Database` class (zone/lua_database.cpp, zone/quest_db.cpp, via
//! `QuestHost::sql_open`): the connection of a `Database` object and the statements on it, so that
//! transactions, locks, variables and temporary tables hold. Scripts are server-authored; nothing a client
//! sends reaches this.
//!
//! C++ plain `Database()` is the zone's own connection; here the plain objects share one that is apart from
//! the zone's, so a script never holds the zone's work up.
//!
//! The C++ runs one zone per process; here many zones share the database's connection limit. So a connection
//! outside a transaction closes after `IDLE_CLOSE` and opens again at the next statement, and the process
//! holds at most `MAX_CONNS`. The shared one is only kept past its handler while at most half of those are
//! in use, so zones at rest never fill the cap. shortcut: a closed connection's variables, temporary tables and named locks
//! are gone; keep such connections open if a script needs them across events.
//!
//! Values follow the C++: the small numeric columns (tiny, short, int24, long, float, double) are
//! numbers, 64-bit integers, bit, time and date columns text, the rest the raw bytes.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eq_quest_lua::{SqlConn, SqlParam, SqlReply, SqlSession, SqlVal};
use mysql_async::consts::ColumnType as T;
use mysql_async::consts::StatusFlags;
use mysql_async::prelude::Queryable;
use mysql_async::{Params, Value};

use crate::db::Db;

fn param(p: SqlParam) -> Value {
    match p {
        SqlParam::Null => Value::NULL,
        SqlParam::Bool(b) => Value::Int(i64::from(b)),
        SqlParam::Num(n) if n.fract() == 0.0 && n.abs() < 9e15 => Value::Int(n as i64),
        SqlParam::Num(n) => Value::Double(n),
        SqlParam::Str(s) => Value::Bytes(s),
    }
}

fn cell(v: Value, ty: T) -> SqlVal {
    let numeric = matches!(
        ty,
        T::MYSQL_TYPE_TINY
            | T::MYSQL_TYPE_SHORT
            | T::MYSQL_TYPE_INT24
            | T::MYSQL_TYPE_LONG
            | T::MYSQL_TYPE_FLOAT
            | T::MYSQL_TYPE_DOUBLE
    );
    match v {
        Value::NULL => SqlVal::Null,
        Value::Int(i) if numeric => SqlVal::Num(i as f64),
        Value::UInt(u) if numeric => SqlVal::Num(u as f64),
        Value::Float(f) if numeric => SqlVal::Num(f64::from(f)),
        Value::Double(d) if numeric => SqlVal::Num(d),
        Value::Bytes(b) if numeric => SqlVal::Num(
            String::from_utf8_lossy(&b)
                .trim()
                .parse::<f64>()
                .unwrap_or(0.0),
        ),
        Value::Bytes(b) => SqlVal::Str(b),
        // the rest (64-bit integers, dates and times) as the text of the value
        other => SqlVal::Str(other.as_sql(true).trim_matches('\'').as_bytes().to_vec()),
    }
}

/// `PreparedStmt::GetStmtError`: `(errno) [message] for query [query]`.
fn stmt_error(stage: &str, e: mysql_async::Error, query: &str) -> String {
    use mysql_async::Error;
    match e {
        Error::Server(e) => format!(
            "{stage} error: ({}) [{}] for query [{query}]",
            e.code, e.message
        ),
        e => format!("{stage} error: [{e}] for query [{query}]"),
    }
}

async fn run_on<C: Queryable>(
    conn: &mut C,
    q: &str,
    params: Vec<SqlParam>,
) -> Result<SqlReply, String> {
    let given = params.len();
    let params = if params.is_empty() {
        Params::Empty
    } else {
        Params::Positional(params.into_iter().map(param).collect())
    };
    let stmt = conn
        .prep(q)
        .await
        .map_err(|e| stmt_error("Prepare", e, q))?;
    // `PreparedStmt::CheckArgs`; the driver's own check would close the connection
    let (got, want) = (given, usize::from(stmt.num_params()));
    if got != want {
        return Err(format!(
            "Bad arg count (got {got}, expected {want}) for [{q}]"
        ));
    }
    let mut res = conn
        .exec_iter(stmt, params)
        .await
        .map_err(|e| stmt_error("Execute", e, q))?;
    let cols: Vec<(String, T)> = res
        .columns()
        .map(|c| {
            c.iter()
                .map(|c| (c.name_str().to_string(), c.column_type()))
                .collect()
        })
        .unwrap_or_default();
    let (affected, insert_id) = (res.affected_rows(), res.last_insert_id().unwrap_or(0));
    let rows: Vec<mysql_async::Row> = res.collect().await.map_err(|e| stmt_error("Fetch", e, q))?;
    Ok(SqlReply {
        columns: cols.iter().map(|c| c.0.clone()).collect(),
        rows: rows
            .into_iter()
            .map(|r| {
                r.unwrap()
                    .into_iter()
                    .zip(cols.iter())
                    .map(|(v, (_, t))| cell(v, *t))
                    .collect()
            })
            .collect(),
        affected,
        insert_id,
    })
}

/// `LogMySQLError` of what a script is about to be given.
fn logged<R>(r: Result<R, String>) -> Result<R, String> {
    r.inspect_err(|e| eq_log::log!(General, MySQLError, "{e}"))
}

/// A new connection to `conn`. The error text is `QuestDB`'s; the driver's reason goes to the log only.
async fn connect(db: &Db, conn: &SqlConn) -> Result<mysql_async::Conn, String> {
    let (failed, r) = match conn {
        SqlConn::Custom {
            host,
            user,
            pass,
            name,
            port,
        } => {
            let failed = format!("Failed to connect to db [{host}:{port}]");
            let Ok(p) = u16::try_from(*port) else {
                return logged(Err(failed));
            };
            let opts = eq_db_repos::conn::opts(host, p, user, pass, name);
            (failed, mysql_async::Conn::new(opts).await)
        }
        SqlConn::Default | SqlConn::Content => {
            let content = *conn == SqlConn::Content;
            let r = async {
                let mut c = db.new_conn().await?;
                if content && let Some(schema) = db.content_schema() {
                    c.query_drop(format!("USE `{schema}`")).await?;
                }
                Ok(c)
            }
            .await;
            (
                format!("Failed to connect to db type [{}]", u8::from(content)),
                r,
            )
        }
    };
    logged(r.map_err(|e: mysql_async::Error| {
        eq_log::log!(General, MySQLError, "{failed}: {e}");
        failed
    }))
}

/// A connection idle this long is pinged before use (the database may have restarted).
const PING_AFTER: Duration = Duration::from_secs(1);
/// A connection outside a transaction is closed when it was idle this long.
pub const IDLE_CLOSE: Duration = Duration::from_secs(10);
/// The script connections of the whole process, well below what the zones' save pools need.
const MAX_CONNS: usize = 32;
const CAP_WAIT: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

static OPEN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The sessions of this script thread, for `sweep`.
    static LIVE: RefCell<Vec<Weak<Session>>> = const { RefCell::new(Vec::new()) };
    /// Counts the outermost handlers this thread has finished.
    static HANDLER: Cell<u64> = const { Cell::new(0) };
}

/// The outermost handler returned: the connections it used may make way for others.
pub fn handler_done() {
    HANDLER.with(|h| h.set(h.get() + 1));
}

/// One of the `MAX_CONNS`, given back when the connection goes.
struct Slot(&'static AtomicUsize);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Closes this thread's connections that are outside a transaction and idle for `idle`. True when a
/// connection is still open.
pub fn sweep(idle: Duration) -> bool {
    close_where(|s| s.used.get().elapsed() >= idle)
}

/// Closes this thread's connections outside a transaction that `may` go; true when one is still open.
fn close_where(may: impl Fn(&Session) -> bool) -> bool {
    let live: Vec<_> = LIVE.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|w| w.strong_count() > 0);
        l.iter().filter_map(Weak::upgrade).collect()
    });
    let mut open = false;
    for s in live {
        if !s.in_tx.get() && may(&s) {
            s.disconnect();
        }
        open |= s.conn.try_borrow().map_or(true, |c| c.is_some());
    }
    open
}

pub struct Session {
    rt: Rc<tokio::runtime::Runtime>,
    db: Db,
    target: SqlConn,
    shared: bool,
    conn: RefCell<Option<(mysql_async::Conn, Slot)>>,
    cap: &'static AtomicUsize,
    used: Cell<Instant>,
    /// `HANDLER` at the last use
    handler: Cell<u64>,
    /// the server's status: in a transaction, or `autocommit` off
    in_tx: Cell<bool>,
    /// the connection was lost in a transaction the script has not ended yet
    lost: Cell<bool>,
    closed: Cell<bool>,
}

impl Session {
    fn new(
        rt: Rc<tokio::runtime::Runtime>,
        db: Db,
        target: SqlConn,
        shared: bool,
        cap: &'static AtomicUsize,
    ) -> Rc<Session> {
        let s = Rc::new(Session {
            rt,
            db,
            target,
            shared,
            conn: RefCell::new(None),
            cap,
            used: Cell::new(eq_clock::real::now()),
            handler: Cell::new(0),
            in_tx: Cell::new(false),
            lost: Cell::new(false),
            closed: Cell::new(false),
        });
        LIVE.with(|l| l.borrow_mut().push(Rc::downgrade(&s)));
        s
    }

    /// The shared connection, opened at its first statement.
    pub fn shared(rt: Rc<tokio::runtime::Runtime>, db: Db, target: SqlConn) -> Rc<Session> {
        Self::new(rt, db, target, true, &OPEN)
    }

    /// A `Database` with a connection of its own, opened now.
    pub fn own(
        rt: Rc<tokio::runtime::Runtime>,
        db: Db,
        target: SqlConn,
    ) -> Result<Rc<Session>, String> {
        let s = Self::new(rt, db, target, false, &OPEN);
        s.open()?;
        Ok(s)
    }

    fn touch(&self) {
        self.used.set(eq_clock::real::now());
        self.handler.set(HANDLER.get());
    }

    /// A place under the cap: what earlier handlers of this thread left idle makes way (never a connection of
    /// the running one, whose variables and temporary tables would go), then a short wait for the others'.
    fn slot(&self) -> Result<Slot, String> {
        let start = eq_clock::real::now();
        let mut swept = false;
        loop {
            if self.cap.fetch_add(1, Ordering::Relaxed) < MAX_CONNS {
                return Ok(Slot(self.cap));
            }
            drop(Slot(self.cap));
            if !swept {
                swept = true;
                close_where(|s| s.handler.get() != HANDLER.get());
            } else if start.elapsed() >= CAP_WAIT {
                return logged(Err(format!(
                    "Failed to connect to db: {MAX_CONNS} script connections are open"
                )));
            } else {
                eq_clock::real::thread_sleep(Duration::from_millis(50));
            }
        }
    }

    fn open(&self) -> Result<(), String> {
        let slot = self.slot()?;
        let c = self.rt.block_on(async {
            eq_clock::real::timeout(CONNECT_TIMEOUT, connect(&self.db, &self.target))
                .await
                .unwrap_or_else(|_| logged(Err("Failed to connect to db: timed out".into())))
        })?;
        *self.conn.borrow_mut() = Some((c, slot));
        self.touch();
        Ok(())
    }

    /// The server rolls an open transaction back and frees the locks.
    fn disconnect(&self) {
        let taken = self.conn.try_borrow_mut().ok().and_then(|mut c| c.take());
        if let Some((c, _slot)) = taken {
            let _ = self.rt.block_on(c.disconnect());
        }
        self.in_tx.set(false);
    }

    /// The end of the outermost handler, for the shared connection: what was left open is rolled back, and with
    /// more than half of the cap in use the connection is given up.
    pub fn end_event(&self) {
        if !self.shared {
            return;
        }
        if self.in_tx.get() || self.lost.get() {
            eq_log::log!(
                General,
                MySQLError,
                "a quest script left a transaction open on Database(): rolled back"
            );
            self.disconnect();
            self.lost.set(false);
        } else if self.cap.load(Ordering::Relaxed) > MAX_CONNS / 2 {
            self.disconnect();
        }
    }

    /// `status`: the server's status flags follow `f`. Not after a prepare alone, whose reply the driver
    /// reads as an OK packet with nonsense for flags.
    fn with<R>(
        &self,
        status: bool,
        f: impl AsyncFnOnce(&mut mysql_async::Conn) -> Result<R, String>,
    ) -> Result<R, String> {
        if self.closed.get() {
            return logged(Err("Failed to connect to db: the Database is closed".into()));
        }
        if self.lost.get() {
            return logged(Err(LOST.into()));
        }
        // a restarted database: the connection is made again. Not inside a transaction, whose statements
        // would then run one by one.
        if !self.in_tx.get() && self.used.get().elapsed() >= PING_AFTER {
            let mut conn = self.conn.borrow_mut();
            if let Some((c, _)) = conn.as_mut()
                && self.rt.block_on(c.ping()).is_err()
            {
                *conn = None;
            }
        }
        if self.conn.borrow().is_none() {
            self.open()?;
        }
        let mut conn = self.conn.borrow_mut();
        self.rt.block_on(async {
            let (c, _) = conn.as_mut().ok_or("Failed to connect to db")?;
            let r = f(c).await;
            self.touch();
            // an error's packet carries no status; a ping's answer does
            if r.is_err() && c.ping().await.is_err() {
                *conn = None;
                self.lost.set(self.in_tx.replace(false));
            } else if (status || r.is_err())
                && let Some(ok) = c.last_ok_packet()
            {
                let f = ok.status_flags();
                self.in_tx.set(
                    f.contains(StatusFlags::SERVER_STATUS_IN_TRANS)
                        || !f.contains(StatusFlags::SERVER_STATUS_AUTOCOMMIT),
                );
            }
            logged(r)
        })
    }
}

const LOST: &str =
    "Failed to connect to db: the connection was lost in a transaction; ROLLBACK first";

/// `rollback` or `commit`, to end a lost transaction with.
fn ends_tx(query: &str) -> Option<bool> {
    let q = query.trim().trim_end_matches(';').to_ascii_lowercase();
    match q.as_str() {
        "rollback" => Some(true),
        "commit" => Some(false),
        _ => None,
    }
}

impl SqlSession for Session {
    fn prepare(&self, query: &str) -> Result<(), String> {
        // `db:prepare("ROLLBACK"):execute()` must get through to `execute`
        if self.lost.get() && ends_tx(query).is_some() {
            return Ok(());
        }
        self.with(false, async |c| {
            c.prep(query)
                .await
                .map(drop)
                .map_err(|e| stmt_error("Prepare", e, query))
        })
    }

    fn execute(&self, query: &str, params: Vec<SqlParam>) -> Result<SqlReply, String> {
        if self.lost.get() {
            // the script ends the lost transaction: nothing of it is there, so only ROLLBACK succeeds
            match ends_tx(query) {
                Some(true) => {
                    self.lost.set(false);
                    return Ok(SqlReply::default());
                }
                Some(false) => self.lost.set(false),
                None => {}
            }
            return logged(Err(LOST.into()));
        }
        self.with(true, async |c| run_on(c, query, params).await)
    }

    fn close(&self) {
        if !self.shared {
            self.closed.set(true);
            self.lost.set(false);
            self.disconnect();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DbCfg;
    use std::sync::Arc;

    #[test]
    fn values_follow_the_column_types() {
        assert_eq!(cell(Value::Int(5), T::MYSQL_TYPE_LONG), SqlVal::Num(5.0));
        assert_eq!(
            cell(Value::Int(5), T::MYSQL_TYPE_LONGLONG),
            SqlVal::Str(b"5".to_vec())
        );
        assert_eq!(cell(Value::NULL, T::MYSQL_TYPE_LONG), SqlVal::Null);
        assert_eq!(
            cell(Value::Bytes(b"abc".to_vec()), T::MYSQL_TYPE_VAR_STRING),
            SqlVal::Str(b"abc".to_vec())
        );
        assert_eq!(
            cell(Value::Bytes(b"2.5".to_vec()), T::MYSQL_TYPE_DOUBLE),
            SqlVal::Num(2.5)
        );
        assert!(matches!(param(SqlParam::Num(3.0)), Value::Int(3)));
        assert!(matches!(param(SqlParam::Num(3.5)), Value::Double(_)));
    }

    fn runtime() -> Rc<tokio::runtime::Runtime> {
        let mut b = tokio::runtime::Builder::new_current_thread();
        Rc::new(b.enable_all().build().unwrap())
    }

    /// A refused connection is the error `QuestDB` throws, and nothing else. Before, the script saw an empty
    /// reply.
    #[test]
    fn a_refused_connection_is_an_error() {
        let conn = SqlConn::Custom {
            host: "127.0.0.1".into(),
            user: "u".into(),
            pass: "p".into(),
            name: "d".into(),
            port: 1,
        };
        let e = Session::own(runtime(), Db::none(), conn).err().unwrap();
        assert_eq!(e, "Failed to connect to db [127.0.0.1:1]");
    }

    /// `script_init.lua` runs as the scripts load, so the database is there from the start: before, a
    /// `Database` made in it raised.
    #[test]
    fn a_statement_prepares_in_script_init() {
        use std::sync::Mutex;
        let dir = std::env::temp_dir().join(format!("quest_sql_init_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global").join("script_init.lua"),
            "report(pcall(function() Database('127.0.0.1', 'u', 'p', 'n', 1) end))",
        )
        .unwrap();
        let got = Arc::new(Mutex::new(None));
        let said = got.clone();
        let ext: eq_quest_lua::LuaExtension =
            Arc::new(move |lua: &eq_quest_lua::mlua::Lua, _: &_| {
                let said = said.clone();
                let f = lua.create_function(move |_, (ok, e): (bool, Option<String>)| {
                    *said.lock().unwrap() = Some((ok, e.unwrap_or_default()));
                    Ok(())
                });
                lua.globals().set("report", f.unwrap()).unwrap();
            });
        let q = crate::quest::Quests::start_with(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            Default::default(),
            (1, 0, "Test".into()),
            Some(ext),
            None,
            Some(crate::quest_instances::InstanceCfg {
                db: Db::none(),
                rules: Default::default(),
                zones: Default::default(),
            }),
        );
        q.check_scripts(vec![]);
        let (ok, e) = got.lock().unwrap().clone().expect("script_init ran");
        // nothing listens there: only a backend that is there gets as far as the address
        assert!(!ok && e.contains("[127.0.0.1:1]"), "{ok} {e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The database of EQEMU_SERVER_DIR, None to skip without.
    fn server_db() -> Option<(Rc<tokio::runtime::Runtime>, Db, DbCfg)> {
        let dir = std::env::var("EQEMU_SERVER_DIR").ok()?;
        let text = std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap();
        let j: serde_json::Value = serde_json::from_str(&text).unwrap();
        let d = &j["server"]["database"];
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        let port = d["port"].as_u64();
        let cfg = DbCfg {
            host: s("host"),
            port: port.unwrap_or_else(|| s("port").parse().unwrap_or(3306)) as u16,
            user: s("username"),
            pass: s("password"),
            name: s("db"),
            pool_min: 0,
            pool_max: 0,
            pool_idle_secs: 0,
        };
        let rt = runtime();
        let db = rt.block_on(async { Db::connect(&cfg) });
        Some((rt, db, cfg))
    }

    fn one(s: &Session, q: &str) -> SqlVal {
        s.execute(q, vec![]).unwrap().rows[0][0].clone()
    }

    fn ran(s: &Session, q: &str) {
        s.execute(q, vec![]).unwrap();
    }

    /// A `Database` object keeps its connection (zone/quest_db.cpp:26-68): transactions, variables and
    /// temporary tables hold, two objects do not see each other's open transaction, and `close` ends it.
    /// Before, every statement ran on a connection of its own, so `ROLLBACK` undid nothing.
    #[test]
    fn an_object_keeps_its_connection() {
        let Some((rt, db, cfg)) = server_db() else {
            return;
        };
        let custom = SqlConn::Custom {
            host: cfg.host.clone(),
            user: cfg.user.clone(),
            pass: cfg.pass.clone(),
            name: cfg.name.clone(),
            port: cfg.port.into(),
        };
        let other = Session::own(rt.clone(), db.clone(), SqlConn::Default).unwrap();
        let table = format!("quest_sql_tx_{}", std::process::id());
        ran(
            &other,
            &format!("CREATE TABLE {table} (id INT) ENGINE=InnoDB"),
        );
        let count = format!("SELECT COUNT(id) + 0.0e0 FROM {table}");
        let insert = format!("INSERT INTO {table} VALUES (1)");
        for target in [custom, SqlConn::Default] {
            let s = Session::own(rt.clone(), db.clone(), target).unwrap();
            ran(&s, "START TRANSACTION");
            ran(&s, &insert);
            assert_eq!(one(&s, &count), SqlVal::Num(1.0));
            assert_eq!(one(&other, &count), SqlVal::Num(0.0));
            ran(&s, "ROLLBACK");
            assert_eq!(one(&s, &count), SqlVal::Num(0.0));
            ran(&s, "SET @quest_v = 7");
            ran(&s, "CREATE TEMPORARY TABLE quest_sql_tmp (id INT)");
            ran(&s, "SELECT * FROM quest_sql_tmp");
            assert_eq!(one(&s, "SELECT @quest_v + 0.0e0"), SqlVal::Num(7.0));
            // an error leaves the connection usable, the transaction open
            ran(&s, "START TRANSACTION");
            ran(&s, &insert);
            assert!(s.execute("SELECT * FROM quest_sql_none", vec![]).is_err());
            assert_eq!(one(&s, &count), SqlVal::Num(1.0));
            // an open transaction goes with the connection
            let id = one(&s, "SELECT CONNECTION_ID()");
            s.close();
            assert_eq!(one(&other, &count), SqlVal::Num(0.0));
            let SqlVal::Num(id) = id else {
                panic!("{id:?}")
            };
            let live = format!(
                "SELECT COUNT(*) + 0.0e0 FROM information_schema.processlist WHERE id = {id} AND command <> 'Killed'"
            );
            eq_clock::real::thread_sleep(Duration::from_millis(200));
            assert_eq!(one(&other, &live), SqlVal::Num(0.0));
            assert!(s.execute("SELECT 1", vec![]).is_err());
        }

        // the shared one: left open at the end of an event, rolled back; committed, kept
        let shared = Session::shared(rt.clone(), db.clone(), SqlConn::Default);
        ran(&shared, "begin");
        ran(&shared, &insert);
        shared.end_event();
        assert_eq!(one(&shared, &count), SqlVal::Num(0.0));
        ran(&shared, "START TRANSACTION");
        ran(&shared, &insert);
        ran(&shared, "COMMIT");
        ran(&shared, "SET autocommit = 0");
        ran(&shared, &insert);
        shared.end_event();
        assert_eq!(one(&other, &count), SqlVal::Num(1.0));

        // the database drops the connection (a restart): the shared one is made again
        let SqlVal::Num(id) = one(&shared, "SELECT CONNECTION_ID()") else {
            panic!()
        };
        ran(&other, &format!("KILL {id}"));
        eq_clock::real::thread_sleep(PING_AFTER + Duration::from_millis(100));
        assert_eq!(one(&shared, &count), SqlVal::Num(1.0));
        ran(&other, &format!("DROP TABLE {table}"));

        // `Database.Content`: the content schema when one is configured
        let mut content = cfg.clone();
        content.name = "information_schema".into();
        let db = db.with_content(&cfg, &content).map_err(|e| e.1).unwrap();
        for s in [
            Session::own(rt.clone(), db.clone(), SqlConn::Content).unwrap(),
            Session::shared(rt.clone(), db.clone(), SqlConn::Content),
        ] {
            assert_eq!(
                one(&s, "SELECT DATABASE()"),
                SqlVal::Str(b"information_schema".to_vec())
            );
        }
    }

    fn id(s: &Session) -> SqlVal {
        one(s, "SELECT CONNECTION_ID()")
    }

    /// Scripts hold at most `MAX_CONNS` connections, an idle one outside a transaction closes and comes back
    /// at the next statement, and more `Database` objects than the cap still work. Before, every object and
    /// every zone kept its connection, past the server's limit.
    #[test]
    fn idle_connections_close_and_the_process_is_capped() {
        let Some((rt, db, _)) = server_db() else {
            return;
        };
        static CAP: AtomicUsize = AtomicUsize::new(0);
        let make = || {
            let s = Session::new(rt.clone(), db.clone(), SqlConn::Default, false, &CAP);
            s.open().map(|()| s)
        };
        // one handler each: a later one may take the place of an earlier one's idle connection
        let all: Vec<_> = (0..MAX_CONNS + 8)
            .map(|_| {
                handler_done();
                make().unwrap()
            })
            .collect();
        assert!(CAP.load(Ordering::Relaxed) <= MAX_CONNS);
        for s in &all {
            handler_done();
            assert_eq!(one(s, "SELECT 1 + 0.0e0"), SqlVal::Num(1.0));
            assert!(CAP.load(Ordering::Relaxed) <= MAX_CONNS);
        }

        sweep(Duration::ZERO);
        assert_eq!(CAP.load(Ordering::Relaxed), 0);
        let s = &all[0];
        let first = id(s);
        sweep(IDLE_CLOSE);
        assert_eq!(id(s), first, "not idle for long enough");
        // a transaction keeps its connection, also one begun behind a comment
        ran(s, "/* a comment */ BEGIN");
        sweep(Duration::ZERO);
        assert_eq!(id(s), first);
        ran(s, "ROLLBACK");
        sweep(Duration::ZERO);
        assert_ne!(id(s), first);
        ran(s, "SET autocommit = 1");
        sweep(Duration::ZERO);
        assert_eq!(CAP.load(Ordering::Relaxed), 0);

        // all places in transactions: the next object raises
        for s in &all[..MAX_CONNS] {
            ran(s, "BEGIN");
        }
        let e = make().err().unwrap();
        assert!(e.ends_with("script connections are open"), "{e}");
        ran(s, "COMMIT");
        handler_done();
        assert!(make().is_ok());

        // the running handler's connections stay, idle or not; before, the cap closed them under the script
        for s in &all[..MAX_CONNS] {
            ran(s, "ROLLBACK");
        }
        sweep(Duration::ZERO);
        handler_done();
        let mine: Vec<_> = (0..MAX_CONNS).map(|_| make().unwrap()).collect();
        let first = id(&mine[0]);
        assert!(make().is_err());
        assert_eq!(id(&mine[0]), first);
        handler_done();
        assert!(make().is_ok());
    }

    /// The shared connection stays for the next handler only while at most half the cap is in use. Before,
    /// each zone at rest held one, and with more zones than the cap the others failed.
    #[test]
    fn a_shared_connection_at_rest_makes_way() {
        let Some((rt, db, _)) = server_db() else {
            return;
        };
        static CAP: AtomicUsize = AtomicUsize::new(0);
        let make = |shared| {
            let s = Session::new(rt.clone(), db.clone(), SqlConn::Default, shared, &CAP);
            s.open().unwrap();
            s
        };
        let shared = make(true);
        let _others: Vec<_> = (1..MAX_CONNS / 2).map(|_| make(false)).collect();
        shared.end_event();
        assert_eq!(CAP.load(Ordering::Relaxed), MAX_CONNS / 2, "kept");
        let _one_more = make(false);
        shared.end_event();
        assert_eq!(CAP.load(Ordering::Relaxed), MAX_CONNS / 2, "given up");
    }

    /// A prepare alone leaves no transaction: the sweep closes the connection, and after a lost one the next
    /// statement runs. Before, the prepare's reply was read as status flags, so both took it for a
    /// transaction.
    #[test]
    fn a_prepare_alone_opens_no_transaction() {
        let Some((rt, db, _)) = server_db() else {
            return;
        };
        static CAP: AtomicUsize = AtomicUsize::new(0);
        let other = Session::own(rt.clone(), db.clone(), SqlConn::Default).unwrap();
        // several statement ids, which is what the misread flags were made of
        for i in 0..4 {
            let s = Session::new(rt.clone(), db.clone(), SqlConn::Default, false, &CAP);
            s.open().unwrap();
            for j in 0..=i {
                s.prepare(&format!("SELECT {j}")).unwrap();
            }
            sweep(Duration::ZERO);
            assert_eq!(CAP.load(Ordering::Relaxed), 0, "closed after {i}");
            s.prepare("SELECT 9").unwrap();
            let SqlVal::Num(n) = id(&s) else { panic!() };
            s.prepare("SELECT 10").unwrap();
            ran(&other, &format!("KILL {n}"));
            eq_clock::real::thread_sleep(PING_AFTER + Duration::from_millis(100));
            ran(&s, "SELECT 1");
            s.close();
        }
    }

    /// A script ends a lost transaction the way every script runs a statement, `db:prepare(..):execute()`.
    /// Before, the prepare raised and the script had no way out.
    #[test]
    fn a_script_rolls_a_lost_transaction_back() {
        use std::sync::Mutex;
        let Some((_, db, cfg)) = server_db() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("quest_sql_lost_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        let script = r#"
            local function run(db, q)
                local st = db:prepare(q)
                st:execute()
                return st
            end
            report(pcall(function()
                local db = Database()
                local other = Database([[HOST]], [[USER]], [[PASS]], [[NAME]], PORT)
                run(db, "BEGIN")
                local id = run(db, "SELECT CONNECTION_ID() AS id"):fetch_hash().id
                run(other, "KILL " .. id)
                assert(not pcall(run, db, "SELECT 1"), "the connection is gone")
                local ok, e = pcall(run, db, "SELECT 1")
                assert(not ok and tostring(e):find("ROLLBACK first"), tostring(e))
                run(db, "ROLLBACK")
                run(db, "SELECT 1")
            end))
            "#
        .replace("HOST", &cfg.host)
        .replace("USER", &cfg.user)
        .replace("PASS", &cfg.pass)
        .replace("NAME", &cfg.name)
        .replace("PORT", &cfg.port.to_string());
        std::fs::write(dir.join("global").join("script_init.lua"), script).unwrap();
        let got = Arc::new(Mutex::new(None));
        let said = got.clone();
        let ext: eq_quest_lua::LuaExtension =
            Arc::new(move |lua: &eq_quest_lua::mlua::Lua, _: &_| {
                let said = said.clone();
                let f = lua.create_function(move |_, (ok, e): (bool, Option<String>)| {
                    *said.lock().unwrap() = Some((ok, e.unwrap_or_default()));
                    Ok(())
                });
                lua.globals().set("report", f.unwrap()).unwrap();
            });
        let q = crate::quest::Quests::start_with(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            Default::default(),
            (1, 0, "Test".into()),
            Some(ext),
            None,
            Some(crate::quest_instances::InstanceCfg {
                db,
                rules: Default::default(),
                zones: Default::default(),
            }),
        );
        q.check_scripts(vec![]);
        let (ok, e) = got.lock().unwrap().clone().expect("script_init ran");
        assert!(ok, "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A connection lost inside a transaction: the statements raise until the script ends it. Before, the
    /// next one ran on a new connection, outside any transaction.
    #[test]
    fn a_lost_transaction_raises_until_rollback() {
        let Some((rt, db, _)) = server_db() else {
            return;
        };
        let other = Session::own(rt.clone(), db.clone(), SqlConn::Default).unwrap();
        for (s, end) in [
            (
                Session::shared(rt.clone(), db.clone(), SqlConn::Default),
                "rollback;",
            ),
            (
                Session::own(rt.clone(), db.clone(), SqlConn::Default).unwrap(),
                "COMMIT",
            ),
        ] {
            ran(&s, "BEGIN");
            let SqlVal::Num(n) = id(&s) else { panic!() };
            ran(&other, &format!("KILL {n}"));
            assert!(s.execute("SELECT 1", vec![]).is_err());
            assert_eq!(s.execute("SELECT 1", vec![]).unwrap_err(), LOST);
            assert_eq!(s.execute(end, vec![]).is_ok(), end == "rollback;");
            ran(&s, "SELECT 1");
        }
    }

    /// Against the database of EQEMU_SERVER_DIR (skips without). Before, each of these was an empty
    /// reply.
    #[tokio::test]
    async fn a_failed_statement_gives_the_servers_message() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            return;
        };
        let pool =
            eq_db_repos::conn::pool_from_eqemu_config(&format!("{dir}/eqemu_config.json")).unwrap();
        let mut c = pool.get_conn().await.unwrap();
        c.query_drop("CREATE TEMPORARY TABLE quest_sql_t (id INT PRIMARY KEY)")
            .await
            .unwrap();
        let insert = "INSERT INTO quest_sql_t VALUES (?)";
        run_on(&mut c, insert, vec![SqlParam::Num(1.0)])
            .await
            .unwrap();
        for (q, p, want) in [
            (insert, vec![SqlParam::Num(1.0)], "Execute error: (1062) ["),
            (
                "SELECT * FROM quest_sql_no_such_table",
                vec![],
                "Prepare error: (1146) [",
            ),
            (insert, vec![], "Bad arg count (got 0, expected 1) for ["),
            (
                "SELECT 1",
                vec![SqlParam::Num(1.0)],
                "Bad arg count (got 1, expected 0) for [",
            ),
        ] {
            let e = run_on(&mut c, q, p).await.unwrap_err();
            assert!(e.starts_with(want), "{e}");
            assert!(e.ends_with(&format!("for query [{q}]")) || e.ends_with(&format!("[{q}]")));
        }
    }
}
