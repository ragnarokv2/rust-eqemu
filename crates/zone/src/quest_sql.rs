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

async fn run_on<C: Queryable>(conn: &mut C, call: SqlCall) -> Option<SqlReply> {
    let params = if call.params.is_empty() {
        Params::Empty
    } else {
        Params::Positional(call.params.into_iter().map(param).collect())
    };
    let mut res = conn.exec_iter(call.query, params).await.ok()?;
    let cols: Vec<(String, T)> = res
        .columns()
        .map(|c| {
            c.iter()
                .map(|c| (c.name_str().to_string(), c.column_type()))
                .collect()
        })
        .unwrap_or_default();
    let (affected, insert_id) = (res.affected_rows(), res.last_insert_id().unwrap_or(0));
    let rows: Vec<mysql_async::Row> = res.collect().await.ok()?;
    Some(SqlReply {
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

/// Answers one `Database` statement of a script.
pub async fn run(db: &Db, call: SqlCall) -> Option<SqlReply> {
    if let SqlConn::Custom {
        host,
        user,
        pass,
        name,
        port,
    } = call.conn.clone()
    {
        let opts = eq_db_repos::conn::opts(&host, u16::try_from(port).ok()?, &user, &pass, &name);
        let mut conn = mysql_async::Conn::new(opts).await.ok()?;
        let r = run_on(&mut conn, call).await;
        let _ = conn.disconnect().await;
        return r;
    }
    let mut conn = db.conn().await.ok()?;
    run_on(&mut conn, call).await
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
}
