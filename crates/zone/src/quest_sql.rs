//! The server side of the scripts' `Database` class (zone/lua_database.cpp, via `QuestHost::sql_call`): one
//! statement through the server's database connection, or through the connection a script names itself.
//! Scripts are server-authored; nothing a client sends reaches this.
//!
//! Values follow the C++: the small numeric columns (tiny, short, int24, long, float, double) are
//! numbers, 64-bit integers, bit, time and date columns text, the rest the raw bytes.

use eq_quest_lua::{SqlCall, SqlConn, SqlParam, SqlReply, SqlVal};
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

async fn run_on<C: Queryable>(conn: &mut C, call: SqlCall) -> Result<SqlReply, String> {
    let given = call.params.len();
    let params = if call.params.is_empty() {
        Params::Empty
    } else {
        Params::Positional(call.params.into_iter().map(param).collect())
    };
    let q = call.query;
    let stmt = conn
        .prep(q.as_str())
        .await
        .map_err(|e| stmt_error("Prepare", e, &q))?;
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
        .map_err(|e| stmt_error("Execute", e, &q))?;
    let cols: Vec<(String, T)> = res
        .columns()
        .map(|c| {
            c.iter()
                .map(|c| (c.name_str().to_string(), c.column_type()))
                .collect()
        })
        .unwrap_or_default();
    let (affected, insert_id) = (res.affected_rows(), res.last_insert_id().unwrap_or(0));
    let rows: Vec<mysql_async::Row> = res
        .collect()
        .await
        .map_err(|e| stmt_error("Fetch", e, &q))?;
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

/// The connection a script names itself (`QuestDB::QuestDB(host, ...)`).
async fn connect(conn: &SqlConn) -> Result<Option<mysql_async::Conn>, String> {
    let SqlConn::Custom {
        host,
        user,
        pass,
        name,
        port,
    } = conn
    else {
        return Ok(None);
    };
    let failed = || format!("Failed to connect to db [{host}:{port}]");
    let p = u16::try_from(*port).map_err(|_| failed())?;
    let opts = eq_db_repos::conn::opts(host, p, user, pass, name);
    mysql_async::Conn::new(opts)
        .await
        .map(Some)
        .map_err(|e| format!("{}: {e}", failed()))
}

/// `LogMySQLError` of what a script is about to be given.
fn logged<R>(r: Result<R, String>) -> Result<R, String> {
    r.inspect_err(|e| eq_log::log!(General, MySQLError, "{e}"))
}

/// The server's pool, or why it cannot be had.
async fn pooled(db: &Db) -> Result<mysql_async::Conn, String> {
    db.conn()
        .await
        .map_err(|e| format!("Failed to connect to db: {e}"))
}

/// Answers one `Database` statement of a script.
pub async fn run(db: &Db, call: SqlCall) -> Result<SqlReply, String> {
    logged(
        async {
            if let Some(mut conn) = connect(&call.conn).await? {
                let r = run_on(&mut conn, call).await;
                let _ = conn.disconnect().await;
                return r;
            }
            run_on(&mut pooled(db).await?, call).await
        }
        .await,
    )
}

/// The part of `Database` and `Database:prepare` that talks to the server before `execute`: the
/// connection, and with a `query` the statement's preparation.
pub async fn check(db: &Db, conn: SqlConn, query: Option<String>) -> Result<(), String> {
    async fn prep<C: Queryable>(conn: &mut C, query: Option<String>) -> Result<(), String> {
        if let Some(q) = query {
            conn.prep(q.as_str())
                .await
                .map_err(|e| stmt_error("Prepare", e, &q))?;
        }
        Ok(())
    }
    logged(
        async {
            if let Some(mut c) = connect(&conn).await? {
                let r = prep(&mut c, query).await;
                let _ = c.disconnect().await;
                return r;
            }
            prep(&mut pooled(db).await?, query).await
        }
        .await,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A refused connection is the error `QuestDB` throws. Before, the script saw an empty reply.
    #[tokio::test]
    async fn a_refused_connection_is_an_error() {
        let conn = SqlConn::Custom {
            host: "127.0.0.1".into(),
            user: "u".into(),
            pass: "p".into(),
            name: "d".into(),
            port: 1,
        };
        let e = connect(&conn).await.unwrap_err();
        assert!(
            e.starts_with("Failed to connect to db [127.0.0.1:1]"),
            "{e}"
        );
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
        let call = |query: &str, params: Vec<SqlParam>| SqlCall {
            conn: SqlConn::Default,
            query: query.into(),
            params,
        };
        let insert = "INSERT INTO quest_sql_t VALUES (?)";
        run_on(&mut c, call(insert, vec![SqlParam::Num(1.0)]))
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
            let e = run_on(&mut c, call(q, p)).await.unwrap_err();
            assert!(e.starts_with(want), "{e}");
            assert!(e.ends_with(&format!("for query [{q}]")) || e.ends_with(&format!("[{q}]")));
        }
    }
}
