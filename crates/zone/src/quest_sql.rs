//! The server side of the scripts' `Database` class (zone/lua_database.cpp, zone/quest_db.cpp, via
//! `QuestHost::sql_open`): the connection of a `Database` object and the statements on it, so that
//! transactions, locks, variables and temporary tables hold. Scripts are server-authored; nothing a client
//! sends reaches this.
//!
//! C++ plain `Database()` is the zone's own connection; here the plain objects share one that is apart from
//! the zone's, so a script never holds the zone's work up.
//!
//! Values follow the C++: the small numeric columns (tiny, short, int24, long, float, double) are
//! numbers, 64-bit integers, bit, time and date columns text, the rest the raw bytes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eq_quest_lua::{SqlConn, SqlParam, SqlReply, SqlSession, SqlVal};
use mysql_async::consts::ColumnType as T;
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

/// A shared connection idle this long is pinged before use (the database may have restarted).
const PING_AFTER: Duration = Duration::from_secs(1);

pub struct Session {
    rt: Rc<tokio::runtime::Runtime>,
    db: Db,
    target: SqlConn,
    shared: bool,
    conn: RefCell<Option<mysql_async::Conn>>,
    used: Cell<Instant>,
    /// a script began a transaction and has not ended it
    in_tx: Cell<bool>,
    /// a script changed `autocommit`
    autocommit_set: Cell<bool>,
}

impl Session {
    /// The shared connection, opened at its first statement.
    pub fn shared(rt: Rc<tokio::runtime::Runtime>, db: Db, target: SqlConn) -> Session {
        Session {
            rt,
            db,
            target,
            shared: true,
            conn: RefCell::new(None),
            used: Cell::new(Instant::now()),
            in_tx: Cell::new(false),
            autocommit_set: Cell::new(false),
        }
    }

    /// A `Database` with a connection of its own, opened now.
    pub fn own(
        rt: Rc<tokio::runtime::Runtime>,
        db: Db,
        target: SqlConn,
    ) -> Result<Rc<Session>, String> {
        let conn = rt.block_on(connect(&db, &target))?;
        let mut s = Self::shared(rt, db, target);
        s.shared = false;
        s.conn = RefCell::new(Some(conn));
        Ok(Rc::new(s))
    }

    fn drop_conn(&self) {
        if let Some(c) = self.conn.borrow_mut().take() {
            // the server rolls an open transaction back and frees the locks
            let _ = self.rt.block_on(c.disconnect());
        }
        self.in_tx.set(false);
        self.autocommit_set.set(false);
    }

    /// Rolls back what a script left open on the shared connection (nothing else is done to it).
    pub fn end_event(&self) {
        if self.shared && (self.in_tx.get() || self.autocommit_set.get()) {
            eq_log::log!(
                General,
                MySQLError,
                "a quest script left a transaction open on Database(): rolled back"
            );
            self.drop_conn();
        }
    }

    fn with<R>(
        &self,
        f: impl AsyncFnOnce(&mut mysql_async::Conn) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut slot = self.conn.borrow_mut();
        self.rt.block_on(async {
            // a restarted database: the shared connection is made again. Not inside a transaction, whose
            // statements would then run one by one.
            if self.shared
                && !self.in_tx.get()
                && self.used.get().elapsed() >= PING_AFTER
                && let Some(c) = slot.as_mut()
                && c.ping().await.is_err()
            {
                *slot = None;
            }
            if slot.is_none() {
                if !self.shared {
                    return logged(Err("Failed to connect to db: the Database is closed".into()));
                }
                *slot = Some(connect(&self.db, &self.target).await?);
            }
            let c = slot.as_mut().ok_or("Failed to connect to db")?;
            let r = f(c).await;
            self.used.set(Instant::now());
            // a lost connection is dropped, so that the next statement makes a new one
            if r.is_err() && self.shared && c.ping().await.is_err() {
                *slot = None;
                self.in_tx.set(false);
                self.autocommit_set.set(false);
            }
            logged(r)
        })
    }

    fn track(&self, query: &str) {
        let q = query.trim_start().to_ascii_lowercase();
        let mut words = q.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        match words.next() {
            Some("begin" | "start") => self.in_tx.set(true),
            Some("commit") => self.in_tx.set(false),
            Some("rollback") if words.all(|w| w != "to") => self.in_tx.set(false),
            Some("set") if q.contains("autocommit") => self.autocommit_set.set(true),
            _ => {}
        }
    }
}

impl SqlSession for Session {
    fn prepare(&self, query: &str) -> Result<(), String> {
        self.with(async |c| {
            c.prep(query)
                .await
                .map(drop)
                .map_err(|e| stmt_error("Prepare", e, query))
        })
    }

    fn execute(&self, query: &str, params: Vec<SqlParam>) -> Result<SqlReply, String> {
        let r = self.with(async |c| run_on(c, query, params).await);
        if r.is_ok() {
            self.track(query);
        }
        r
    }

    fn close(&self) {
        if !self.shared {
            self.drop_conn();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.drop_conn();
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
            std::thread::sleep(Duration::from_millis(200));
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
        std::thread::sleep(PING_AFTER + Duration::from_millis(100));
        assert_eq!(one(&shared, &count), SqlVal::Num(1.0));
        ran(&other, &format!("DROP TABLE {table}"));

        // `Database.Content`: the content schema when one is configured
        let mut content = cfg.clone();
        content.name = "information_schema".into();
        let db = db.with_content(&cfg, &content).map_err(|e| e.1).unwrap();
        for s in [
            Session::own(rt.clone(), db.clone(), SqlConn::Content).unwrap(),
            Rc::new(Session::shared(rt.clone(), db.clone(), SqlConn::Content)),
        ] {
            assert_eq!(
                one(&s, "SELECT DATABASE()"),
                SqlVal::Str(b"information_schema".to_vec())
            );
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
