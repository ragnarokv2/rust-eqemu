//! The recipe calls of `eq` and `Client`: `eq.get_recipe_name`, `get_recipe_made_count`, `has_recipe_learned`
//! (of the initiator), `enable_recipe` / `disable_recipe`, the `get_recipe_*_item_ids` lists and the
//! `get_recipe_*_count` reads (`DataCall::NameLookup` `recipe_*`; `-1` for a missing recipe or entry).

use crate::Inner;
use crate::host::{DataCall, QuestHost};
use mlua::{Lua, Table, Value};
use std::rc::Weak;

/// `Client::GetRecipeMadeCount` / `HasRecipeLearned` of a character
pub(crate) fn char_recipe(
    host: &dyn QuestHost,
    what: &'static str,
    char_id: u32,
    recipe: u32,
) -> i64 {
    host.data_call(DataCall::NameLookup {
        what,
        id: recipe,
        name: char_id.to_string(),
    })
    .and_then(|v| v.parse().ok())
    .unwrap_or(0)
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    let call =
        move |what: &'static str, recipe: u32, name: String| me_call(&me, what, recipe, name);
    fn me_call(me: &Weak<Inner>, what: &'static str, recipe: u32, name: String) -> Option<String> {
        me.upgrade()?.host.data_call(DataCall::NameLookup {
            what,
            id: recipe,
            name,
        })
    }
    let c = call.clone();
    eq.set(
        "get_recipe_name",
        lua.create_function(move |_, id: u32| {
            Ok(c("recipe_name", id, String::new()).unwrap_or_default())
        })?,
    )?;
    for (lua_name, what) in [
        ("enable_recipe", "recipe_enable"),
        ("disable_recipe", "recipe_disable"),
    ] {
        let c = call.clone();
        eq.set(
            lua_name,
            lua.create_function(move |_, id: u32| {
                Ok(c(what, id, String::new()).as_deref() == Some("1"))
            })?,
        )?;
    }
    for kind in ["component", "container", "fail", "salvage", "success"] {
        let (ids, count): (&'static str, &'static str) = match kind {
            "component" => ("recipe_items_component", "recipe_count_component"),
            "container" => ("recipe_items_container", ""),
            "fail" => ("recipe_items_fail", "recipe_count_fail"),
            "salvage" => ("recipe_items_salvage", "recipe_count_salvage"),
            _ => ("recipe_items_success", "recipe_count_success"),
        };
        let c = call.clone();
        eq.set(
            format!("get_recipe_{kind}_item_ids"),
            lua.create_function(move |lua, id: u32| {
                let v = c(ids, id, String::new()).unwrap_or_default();
                lua.create_sequence_from(v.split(',').filter_map(|s| s.parse::<u32>().ok()))
            })?,
        )?;
        if !count.is_empty() {
            let c = call.clone();
            eq.set(
                format!("get_recipe_{kind}_count"),
                lua.create_function(move |_, (id, item): (u32, u32)| {
                    Ok(c(count, id, item.to_string())
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or(-1))
                })?,
            )?;
        }
    }
    Ok(())
}

/// the initiator's character id, for the calls that read the running script's player
pub(crate) fn initiator_char(i: &Inner) -> Option<u32> {
    let id = i
        .running_initiator()
        .filter(|r| r.kind == crate::host::EntKind::Client)?
        .id;
    i.host.mob(id).map(|m| m.character_id)
}

pub(crate) fn install_initiator(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    for (name, what) in [
        ("get_recipe_made_count", "recipe_made"),
        ("has_recipe_learned", "recipe_learned"),
    ] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, id: u32| {
                let n = m
                    .upgrade()
                    .and_then(|i| initiator_char(&i).map(|c| char_recipe(&*i.host, what, c, id)))
                    .unwrap_or(0);
                Ok(if what == "recipe_made" {
                    Value::Integer(n)
                } else {
                    Value::Boolean(n != 0)
                })
            })?,
        )?;
    }
    Ok(())
}
