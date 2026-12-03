//! `Lua_StatBonuses` (zone/lua_stat_bonuses.cpp): the read-only bonus object of `Mob:GetItemBonuses()`,
//! `GetSpellBonuses()` and `GetAABonuses()`. Every getter is one entry of `eq_formulas::stat_bonuses_lua`;
//! a null object answers 0 (`Lua_Safe_Call_Int`).

use std::rc::Rc;

use eq_formulas::{
    StatBonuses,
    stat_bonuses_lua::{STAT_BONUS_GETTERS, SbValue},
};
use mlua::{UserData, UserDataMethods, Value};

pub(crate) struct LuaStatBonuses(pub Option<Rc<StatBonuses>>);

impl UserData for LuaStatBonuses {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("null", |_, s| Ok(s.0.is_none()));
        f.add_field_method_get("valid", |_, s| Ok(s.0.is_some()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["StatBonuses"], key)
        });
        for &name in STAT_BONUS_GETTERS {
            m.add_method(name, move |_, s, idx: Option<i64>| {
                Ok(
                    match s.0.as_ref().and_then(|b| b.lua_get(name, idx.unwrap_or(0))) {
                        Some(SbValue::I(n)) => Value::Integer(n),
                        Some(SbValue::B(b)) => Value::Boolean(b),
                        Some(SbValue::F(f)) => Value::Number(f),
                        None => Value::Integer(0),
                    },
                )
            });
        }
    }
}
