//! Lua_Mob reads that combine two host answers: `GetMax<stat>` (a client's `CalcMax*`, an NPC's plain
//! stat), `IsBlind` (the spell bonuses) and `GetPetTypeName`, plus `eq.get_pet_type_name` and
//! `eq.get_pet_command_name` (`PetType::GetName`, `PetCommand::GetName`).

use mlua::{Lua, UserDataMethods};

use crate::bindings::Ent;
use crate::host::EntKind;

const PET_TYPES: &[&str] = &[
    "Familiar",
    "Animation",
    "Normal",
    "Charmed",
    "Follow",
    "Target Lock",
];
const PET_COMMANDS: &[&str] = &[
    "Health Report",
    "Leader",
    "Attack",
    "QAttack",
    "Follow Me",
    "Guard Here",
    "Sit",
    "Sit Down",
    "Stand Up",
    "Stop",
    "Stop On",
    "Stop Off",
    "Taunt",
    "Taunt On",
    "Taunt Off",
    "Hold",
    "Hold On",
    "Hold Off",
    "Greater Hold",
    "Greater Hold On",
    "Greater Hold Off",
    "Spell Hold",
    "Spell Hold On",
    "Spell Hold Off",
    "Focus",
    "Focus On",
    "Focus Off",
    "Feign",
    "Back Off",
    "Get Lost",
    "Guard Me",
    "Regroup",
    "Regroup On",
    "Regroup Off",
    "Max",
];

fn pet_type_name(t: u8) -> &'static str {
    match t {
        255 => "None",
        t => PET_TYPES
            .get(usize::from(t))
            .copied()
            .unwrap_or("UNKNOWN PET TYPE"),
    }
}

pub(crate) fn install(lua: &Lua, eq: &mlua::Table) -> mlua::Result<()> {
    eq.set(
        "get_pet_type_name",
        lua.create_function(|_, t: u8| Ok(pet_type_name(t)))?,
    )?;
    eq.set(
        "get_pet_command_name",
        lua.create_function(|_, c: u8| {
            Ok(PET_COMMANDS
                .get(usize::from(c))
                .copied()
                .unwrap_or("UNKNOWN PET COMMAND"))
        })?,
    )?;
    Ok(())
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // Mob::GetMaxSTR ..: Client::GetMax* for a client, GetSTR .. for the rest
    for (name, key) in [
        ("GetMaxSTR", "str"),
        ("GetMaxSTA", "sta"),
        ("GetMaxDEX", "dex"),
        ("GetMaxAGI", "agi"),
        ("GetMaxINT", "int"),
        ("GetMaxWIS", "wis"),
        ("GetMaxCHA", "cha"),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(match e.r.kind {
                EntKind::Client => e.host.mob_get(e.r.id, name, [0.0; 2]).unwrap_or(0.0) as i32,
                EntKind::Null => 0,
                _ => crate::api::info(e).map_or(0, |i| crate::api::npc_stat(&i, key) as i32),
            })
        });
    }
    // bots and mercenaries are not part of this server: no entity is one (a client is the only
    // "client or bot")
    for name in ["IsBot", "IsMerc", "IsPetOwnerBot"] {
        m.add_method(name, |_, _e, ()| Ok(false));
    }
    for name in ["IsOfClientBot", "IsOfClientBotMerc"] {
        m.add_method(name, |_, e, ()| Ok(e.r.kind == EntKind::Client));
    }
    m.add_method("IsPetOwnerClientBot", |_, e, ()| {
        Ok(e.r.kind != EntKind::Null
            && e.host
                .mob_get(e.r.id, "IsPetOwnerClient", [0.0; 2])
                .is_some_and(|v| v != 0.0))
    });
    // Mob::IsBlind: the spell bonuses' blind flag
    m.add_method("IsBlind", |_, e, ()| {
        Ok(e.r.kind != EntKind::Null
            && e.host
                .stat_bonuses(e.r.id, 1)
                .is_some_and(|b| b.more.is_blind))
    });
    m.add_method("GetPetTypeName", |_, e, ()| {
        Ok(if e.r.kind == EntKind::Null {
            ""
        } else {
            pet_type_name(
                e.host
                    .mob_get(e.r.id, "GetPetType", [0.0; 2])
                    .unwrap_or(255.0) as u8,
            )
        })
    });
}
