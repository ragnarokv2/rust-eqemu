//! `Lua_Item`: an item's database data, read through the host (`ItemInst:GetItem()`).

use std::rc::Rc;

use mlua::{UserData, UserDataMethods, Value};

use crate::host::{ItemVal, QuestHost};
use crate::item_fields::ITEM_FIELDS;

/// The getters that answer text.
const STRINGS: &[&str] = &[
    "Name",
    "Lore",
    "Comment",
    "CharmFile",
    "IDFile",
    "Filename",
    "ClickName",
    "FocusName",
    "ProcName",
    "ScrollName",
    "WornName",
];

/// An item by id; a null item (id 0, or no host) answers the defaults.
pub(crate) struct Item {
    pub id: u32,
    pub host: Option<Rc<dyn QuestHost>>,
}

impl UserData for Item {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        // `.def("null", &Lua_Item::Null)` and `.def("valid", &Lua_Item::Valid)`: methods of an `Item` (not the
        // properties of the other pointer classes: `item.null` is a function there)
        m.add_method("null", |_, i, ()| Ok(i.id == 0));
        m.add_method("valid", |_, i, ()| Ok(i.id != 0));
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Item"], key)
        });
        // AugSlotType(i) / AugSlotUnk2(i) / AugSlotVisible(i): the socket's columns
        for name in ["AugSlotType", "AugSlotUnk2", "AugSlotVisible"] {
            m.add_method(name, move |_, i, index: u8| {
                Ok(i.host
                    .as_ref()
                    .filter(|_| i.id != 0)
                    .and_then(|h| h.item_field(i.id, &format!("{name}:{index}")))
                    .map_or(0, |v| match v {
                        ItemVal::Int(n) => n,
                        _ => 0,
                    }))
            });
        }
        for &name in ITEM_FIELDS {
            m.add_method(name, move |lua, i, ()| {
                let v = i
                    .host
                    .as_ref()
                    .filter(|_| i.id != 0)
                    .and_then(|h| h.item_field(i.id, name));
                // Lua_Safe_Call_*: a null item answers the type's default (the getter's type is not
                // known here, so 0 for a number or flag, "" for a name)
                Ok(match v {
                    Some(ItemVal::Int(n)) => Value::Integer(n),
                    Some(ItemVal::Float(n)) => Value::Number(n),
                    Some(ItemVal::Bool(b)) => Value::Boolean(b),
                    Some(ItemVal::Str(s)) => Value::String(lua.create_string(&s)?),
                    None if STRINGS.contains(&name) => Value::String(lua.create_string("")?),
                    None => Value::Integer(0),
                })
            });
        }
    }
}
