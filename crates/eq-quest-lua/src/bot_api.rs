//! The Lua calls that name bots. The zone has no bot object for scripts yet, so the entity list finds nothing and
//! `Entity:CastToBot` is a null object; `eq.get_bot_*_by_id` and `eq.get_bot_ids_by_character_id` read `bot_data`
//! through the host. The `Client` bot limits are the C++ ones: rules, the GM bypass and the character's data
//! buckets.

use crate::Inner;
use crate::api::{EntityList, mk, null};
use crate::bindings::Ent;
use crate::data_api::{get, mob_scope, set};
use crate::host::EntKind;
use mlua::{Lua, Table, UserDataMethods, Variadic};
use std::rc::Weak;

/// `eq.get_bot_*_by_id` and `eq.get_bot_ids_by_character_id` (lua_general.cpp:5438-5500): the zone's answer from
/// `bot_data`; `BotDatabase::Get*ByID` of a bot with no row gives `Class::None`, `Gender::Neuter`, level 0, no name
/// and `Race::Doug`.
pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    let row = move |me: &Weak<Inner>, id: u32| me.upgrade().and_then(|i| i.host.bot_row(id));
    let m = me.clone();
    eq.set(
        "get_bot_class_by_id",
        lua.create_function(move |_, id: u32| Ok(row(&m, id).map_or(0, |r| i64::from(r.class))))?,
    )?;
    let m = me.clone();
    eq.set(
        "get_bot_gender_by_id",
        lua.create_function(move |_, id: u32| Ok(row(&m, id).map_or(2, |r| i64::from(r.gender))))?,
    )?;
    let m = me.clone();
    eq.set(
        "get_bot_level_by_id",
        lua.create_function(move |_, id: u32| Ok(row(&m, id).map_or(0, |r| i64::from(r.level))))?,
    )?;
    let m = me.clone();
    eq.set(
        "get_bot_race_by_id",
        lua.create_function(move |_, id: u32| Ok(row(&m, id).map_or(0, |r| i64::from(r.race))))?,
    )?;
    let m = me.clone();
    eq.set(
        "get_bot_name_by_id",
        lua.create_function(move |_, id: u32| Ok(row(&m, id).map(|r| r.name).unwrap_or_default()))?,
    )?;
    // the ids of the owner's bots (optionally one class)
    eq.set(
        "get_bot_ids_by_character_id",
        lua.create_function(move |lua, (character_id, class_id): (u32, Option<u8>)| {
            let ids = me
                .upgrade()
                .map(|i| i.host.bot_ids(character_id, class_id.unwrap_or(0)))
                .unwrap_or_default();
            lua.create_sequence_from(ids)
        })?,
    )?;
    Ok(())
}

pub(crate) fn add_entity_list_methods<M: UserDataMethods<EntityList>>(m: &mut M) {
    for n in ["GetBotByID", "GetBotByName", "GetRandomBot"] {
        m.add_method(n, |lua, l, _: Variadic<mlua::Value>| {
            mk(lua, &l.host, null())
        });
    }
    for n in ["GetBotOwnerByBotEntityID", "GetBotOwnerByBotID"] {
        m.add_method(n, |lua, l, _: Variadic<mlua::Value>| {
            mk(lua, &l.host, null())
        });
    }
    for n in [
        "GetBotList",
        "GetBotListByCharacterID",
        "GetBotListByClientName",
    ] {
        m.add_method(n, |lua, l, _: Variadic<mlua::Value>| l.list(lua, vec![]));
    }
    for n in [
        "SignalAllBotsByOwnerCharacterID",
        "SignalAllBotsByOwnerName",
        "SignalBotByBotID",
        "SignalBotByBotName",
    ] {
        m.add_method(n, |_, _, _: Variadic<mlua::Value>| Ok(()));
    }
}

/// `Strings::IsNumber` then `Strings::ToInt` of a bucket value
fn bucket_int(s: &str) -> Option<i64> {
    let d = s.strip_prefix('-').unwrap_or(s);
    (!d.is_empty() && d.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().unwrap_or(0))
}

fn rule_int(e: &Ent, name: &str) -> i64 {
    e.host
        .rule(name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// `bot_<what>` or `bot_<what>_<class>` for a player class (`GetClassIDName` in lower case)
fn bucket_name(what: &str, class: u8) -> String {
    if (1..=16).contains(&class) {
        format!(
            "bot_{what}_{}",
            crate::api::class_name(class).to_lowercase()
        )
    } else {
        format!("bot_{what}")
    }
}

/// `Client::GetBotCreationLimit` / `GetBotRequiredLevel` / `GetBotSpawnLimit`:
/// `what` is the bucket word, `rule` the default, `bypass` the (status rule, value rule) of a GM.
fn limit(e: &Ent, what: &str, class: u8, rule: &str, bypass: (&str, Option<&str>)) -> i64 {
    if e.r.kind != EntKind::Client {
        return 0;
    }
    let Some(i) = e.host.mob(e.r.id) else {
        return 0;
    };
    if i.gm && i64::from(i.admin) >= rule_int(e, bypass.0) {
        return bypass.1.map_or(0, |r| rule_int(e, r));
    }
    let mut v = rule_int(e, rule);
    let b = mob_scope(e)
        .map(|s| get(&e.host, s, bucket_name(what, class)))
        .unwrap_or_default();
    if let Some(n) = bucket_int(&b) {
        v = n;
    }
    if class != 0 && b.is_empty() {
        return -1; // NO_BOT_LIMIT
    }
    if what == "spawn_limit" && class == 0 {
        // Bots:ZonesWithSpawnLimits / ZoneSpawnLimits lower it, ZonesWithForcedSpawnLimits / ZoneForcedSpawnLimits set it
        let zone = e.host.zone_ids().0.to_string();
        let pick = |zones: &str, limits: &str| {
            let z: Vec<&str> = zones.split(',').collect();
            let l: Vec<&str> = limits.split(',').collect();
            let at = z.iter().position(|x| *x == zone)?;
            (z.len() == l.len()).then(|| l[at].trim().parse::<u32>().ok())?
        };
        let rs = |n: &str| e.host.rule(n).unwrap_or_default();
        if let Some(n) = pick(
            &rs("Bots:ZonesWithSpawnLimits"),
            &rs("Bots:ZoneSpawnLimits"),
        ) && i64::from(n) < v
        {
            v = i64::from(n);
        }
        if let Some(n) = pick(
            &rs("Bots:ZonesWithForcedSpawnLimits"),
            &rs("Bots:ZoneForcedSpawnLimits"),
        ) {
            v = i64::from(n);
        }
    }
    v
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // Entity::CastToBot: no bot exists
    m.add_method("CastToBot", |lua, e, ()| mk(lua, &e.host, null()));
    // Entity::CastToMerc: the merc itself, a null object for anything else
    m.add_method("CastToMerc", |lua, e, ()| {
        let merc =
            e.r.kind == EntKind::Npc && e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0);
        mk(lua, &e.host, if merc { e.r } else { null() })
    });
    m.add_method("GetBotCreationLimit", |_, e, c: Option<u8>| {
        // a uint32: NO_BOT_LIMIT (-1) wraps
        Ok(limit(
            e,
            "creation_limit",
            c.unwrap_or(0),
            "Bots:CreationLimit",
            (
                "Bots:MinStatusToBypassCreateLimit",
                Some("Bots:MinStatusBypassCreateLimit"),
            ),
        ) as u32)
    });
    m.add_method("GetBotRequiredLevel", |_, e, c: Option<u8>| {
        Ok(limit(
            e,
            "required_level",
            c.unwrap_or(0),
            "Bots:BotCharacterLevel",
            ("Bots:MinStatusToBypassBotLevelRequirement", None),
        ))
    });
    m.add_method("GetBotSpawnLimit", |_, e, c: Option<u8>| {
        Ok(limit(
            e,
            "spawn_limit",
            c.unwrap_or(0),
            "Bots:SpawnLimit",
            (
                "Bots:MinStatusToBypassSpawnLimit",
                Some("Bots:MinStatusBypassSpawnLimit"),
            ),
        ))
    });
    for (n, what) in [
        ("SetBotCreationLimit", "creation_limit"),
        ("SetBotRequiredLevel", "required_level"),
        ("SetBotSpawnLimit", "spawn_limit"),
    ] {
        m.add_method(n, move |_, e, (v, c): (i64, Option<u8>)| {
            if e.r.kind == EntKind::Client
                && let Some(s) = mob_scope(e)
            {
                set(
                    &e.host,
                    s,
                    bucket_name(what, c.unwrap_or(0)),
                    v.to_string(),
                    String::new(),
                );
            }
            Ok(())
        });
    }
    // Client::CampAllBots: Bot::BotOrderCampAll finds none
    m.add_method("CampAllBots", |_, _, _: Option<u8>| Ok(()));
}
