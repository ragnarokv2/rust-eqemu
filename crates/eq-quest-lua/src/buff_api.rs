//! `Lua_Buff` (a buff slot of a mob: `Mob:GetBuffs()`, `Mob:FindBuffBySlot(slot)`) and the calls of `Mob`
//! that look at the slots. The values come from the zone by `QuestHost::mob_get` with the key
//! `Buff:<name>` and the slot as the first argument.

use std::rc::Rc;

use mlua::{UserData, UserDataMethods, Value};

use crate::bindings::Ent;
use crate::host::{EntKind, QuestHost};

/// (Lua name, the zone's key, how the script sees it: 0 number, 1 text, 2 flag)
const GETTERS: &[(&str, &str, u8)] = &[
    ("GetCastOnX", "Buff:GetCastOnX", 0),
    ("GetCastOnY", "Buff:GetCastOnY", 0),
    ("GetCastOnZ", "Buff:GetCastOnZ", 0),
    ("GetCasterID", "Buff:GetCasterID", 0),
    ("GetCasterLevel", "Buff:GetCasterLevel", 0),
    ("GetCasterName", "Buff:GetCasterName", 1),
    ("GetCounters", "Buff:GetCounters", 0),
    ("GetDOTRune", "Buff:GetDOTRune", 0),
    ("GetExtraDIChance", "Buff:GetExtraDIChance", 0),
    ("GetInstrumentModifier", "Buff:GetInstrumentModifier", 0),
    ("GetMagicRune", "Buff:GetMagicRune", 0),
    ("GetMeleeRune", "Buff:GetMeleeRune", 0),
    ("GetNumberOfHits", "Buff:GetNumberOfHits", 0),
    ("GetRootBreakChance", "Buff:GetRootBreakChance", 0),
    ("GetSpellID", "Buff:GetSpellID", 0),
    ("GetTicsRemaining", "Buff:GetTicsRemaining", 0),
    ("GetVirusSpreadTime", "Buff:GetVirusSpreadTime", 0),
    ("IsCasterClient", "Buff:IsCasterClient", 2),
    ("IsPersistentBuff", "Buff:IsPersistentBuff", 2),
    ("SendsClientUpdate", "Buff:SendsClientUpdate", 2),
];

/// A slot of a mob's buffs; `slot` is `u32::MAX` for the null buff.
pub(crate) struct Buff {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) mob: u32,
    pub(crate) slot: u32,
}

impl UserData for Buff {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, b| Ok(b.slot != u32::MAX));
        f.add_field_method_get("null", |_, b| Ok(b.slot == u32::MAX));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Buff"], key)
        });
        for &(name, key, kind) in GETTERS {
            if kind == 1 {
                m.add_method(name, move |_, b, ()| {
                    Ok(if b.slot == u32::MAX {
                        String::new()
                    } else {
                        b.host
                            .mob_get_str(b.mob, key, [f64::from(b.slot), 0.0])
                            .unwrap_or_default()
                    })
                });
            } else {
                m.add_method(name, move |_, b, ()| {
                    let v = if b.slot == u32::MAX {
                        0.0
                    } else {
                        b.host
                            .mob_get(b.mob, key, [f64::from(b.slot), 0.0])
                            .unwrap_or(0.0)
                    };
                    Ok(if kind == 2 {
                        Value::Boolean(v != 0.0)
                    } else {
                        Value::Integer(v as i64)
                    })
                });
            }
        }
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // GetBuffs(): every slot of the mob (an empty one answers the unknown spell)
    m.add_method("GetBuffs", |lua, e, ()| {
        let t = lua.create_table()?;
        if e.r.kind != EntKind::Null {
            let n = e.host.mob_get(e.r.id, "Buff:Max", [0.0; 2]).unwrap_or(0.0) as u32;
            for slot in 0..n {
                t.set(
                    slot + 1,
                    lua.create_userdata(Buff {
                        host: e.host.clone(),
                        mob: e.r.id,
                        slot,
                    })?,
                )?;
            }
        }
        Ok(t)
    });
    // FindBuffBySlot(slot): the slot's buff, a null buff when the slot is out of range
    // FindBuffBySlot(slot): Mob::FindBuffBySlot, the spell id of the slot (0 for an empty or unknown slot)
    m.add_method("FindBuffBySlot", |_, e, slot: i32| {
        if e.r.kind == EntKind::Null || slot < 0 {
            return Ok(0u16);
        }
        let max = e.host.mob_get(e.r.id, "Buff:Max", [0.0; 2]).unwrap_or(0.0) as i32;
        if slot >= max {
            return Ok(0);
        }
        let id = e
            .host
            .mob_get(e.r.id, "Buff:GetSpellID", [f64::from(slot), 0.0])
            .unwrap_or(0.0) as u32;
        // IsValidSpell: an empty slot holds 0xFFFF
        Ok(if (1..0xFFFF).contains(&id) {
            id as u16
        } else {
            0
        })
    });
}
