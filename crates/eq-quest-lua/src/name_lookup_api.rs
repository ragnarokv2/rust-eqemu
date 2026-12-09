//! `eq.get_char_name_by_id`, `get_char_id_by_name`, `get_guild_id_by_char_id`, `get_guild_name_by_id`,
//! `get_group_id_by_char_id`, `get_raid_id_by_char_id`, `get_npc_name_by_id`, `get_clean_npc_name_by_id`:
//! one database lookup each (`DataCall::NameLookup`), an empty string / 0 when there is no such row.

use crate::Inner;
use crate::host::DataCall;
use mlua::{Lua, Value};
use std::rc::Weak;

/// (Lua name, lookup, answers a number)
const LOOKUPS: &[(&str, &str, bool)] = &[
    ("get_char_name_by_id", "char_name", false),
    ("get_guild_id_by_char_id", "guild_id", true),
    ("get_guild_name_by_id", "guild_name", false),
    ("get_group_id_by_char_id", "group_id", true),
    ("get_raid_id_by_char_id", "raid_id", true),
    ("get_npc_name_by_id", "npc_name", false),
    ("get_clean_npc_name_by_id", "clean_npc_name", false),
    ("get_faction_name", "faction_name", false),
    ("get_skill_name", "skill_name", false),
    ("get_language_name", "language_name", false),
    ("get_body_type_name", "body_type_name", false),
    ("get_ldon_theme_name", "ldon_theme_name", false),
];

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    for &(name, what, number) in LOOKUPS {
        let m = me.clone();
        eq.set(
            name,
            // luabind casts a negative number to the unsigned id: -4 is an id no row has, not an error
            lua.create_function(move |lua, id: i64| {
                let id = id as u32;
                let v = m
                    .upgrade()
                    .and_then(|i| {
                        i.host.data_call(DataCall::NameLookup {
                            what,
                            id,
                            name: String::new(),
                        })
                    })
                    .unwrap_or_default();
                Ok(if number {
                    Value::Integer(v.parse().unwrap_or(0))
                } else {
                    Value::String(lua.create_string(&v)?)
                })
            })?,
        )?;
    }
    // seconds_to_time(seconds) / time_to_seconds("2h")
    let m = me.clone();
    eq.set(
        "seconds_to_time",
        lua.create_function(move |_, seconds: i32| {
            Ok(m.upgrade()
                .and_then(|i| {
                    i.host.data_call(DataCall::NameLookup {
                        what: "seconds_to_time",
                        id: seconds as u32,
                        name: String::new(),
                    })
                })
                .unwrap_or_default())
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "time_to_seconds",
        lua.create_function(move |_, text: String| {
            Ok(m.upgrade()
                .and_then(|i| {
                    i.host.data_call(DataCall::NameLookup {
                        what: "time_to_seconds",
                        id: 0,
                        name: text,
                    })
                })
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0))
        })?,
    )?;
    // is_hotzone / is_raining / is_snowing: the running zone's state (false without a zone)
    for (name, field) in [
        ("is_hotzone", "IsHotzone"),
        ("is_raining", "IsRaining"),
        ("is_snowing", "IsSnowing"),
    ] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, ()| {
                Ok(matches!(
                    m.upgrade().and_then(|i| i.host.zone_field(field)),
                    Some(crate::ItemVal::Bool(true))
                ))
            })?,
        )?;
    }
    // set_hotzone(bool): Zone::SetIsHotzone
    let m = me.clone();
    eq.set(
        "set_hotzone",
        lua.create_function(move |_, on: bool| {
            if let Some(i) = m.upgrade() {
                i.host.act(crate::host::HostAction::ZoneSet {
                    key: "hotzone",
                    value: i64::from(on),
                });
            }
            Ok(())
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "get_hex_color_code",
        lua.create_function(move |_, name: String| {
            Ok(m.upgrade()
                .and_then(|i| {
                    i.host.data_call(DataCall::NameLookup {
                        what: "hex_color",
                        id: 0,
                        name,
                    })
                })
                .unwrap_or_default())
        })?,
    )?;
    let m = me;
    eq.set(
        "get_char_id_by_name",
        lua.create_function(move |_, name: String| {
            Ok(m.upgrade()
                .and_then(|i| {
                    i.host.data_call(DataCall::NameLookup {
                        what: "char_id",
                        id: 0,
                        name,
                    })
                })
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0))
        })?,
    )?;
    Ok(())
}
