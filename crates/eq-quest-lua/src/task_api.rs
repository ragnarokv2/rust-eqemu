//! The `eq.*` task calls of lua_general.cpp that act on the quest's initiator (QuestManager::completetask,
//! failtask, enabletask, disabletask, resettaskactivity, istaskenabled, istaskappropriate, istaskcompleted,
//! gettaskactivitydonecount, gettaskname). The zone answers them through `mob_get` / `MobOp::Set` of the
//! initiator. Task sets (`first_task_in_set` ...) and the speak activities are not ported.
//!
//! Without the task system (`TaskSystem:EnableTaskSystem` off) the zone answers nothing and every call
//! gives the C++ default (false, 0, an empty name).

use crate::Inner;
use crate::host::{EntKind, HostAction, MobOp};
use mlua::{Lua, Table, Value};
use std::rc::{Rc, Weak};

/// The client that started the running script, when there is one
fn initiator(i: &Inner) -> Option<u32> {
    i.st.borrow()
        .running
        .last()
        .and_then(|r| r.initiator)
        .filter(|o| o.kind == EntKind::Client)
        .map(|o| o.id)
}

fn set(i: &Inner, id: u32, key: &'static str, args: [f64; 4]) {
    i.host.act(HostAction::MobOp {
        id,
        op: MobOp::Set { key, args },
    });
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    macro_rules! with_inner {
        ($name:literal, $f:expr) => {{
            let m = me.clone();
            eq.set(
                $name,
                lua.create_function(move |lua, a: mlua::Variadic<Value>| {
                    let Some(i) = m.upgrade() else {
                        return Ok(Value::Nil);
                    };
                    let f: fn(&Lua, &Rc<Inner>, &[Value]) -> mlua::Result<Value> = $f;
                    f(lua, &i, &a)
                })?,
            )?;
        }};
    }
    fn n(a: &[Value], k: usize) -> f64 {
        match a.get(k) {
            Some(Value::Integer(v)) => *v as f64,
            Some(Value::Number(v)) => *v,
            _ => 0.0,
        }
    }
    // the task ids of `eq.enable_task(count, {ids})` / `disable_task`
    fn ids(a: &[Value]) -> Vec<f64> {
        let count = n(a, 0).max(0.0) as usize;
        let Some(Value::Table(t)) = a.get(1) else {
            return Vec::new();
        };
        // the count is the script's: never read past the table
        (1..=count.min(t.raw_len()))
            .filter_map(|k| t.get::<f64>(k).ok())
            .collect::<Vec<_>>()
    }
    with_inner!("is_task_enabled", |_, i, a| {
        Ok(Value::Boolean(initiator(i).is_some_and(|c| {
            i.host.mob_get(c, "IsTaskEnabled", [n(a, 0), 0.0]) == Some(1.0)
        })))
    });
    with_inner!("is_task_appropriate", |_, i, a| {
        Ok(Value::Boolean(initiator(i).is_some_and(|c| {
            i.host.mob_get(c, "IsTaskAppropriate", [n(a, 0), 0.0]) == Some(1.0)
        })))
    });
    // lua_is_task_completed returns an int: 1 or 0
    with_inner!("is_task_completed", |_, i, a| {
        let task = n(a, 0) as u32;
        Ok(Value::Integer(i64::from(
            initiator(i)
                .and_then(|c| i.host.mob(c))
                .is_some_and(|m| m.tasks_completed.contains(&task)),
        )))
    });
    with_inner!("get_task_activity_done_count", |_, i, a| {
        Ok(Value::Integer(
            initiator(i)
                .and_then(|c| {
                    i.host
                        .mob_get(c, "TaskActivityDoneCount", [n(a, 0), n(a, 1)])
                })
                .unwrap_or(0.0) as i64,
        ))
    });
    with_inner!("get_task_name", |lua, i, a| {
        Ok(Value::String(
            lua.create_string(
                i.host
                    .mob_get_str(0, "TaskName", [n(a, 0), 0.0])
                    .unwrap_or_default(),
            )?,
        ))
    });
    // completetask answers whether the client had the task
    with_inner!("complete_task", |_, i, a| {
        let task = n(a, 0) as u32;
        let Some(c) = initiator(i) else {
            return Ok(Value::Boolean(false));
        };
        let had = i
            .host
            .mob(c)
            .is_some_and(|m| m.tasks_active.contains(&task));
        set(i, c, "CompleteTask", [f64::from(task), 0.0, 0.0, 0.0]);
        Ok(Value::Boolean(had))
    });
    with_inner!("fail_task", |_, i, a| {
        if let Some(c) = initiator(i) {
            set(i, c, "FailTask", [n(a, 0), 0.0, 0.0, 0.0]);
        }
        Ok(Value::Nil)
    });
    with_inner!("reset_task_activity", |_, i, a| {
        if let Some(c) = initiator(i) {
            set(i, c, "ResetTaskActivity", [n(a, 0), n(a, 1), 0.0, 0.0]);
        }
        Ok(Value::Nil)
    });
    with_inner!("enable_task", |_, i, a| {
        if let Some(c) = initiator(i) {
            for t in ids(a) {
                set(i, c, "EnableTask", [t, 0.0, 0.0, 0.0]);
            }
        }
        Ok(Value::Nil)
    });
    with_inner!("disable_task", |_, i, a| {
        if let Some(c) = initiator(i) {
            for t in ids(a) {
                set(i, c, "DisableTask", [t, 0.0, 0.0, 0.0]);
            }
        }
        Ok(Value::Nil)
    });
    Ok(())
}
