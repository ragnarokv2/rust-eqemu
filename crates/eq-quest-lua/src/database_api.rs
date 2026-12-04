//! `Lua_Database` / `Lua_MySQLPreparedStmt` (zone/lua_database.cpp): server scripts run SQL through the
//! server's own database connection. The scripts are server-authored (the quest files on the server
//! disk), nothing a client sends reaches this; the zone answers one `QuestHost::sql_call` per execute.
//!
//! shortcut: the result is read whole at execute (the C++ streams it through `fetch`); `set_options` is
//! accepted and ignored (it only chooses buffering); `Database.Content` is the same database as
//! `Default` (the server has one connection config).

use crate::Inner;
use crate::host::{QuestHost, SqlCall, SqlConn, SqlParam, SqlReply, SqlVal};
use mlua::{Lua, MetaMethod, UserData, UserDataMethods, Value, Variadic};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub(crate) struct Database {
    host: Rc<dyn QuestHost>,
    conn: SqlConn,
    open: RefCell<bool>,
}

pub(crate) struct Stmt {
    host: Rc<dyn QuestHost>,
    conn: SqlConn,
    query: String,
    open: RefCell<bool>,
    reply: RefCell<SqlReply>,
    next: RefCell<usize>,
}

impl UserData for Database {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("close", |_, d, ()| {
            *d.open.borrow_mut() = false;
            Ok(())
        });
        // a closed database gives nil (the C++ returns a null statement)
        m.add_method("prepare", |lua, d, query: String| {
            if !*d.open.borrow() {
                return Ok(Value::Nil);
            }
            Ok(Value::UserData(lua.create_userdata(Stmt {
                host: d.host.clone(),
                conn: d.conn.clone(),
                query,
                open: RefCell::new(true),
                reply: RefCell::new(SqlReply::default()),
                next: RefCell::new(0),
            })?))
        });
    }
}

fn param(v: &Value) -> Option<SqlParam> {
    match v {
        Value::Boolean(b) => Some(SqlParam::Bool(*b)),
        Value::Integer(i) => Some(SqlParam::Num(*i as f64)),
        Value::Number(n) => Some(SqlParam::Num(*n)),
        Value::String(s) => Some(SqlParam::Str(s.as_bytes().to_vec())),
        // a table stands for NULL (a nil cannot sit in a list)
        Value::Table(_) => Some(SqlParam::Null),
        _ => None,
    }
}

fn val(lua: &Lua, v: &SqlVal) -> mlua::Result<Value> {
    Ok(match v {
        SqlVal::Null => Value::Nil,
        SqlVal::Num(n) => Value::Number(*n),
        SqlVal::Str(b) => Value::String(lua.create_string(b)?),
    })
}

impl Stmt {
    fn run(&self, params: Vec<SqlParam>) {
        if !*self.open.borrow() {
            return;
        }
        let r = self.host.sql_call(SqlCall {
            conn: self.conn.clone(),
            query: self.query.clone(),
            params,
        });
        *self.reply.borrow_mut() = r.unwrap_or_default();
        *self.next.borrow_mut() = 0;
    }

    fn fetch(&self, lua: &Lua, hash: bool) -> mlua::Result<Value> {
        let reply = self.reply.borrow();
        let mut next = self.next.borrow_mut();
        if !*self.open.borrow() {
            return Ok(Value::Nil);
        }
        let Some(row) = reply.rows.get(*next) else {
            return Ok(Value::Nil);
        };
        *next += 1;
        let t = lua.create_table()?;
        for (i, v) in row.iter().enumerate() {
            if hash {
                if let Some(name) = reply.columns.get(i) {
                    t.set(name.as_str(), val(lua, v)?)?;
                }
            } else {
                t.raw_set(i + 1, val(lua, v)?)?;
            }
        }
        Ok(Value::Table(t))
    }
}

impl UserData for Stmt {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("close", |_, s, ()| {
            *s.open.borrow_mut() = false;
            Ok(())
        });
        // the arguments are read like ipairs: up to the first nil
        m.add_method("execute", |_, s, args: Option<mlua::Table>| {
            let mut params = vec![];
            if let Some(t) = args {
                let mut i = 1;
                loop {
                    let v: Value = t.raw_get(i)?;
                    if v.is_nil() {
                        break;
                    }
                    params.extend(param(&v));
                    i += 1;
                }
            }
            s.run(params);
            Ok(())
        });
        m.add_method("fetch", |lua, s, ()| s.fetch(lua, false));
        m.add_method("fetch_array", |lua, s, ()| s.fetch(lua, false));
        m.add_method("fetch_hash", |lua, s, ()| s.fetch(lua, true));
        m.add_method("insert_id", |_, s, ()| Ok(s.reply.borrow().insert_id));
        m.add_method("num_fields", |_, s, ()| Ok(s.reply.borrow().columns.len()));
        m.add_method("num_rows", |_, s, ()| Ok(s.reply.borrow().rows.len()));
        m.add_method("rows_affected", |_, s, ()| Ok(s.reply.borrow().affected));
        m.add_method("set_options", |_, _, _: Variadic<Value>| Ok(()));
    }
}

/// The global `Database` class: `Database()`, `Database(conn[, flag])`, `Database(host, user, password,
/// name, port)` and the constants `Database.Default` / `Database.Content`.
pub(crate) fn install(lua: &Lua, me: Weak<Inner>) -> mlua::Result<()> {
    let class = lua.create_table()?;
    class.set("Default", 0)?;
    class.set("Content", 1)?;
    let meta = lua.create_table()?;
    meta.set(
        MetaMethod::Call.name(),
        lua.create_function(move |lua, args: Variadic<Value>| {
            let host = me
                .upgrade()
                .map(|i| i.host.clone())
                .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))?;
            // args[0] is the class table itself
            let a = &args[1.min(args.len())..];
            let conn = match a {
                [
                    Value::String(h),
                    Value::String(u),
                    Value::String(p),
                    Value::String(n),
                    port,
                    ..,
                ] => SqlConn::Custom {
                    host: h.to_string_lossy().to_string(),
                    user: u.to_string_lossy().to_string(),
                    pass: p.to_string_lossy().to_string(),
                    name: n.to_string_lossy().to_string(),
                    port: match port {
                        Value::Integer(i) => *i as u32,
                        Value::Number(n) => *n as u32,
                        _ => 3306,
                    },
                },
                [Value::Integer(1), ..] => SqlConn::Content,
                _ => SqlConn::Default,
            };
            lua.create_userdata(Database {
                host,
                conn,
                open: RefCell::new(true),
            })
        })?,
    )?;
    class.set_metatable(Some(meta));
    lua.globals().set("Database", class)
}
