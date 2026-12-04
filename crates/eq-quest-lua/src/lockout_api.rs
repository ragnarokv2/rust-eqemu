//! The expedition lockouts of characters: `Client:AddExpeditionLockoutDuration`, `RemoveExpeditionLockout`,
//! `RemoveAllExpeditionLockouts`, `GetExpeditionLockouts`, `GetLockoutExpeditionUUID` and the `eq.*_by_char_id`
//! / `add_expedition_lockout_all_clients` functions (`DzLockoutOp`, `DataCall::DzLockouts`).

use crate::Inner;
use crate::bindings::Ent;
use crate::host::{DataCall, HostAction, QuestHost};
use mlua::{Lua, Table, UserDataMethods, Value, Variadic};
use std::rc::Weak;

/// (expedition, event, seconds left, uuid) of the character's unexpired lockouts
fn lockouts(host: &dyn QuestHost, char_id: u32) -> Vec<(String, String, i64, String)> {
    host.data_call(DataCall::DzLockouts { char_id })
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some((
                p.next()?.to_string(),
                p.next()?.to_string(),
                p.next()?.parse().ok()?,
                p.next().unwrap_or("").to_string(),
            ))
        })
        .collect()
}

fn op(
    host: &dyn QuestHost,
    character: u32,
    kind: u8,
    expedition: &str,
    event: &str,
    seconds: i32,
    uuid: &str,
) {
    host.act(HostAction::DzLockoutOp {
        character,
        kind,
        expedition: expedition.to_string(),
        event: event.to_string(),
        seconds,
        uuid: uuid.to_string(),
    });
}

fn text(a: &[Value], k: usize) -> String {
    match a.get(k) {
        Some(Value::String(s)) => s.to_string_lossy(),
        _ => String::new(),
    }
}

fn int(a: &[Value], k: usize) -> i32 {
    match a.get(k) {
        Some(Value::Integer(v)) => *v as i32,
        Some(Value::Number(v)) => *v as i32,
        _ => 0,
    }
}

/// `{[expedition] = {[event] = seconds}}` (with an expedition name: `{[event] = seconds}`)
fn client_table(
    lua: &Lua,
    l: &[(String, String, i64, String)],
    only: Option<&str>,
) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (exp, ev, left, _) in l {
        match only {
            Some(name) if name == exp => t.set(ev.as_str(), *left)?,
            Some(_) => {}
            None => {
                let sub: Table = match t.get::<Value>(exp.as_str())? {
                    Value::Table(s) => s,
                    _ => {
                        let s = lua.create_table()?;
                        t.set(exp.as_str(), s.clone())?;
                        s
                    }
                };
                sub.set(ev.as_str(), *left)?;
            }
        }
    }
    Ok(t)
}

pub(crate) fn add_client_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    fn cid(e: &Ent) -> u32 {
        e.host.mob(e.r.id).map_or(0, |i| i.character_id)
    }
    m.add_method(
        "AddExpeditionLockoutDuration",
        |_, e, a: Variadic<Value>| {
            crate::api::client_only(e, "AddExpeditionLockoutDuration")?;
            op(
                &*e.host,
                cid(e),
                1,
                &text(&a, 0),
                &text(&a, 1),
                int(&a, 2),
                &text(&a, 3),
            );
            Ok(())
        },
    );
    m.add_method(
        "RemoveExpeditionLockout",
        |_, e, (exp, event): (String, String)| {
            crate::api::client_only(e, "RemoveExpeditionLockout")?;
            op(&*e.host, cid(e), 2, &exp, &event, 0, "");
            Ok(())
        },
    );
    m.add_method(
        "RemoveAllExpeditionLockouts",
        |_, e, exp: Option<String>| {
            crate::api::client_only(e, "RemoveAllExpeditionLockouts")?;
            op(&*e.host, cid(e), 3, &exp.unwrap_or_default(), "", 0, "");
            Ok(())
        },
    );
    m.add_method("GetExpeditionLockouts", |lua, e, exp: Option<String>| {
        crate::api::client_only(e, "GetExpeditionLockouts")?;
        client_table(lua, &lockouts(&*e.host, cid(e)), exp.as_deref())
    });
    m.add_method(
        "GetLockoutExpeditionUUID",
        |_, e, (exp, event): (String, String)| {
            crate::api::client_only(e, "GetLockoutExpeditionUUID")?;
            Ok(lockouts(&*e.host, cid(e))
                .into_iter()
                .find(|l| l.0 == exp && l.1 == event)
                .map(|l| l.3)
                .unwrap_or_default())
        },
    );
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    macro_rules! def {
        ($name:literal, |$h:ident, $a:ident| $body:expr) => {{
            let m = me.clone();
            eq.set(
                $name,
                lua.create_function(move |lua, $a: Variadic<Value>| {
                    let _ = &lua;
                    let Some(i) = m.upgrade() else {
                        return Ok(Value::Nil);
                    };
                    let $h = &*i.host;
                    $body
                })?,
            )?;
        }};
    }
    // (char id, expedition, event, seconds[, uuid]) / (expedition, event, seconds[, uuid]) for every client
    def!("add_expedition_lockout_by_char_id", |h, a| {
        op(
            h,
            int(&a, 0) as u32,
            0,
            &text(&a, 1),
            &text(&a, 2),
            int(&a, 3),
            &text(&a, 4),
        );
        Ok(Value::Nil)
    });
    def!("add_expedition_lockout_all_clients", |h, a| {
        op(
            h,
            0,
            0,
            &text(&a, 0),
            &text(&a, 1),
            int(&a, 2),
            &text(&a, 3),
        );
        Ok(Value::Nil)
    });
    def!("remove_expedition_lockout_by_char_id", |h, a| {
        op(h, int(&a, 0) as u32, 2, &text(&a, 1), &text(&a, 2), 0, "");
        Ok(Value::Nil)
    });
    def!("remove_all_expedition_lockouts_by_char_id", |h, a| {
        op(h, int(&a, 0) as u32, 3, &text(&a, 1), "", 0, "");
        Ok(Value::Nil)
    });
    // get_expedition_lockout_by_char_id(char, expedition, event) -> {remaining, uuid}
    let m = me.clone();
    eq.set(
        "get_expedition_lockout_by_char_id",
        lua.create_function(move |lua, (cid, exp, event): (u32, String, String)| {
            let t = lua.create_table()?;
            if let Some(i) = m.upgrade()
                && let Some(l) = lockouts(&*i.host, cid)
                    .into_iter()
                    .find(|l| l.0 == exp && l.1 == event)
            {
                t.set("remaining", l.2)?;
                t.set("uuid", l.3)?;
            }
            Ok(t)
        })?,
    )?;
    // get_expedition_lockouts_by_char_id(char[, expedition]) -> {[expedition] = {[event] = {remaining, uuid}}}
    let m = me.clone();
    eq.set(
        "get_expedition_lockouts_by_char_id",
        lua.create_function(move |lua, (cid, exp): (u32, Option<String>)| {
            let t = lua.create_table()?;
            let Some(i) = m.upgrade() else {
                return Ok(t);
            };
            for (e, ev, left, uuid) in lockouts(&*i.host, cid) {
                let target = match &exp {
                    Some(name) if *name == e => t.clone(),
                    Some(_) => continue,
                    None => match t.get::<Value>(e.as_str())? {
                        Value::Table(s) => s,
                        _ => {
                            let s = lua.create_table()?;
                            t.set(e.as_str(), s.clone())?;
                            s
                        }
                    },
                };
                let row = lua.create_table()?;
                row.set("remaining", left)?;
                row.set("uuid", uuid)?;
                target.set(ev.as_str(), row)?;
            }
            Ok(t)
        })?,
    )?;
    Ok(())
}
