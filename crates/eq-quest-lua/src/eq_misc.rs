//! More `eq.*` functions of lua_general.cpp: the expansion checks (`is_<expansion>_enabled`,
//! `is_current_expansion_<expansion>`), `get_zone_time`, `target_global` and `attack_npc_type`.

use crate::Inner;
use crate::host::{DataCall, EntKind, HostAction};
use mlua::{Lua, Value};
use std::rc::Weak;

/// Expansion::ExpansionNumber in order (Classic = 0): the Lua name stem and its number
const EXPANSIONS: &[&str] = &[
    "classic",
    "the_ruins_of_kunark",
    "the_scars_of_velious",
    "the_shadows_of_luclin",
    "the_planes_of_power",
    "the_legacy_of_ykesha",
    "lost_dungeons_of_norrath",
    "gates_of_discord",
    "omens_of_war",
    "dragons_of_norrath",
    "depths_of_darkhollow",
    "prophecy_of_ro",
    "the_serpents_spine",
    "the_buried_sea",
    "secrets_of_faydwer",
    "seeds_of_destruction",
    "underfoot",
    "house_of_thule",
    "veil_of_alaris",
    "rain_of_fear",
    "call_of_the_forsaken",
    "the_darkened_sea",
    "the_broken_mirror",
    "empires_of_kunark",
    "ring_of_scale",
    "the_burning_lands",
    "torment_of_velious",
];

/// Expansion::EXPANSION_ALL
const EXPANSION_ALL: i32 = -1;

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let current = |me: &Weak<Inner>| -> i32 {
        me.upgrade()
            .and_then(|i| i.host.rule("Expansion:CurrentExpansion"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(EXPANSION_ALL)
    };
    for (n, stem) in EXPANSIONS.iter().enumerate() {
        let n = n as i32;
        let m = me.clone();
        eq.set(
            format!("is_{stem}_enabled"),
            lua.create_function(move |_, ()| {
                let c = current(&m);
                Ok(c >= n || c == EXPANSION_ALL)
            })?,
        )?;
        let m = me.clone();
        eq.set(
            format!("is_current_expansion_{stem}"),
            lua.create_function(move |_, ()| Ok(current(&m) == n))?,
        )?;
    }
    // get_zone_time(): the EQ clock of the zone: {zone_hour, zone_minute, zone_time}
    let m = me.clone();
    eq.set(
        "get_zone_time",
        lua.create_function(move |lua, ()| {
            let (hour, minute) = m.upgrade().map_or((1, 0), |i| i.host.eq_time());
            let t = lua.create_table()?;
            t.set("zone_hour", i32::from(hour) - 1)?;
            t.set("zone_minute", minute)?;
            t.set("zone_time", (i32::from(hour) - 1) * 100 + i32::from(minute))?;
            Ok(t)
        })?,
    )?;
    // target_global(name, value, duration, npc_id, char_id, zone_id)
    let m = me.clone();
    eq.set(
        "target_global",
        lua.create_function(
            move |_,
                  (name, value, duration, npc_id, char_id, zone_id): (
                String,
                Value,
                String,
                u32,
                i32,
                u32,
            )| {
                if let Some(i) = m.upgrade() {
                    i.host.data_call(DataCall::GlobalSet {
                        name,
                        value: match value {
                            Value::String(s) => s.to_string_lossy().to_string(),
                            Value::Integer(n) => n.to_string(),
                            Value::Number(n) => n.to_string(),
                            _ => String::new(),
                        },
                        npc_id,
                        char_id,
                        zone_id,
                        duration,
                    });
                }
                Ok(())
            },
        )?,
    )?;
    // attack_npc_type(npc_type_id): the running NPC takes the first NPC of that type on its hate list
    let m = me;
    eq.set(
        "attack_npc_type",
        lua.create_function(move |_, npc_type: u32| {
            let Some(i) = m.upgrade() else { return Ok(()) };
            let Some(owner) =
                i.st.borrow()
                    .running
                    .last()
                    .and_then(|r| r.owner)
                    .filter(|o| o.kind == EntKind::Npc)
            else {
                return Ok(());
            };
            let target = i
                .host
                .entities(EntKind::Npc)
                .into_iter()
                .find(|r| i.host.npc_type_id(r.id) == npc_type);
            match target {
                Some(t) if t.id != owner.id => i.host.act(HostAction::Attack {
                    npc: owner.id,
                    target: t.id,
                }),
                Some(t) => {
                    let name = i.host.mob_name(t.id);
                    i.host
                        .mob_say(owner.id, &format!("I am unable to attack {name}."), None);
                }
                None => i.host.mob_say(
                    owner.id,
                    &format!("I am unable to locate NPC type {npc_type}"),
                    None,
                ),
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
