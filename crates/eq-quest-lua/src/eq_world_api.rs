//! `eq.*` calls of the initiating player and the zone: `marquee`, `zone` / `zone_group` / `zone_raid`,
//! `whisper`, `rain`, `snow` and `set_sky`.

use crate::Inner;
use crate::act_api::ActOp;
use crate::host::{DataCall, EntKind, HostAction};
use mlua::{Lua, Table, Value, Variadic};
use std::rc::Weak;

fn num(v: &Value) -> f64 {
    match v {
        Value::Integer(n) => *n as f64,
        Value::Number(n) => *n,
        _ => 0.0,
    }
}

/// The client that started the running script
fn initiator(i: &Inner) -> Option<u32> {
    i.running_initiator()
        .filter(|r| r.kind == EntKind::Client)
        .map(|r| r.id)
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    // marquee(type, message[, duration]) / (type, priority, fade_in, fade_out, duration, message): to the
    // initiator; the short forms are priority 510, fade in 0, fade out 3000, duration 3000
    let m = me.clone();
    eq.set(
        "marquee",
        lua.create_function(move |_, a: Variadic<Value>| {
            let Some(i) = m.upgrade() else {
                return Ok(());
            };
            let Some(client) = initiator(&i) else {
                return Ok(());
            };
            let n = |k: usize| a.get(k).map_or(0, |v| num(v) as u32);
            let s = |k: usize| match a.get(k) {
                Some(Value::String(s)) => s.to_string_lossy(),
                Some(v) => num(v).to_string(),
                None => String::new(),
            };
            let (priority, fade_in, fade_out, duration, text) = if a.len() >= 6 {
                (n(1), n(2), n(3), n(4), s(5))
            } else {
                (510, 0, 3000, if a.len() >= 3 { n(2) } else { 3000 }, s(1))
            };
            i.host.act(HostAction::Marquee {
                client,
                typ: n(0),
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            });
            Ok(())
        })?,
    )?;
    // zone(name) / zone_group(name) / zone_raid(name): QuestManager::Zone* = Client::MoveZone* of the initiator
    for (name, scope) in [("zone", 0u8), ("zone_group", 1), ("zone_raid", 2)] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, zone: String| {
                if let Some(i) = m.upgrade()
                    && let Some(id) = initiator(&i)
                {
                    i.host.act(HostAction::Act {
                        id,
                        op: ActOp::MoveZone {
                            zone,
                            instance: 0,
                            pos: [0.0; 4],
                            scope,
                        },
                    });
                }
                Ok(())
            })?,
        )?;
    }
    // whisper(message): the NPC "whispers" to the initiator (Chat::EchoChat1)
    let m = me.clone();
    eq.set(
        "whisper",
        lua.create_function(move |_, text: String| {
            if let Some(i) = m.upgrade()
                && let Some(client) = initiator(&i)
                && let Some(owner) = i.running_owner()
            {
                let name = i
                    .host
                    .mob(owner.id)
                    .map_or(String::new(), |o| crate::api::clean_name(&o.name));
                i.host
                    .mob_message(client, 315, &format!("{name} whispers, '{text}'"));
            }
            Ok(())
        })?,
    )?;
    // create_guild(name, leader) / set_guild(guild_id, rank): for the initiator
    let m = me.clone();
    eq.set(
        "create_guild",
        lua.create_function(move |_, (name, leader): (String, String)| {
            if let Some(i) = m.upgrade()
                && let Some(client) = initiator(&i)
            {
                i.host.act(HostAction::Guild {
                    client,
                    create: true,
                    guild_id: 0,
                    rank: 0,
                    name,
                    leader,
                });
            }
            Ok(())
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "set_guild",
        lua.create_function(move |_, (guild_id, rank): (u32, u8)| {
            if let Some(i) = m.upgrade()
                && let Some(client) = initiator(&i)
            {
                i.host.act(HostAction::Guild {
                    client,
                    create: false,
                    guild_id,
                    rank,
                    name: String::new(),
                    leader: String::new(),
                });
            }
            Ok(())
        })?,
    )?;
    // clear_spawn_timers(): Zone::ClearSpawnTimers
    let m = me.clone();
    eq.set(
        "clear_spawn_timers",
        lua.create_function(move |_, ()| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "clear_spawn_timers",
                    value: 0,
                });
            }
            Ok(())
        })?,
    )?;
    // process_mobs_while_zone_empty(on): QuestManager::processmobswhilezoneempty
    let m = me.clone();
    eq.set(
        "process_mobs_while_zone_empty",
        lua.create_function(move |_, on: bool| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "process_mobs_while_zone_empty",
                    value: i64::from(on),
                });
            }
            Ok(())
        })?,
    )?;
    // get_dz_task_id(): QuestManager::GetCurrentDzTaskID; end_dz_task([send_fail]): EndCurrentDzTask
    let m = me.clone();
    eq.set(
        "get_dz_task_id",
        lua.create_function(move |_, ()| {
            let Some(i) = m.upgrade() else { return Ok(0) };
            if i.host.rule("TaskSystem:EnableTaskSystem").as_deref() != Some("true") {
                return Ok(0);
            }
            let dz_id = i.host.mob_get(0, "DzHereId", [0.0; 2]).unwrap_or(0.0) as u32;
            if dz_id == 0 {
                return Ok(0);
            }
            Ok(i.host
                .data_call(DataCall::DzTaskId { dz_id })
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0))
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "end_dz_task",
        lua.create_function(move |_, send_fail: Option<bool>| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "end_dz_task",
                    value: i64::from(send_fail.unwrap_or(false)),
                });
            }
            Ok(())
        })?,
    )?;
    // remove_spawn_point(spawn2_id) / add_spawn_point({spawn2_id = .., spawngroup_id = .., x, y, z, heading,
    // respawn, variance[, timeleft, grid, path_when_zone_idle, condition_id, condition_min_value, enabled,
    // animation]}): lua_remove_spawn_point / lua_add_spawn_point. A missing or mistyped required field does
    // nothing; a mistyped optional one keeps its default.
    let m = me.clone();
    eq.set(
        "remove_spawn_point",
        lua.create_function(move |_, id: u32| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "remove_spawn_point",
                    value: i64::from(id),
                });
            }
            Ok(())
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "add_spawn_point",
        lua.create_function(move |_, t: Value| {
            let (Some(i), Value::Table(t)) = (m.upgrade(), t) else {
                return Ok(());
            };
            let req_u = |k: &str| t.get::<Option<u32>>(k).ok().flatten();
            let req_f = |k: &str| t.get::<Option<f32>>(k).ok().flatten();
            let (
                Some(spawn2_id),
                Some(spawngroup_id),
                Some(x),
                Some(y),
                Some(z),
                Some(h),
                Some(respawn),
                Some(variance),
            ) = (
                req_u("spawn2_id"),
                req_u("spawngroup_id"),
                req_f("x"),
                req_f("y"),
                req_f("z"),
                req_f("heading"),
                req_u("respawn"),
                req_u("variance"),
            )
            else {
                return Ok(());
            };
            let opt_i = |k: &str, d: i32| t.get::<Option<i32>>(k).ok().flatten().unwrap_or(d);
            let opt_b = |k: &str, d: bool| t.get::<Option<bool>>(k).ok().flatten().unwrap_or(d);
            i.host.act(HostAction::AddSpawnPoint {
                spawn2_id,
                spawngroup_id,
                pos: [x, y, z, h],
                respawn,
                variance,
                timeleft: req_u("timeleft").unwrap_or(0),
                grid: req_u("grid").unwrap_or(0),
                path_when_zone_idle: opt_b("path_when_zone_idle", false),
                condition_id: opt_i("condition_id", 0),
                condition_min_value: opt_i("condition_min_value", 0),
                enabled: opt_b("enabled", true),
                animation: opt_i("animation", 0),
            });
            Ok(())
        })?,
    )?;
    // clear_opcode(op) / map_opcodes(): ClearMappedOpcode / MapOpcodes of the zone's handler tables
    let m = me.clone();
    eq.set(
        "clear_opcode",
        lua.create_function(move |_, op: i64| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "clear_opcode",
                    value: op,
                });
            }
            Ok(())
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "map_opcodes",
        lua.create_function(move |_, ()| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "map_opcodes",
                    value: 0,
                });
            }
            Ok(())
        })?,
    )?;
    // clear_npctype_cache(npc_type_id): QuestManager::ClearNPCTypeCache
    let m = me.clone();
    eq.set(
        "clear_npctype_cache",
        lua.create_function(move |_, id: i32| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "clear_npctype_cache",
                    value: i64::from(id),
                });
            }
            Ok(())
        })?,
    )?;
    // reloadzonestaticdata(): QuestManager::ReloadZoneStaticData
    let m = me.clone();
    eq.set(
        "reloadzonestaticdata",
        lua.create_function(move |_, ()| {
            if let Some(i) = m.upgrade() {
                i.host.act(HostAction::ZoneSet {
                    key: "reload_static_data",
                    value: 0,
                });
            }
            Ok(())
        })?,
    )?;
    // rain(weather) / snow(weather) / set_sky(sky); upstream's lua_snow calls quest_manager.rain (lua_general.cpp:464),
    // so eq.snow(1) sets the weather to 1, which is rain
    for (name, key) in [("rain", "rain"), ("snow", "rain"), ("set_sky", "sky")] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, v: i32| {
                if let Some(i) = m.upgrade() {
                    i.host.act(HostAction::ZoneSet {
                        key,
                        value: i64::from(v as u32),
                    });
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}
