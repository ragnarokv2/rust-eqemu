//! `Lua_Object` (zone/lua_object.cpp): a ground object or tradeskill container by its entity id, read through
//! `QuestHost::object_info`; changes go out as `HostAction::ObjectOp`.

use std::rc::Rc;

use mlua::{Lua, UserData, UserDataMethods, Value};

use crate::host::{HostAction, ObjectInfo, ObjectOp, QuestHost};

pub(crate) struct Object {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
}

impl Object {
    fn info(&self) -> Option<ObjectInfo> {
        self.host.object_info(self.id)
    }
    fn op(&self, op: ObjectOp) {
        if self.info().is_some() {
            self.host.act(HostAction::ObjectOp { id: self.id, op });
        }
    }
}

/// An object by entity id as a script object (the null object for one that is not in the zone).
pub(crate) fn object(
    lua: &Lua,
    host: &Rc<dyn QuestHost>,
    id: u32,
) -> mlua::Result<mlua::AnyUserData> {
    let id = if host.object_info(id).is_some() {
        id
    } else {
        0
    };
    lua.create_userdata(Object {
        host: host.clone(),
        id,
    })
}

impl UserData for Object {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, o| Ok(o.id != 0));
        f.add_field_method_get("null", |_, o| Ok(o.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Object", "Entity"], key)
        });
        macro_rules! read {
            ($name:literal, $default:expr, |$i:ident| $body:expr) => {
                m.add_method($name, |_, o, ()| Ok(o.info().map_or($default, |$i| $body)));
            };
        }
        read!("GetID", 0u32, |i| i.id);
        read!("GetDBID", 0u32, |i| i.db_id);
        read!("GetType", 0u32, |i| i.kind);
        read!("GetIcon", 0u32, |i| i.icon);
        read!("GetItemID", 0u32, |i| i.item_id);
        read!("GetModelName", String::new(), |i| i.model);
        read!("GetX", 0.0f32, |i| i.pos[0]);
        read!("GetY", 0.0f32, |i| i.pos[1]);
        read!("GetZ", 0.0f32, |i| i.pos[2]);
        read!("GetHeading", 0.0f32, |i| i.pos[3]);
        read!("IsGroundSpawn", false, |i| i.ground_spawn);
        let pos = |x, y, z, h| ObjectOp::Pos { x, y, z, h };
        m.add_method("SetX", move |_, o, v: f32| {
            o.op(pos(Some(v), None, None, None));
            Ok(())
        });
        m.add_method("SetY", move |_, o, v: f32| {
            o.op(pos(None, Some(v), None, None));
            Ok(())
        });
        m.add_method("SetZ", move |_, o, v: f32| {
            o.op(pos(None, None, Some(v), None));
            Ok(())
        });
        m.add_method("SetHeading", move |_, o, v: f32| {
            o.op(pos(None, None, None, Some(v)));
            Ok(())
        });
        m.add_method("SetLocation", move |_, o, (x, y, z): (f32, f32, f32)| {
            o.op(pos(Some(x), Some(y), Some(z), None));
            Ok(())
        });
        m.add_method("SetType", |_, o, v: u32| {
            o.op(ObjectOp::SetType(v));
            Ok(())
        });
        m.add_method("SetIcon", |_, o, v: u32| {
            o.op(ObjectOp::SetIcon(v));
            Ok(())
        });
        m.add_method("SetModelName", |_, o, v: String| {
            o.op(ObjectOp::SetModel(v));
            Ok(())
        });
        // DeleteItem(index): a container object loses the item at that bag index (and saves its contents)
        m.add_method("DeleteItem", |_, o, index: i64| {
            o.op(ObjectOp::DeleteItem(index as u8));
            Ok(())
        });
        m.add_method("SetItemID", |_, o, v: u32| {
            o.op(ObjectOp::SetItemId(v));
            Ok(())
        });
        for (name, op) in [
            ("ClearUser", ObjectOp::ClearUser),
            ("Close", ObjectOp::Close),
            ("StartDecay", ObjectOp::StartDecay),
            ("Depop", ObjectOp::Depop),
            ("Repop", ObjectOp::Repop),
        ] {
            m.add_method(name, move |_, o, _: mlua::Variadic<Value>| {
                o.op(op.clone());
                Ok(())
            });
        }
        m.add_method("Delete", |_, o, reset: Option<bool>| {
            o.op(ObjectOp::Delete(reset.unwrap_or(false)));
            Ok(())
        });
        m.add_method("SetID", |_, o, v: i64| {
            o.op(ObjectOp::SetId(v as u16));
            Ok(())
        });
        // Save(): always true for an object (Object::Save)
        m.add_method("Save", |_, o, ()| {
            let ok = o.info().is_some();
            o.op(ObjectOp::Save);
            Ok(ok)
        });
        // VarSave(): the object's row id. shortcut: an object without a row gets one by the save, but its new
        // id only comes back to the next read (0 here)
        m.add_method("VarSave", |_, o, ()| {
            let id = o.info().map_or(0, |i| i.db_id);
            o.op(ObjectOp::Save);
            Ok(id)
        });
        // entity variables (the host keeps them by entity id)
        m.add_method(
            "SetEntityVariable",
            |_, o, (name, value): (String, String)| {
                o.host.set_entity_var(o.id, &name, &value);
                Ok(())
            },
        );
        m.add_method("GetEntityVariable", |_, o, name: String| {
            Ok(o.host.entity_var(o.id, &name).unwrap_or_default())
        });
        m.add_method("EntityVariableExists", |_, o, name: String| {
            Ok(o.host.entity_var(o.id, &name).is_some())
        });
        m.add_method("DeleteEntityVariable", |_, o, name: String| {
            Ok(o.host.delete_entity_var(o.id, &name))
        });
        m.add_method("GetEntityVariables", |lua, o, ()| {
            lua.create_sequence_from(o.host.entity_var_names(o.id))
        });
        m.add_method("ClearEntityVariables", |_, o, ()| {
            Ok(o.host.clear_entity_vars(o.id))
        });
    }
}
