//! The experience modifier calls (`character_exp_modifiers`): `Client:Get/SetEXPModifier`, `Get/SetAAEXPModifier`
//! (no argument: the zone's loaded value; a zone id and an instance version: the database row), `Zones:Get/Set*`
//! of a client or a character id, and `eq.get/set_*exp_modifier_by_char_id`.
//!
//! Kept as upstream: `Zones:SetEXPModifier(client, v)` sets the AA modifier (`Lua_Zone::SetEXPModifier` calls
//! `SetAAEXPModifier`).

use crate::bindings::Ent;
use crate::host::{DataCall, EntKind, ExpModScope, HostAction, QuestHost};
use mlua::{AnyUserData, Lua, Table, UserDataMethods, Value, Variadic};
use std::rc::Weak;

fn num(a: &[Value], k: usize) -> Option<f64> {
    match a.get(k) {
        Some(Value::Integer(v)) => Some(*v as f64),
        Some(Value::Number(v)) => Some(*v),
        _ => None,
    }
}

/// `ZoneDatabase::Get(AA)EXPModifierByCharID`: (aa, exp)
fn read_row(host: &dyn QuestHost, character: u32, zone: u32, version: i32) -> (f32, f32) {
    let Some(v) = host.data_call(DataCall::NameLookup {
        what: "exp_modifier",
        id: character,
        name: format!("{zone},{version}"),
    }) else {
        return (1.0, 1.0);
    };
    let (aa, exp) = v.split_once(',').unwrap_or(("1", "1"));
    (aa.parse().unwrap_or(1.0), exp.parse().unwrap_or(1.0))
}

/// A loaded value of the zone (`mob_get` `Mem*`): 1.0 when the zone does not answer
fn loaded(host: &dyn QuestHost, client: u32, key: &'static str, character: u32) -> f32 {
    host.mob_get(client, key, [f64::from(character), 0.0])
        .unwrap_or(1.0) as f32
}

fn set(
    host: &dyn QuestHost,
    character: u32,
    zone: u32,
    version: i32,
    value: f32,
    aa: bool,
    scope: ExpModScope,
) {
    host.act(HostAction::ExpModifierSet {
        character,
        zone,
        version,
        value,
        aa,
        scope,
    });
}

fn character_of(e: &Ent) -> u32 {
    e.host.mob(e.r.id).map_or(0, |m| m.character_id)
}

pub(crate) fn add_client_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    for (name, aa) in [("GetEXPModifier", false), ("GetAAEXPModifier", true)] {
        m.add_method(name, move |_, e, a: Variadic<Value>| {
            crate::api::client_only(e, name)?;
            let Some(zone) = num(&a, 0) else {
                let key = if aa {
                    "MemAAEXPModifier"
                } else {
                    "MemEXPModifier"
                };
                return Ok(loaded(&*e.host, e.r.id, key, 0));
            };
            let version = num(&a, 1).map_or(-1, |v| v as i16 as i32);
            let (a_m, x_m) = read_row(&*e.host, character_of(e), zone as u32, version);
            Ok(if aa { a_m } else { x_m })
        });
    }
    for (name, aa) in [("SetEXPModifier", false), ("SetAAEXPModifier", true)] {
        m.add_method(name, move |_, e, a: Variadic<Value>| {
            crate::api::client_only(e, name)?;
            let cid = character_of(e);
            if a.len() <= 1 {
                let v = num(&a, 0).unwrap_or(0.0) as f32;
                set(&*e.host, cid, 0, -1, v, aa, ExpModScope::Loaded);
                return Ok(());
            }
            let version = num(&a, 2).map_or(-1, |v| v as i16 as i32);
            let zone = num(&a, 0).unwrap_or(0.0) as u32;
            let value = num(&a, 1).unwrap_or(0.0) as f32;
            set(&*e.host, cid, zone, version, value, aa, ExpModScope::Client);
            Ok(())
        });
    }
}

/// `Lua_Zone` methods: a client argument or a character id
pub(crate) fn add_zone_methods<M: UserDataMethods<crate::data_api::Zone>>(m: &mut M) {
    fn client(u: &AnyUserData) -> Option<(u32, u32)> {
        let e = u.borrow::<Ent>().ok()?;
        (e.r.kind == EntKind::Client)
            .then(|| (e.r.id, e.host.mob(e.r.id).map_or(0, |m| m.character_id)))
    }
    for (name, key) in [
        ("GetEXPModifier", "MemEXPModifier"),
        ("GetAAEXPModifier", "MemAAEXPModifier"),
    ] {
        m.add_method(name, move |_, z, c: AnyUserData| {
            Ok(client(&c).map_or(0.0, |(id, _)| loaded(&*z.host(), id, key, 0)))
        });
    }
    for (name, key) in [
        ("GetEXPModifierByCharacterID", "MemEXPModifierByChar"),
        ("GetAAEXPModifierByCharacterID", "MemAAEXPModifierByChar"),
    ] {
        m.add_method(name, move |_, z, cid: u32| {
            Ok(loaded(&*z.host(), 0, key, cid))
        });
    }
    // Lua_Zone::SetEXPModifier(client, v) calls SetAAEXPModifier (kept)
    for name in ["SetEXPModifier", "SetAAEXPModifier"] {
        m.add_method(name, move |_, z, (c, v): (AnyUserData, f32)| {
            if let Some((_, cid)) = client(&c) {
                set(&*z.host(), cid, 0, -1, v, true, ExpModScope::Loaded);
            }
            Ok(())
        });
    }
    // upstream's `Lua_Zone::SetEXPModifierByCharacterID` calls SetAAEXPModifierByCharacterID too (kept)
    for name in [
        "SetEXPModifierByCharacterID",
        "SetAAEXPModifierByCharacterID",
    ] {
        m.add_method(name, move |_, z, (cid, v): (u32, f32)| {
            set(&*z.host(), cid, 0, -1, v, true, ExpModScope::Loaded);
            Ok(())
        });
    }
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<crate::Inner>) -> mlua::Result<()> {
    for (name, aa) in [
        ("get_exp_modifier_by_char_id", false),
        ("get_aa_exp_modifier_by_char_id", true),
    ] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, a: Variadic<Value>| {
                let Some(i) = m.upgrade() else {
                    return Ok(1.0);
                };
                let version = num(&a, 2).map_or(-1, |v| v as i16 as i32);
                let (a_m, x_m) = read_row(
                    &*i.host,
                    num(&a, 0).unwrap_or(0.0) as u32,
                    num(&a, 1).unwrap_or(0.0) as u32,
                    version,
                );
                Ok(if aa { a_m } else { x_m })
            })?,
        )?;
    }
    for (name, aa) in [
        ("set_exp_modifier_by_char_id", false),
        ("set_aa_exp_modifier_by_char_id", true),
    ] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, a: Variadic<Value>| {
                if let Some(i) = m.upgrade() {
                    let version = num(&a, 3).map_or(-1, |v| v as i16 as i32);
                    set(
                        &*i.host,
                        num(&a, 0).unwrap_or(0.0) as u32,
                        num(&a, 1).unwrap_or(0.0) as u32,
                        version,
                        num(&a, 2).unwrap_or(0.0) as f32,
                        aa,
                        ExpModScope::Row,
                    );
                }
                Ok(())
            })?,
        )?;
    }
    Ok(())
}
