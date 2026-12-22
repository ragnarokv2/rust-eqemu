//! The `luabind::constructor`s of the C++ lua_*.cpp classes besides the entity ones (`bindings.rs`),
//! `Packet` and `Database`: `Spell(id)`, `Item(id)`, `ItemInst(id[, charges])` and the empty forms, which
//! make a null object. `EntityList()` and `Zones()` have no null form here and are not bound.

use std::rc::Rc;

use mlua::{IntoLua, Lua, Table, Value, Variadic};

use crate::api::{Group, Inventory, ItemInst, Raid, Spawn};
use crate::{ItemInfo, ItemVal, QuestHost};

/// luabind's `int` takes a number only
fn int(v: &Value) -> mlua::Result<i64> {
    match v {
        Value::Integer(i) => Ok(*i),
        Value::Number(n) => Ok(*n as i64),
        _ => Err(no_overload()),
    }
}

fn no_overload() -> mlua::Error {
    mlua::Error::runtime("No matching overload found for the constructor")
}

/// `database.GetItem`: the item's id, or None for one that does not exist
fn item_id(host: &dyn QuestHost, v: &Value) -> mlua::Result<Option<u32>> {
    Ok(u32::try_from(int(v)?)
        .ok()
        .filter(|&id| id != 0 && host.item_field(id, "ID").is_some()))
}

/// `SharedDatabase::CreateItem(id, charges)` with `CreateBaseItem`'s minimum charges
fn create_item(host: &dyn QuestHost, id: u32, charges: i16) -> ItemInst {
    let num = |name: &str| match host.item_field(id, name) {
        Some(ItemVal::Int(n)) => n,
        Some(ItemVal::Bool(b)) => i64::from(b),
        _ => 0,
    };
    let stackable = num("Stackable") != 0;
    let mut charges = i32::from(charges);
    if (charges == 0 && num("MaxCharges") == -1) || (charges <= 0 && stackable) {
        charges = 1;
    }
    let name = match host.item_field(id, "Name") {
        Some(ItemVal::Str(s)) => s,
        _ => String::new(),
    };
    ItemInst::new(ItemInfo {
        id,
        charges,
        name,
        stackable,
        ext: None,
    })
}

fn class(
    lua: &Lua,
    name: &str,
    make: impl Fn(&Lua, &[Value]) -> mlua::Result<Value> + 'static,
) -> mlua::Result<()> {
    let g = lua.globals();
    let table = match g.get::<Option<Table>>(name)? {
        Some(t) => t,
        None => {
            let t = lua.create_table()?;
            g.set(name, &t)?;
            t
        }
    };
    let mt = lua.create_table()?;
    mt.set(
        "__call",
        // the first argument is the class table itself
        lua.create_function(move |lua, (_, a): (Value, Variadic<Value>)| make(lua, &a))?,
    )?;
    table.set_metatable(Some(mt));
    Ok(())
}

/// A class with the empty constructor only
fn null_class<T: mlua::UserData + 'static>(
    lua: &Lua,
    name: &str,
    null: impl Fn() -> T + 'static,
) -> mlua::Result<()> {
    class(lua, name, move |lua, a| match a {
        [] => null().into_lua(lua),
        _ => Err(no_overload()),
    })
}

pub(crate) fn install(lua: &Lua, host: Rc<dyn QuestHost>) -> mlua::Result<()> {
    let h = host.clone();
    class(lua, "Spell", move |lua, a| {
        let id = match a {
            [] => None,
            [id] => u32::try_from(int(id)?)
                .ok()
                .filter(|&id| h.is_valid_spell(id)),
            _ => return Err(no_overload()),
        };
        lua.create_userdata(crate::bindings::Spell {
            id: id.unwrap_or(0),
            valid: id.is_some(),
        })
        .map(Value::UserData)
    })?;
    let h = host.clone();
    class(lua, "Item", move |lua, a| {
        let id = match a {
            [] => None,
            [id] => item_id(&*h, id)?,
            _ => return Err(no_overload()),
        };
        lua.create_userdata(crate::item_api::Item {
            id: id.unwrap_or(0),
            host: Some(h.clone()),
        })
        .map(Value::UserData)
    })?;
    let h = host.clone();
    class(lua, "ItemInst", move |lua, a| {
        let (id, charges) = match a {
            [] => (None, 0),
            [id] => (item_id(&*h, id)?, 0),
            [id, charges] => (item_id(&*h, id)?, int(charges)? as i16),
            _ => return Err(no_overload()),
        };
        lua.create_userdata(id.map_or_else(ItemInst::default, |id| create_item(&*h, id, charges)))
            .map(Value::UserData)
    })?;
    let h = host.clone();
    null_class(lua, "Spawn", move || Spawn {
        host: h.clone(),
        id: 0,
    })?;
    let h = host.clone();
    null_class(lua, "Raid", move || Raid {
        host: h.clone(),
        id: 0,
        members: vec![],
    })?;
    let h = host.clone();
    null_class(lua, "Group", move || Group {
        host: h.clone(),
        id: 0,
        members: vec![],
    })?;
    let h = host.clone();
    null_class(lua, "Inventory", move || Inventory {
        host: h.clone(),
        client: 0,
    })?;
    let h = host.clone();
    null_class(lua, "Buff", move || crate::buff_api::Buff {
        host: h.clone(),
        mob: 0,
        slot: u32::MAX,
    })?;
    let h = host.clone();
    // door id 0 is a door a zone can have
    null_class(lua, "Door", move || {
        crate::data_api::Door::new(h.clone(), u32::MAX)
    })?;
    let h = host.clone();
    null_class(lua, "Object", move || crate::object_api::Object {
        host: h.clone(),
        id: 0,
    })?;
    null_class(lua, "Expedition", move || {
        crate::expedition_api::Expedition {
            host: host.clone(),
            id: 0,
        }
    })?;
    null_class(lua, "StatBonuses", || {
        crate::stat_bonuses_api::LuaStatBonuses(None)
    })
}
