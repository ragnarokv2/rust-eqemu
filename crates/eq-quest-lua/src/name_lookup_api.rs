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
];

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    for &(name, what, number) in LOOKUPS {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |lua, id: u32| {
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
