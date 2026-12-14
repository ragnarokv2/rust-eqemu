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
    // Mob:IsBot: a bot entity (an NPC with a bot id); bots and mercenaries answer through their own binding
    m.add_method("IsBot", |_, e, ()| {
        Ok(crate::api::info(e).is_some_and(|i| i.bot_id != 0))
    });
    // Entity::IsMerc: an NPC the zone made a mercenary of
    m.add_method("IsMerc", |_, e, ()| {
        Ok(e.r.kind == EntKind::Npc && e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0))
    });
    m.add_method("IsOfClientBot", |_, e, ()| {
        Ok(e.r.kind == EntKind::Client || crate::api::info(e).is_some_and(|i| i.bot_id != 0))
    });
    m.add_method("IsOfClientBotMerc", |_, e, ()| {
        Ok(e.r.kind == EntKind::Client
            || crate::api::info(e).is_some_and(|i| i.bot_id != 0)
            || (e.r.kind == EntKind::Npc
                && e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0)))
    });
    m.add_method("IsPetOwnerClientBot", |_, e, ()| {
        Ok(e.r.kind != EntKind::Null
            && e.host
                .mob_get(e.r.id, "IsPetOwnerClient", [0.0; 2])
                .is_some_and(|v| v != 0.0))
    });
    // the memorized spells and learned disciplines by slot (Client::FindMemmedSpellBySlot, ...BySpellID,
    // FindEmptyMemSlot, GetDiscSlotBySpellID, GetNextAvailableDisciplineSlot); a value is a spell when it
    // is not 0 or the empty marker
    fn is_spell(s: u32) -> bool {
        s != 0 && s < 0x1_0000
    }
    m.add_method("FindMemmedSpellBySlot", |_, e, slot: i64| {
        crate::api::client_only(e, "FindMemmedSpellBySlot")?;
        Ok(usize::try_from(slot)
            .ok()
            .and_then(|s| e.host.client_spells(e.r.id).mem.get(s).copied())
            .filter(|&s| is_spell(s))
            .unwrap_or(0))
    });
    m.add_method("FindMemmedSpellBySpellID", |_, e, spell: u32| {
        crate::api::client_only(e, "FindMemmedSpellBySpellID")?;
        Ok(e.host
            .client_spells(e.r.id)
            .mem
            .iter()
            .take(12)
            .position(|&s| s == spell)
            .map_or(-1, |p| p as i64))
    });
    m.add_method("FindEmptyMemSlot", |_, e, ()| {
        crate::api::client_only(e, "FindEmptyMemSlot")?;
        Ok(e.host
            .client_spells(e.r.id)
            .mem
            .iter()
            .take(12)
            .position(|&s| !is_spell(s))
            .map_or(-1, |p| p as i64))
    });
    // Client::GetDiscSlotBySpellID
    m.add_method("GetDiscSlotBySpellID", |_, e, spell: i64| {
        crate::api::client_only(e, "GetDiscSlotBySpellID")?;
        Ok(e.host
            .client_spells(e.r.id)
            .disciplines
            .iter()
            .position(|&s| i64::from(s) == spell)
            .map_or(-1, |p| p as i64))
    });
    // Client::GetNextAvailableDisciplineSlot
    // (spells.cpp:7194: the first free slot at or after `starting_slot`, default 0; -1 when none)
    m.add_method(
        "GetNextAvailableDisciplineSlot",
        |_, e, start: Option<i64>| {
            crate::api::client_only(e, "GetNextAvailableDisciplineSlot")?;
            let d = e.host.client_spells(e.r.id).disciplines;
            // MAX_PP_DISCIPLINES slots; a slot past the host's list is empty
            let start = usize::try_from(start.unwrap_or(0)).unwrap_or(0);
            Ok((start..100)
                .find(|&i| d.get(i).is_none_or(|&s| !is_spell(s)))
                .map_or(-1, |i| i as i64))
        },
    );
    // Client::GetHealAmt / GetSpellDmg: the item bonuses' heal amount and spell damage
    m.add_method("GetHealAmount", |_, e, ()| {
        crate::api::client_or_bot(e, "GetHealAmount")?;
        Ok(e.host
            .stat_bonuses(e.r.id, 0)
            .map_or(0, |b| b.more.heal_amt))
    });
    m.add_method("GetSpellDamage", |_, e, ()| {
        crate::api::client_or_bot(e, "GetSpellDamage")?;
        Ok(e.host
            .stat_bonuses(e.r.id, 0)
            .map_or(0, |b| b.more.spell_dmg))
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
