//! The `eq.*` task calls of lua_general.cpp that act on the quest's initiator (QuestManager::completetask,
//! failtask, enabletask, disabletask, resettaskactivity, istaskenabled, istaskappropriate, istaskcompleted,
//! gettaskactivitydonecount, gettaskname). The zone answers them through `mob_get` / `MobOp::Set` of the
//! initiator. The task sets (`first_task_in_set` ... `task_set_selector`), `task_time_left`, `uncomplete_task` and
//! `are_tasks_completed` are here.
//!
//! Without the task system (`TaskSystem:EnableTaskSystem` off) the zone answers nothing and every call
//! gives the C++ default (false, 0, an empty name).

use crate::Inner;
use crate::host::{EntKind, HostAction, MobOp, QuestHost};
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
    // the task ids of `eq.enable_task({ids})` / `disable_task`: upstream reads one table, `table[1..]` until the
    // first nil, at most MAXCHOOSERENTRIES (40). The older `(count, {ids})` shape is still read.
    fn ids(a: &[Value]) -> Vec<f64> {
        const MAX_CHOOSER_ENTRIES: usize = 40;
        let (table, limit) = match (a.first(), a.get(1)) {
            (Some(Value::Table(t)), _) => (t, MAX_CHOOSER_ENTRIES),
            (_, Some(Value::Table(t))) => (t, (n(a, 0).max(0.0) as usize).min(MAX_CHOOSER_ENTRIES)),
            _ => return Vec::new(),
        };
        let mut out = Vec::new();
        for k in 1..=limit.min(table.raw_len().max(limit)) {
            match table.get::<Value>(k) {
                Ok(Value::Integer(v)) => out.push(v as f64),
                Ok(Value::Number(v)) => out.push(v),
                _ => break,
            }
        }
        out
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
    with_inner!("complete_task", |_, i, a| {
        Ok(Value::Boolean(initiator(i).is_some_and(|c| {
            complete_task(&*i.host, c, n(a, 0) as u32)
        })))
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
    // the set calls answer -1 without the task system or an initiator (QuestManager::*taskinset)
    macro_rules! set_get {
        ($name:literal, $key:literal, $init:expr) => {
            with_inner!($name, |_, i, a| {
                let who = if $init { initiator(i) } else { Some(0) };
                Ok(Value::Integer(
                    who.and_then(|c| i.host.mob_get(c, $key, [n(a, 0), n(a, 1)]))
                        .unwrap_or(-1.0) as i64,
                ))
            });
        };
    }
    set_get!("first_task_in_set", "FirstTaskInSet", false);
    set_get!("last_task_in_set", "LastTaskInSet", false);
    set_get!("next_task_in_set", "NextTaskInSet", false);
    set_get!("enabled_task_count", "EnabledTaskCount", true);
    set_get!("active_tasks_in_set", "ActiveTasksInSet", true);
    set_get!("completed_tasks_in_set", "CompletedTasksInSet", true);
    set_get!("task_time_left", "TaskTimeLeft", true);
    with_inner!("task_set_selector", |_, i, a| {
        if let Some(c) = initiator(i) {
            let owner = f64::from(i.running_owner().map_or(0, |o| o.id));
            let ignore = f64::from(u8::from(matches!(a.get(1), Some(Value::Boolean(true)))));
            set(i, c, "TaskSetSelector", [n(a, 0), owner, ignore, 0.0]);
        }
        Ok(Value::Nil)
    });
    with_inner!("uncomplete_task", |_, i, a| {
        let task = n(a, 0) as u32;
        let Some(c) = initiator(i) else {
            return Ok(Value::Boolean(false));
        };
        Ok(Value::Boolean(uncomplete_task(&*i.host, c, task)))
    });
    // lua_are_tasks_completed returns an int; a non-table or empty list is 0
    with_inner!("are_tasks_completed", |_, i, a| {
        let Some(Value::Table(t)) = a.first() else {
            return Ok(Value::Integer(0));
        };
        Ok(Value::Integer(i64::from(
            initiator(i).is_some_and(|c| tasks_completed(&*i.host, c, t)),
        )))
    });
    Ok(())
}

/// `ClientTaskState::CompleteTask`: true when the task exists, held or not (no name: no such task)
pub(crate) fn complete_task(host: &dyn QuestHost, client: u32, task: u32) -> bool {
    host.act(HostAction::MobOp {
        id: client,
        op: MobOp::Set {
            key: "CompleteTask",
            args: [f64::from(task), 0.0, 0.0, 0.0],
        },
    });
    host.mob_get_str(0, "TaskName", [f64::from(task), 0.0])
        .is_some_and(|name| !name.is_empty())
}

/// `Client::UncompleteTask`: true when the client had the task recorded as completed; a completed
/// shared task is not one (`ClientTaskState::UncompleteTask` looks at `m_completed_tasks` only)
pub(crate) fn uncomplete_task(host: &dyn QuestHost, client: u32, task: u32) -> bool {
    let had = host
        .mob(client)
        .is_some_and(|m| m.tasks_completed_solo.contains(&task));
    host.act(HostAction::MobOp {
        id: client,
        op: MobOp::Set {
            key: "UncompleteTask",
            args: [f64::from(task), 0.0, 0.0, 0.0],
        },
    });
    had
}

/// `ClientTaskState::AreTasksCompleted` over the table's task ids (a non-number counts as task 0, the
/// list ends at the first nil); false without `TaskSystem:RecordCompletedTasks` or for an empty list.
/// Completed shared tasks do not count: it asks `IsTaskCompleted` without the client.
pub(crate) fn tasks_completed(host: &dyn QuestHost, client: u32, t: &Table) -> bool {
    if host.rule("TaskSystem:RecordCompletedTasks").as_deref() == Some("false") {
        return false;
    }
    let ids: Vec<u32> = (1..)
        .map_while(|k| match t.get::<Value>(k) {
            Ok(Value::Nil) | Err(_) => None,
            Ok(Value::Integer(v)) => Some(v as u32),
            Ok(Value::Number(v)) => Some(v as u32),
            Ok(_) => Some(0),
        })
        .take(10_000)
        .collect();
    let Some(m) = host.mob(client) else {
        return false;
    };
    !ids.is_empty() && ids.iter().all(|id| m.tasks_completed_solo.contains(id))
}
