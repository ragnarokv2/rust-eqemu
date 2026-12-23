//! What a quest script can name: the methods and fields each bound object type registers, and the
//! global tables of a fresh Lua state (`eq`, the constant tables). `crates/eq-ledger` compares this
//! list with the luabind registrations of upstream's `zone/lua_*.cpp`.
//!
//! The methods are taken by handing each type's own `add_methods` / `add_fields` a recorder in place
//! of mlua's registry, so the list is what the registration code names, including the names it
//! takes from tables; nothing is read from source text.

use crate::host::{QuestHost, SummonItem};
use crate::{LuaExtension, QuestEngine, QuestPaths};
use mlua::{
    AnyUserData, FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, MaybeSend, Result, UserData,
    UserDataFields, UserDataMethods, Value,
};
use std::marker::PhantomData;
use std::rc::Rc;

/// One name a script can use: `class` is the luabind class or global table (`Client`, `eq`,
/// `Slot`), `kind` is "method", "field" (a property of an object) or "global" (a key of a global
/// table of a fresh state).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Registered {
    pub class: String,
    pub name: String,
    pub kind: &'static str,
}

struct Recorder<T> {
    names: Vec<(String, &'static str)>,
    t: PhantomData<T>,
}

impl<T> UserDataMethods<T> for Recorder<T> {
    fn add_method<M, A, R>(&mut self, name: impl ToString, _: M)
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.names.push((name.to_string(), "method"));
    }
    fn add_method_mut<M, A, R>(&mut self, name: impl ToString, _: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.names.push((name.to_string(), "method"));
    }
    fn add_function<F, A, R>(&mut self, name: impl ToString, _: F)
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.names.push((name.to_string(), "method"));
    }
    fn add_function_mut<F, A, R>(&mut self, name: impl ToString, _: F)
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.names.push((name.to_string(), "method"));
    }
    // metamethods (__index, __eq ...) are not names a script calls
    fn add_meta_method<M, A, R>(&mut self, _: impl ToString, _: M)
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
    }
    fn add_meta_method_mut<M, A, R>(&mut self, _: impl ToString, _: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
    }
    fn add_meta_function<F, A, R>(&mut self, _: impl ToString, _: F)
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
    }
    fn add_meta_function_mut<F, A, R>(&mut self, _: impl ToString, _: F)
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
    }
}

impl<T> UserDataFields<T> for Recorder<T> {
    fn add_field<V>(&mut self, name: impl ToString, _: V)
    where
        V: IntoLua + 'static,
    {
        self.names.push((name.to_string(), "field"));
    }
    fn add_field_method_get<M, R>(&mut self, name: impl ToString, _: M)
    where
        M: Fn(&Lua, &T) -> Result<R> + MaybeSend + 'static,
        R: IntoLua,
    {
        self.names.push((name.to_string(), "field"));
    }
    fn add_field_method_set<M, A>(&mut self, name: impl ToString, _: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<()> + MaybeSend + 'static,
        A: FromLua,
    {
        self.names.push((name.to_string(), "field"));
    }
    fn add_field_function_get<F, R>(&mut self, name: impl ToString, _: F)
    where
        F: Fn(&Lua, AnyUserData) -> Result<R> + MaybeSend + 'static,
        R: IntoLua,
    {
        // a getter that returns a function is a method to a script (`raising` in database_api)
        let kind = if std::any::type_name::<R>() == std::any::type_name::<mlua::Function>() {
            "method"
        } else {
            "field"
        };
        self.names.push((name.to_string(), kind));
    }
    fn add_field_function_set<F, A>(&mut self, name: impl ToString, _: F)
    where
        F: FnMut(&Lua, AnyUserData, A) -> Result<()> + MaybeSend + 'static,
        A: FromLua,
    {
        self.names.push((name.to_string(), "field"));
    }
    fn add_meta_field<V>(&mut self, _: impl ToString, _: V)
    where
        V: IntoLua + 'static,
    {
    }
    fn add_meta_field_with<F, R>(&mut self, _: impl ToString, _: F)
    where
        F: FnOnce(&Lua) -> Result<R> + 'static,
        R: IntoLua,
    {
    }
}

fn record<T: UserData>(classes: &[&str], out: &mut Vec<Registered>) {
    let mut r = Recorder::<T> {
        names: Vec::new(),
        t: PhantomData,
    };
    T::add_fields(&mut r);
    T::add_methods(&mut r);
    for class in classes {
        for (name, kind) in &r.names {
            out.push(Registered {
                class: class.to_string(),
                name: name.clone(),
                kind,
            });
        }
    }
}

/// A zone with nothing in it: enough to build the Lua state.
pub(crate) struct NoZone;

impl QuestHost for NoZone {
    fn zone_short_name(&self) -> String {
        String::new()
    }
    fn instance_version(&self) -> u32 {
        0
    }
    fn zone_loaded(&self) -> bool {
        false
    }
    fn npc_type_name(&self, _: u32) -> Option<String> {
        None
    }
    fn npc_type_id(&self, _: u32) -> u32 {
        0
    }
    fn now_ms(&self) -> u64 {
        0
    }
    fn is_valid_spell(&self, _: u32) -> bool {
        false
    }
    fn mob_name(&self, _: u32) -> String {
        String::new()
    }
    fn mob_hp(&self, _: u32) -> i64 {
        0
    }
    fn mob_level(&self, _: u32) -> i32 {
        0
    }
    fn mob_say(&self, _: u32, _: &str, _: Option<u8>) {}
    fn mob_shout(&self, _: u32, _: &str, _: Option<u8>) {}
    fn mob_emote(&self, _: u32, _: &str) {}
    fn mob_message(&self, _: u32, _: u32, _: &str) {}
    fn client_add_exp(&self, _: u32, _: u32) {}
    fn client_summon_item(&self, _: u32, _: &SummonItem) {}
}

/// Every name the bindings register, sorted and without duplicates.
///
/// The object types and the luabind classes they stand for: one type serves `Entity`, `Mob`,
/// `Client`, `NPC`, `Merc` and `Corpse` (which methods answer depends on the object at call time), so a
/// method registered there is listed under all five.
pub fn registered() -> Vec<Registered> {
    registered_with(None)
}

/// [`registered`] with what a plugin's [`LuaExtension`] adds to the global and class tables.
pub fn registered_with(ext: Option<LuaExtension>) -> Vec<Registered> {
    let mut out = Vec::new();
    record::<crate::bindings::Ent>(
        &["Entity", "Mob", "Client", "NPC", "Merc", "Corpse"],
        &mut out,
    );
    // the calls of `Lua_Bot`: what `add_bot_methods` registers
    {
        let mut r = Recorder::<crate::bindings::Ent> {
            names: Vec::new(),
            t: PhantomData,
        };
        crate::bot_api::add_bot_methods(&mut r);
        for (name, kind) in &r.names {
            out.push(Registered {
                class: "Bot".to_string(),
                name: name.clone(),
                kind,
            });
        }
    }
    record::<crate::bindings::Spell>(&["Spell"], &mut out);
    record::<crate::api::Spawn>(&["Spawn"], &mut out);
    record::<crate::api::Raid>(&["Raid"], &mut out);
    record::<crate::api::Group>(&["Group"], &mut out);
    record::<crate::api::Inventory>(&["Inventory"], &mut out);
    record::<crate::api::ItemInst>(&["ItemInst"], &mut out);
    record::<crate::api::EntityList>(&["EntityList"], &mut out);
    record::<crate::buff_api::Buff>(&["Buff"], &mut out);
    record::<crate::data_api::Zone>(&["Zones"], &mut out);
    record::<crate::data_api::Door>(&["Door"], &mut out);
    record::<crate::database_api::Database>(&["Database"], &mut out);
    record::<crate::database_api::Stmt>(&["MySQLPreparedStmt"], &mut out);
    record::<crate::expedition_api::Expedition>(&["Expedition"], &mut out);
    record::<crate::item_api::Item>(&["Item"], &mut out);
    record::<crate::object_api::Object>(&["Object"], &mut out);
    record::<crate::packet_api::Packet>(&["Packet"], &mut out);
    record::<crate::stat_bonuses_api::LuaStatBonuses>(&["StatBonuses"], &mut out);

    // the global tables of a fresh state, one level deep
    let engine = QuestEngine::with_extension(Rc::new(NoZone), QuestPaths::default(), ext);
    let lua = engine.0.lua.borrow();
    for pair in lua.globals().pairs::<Value, Value>() {
        let Ok((Value::String(class), Value::Table(t))) = pair else {
            continue;
        };
        let class = class.to_string_lossy();
        for kv in t.pairs::<Value, Value>() {
            if let Ok((Value::String(name), v)) = kv {
                out.push(Registered {
                    class: class.clone(),
                    name: name.to_string_lossy(),
                    kind: "global",
                });
                // the functions of the `Zone` table (the zone timers) are what a Lua_Zone (`Zones`)
                // answers: the userdata looks its methods up there
                if class == "Zone" && matches!(v, Value::Function(_)) {
                    out.push(Registered {
                        class: "Zones".into(),
                        name: name.to_string_lossy(),
                        kind: "method",
                    });
                }
            }
        }
    }
    drop(lua);
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_methods_fields_and_globals() {
        let all = super::registered();
        let has = |class: &str, name: &str, kind: &str| {
            all.iter()
                .any(|r| r.class == class && r.name == name && r.kind == kind)
        };
        // a method written out in add_methods, one that comes from a list, one on a second class
        assert!(has("Client", "AddEXP", "method"));
        assert!(has("Mob", "GetName", "method"));
        assert!(has("Spell", "ID", "method"));
        assert!(has("Mob", "valid", "field"));
        assert!(has("eq", "set_timer", "global"));
        assert!(!has("Client", "NoSuchMethod", "method"));
        // the zone timers sit in the Zone class table and answer for a Lua_Zone
        assert!(has("Zones", "SetTimer", "method"));
        // the database objects
        assert!(has("Database", "prepare", "method"));
        assert!(has("MySQLPreparedStmt", "fetch_hash", "method"));
    }
}
