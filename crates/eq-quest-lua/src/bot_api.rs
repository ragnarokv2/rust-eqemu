//! The Lua calls that name bots. The zone has no bot object for scripts yet, so the entity list finds nothing and
//! `Entity:CastToBot` is a null object; `eq.get_bot_*_by_id` and `eq.get_bot_ids_by_character_id` read `bot_data`
//! through the host. The `Client` bot limits are the C++ ones: rules, the GM bypass and the character's data
//! buckets.

use crate::Inner;
use crate::api::{EntityList, mk, null};
use crate::bindings::Ent;
use crate::data_api::{get, mob_scope, set};
use crate::host::{EntKind, HostAction, MobOp};
use mlua::{Lua, Table, UserDataMethods, Variadic};
use std::rc::{Rc, Weak};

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

/// The bots of the zone, in the order of their entity ids (`EntityList::bot_list`), with what a lookup needs.
fn bots(
    host: &Rc<dyn crate::host::QuestHost>,
) -> Vec<(crate::host::EntRef, Rc<crate::host::MobInfo>)> {
    host.entities(EntKind::Npc)
        .into_iter()
        .filter_map(|r| host.mob(r.id).map(|i| (r, i)))
        .filter(|(_, i)| i.bot_id != 0)
        .collect()
}

/// The client that is `character_id` (a bot's owner), by `character_id`.
pub(crate) fn client_of(
    host: &Rc<dyn crate::host::QuestHost>,
    character_id: u32,
) -> crate::host::EntRef {
    host.entities(EntKind::Client)
        .into_iter()
        .find(|r| {
            character_id != 0
                && host
                    .mob(r.id)
                    .is_some_and(|i| i.character_id == character_id)
        })
        .unwrap_or_else(null)
}

pub(crate) fn add_entity_list_methods<M: UserDataMethods<EntityList>>(m: &mut M) {
    // GetBotByID(bot_id), GetBotByName(name): `EntityList::GetBotByBotID` / `GetBotByBotName`
    m.add_method("GetBotByID", |lua, l, id: u32| {
        let r = bots(&l.host)
            .into_iter()
            .find(|(_, i)| i.bot_id == id)
            .map_or_else(null, |(r, _)| r);
        mk(lua, &l.host, r)
    });
    m.add_method("GetBotByName", |lua, l, name: String| {
        let r = bots(&l.host)
            .into_iter()
            .find(|(_, i)| i.name.eq_ignore_ascii_case(&name))
            .map_or_else(null, |(r, _)| r);
        mk(lua, &l.host, r)
    });
    // GetRandomBot: the zone's random pick is the host's; the first bot stands in until the host gives one
    m.add_method("GetRandomBot", |lua, l, _: Variadic<mlua::Value>| {
        let r = bots(&l.host)
            .into_iter()
            .next()
            .map_or_else(null, |(r, _)| r);
        mk(lua, &l.host, r)
    });
    m.add_method("GetBotOwnerByBotEntityID", |lua, l, id: u32| {
        let owner = bots(&l.host)
            .into_iter()
            .find(|(r, _)| r.id == id)
            .map_or_else(null, |(_, i)| client_of(&l.host, i.bot_owner_character_id));
        mk(lua, &l.host, owner)
    });
    m.add_method("GetBotOwnerByBotID", |lua, l, id: u32| {
        let owner = bots(&l.host)
            .into_iter()
            .find(|(_, i)| i.bot_id == id)
            .map_or_else(null, |(_, i)| client_of(&l.host, i.bot_owner_character_id));
        mk(lua, &l.host, owner)
    });
    m.add_method("GetBotList", |lua, l, _: ()| {
        let refs = bots(&l.host).into_iter().map(|(r, _)| r).collect();
        l.list(lua, refs)
    });
    // GetBotListByCharacterID(character_id[, class_id])
    m.add_method(
        "GetBotListByCharacterID",
        |lua, l, (cid, class): (u32, Option<u8>)| {
            let refs = bots(&l.host)
                .into_iter()
                .filter(|(_, i)| {
                    i.bot_owner_character_id == cid && class.is_none_or(|c| c == 0 || i.class == c)
                })
                .map(|(r, _)| r)
                .collect();
            l.list(lua, refs)
        },
    );
    // GetBotListByClientName(name[, class_id]): the bots of the client of that name
    m.add_method(
        "GetBotListByClientName",
        |lua, l, (name, class): (String, Option<u8>)| {
            let cid = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .filter_map(|r| l.host.mob(r.id))
                .find(|i| i.name.eq_ignore_ascii_case(&name))
                .map_or(0, |i| i.character_id);
            let refs = bots(&l.host)
                .into_iter()
                .filter(|(_, i)| {
                    cid != 0
                        && i.bot_owner_character_id == cid
                        && class.is_none_or(|c| c == 0 || i.class == c)
                })
                .map(|(r, _)| r)
                .collect();
            l.list(lua, refs)
        },
    );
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
    // Entity::CastToBot: the same pointer when the entity is a bot, else a null object; CastToMerc: no mercenary exists
    m.add_method("CastToBot", |lua, e, ()| {
        let r = if crate::api::info(e).is_some_and(|i| i.bot_id != 0) {
            e.r
        } else {
            null()
        };
        mk(lua, &e.host, r)
    });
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
    // Client::CampAllBots: Bot::BotOrderCampAll
    m.add_method("CampAllBots", |_, e, class_id: Option<u8>| {
        if e.r.kind == EntKind::Client {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::BotCampAll {
                    class_id: class_id.unwrap_or(0),
                },
            });
        }
        Ok(())
    });
}

/// The calls `Lua_Bot` adds to `Lua_Mob` (zone/lua_bot.cpp), for the bots the zone holds; a call on anything else is the
/// "nil value" a script gets from a method the class does not have.
pub(crate) fn add_bot_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    fn bot_only(e: &Ent, method: &str) -> mlua::Result<()> {
        if crate::api::info(e).is_some_and(|i| i.bot_id != 0) {
            Ok(())
        } else {
            Err(mlua::Error::runtime(format!(
                "attempt to call method '{method}' (a nil value)"
            )))
        }
    }
    let op = |e: &Ent, op: MobOp| e.host.act(HostAction::MobOp { id: e.r.id, op });
    // Escape: a client's (`Client::Escape`) or a bot's (`Bot::Escape`)
    m.add_method("Escape", move |_, e, ()| {
        if e.r.kind == EntKind::Client {
            op(
                e,
                MobOp::Set {
                    key: "Escape",
                    args: [0.0; 4],
                },
            );
        } else {
            bot_only(e, "Escape")?;
            op(e, MobOp::BotEscape);
        }
        Ok(())
    });
    // Fling is the Client's and the Bot's: this later registration of the same method must take clients too
    m.add_method("Fling", |_, e, a: Variadic<mlua::Value>| {
        crate::api::fling_call(e, a)
    });
    m.add_method("Camp", move |_, e, save: Option<bool>| {
        bot_only(e, "Camp")?;
        op(
            e,
            MobOp::BotCamp {
                save: save.unwrap_or(true),
            },
        );
        Ok(())
    });
    // Sit / Stand: a client's (`Client::Sit`) or a bot's (`Bot::Sit`)
    for (name, sit) in [("Sit", true), ("Stand", false)] {
        m.add_method(name, move |_, e, ()| {
            // a bot sits through `Bot::Sit`; a client or a merc through the generic setter
            if e.r.kind == EntKind::Npc && crate::api::info(e).is_some_and(|i| i.bot_id != 0) {
                op(e, MobOp::BotSit { sit });
            } else {
                op(
                    e,
                    MobOp::Set {
                        key: name,
                        args: [0.0; 4],
                    },
                );
            }
            Ok(())
        });
    }
    m.add_method("SendSpellAnim", move |_, e, (target, spell): (u16, u16)| {
        bot_only(e, "SendSpellAnim")?;
        op(e, MobOp::BotSpellAnim { target, spell });
        Ok(())
    });
    m.add_method("OwnerMessage", move |_, e, text: String| {
        bot_only(e, "OwnerMessage")?;
        op(e, MobOp::BotOwnerMessage(text));
        Ok(())
    });
    m.add_method("RaidGroupSay", move |_, e, text: String| {
        bot_only(e, "RaidGroupSay")?;
        op(e, MobOp::BotRaidGroupSay(text));
        Ok(())
    });
    // HasBotSpellEntry(spell_id): the bot's own spell list has an entry for the spell (`Bot::HasBotSpellEntry`)
    m.add_method("HasBotSpellEntry", move |_, e, spell_id: u32| {
        bot_only(e, "HasBotSpellEntry")?;
        Ok(e.host
            .mob_get(e.r.id, "HasBotSpellEntry", [f64::from(spell_id), 0.0])
            .is_some_and(|v| v != 0.0))
    });
    m.add_method("GetExpansionBitmask", |_, e, ()| {
        bot_only(e, "GetExpansionBitmask")?;
        Ok(crate::api::info(e).map_or(0, |i| i.bot_expansion_bitmask))
    });
    m.add_method("SetExpansionBitmask", move |_, e, mask: i32| {
        bot_only(e, "SetExpansionBitmask")?;
        op(e, MobOp::BotSetExpansionBitmask(mask));
        Ok(())
    });
    m.add_method("GetBotID", |_, e, ()| {
        Ok(crate::api::info(e).map_or(0, |i| i.bot_id))
    });
}
