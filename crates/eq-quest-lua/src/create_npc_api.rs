//! `eq.create_npc(table, x, y, z, heading)` (`lua_create_npc` of lua_general.cpp).
//!
//! Kept C++ quirk: the numeric parse macro (`LuaCreateNPCParse`) writes `npc_type->size = default_value` when a
//! field is missing or has the wrong Lua type, not the field's own default. So a field a script leaves out stays 0
//! (the type is memset), the NPC has the *last missing field's default* as its size, and a `size` the script gave
//! is overwritten by any later missing field. The string macro uses the field's own member, as intended.
//! Fields the zone has no member for (`ranged_type`, `ammo_idfile`, `qglobal`, `mount_color`, `private_corpse`)
//! are parsed and dropped.

use crate::Inner;
use crate::host::HostAction;
use mlua::{Lua, Table, Value};
use std::rc::Weak;

#[derive(Clone, Copy)]
enum K {
    U8,
    U16,
    U32,
    I16,
    I32,
    F32,
    Bool,
    /// a string of at most this many bytes (strncpy: the last byte is kept for the NUL here)
    Str(usize),
}

/// (table key, kind, the default the macro puts into `size`) in the order of the C++ parse
#[rustfmt::skip]
const FIELDS: &[(&str, K, &str)] = &[
    ("name", K::Str(64), "_"), ("lastname", K::Str(64), ""),
    ("current_hp", K::I32, "30"), ("max_hp", K::I32, "30"), ("size", K::F32, "6"), ("runspeed", K::F32, "1.25"),
    ("gender", K::U8, "0"), ("race", K::U16, "1"), ("class_", K::U8, "1"), ("bodytype", K::U8, "0"),
    ("deity", K::U8, "0"), ("level", K::U8, "1"), ("npc_id", K::U32, "1"), ("texture", K::U8, "0"),
    ("helmtexture", K::U8, "0"), ("loottable_id", K::U32, "0"), ("npc_spells_id", K::U32, "0"),
    ("npc_spells_effects_id", K::U32, "0"), ("npc_faction_id", K::I32, "0"), ("merchanttype", K::U32, "0"),
    ("alt_currency_type", K::U32, "0"), ("adventure_template", K::U32, "0"), ("trap_template", K::U32, "0"),
    ("light", K::U8, "0"), ("AC", K::U32, "0"), ("Mana", K::U32, "0"), ("ATK", K::U32, "0"),
    ("STR", K::U32, "0"), ("STA", K::U32, "0"), ("DEX", K::U32, "0"), ("AGI", K::U32, "0"), ("INT", K::U32, "0"),
    ("WIS", K::U32, "0"), ("CHA", K::U32, "0"),
    ("MR", K::I32, "0"), ("FR", K::I32, "0"), ("CR", K::I32, "0"), ("PR", K::I32, "0"), ("DR", K::I32, "0"),
    ("Corrup", K::I32, "0"), ("PhR", K::I32, "0"),
    ("haircolor", K::U8, "0"), ("beardcolor", K::U8, "0"), ("eyecolor1", K::U8, "0"), ("eyecolor2", K::U8, "0"),
    ("hairstyle", K::U8, "0"), ("luclinface", K::U8, "0"), ("beard", K::U8, "0"),
    ("drakkin_heritage", K::U32, "0"), ("drakkin_tattoo", K::U32, "0"), ("drakkin_details", K::U32, "0"),
    ("armor_tint.Head.Color", K::U32, "0"), ("armor_tint.Chest.Color", K::U32, "0"),
    ("armor_tint.Arms.Color", K::U32, "0"), ("armor_tint.Wrist.Color", K::U32, "0"),
    ("armor_tint.Hands.Color", K::U32, "0"), ("armor_tint.Legs.Color", K::U32, "0"),
    ("armor_tint.Feet.Color", K::U32, "0"), ("armor_tint.Primary.Color", K::U32, "0"),
    ("armor_tint.Secondary.Color", K::U32, "0"),
    ("min_dmg", K::U32, "2"), ("max_dmg", K::U32, "4"), ("attack_count", K::I16, "0"),
    ("special_abilities", K::Str(512), ""), ("d_melee_texture1", K::U32, "0"), ("d_melee_texture2", K::U32, "0"),
    ("ammo_idfile", K::Str(30), ""), ("prim_melee_type", K::U8, "0"), ("sec_melee_type", K::U8, "0"),
    ("ranged_type", K::U8, "0"), ("hp_regen", K::I32, "1"), ("mana_regen", K::I32, "1"),
    ("aggroradius", K::I32, "0"), ("assistradius", K::I32, "0"), ("see_invis", K::U8, "0"),
    ("see_invis_undead", K::Bool, "0"), ("see_hide", K::Bool, "0"), ("see_improved_hide", K::Bool, "0"),
    ("qglobal", K::Bool, "0"), ("npc_aggro", K::Bool, "0"), ("spawn_limit", K::U8, "0"), ("mount_color", K::U8, "0"),
    ("attack_speed", K::F32, "0"), ("attack_delay", K::U8, "30"), ("accuracy_rating", K::I32, "0"),
    ("avoidance_rating", K::I32, "0"), ("findable", K::Bool, "0"), ("trackable", K::Bool, "0"),
    ("slow_mitigation", K::I16, "0"), ("maxlevel", K::U8, "0"), ("scalerate", K::U32, "0"),
    ("private_corpse", K::Bool, "0"), ("unique_spawn_by_name", K::Bool, "0"), ("underwater", K::Bool, "0"),
    ("emoteid", K::U32, "0"), ("spellscale", K::F32, "0"), ("healscale", K::F32, "0"),
    ("no_target_hotkey", K::Bool, "0"), ("raid_target", K::Bool, "0"),
];

/// `static_cast<T>` of a Lua number, through a wide integer (the C++ result for an out of range value is
/// undefined; this wraps)
fn cast(k: K, v: f64) -> f64 {
    let i = v as i64;
    match k {
        K::U8 => f64::from(i as u8),
        K::U16 => f64::from(i as u16),
        K::U32 => f64::from(i as u32),
        K::I16 => f64::from(i as i16),
        K::I32 => f64::from(i as i32),
        K::F32 => f64::from(v as f32),
        K::Bool | K::Str(_) => v,
    }
}

/// The parsed NPC type: the values of the fields that were given (or whose macro default went to `size`)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NpcSpec {
    pub numbers: Vec<(&'static str, f64)>,
    pub strings: Vec<(&'static str, String)>,
}

/// `lua_create_npc`'s parse of the table
pub fn parse(table: &Table) -> NpcSpec {
    let mut spec = NpcSpec::default();
    let set = |spec: &mut NpcSpec, key: &'static str, v: f64| match spec
        .numbers
        .iter_mut()
        .find(|(k, _)| *k == key)
    {
        Some(e) => e.1 = v,
        None => spec.numbers.push((key, v)),
    };
    for &(key, kind, default) in FIELDS {
        let v: Value = table.get(key).unwrap_or(Value::Nil);
        match kind {
            K::Str(len) => {
                let text = match &v {
                    Value::String(s) => s.to_string_lossy(),
                    _ => default.to_string(),
                };
                // strncpy(.., len) into char[len]: keep room for the end of the string
                let text: String = text.chars().take(len - 1).collect();
                match spec.strings.iter_mut().find(|(k, _)| *k == key) {
                    Some(e) => e.1 = text,
                    None => spec.strings.push((key, text)),
                }
            }
            K::Bool => match v {
                Value::Boolean(b) => set(&mut spec, key, f64::from(u8::from(b))),
                // the quirk: the default of the missing field goes to size
                _ => set(
                    &mut spec,
                    "size",
                    cast(K::F32, default.parse().unwrap_or(0.0)),
                ),
            },
            _ => match v {
                Value::Integer(n) => set(&mut spec, key, cast(kind, n as f64)),
                Value::Number(n) => set(&mut spec, key, cast(kind, n)),
                _ => set(
                    &mut spec,
                    "size",
                    cast(K::F32, default.parse().unwrap_or(0.0)),
                ),
            },
        }
    }
    spec
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    eq.set(
        "create_npc",
        lua.create_function(move |_, (t, x, y, z, h): (Value, f32, f32, f32, f32)| {
            // a non-table does nothing
            let Value::Table(t) = t else {
                return Ok(());
            };
            if let Some(i) = me.upgrade() {
                i.host.act(HostAction::CreateNpc {
                    spec: parse(&t),
                    pos: [x, y, z, h],
                });
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
