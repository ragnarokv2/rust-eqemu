//! `Lua_Database` / `Lua_MySQLPreparedStmt` (zone/lua_database.cpp): server scripts run SQL through the
//! server's database. The scripts are server-authored (the quest files on the server
//! disk), nothing a client sends reaches this; the zone gives each `Database` its `SqlSession`.
//!
//! shortcut: the result is read whole at execute (the C++ streams it through `fetch`); `set_options` is
//! accepted and ignored (it only chooses buffering).

use crate::Inner;
use crate::host::{SqlConn, SqlParam, SqlReply, SqlSession, SqlVal};
use mlua::{
    FromLuaMulti, Function, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods,
    UserDataRef, Value, Variadic,
};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Held by each `Database` with a connection of its own, to count those not collected yet.
#[derive(Clone, Default)]
struct OwnConns(Rc<()>);

/// Connections of their own left to the collector before it is run: a script that makes one per event and
/// never closes it must not use up the database's connections (userdata are too small to hurry LuaJIT).
const OWN_CONNS_BEFORE_GC: usize = 16;

pub(crate) struct Database {
    session: RefCell<Option<Rc<dyn SqlSession>>>,
    _own: Option<OwnConns>,
}

pub(crate) struct Stmt {
    session: Rc<dyn SqlSession>,
    query: String,
    open: RefCell<bool>,
    reply: RefCell<SqlReply>,
    next: RefCell<usize>,
}

impl UserData for Database {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        // a closed database gives nil (the C++ returns a null statement)
        f.add_field_function_get("prepare", |lua, _| {
            raising(lua, |lua, (d, query): (UserDataRef<Database>, String)| {
                let Some(session) = d.session.borrow().clone() else {
                    return Ok((Value::Nil, None));
                };
                if let Err(e) = session.prepare(&query) {
                    return Ok((Value::Nil, Some(e)));
                }
                let stmt = lua.create_userdata(Stmt {
                    session,
                    query,
                    open: RefCell::new(true),
                    reply: RefCell::new(SqlReply::default()),
                    next: RefCell::new(0),
                })?;
                Ok((Value::UserData(stmt), None))
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("close", |_, d, ()| {
            if let Some(s) = d.session.borrow_mut().take() {
                s.close();
            }
            Ok(())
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

/// `f` gives a value or the text of a `std::runtime_error`; the latter is raised as the string
/// luabind makes of one, so `pcall` sees what it sees in C++.
fn raising<A: FromLuaMulti + 'static>(
    lua: &Lua,
    f: impl Fn(&Lua, A) -> mlua::Result<(Value, Option<String>)> + 'static,
) -> mlua::Result<Function> {
    // compiled once: `db.prepare` and `stmt.execute` are read on every use
    let wrap = match lua.named_registry_value::<Option<Function>>("eq_sql_raising")? {
        Some(w) => w,
        None => {
            let w: Function = lua
                .load(
                    r#"local f = ...
                    return function(...)
                        local v, e = f(...)
                        if e then error("std::runtime_error: '" .. e .. "'", 0) end
                        return v
                    end"#,
                )
                .into_function()?;
            lua.set_named_registry_value("eq_sql_raising", &w)?;
            w
        }
    };
    wrap.call(lua.create_function(f)?)
}

impl Stmt {
    fn run(&self, params: Vec<SqlParam>) -> Option<String> {
        if !*self.open.borrow() {
            return None;
        }
        match self.session.execute(&self.query, params) {
            Ok(r) => {
                *self.reply.borrow_mut() = r;
                *self.next.borrow_mut() = 0;
                None
            }
            // a failed execute throws before the result is assigned: the previous one stays
            Err(e) => Some(e),
        }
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
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        // the arguments are read like ipairs: up to the first nil
        f.add_field_function_get("execute", |lua, _| {
            raising(
                lua,
                |_, (s, args): (UserDataRef<Stmt>, Option<mlua::Table>)| {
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
                    Ok((Value::Nil, s.run(params)))
                },
            )
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("close", |_, s, ()| {
            *s.open.borrow_mut() = false;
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
        raising(lua, move |lua, args: Variadic<Value>| {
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
            // `QuestDB`: a connection of its own for (host, ...) and for `true`
            let own = matches!(conn, SqlConn::Custom { .. })
                || matches!(a, [_, Value::Boolean(true), ..]);
            let token = if own {
                let count = match lua.app_data_ref::<OwnConns>() {
                    Some(t) => Rc::strong_count(&t.0),
                    None => {
                        lua.set_app_data(OwnConns::default());
                        1
                    }
                };
                if count > OWN_CONNS_BEFORE_GC {
                    // twice: a finalized userdata is freed in the next cycle
                    lua.gc_collect()?;
                    lua.gc_collect()?;
                }
                lua.app_data_ref::<OwnConns>().map(|t| t.clone())
            } else {
                None
            };
            let session = match host.sql_open(conn, own) {
                Ok(s) => s,
                Err(e) => return Ok((Value::Nil, Some(e))),
            };
            let db = lua.create_userdata(Database {
                session: RefCell::new(Some(session)),
                _own: token,
            })?;
            Ok((Value::UserData(db), None))
        })?,
    )?;
    class.set_metatable(Some(meta));
    lua.globals().set("Database", class)
}
