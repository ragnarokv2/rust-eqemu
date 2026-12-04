//! The cross-zone and world-wide functions of lua_general.cpp (`eq.cross_zone_*`, `eq.world_wide_*`):
//! each builds one `CzMsg` that the zone encodes as the ServerOP_CZ* / ServerOP_WW* packet.
//!
//! The upstream names are `cross_zone_<action>_by_<target>` (targets: char_id, client_name,
//! expedition_id, group_id, guild_id, raid_id; `message_player` and `signal_client` use `name`
//! instead of `client_name`, `signal_npc` is `by_npctype_id`) and `world_wide_<action>`, whose
//! trailing optional arguments are the status range. The LDoN functions are not bound.

use std::rc::{Rc, Weak};

use mlua::{Lua, Value, Variadic};

use crate::Inner;
use crate::host::HostAction;

/// CZUpdateType_*: who a cross-zone packet is for, or (world wide) every client in a status range.
#[derive(Clone, Debug, PartialEq)]
pub enum CzWho {
    Character(u32),
    Group(u32),
    Raid(u32),
    Guild(u32),
    Expedition(u32),
    Name(String),
    /// NPC type id
    Npc(u32),
    Status {
        min: u8,
        max: u8,
    },
    AllNpcs,
}

/// CZTaskUpdateSubtype_*
pub const TASK_RESET: u8 = 0;
pub const TASK_UPDATE: u8 = 1;
pub const TASK_ASSIGN: u8 = 2;
pub const TASK_DISABLE: u8 = 3;
pub const TASK_ENABLE: u8 = 4;
pub const TASK_FAIL: u8 = 5;
pub const TASK_REMOVE: u8 = 6;

#[derive(Clone, Debug, PartialEq)]
pub enum CzWhat {
    Message {
        typ: u32,
        text: String,
    },
    Marquee {
        typ: u32,
        priority: u32,
        fade_in: u32,
        fade_out: u32,
        duration: u32,
        text: String,
    },
    Signal(i32),
    EntityVariable {
        name: String,
        value: String,
    },
    MoveZone {
        zone: String,
        pos: [f32; 4],
    },
    MoveInstance {
        instance_id: u16,
        pos: [f32; 4],
    },
    /// Cast (true) or Remove
    Spell {
        cast: bool,
        spell_id: u32,
    },
    Task {
        sub: u8,
        task: u32,
        sub_id: i32,
        count: i32,
        enforce_level: bool,
    },
    Dialogue(String),
    /// received only: the LDoN update is the adventure code's (see `LdonUpdate` for the sender)
    Ldon,
    /// `cross_zone_*_ldon_*` / `world_wide_*_ldon_*`: subtype 0 add loss, 1 add points, 2 add win,
    /// 3 remove loss, 4 remove win (`CZLDoNUpdateSubtype`); `points` is 1 outside the points subtype
    LdonUpdate {
        subtype: u8,
        theme_id: u32,
        points: i32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CzMsg {
    pub who: CzWho,
    pub what: CzWhat,
}

fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Integer(i)) => *i,
        Some(Value::Number(n)) => *n as i64,
        Some(Value::String(s)) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

fn float(v: Option<&Value>) -> f32 {
    match v {
        Some(Value::Number(n)) => *n as f32,
        Some(Value::Integer(i)) => *i as f32,
        Some(Value::String(s)) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.to_string_lossy().to_string(),
        Some(Value::Integer(i)) => i.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The what of a cross-zone `action` from the arguments after the target; None for an unknown action
/// or too few arguments.
fn cz_what(action: &str, a: &[Value]) -> Option<CzWhat> {
    let g = |i: usize| a.get(i);
    let need = |n: usize| (a.len() >= n).then_some(());
    let task = |sub: u8, sub_id: i32, count: i32, enforce: bool| CzWhat::Task {
        sub,
        task: int(g(0)) as u32,
        sub_id,
        count,
        enforce_level: enforce,
    };
    Some(match action {
        "assign_task" => {
            need(1)?;
            task(
                TASK_ASSIGN,
                -1,
                1,
                matches!(g(1), Some(Value::Boolean(true))),
            )
        }
        "disable_task" => {
            need(1)?;
            task(TASK_DISABLE, -1, 1, false)
        }
        "add_ldon_loss" | "add_ldon_win" | "remove_ldon_loss" | "remove_ldon_win" => {
            need(1)?;
            CzWhat::LdonUpdate {
                subtype: match action {
                    "add_ldon_loss" => 0,
                    "add_ldon_win" => 2,
                    "remove_ldon_loss" => 3,
                    _ => 4,
                },
                theme_id: int(g(0)) as u32,
                points: 1,
            }
        }
        "add_ldon_points" => {
            need(2)?;
            CzWhat::LdonUpdate {
                subtype: 1,
                theme_id: int(g(0)) as u32,
                points: int(g(1)) as i32,
            }
        }
        "enable_task" => {
            need(1)?;
            task(TASK_ENABLE, -1, 1, false)
        }
        "fail_task" => {
            need(1)?;
            task(TASK_FAIL, -1, 1, false)
        }
        "remove_task" => {
            need(1)?;
            task(TASK_REMOVE, -1, 1, false)
        }
        "reset_activity" => {
            need(2)?;
            task(TASK_RESET, int(g(1)) as i32, 1, false)
        }
        "update_activity" => {
            need(2)?;
            let count = if a.len() > 2 { int(g(2)) as i32 } else { 1 };
            task(TASK_UPDATE, int(g(1)) as i32, count, false)
        }
        "cast_spell" | "remove_spell" => {
            need(1)?;
            CzWhat::Spell {
                cast: action == "cast_spell",
                spell_id: int(g(0)) as u32,
            }
        }
        "dialogue_window" => {
            need(1)?;
            CzWhat::Dialogue(text(g(0)))
        }
        "marquee" => {
            need(6)?;
            CzWhat::Marquee {
                typ: int(g(0)) as u32,
                priority: int(g(1)) as u32,
                fade_in: int(g(2)) as u32,
                fade_out: int(g(3)) as u32,
                duration: int(g(4)) as u32,
                text: text(g(5)),
            }
        }
        "set_entity_variable" => {
            need(2)?;
            CzWhat::EntityVariable {
                name: text(g(0)),
                value: text(g(1)),
            }
        }
        "signal_client" | "signal_npc" => {
            need(1)?;
            CzWhat::Signal(int(g(0)) as i32)
        }
        "move_player" => {
            need(1)?;
            CzWhat::MoveZone {
                zone: text(g(0)),
                pos: [float(g(1)), float(g(2)), float(g(3)), float(g(4))],
            }
        }
        "move_instance" => {
            need(1)?;
            CzWhat::MoveInstance {
                instance_id: int(g(0)) as u16,
                pos: [float(g(1)), float(g(2)), float(g(3)), float(g(4))],
            }
        }
        _ => return None,
    })
}

/// The cross-zone target kind of a function name suffix, from its first argument.
fn cz_who(suffix: &str, v: Option<&Value>) -> Option<CzWho> {
    let id = int(v) as u32;
    Some(match suffix {
        "char_id" => CzWho::Character(id),
        "group_id" => CzWho::Group(id),
        "raid_id" => CzWho::Raid(id),
        "guild_id" => CzWho::Guild(id),
        "expedition_id" => CzWho::Expedition(id),
        "client_name" | "name" => CzWho::Name(text(v)),
        "npctype_id" => CzWho::Npc(id),
        _ => return None,
    })
}

const CZ_ACTIONS: [&str; 20] = [
    "add_ldon_loss",
    "add_ldon_points",
    "add_ldon_win",
    "remove_ldon_loss",
    "remove_ldon_win",
    "assign_task",
    "cast_spell",
    "dialogue_window",
    "disable_task",
    "enable_task",
    "fail_task",
    "marquee",
    "move_instance",
    "move_player",
    "remove_spell",
    "remove_task",
    "reset_activity",
    "set_entity_variable",
    "update_activity",
    "message_player",
];
const CZ_TARGETS: [&str; 6] = [
    "char_id",
    "client_name",
    "expedition_id",
    "group_id",
    "guild_id",
    "raid_id",
];
/// WW actions and the number of arguments before the optional status range
const WW_ACTIONS: [(&str, usize); 23] = [
    ("add_ldon_loss", 1),
    ("add_ldon_points", 2),
    ("add_ldon_win", 1),
    ("remove_ldon_loss", 1),
    ("remove_ldon_win", 1),
    ("assign_task", 1),
    ("cast_spell", 1),
    ("dialogue_window", 1),
    ("disable_task", 1),
    ("enable_task", 1),
    ("fail_task", 1),
    ("marquee", 6),
    ("message", 2),
    ("move", 1),
    ("move_instance", 1),
    ("remove_spell", 1),
    ("remove_task", 1),
    ("reset_activity", 2),
    ("set_entity_variable_client", 2),
    ("signal_client", 1),
    ("update_activity", 2),
    ("set_entity_variable_npc", 2),
    ("signal_npc", 1),
];

/// `world_wide_*`: the arguments, then min_status and max_status (both default 0). The task
/// functions with an optional argument (assign_task's enforce flag, update_activity's count) are
/// told apart by the argument count, as the C++ overloads are.
fn ww_msg(action: &str, base: usize, a: &[Value]) -> Option<CzMsg> {
    // the optional middle argument
    let optional = matches!(action, "assign_task" | "update_activity") as usize;
    let npc = matches!(action, "set_entity_variable_npc" | "signal_npc");
    if a.len() < base {
        return None;
    }
    let (min, max) = if npc {
        (0, 0)
    } else {
        let rest = &a[base + optional.min(a.len() - base)..];
        (int(rest.first()) as u8, int(rest.get(1)) as u8)
    };
    let what = match action {
        "message" => CzWhat::Message {
            typ: int(a.first()) as u32,
            text: text(a.get(1)),
        },
        "move" => CzWhat::MoveZone {
            zone: text(a.first()),
            pos: [0.0; 4],
        },
        "set_entity_variable_client" | "set_entity_variable_npc" => {
            cz_what("set_entity_variable", a)?
        }
        "signal_client" | "signal_npc" => cz_what("signal_client", a)?,
        other => cz_what(other, &a[..a.len().min(base + optional)])?,
    };
    let who = match action {
        "set_entity_variable_npc" | "signal_npc" => CzWho::AllNpcs,
        _ => CzWho::Status { min, max },
    };
    Some(CzMsg { who, what })
}

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let inner = move || -> mlua::Result<Rc<Inner>> {
        me.upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    // cross_zone_<action>_by_<target>(target, args...) (message_player: type, target, message)
    let mut cz: Vec<(String, &'static str, String)> = vec![];
    for action in CZ_ACTIONS {
        for target in CZ_TARGETS {
            let t = if action == "message_player" && target == "client_name" {
                "name"
            } else {
                target
            };
            cz.push((format!("cross_zone_{action}_by_{t}"), action, t.to_string()));
        }
    }
    for target in [
        "char_id",
        "name",
        "expedition_id",
        "group_id",
        "guild_id",
        "raid_id",
    ] {
        cz.push((
            format!("cross_zone_signal_client_by_{target}"),
            "signal_client",
            target.to_string(),
        ));
    }
    cz.push((
        "cross_zone_signal_npc_by_npctype_id".into(),
        "signal_npc",
        "npctype_id".into(),
    ));
    for (name, action, target) in cz {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, a: Variadic<Value>| {
                let inn = i()?;
                let a: &[Value] = &a;
                // message_player takes the message type first
                let (who, rest): (Option<CzWho>, &[Value]) = if action == "message_player" {
                    (cz_who(&target, a.get(1)), a.get(2..).unwrap_or(&[]))
                } else {
                    (cz_who(&target, a.first()), a.get(1..).unwrap_or(&[]))
                };
                let what = if action == "message_player" {
                    (a.len() >= 3).then(|| CzWhat::Message {
                        typ: int(a.first()) as u32,
                        text: text(rest.first()),
                    })
                } else {
                    cz_what(action, rest)
                };
                if let (Some(who), Some(what)) = (who, what) {
                    inn.host.act(HostAction::CrossZone(CzMsg { who, what }));
                }
                Ok(())
            })?,
        )?;
    }
    for (action, base) in WW_ACTIONS {
        let i = inner.clone();
        eq.set(
            format!("world_wide_{action}"),
            lua.create_function(move |_, a: Variadic<Value>| {
                let inn = i()?;
                if let Some(m) = ww_msg(action, base, &a) {
                    inn.host.act(HostAction::CrossZone(m));
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(lua: &Lua, src: &str) -> Vec<Value> {
        lua.load(format!("return {src}"))
            .eval::<mlua::MultiValue>()
            .unwrap()
            .into_iter()
            .collect()
    }

    #[test]
    fn ldon_updates_carry_the_subtype_theme_and_points() {
        let lua = Lua::new();
        let ldon = |what: Option<CzWhat>| match what {
            Some(CzWhat::LdonUpdate {
                subtype,
                theme_id,
                points,
            }) => Some((subtype, theme_id, points)),
            _ => None,
        };
        let a = vals(&lua, "3");
        assert_eq!(ldon(cz_what("add_ldon_loss", &a)), Some((0, 3, 1)));
        assert_eq!(ldon(cz_what("add_ldon_win", &a)), Some((2, 3, 1)));
        assert_eq!(ldon(cz_what("remove_ldon_loss", &a)), Some((3, 3, 1)));
        assert_eq!(ldon(cz_what("remove_ldon_win", &a)), Some((4, 3, 1)));
        // points need the points argument
        assert_eq!(ldon(cz_what("add_ldon_points", &a)), None);
        let a = vals(&lua, "3, -5");
        assert_eq!(ldon(cz_what("add_ldon_points", &a)), Some((1, 3, -5)));
        let m = ww_msg("add_ldon_points", 2, &vals(&lua, "4, 9, 10, 80")).unwrap();
        assert_eq!(m.who, CzWho::Status { min: 10, max: 80 });
        assert_eq!(ldon(Some(m.what)), Some((1, 4, 9)));
    }

    #[test]
    fn world_wide_overloads_are_told_apart_by_the_argument_count() {
        let lua = Lua::new();
        let m = ww_msg("update_activity", 2, &vals(&lua, "7, 2")).unwrap();
        assert_eq!(m.who, CzWho::Status { min: 0, max: 0 });
        assert!(matches!(
            m.what,
            CzWhat::Task {
                sub: 1,
                task: 7,
                sub_id: 2,
                count: 1,
                ..
            }
        ));
        let m = ww_msg("update_activity", 2, &vals(&lua, "7, 2, 5, 10, 80")).unwrap();
        assert_eq!(m.who, CzWho::Status { min: 10, max: 80 });
        assert!(matches!(m.what, CzWhat::Task { count: 5, .. }));
        let m = ww_msg("assign_task", 1, &vals(&lua, "9, true, 50")).unwrap();
        assert_eq!(m.who, CzWho::Status { min: 50, max: 0 });
        assert!(matches!(
            m.what,
            CzWhat::Task {
                sub: 2,
                enforce_level: true,
                ..
            }
        ));
        let m = ww_msg("message", 2, &vals(&lua, "15, 'hi', 100, 255")).unwrap();
        assert_eq!(m.who, CzWho::Status { min: 100, max: 255 });
        let m = ww_msg("signal_npc", 1, &vals(&lua, "4")).unwrap();
        assert_eq!((m.who, m.what), (CzWho::AllNpcs, CzWhat::Signal(4)));
        assert!(ww_msg("marquee", 6, &vals(&lua, "1, 2")).is_none());
    }

    #[test]
    fn cross_zone_arguments_follow_the_target() {
        let lua = Lua::new();
        assert_eq!(
            cz_what("move_player", &vals(&lua, "'bazaar', 1, 2.5, 3")),
            Some(CzWhat::MoveZone {
                zone: "bazaar".into(),
                pos: [1.0, 2.5, 3.0, 0.0]
            })
        );
        assert!(matches!(
            cz_what("update_activity", &vals(&lua, "7, 2, 4")),
            Some(CzWhat::Task {
                sub: 1,
                count: 4,
                ..
            })
        ));
        assert_eq!(
            cz_who("client_name", vals(&lua, "'Bob'").first()),
            Some(CzWho::Name("Bob".into()))
        );
        assert!(cz_what("nope", &[]).is_none());
    }
}
