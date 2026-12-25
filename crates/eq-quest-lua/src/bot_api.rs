//! The Lua calls that name bots. The zone has no bot object for scripts yet, so the entity list finds nothing and
//! `Entity:CastToBot` is a null object; `eq.get_bot_*_by_id` and `eq.get_bot_ids_by_character_id` read `bot_data`
//! through the host. The `Client` bot limits are the C++ ones: rules, the GM bypass and the character's data
//! buckets.

use crate::Inner;
use crate::api::{EntityList, mk, null};
use crate::bindings::Ent;
use crate::data_api::{get, mob_scope, set};
use crate::host::{EntKind, HostAction, MobOp};
use mlua::{IntoLua, Lua, Table, UserDataMethods, Variadic};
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
            let cid = client_named(&l.host, &name);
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
    // SignalBot*(..): `Bot::Signal` of the bots named (zone/entity.cpp:5162-5200)
    m.add_method("SignalBotByBotID", |_, l, (id, signal): (u32, i32)| {
        signal_bots(&l.host, signal, |i| i.bot_id == id)
    });
    m.add_method(
        "SignalBotByBotName",
        |_, l, (name, signal): (String, i32)| {
            let first = bots(&l.host)
                .into_iter()
                .find(|(_, i)| i.name.eq_ignore_ascii_case(&name))
                .map_or(0, |(_, i)| i.bot_id);
            signal_bots(&l.host, signal, |i| i.bot_id == first)
        },
    );
    m.add_method(
        "SignalAllBotsByOwnerCharacterID",
        |_, l, (cid, signal): (u32, i32)| {
            signal_bots(&l.host, signal, |i| {
                cid != 0 && i.bot_owner_character_id == cid
            })
        },
    );
    m.add_method(
        "SignalAllBotsByOwnerName",
        |_, l, (name, signal): (String, i32)| {
            let cid = client_named(&l.host, &name);
            signal_bots(&l.host, signal, |i| {
                cid != 0 && i.bot_owner_character_id == cid
            })
        },
    );
}

fn signal_bots(
    host: &Rc<dyn crate::host::QuestHost>,
    signal: i32,
    which: impl Fn(&crate::host::MobInfo) -> bool,
) -> mlua::Result<()> {
    for (r, _) in bots(host).into_iter().filter(|(_, i)| which(i)) {
        let e = Ent {
            r,
            host: host.clone(),
        };
        crate::api::signal_call(&e, signal)?;
    }
    Ok(())
}

/// The character id of the client of that name, 0 for none.
fn client_named(host: &Rc<dyn crate::host::QuestHost>, name: &str) -> u32 {
    host.entities(EntKind::Client)
        .into_iter()
        .filter_map(|r| host.mob(r.id))
        .find(|i| i.name.eq_ignore_ascii_case(name))
        .map_or(0, |i| i.character_id)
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
    // the Inventory reads of `Bot::GetInv()`: the client's calls, answered for a bot too (`api.rs`)
    m.add_method("CountItemEquippedByID", |_, e, id: u32| {
        crate::api::count_item_equipped(e, id)
    });
    m.add_method("CountAugmentEquippedByID", |_, e, id: u32| {
        crate::api::count_augment_equipped(e, id)
    });
    m.add_method("HasAugmentEquippedByID", |_, e, id: u32| {
        crate::api::has_augment_equipped(e, id)
    });
    m.add_method("HasItemEquippedByID", |_, e, id: u32| {
        crate::api::has_item_equipped(e, id)
    });
    m.add_method("GetItemIDAt", |_, e, slot: i32| {
        crate::api::item_id_at(e, slot)
    });
    m.add_method("GetAugmentIDAt", |_, e, (slot, aug): (i32, usize)| {
        crate::api::augment_id_at(e, slot, aug)
    });
    m.add_method("GetAugmentIDsBySlotID", |lua, e, slot: i32| {
        crate::api::augment_ids_by_slot(lua, e, slot)
    });
    // GetBotItemIDBySlot(slot): the item id in the slot, 0 for none (`Bot::GetBotItemBySlot`)
    m.add_method("GetBotItemIDBySlot", |_, e, slot: u16| {
        bot_only(e, "GetBotItemIDBySlot")?;
        Ok(crate::api::info(e).map_or(0, |i| {
            i.slot_items
                .iter()
                .find(|s| s.0 == slot as i16)
                .map_or(0, |s| s.1)
        }))
    });
    // CountBotItem(item_id): the equipment slots (0 ..= 22) that hold the item; HasBotItem: the first such slot or -1
    m.add_method("CountBotItem", |_, e, id: u32| {
        bot_only(e, "CountBotItem")?;
        Ok(crate::api::worn_of(e).iter().filter(|s| s.1 == id).count() as u32)
    });
    m.add_method("HasBotItem", |_, e, id: u32| {
        bot_only(e, "HasBotItem")?;
        Ok(crate::api::worn_of(e)
            .iter()
            .filter(|s| s.1 == id)
            .map(|s| i64::from(s.0))
            .min()
            .unwrap_or(-1))
    });
    m.add_method("RemoveBotItem", move |_, e, id: u32| {
        bot_only(e, "RemoveBotItem")?;
        op(e, MobOp::BotRemoveItem(id));
        Ok(())
    });
    // AddBotItem(slot, item_id[, charges[, attuned[, augment_one .. augment_six]]]) (`Bot::AddBotItem`, charges -1)
    m.add_method("AddBotItem", move |_, e, args: Variadic<mlua::Value>| {
        bot_only(e, "AddBotItem")?;
        let n = |i: usize| match args.get(i) {
            Some(mlua::Value::Integer(v)) => *v,
            Some(mlua::Value::Number(v)) => *v as i64,
            _ => 0,
        };
        let mut augments = [0u32; 6];
        for (k, a) in augments.iter_mut().enumerate() {
            *a = u32::try_from(n(4 + k)).unwrap_or(0);
        }
        op(
            e,
            MobOp::BotAddItem {
                slot: u16::try_from(n(0)).unwrap_or(0),
                item_id: u32::try_from(n(1)).unwrap_or(0),
                charges: if args.len() > 2 {
                    i16::try_from(n(2)).unwrap_or(-1)
                } else {
                    -1
                },
                attuned: matches!(args.get(3), Some(mlua::Value::Boolean(true))),
                augments,
            },
        );
        Ok(())
    });
    // AddItem({item_id = , charges = , slot_id = , attuned = , augment_one = ...}): a slot up to the ammo slot is
    // `Bot::AddBotItem`, any other the owner's `SummonItem`; a client, an NPC and a corpse answer as before
    m.add_method("AddItem", move |_, e, args: mlua::MultiValue| {
        if !crate::api::info(e).is_some_and(|i| i.bot_id != 0) {
            return crate::api::add_item(e, args);
        }
        let Some(mlua::Value::Table(t)) = args.into_iter().next() else {
            return Ok(());
        };
        let get = |k: &str| t.get::<Option<u32>>(k).ok().flatten();
        let Some(item_id) = get("item_id") else {
            return Ok(());
        };
        let mut augments = [0u32; 6];
        for (a, n) in augments.iter_mut().zip([
            "augment_one",
            "augment_two",
            "augment_three",
            "augment_four",
            "augment_five",
            "augment_six",
        ]) {
            *a = get(n).unwrap_or(0);
        }
        let attuned = t
            .get::<Option<bool>>("attuned")
            .ok()
            .flatten()
            .unwrap_or(false);
        // EQ::invslot::slotCursor, slotAmmo
        let slot = t.get::<Option<u32>>("slot_id").ok().flatten().unwrap_or(33);
        let charges = i16::try_from(get("charges").unwrap_or(0)).unwrap_or(i16::MAX);
        if slot <= 22 {
            op(
                e,
                MobOp::BotAddItem {
                    slot: slot as u16,
                    item_id,
                    charges,
                    attuned,
                    augments,
                },
            );
        } else if let Some(owner) = crate::api::info(e)
            .map(|i| client_of(&e.host, i.bot_owner_character_id))
            .filter(|r| r.id != 0)
        {
            e.host.act(HostAction::AddItem {
                client: owner.id,
                item_id,
                charges,
                augments,
                attuned,
                slot: slot as i32,
            });
        }
        Ok(())
    });
    // GetBotItem(slot) and GetItemAt(slot): the item instance in the slot (`Bot::GetInv`), null for none;
    // GetAugmentAt(slot, index): the one in the socket
    m.add_method("GetBotItem", |lua, e, slot: i32| {
        bot_item_inst(lua, e, slot, None)
    });
    m.add_method("GetItemAt", |lua, e, slot: i32| {
        bot_item_inst(lua, e, slot, None)
    });
    m.add_method("GetAugmentAt", |lua, e, (slot, index): (i32, usize)| {
        bot_item_inst(lua, e, slot, Some(index))
    });
    // GetRawItemAC: the AC of the common items worn, a client's (`Client::GetRawItemAC`) or a bot's (`Bot::GetRawItemAC`)
    m.add_method("GetRawItemAC", |_, e, ()| {
        crate::api::client_or_bot(e, "GetRawItemAC")?;
        Ok(e.host
            .mob_get(e.r.id, "GetRawItemAC", [0.0; 2])
            .map_or(0, |v| v as i64))
    });
    // the buckets of a bot are under its bot id (`Mob::GetScopedBucketKeys`)
    crate::data_api::add_bucket_methods(m);
    // ReloadBotDataBuckets / ReloadBotOwnerDataBuckets (`Mob::LoadDataBucketsCache`)
    for name in ["ReloadBotDataBuckets", "ReloadBotOwnerDataBuckets"] {
        m.add_method(name, move |_, e, ()| {
            bot_only(e, name)?;
            Ok(e.host
                .mob_get(e.r.id, name, [0.0; 2])
                .is_some_and(|v| v != 0.0))
        });
    }
    // the recast and reuse timers of a bot: Get...Timer([id]) is the time left in ms, Set...Timer(id[, ms]) starts one
    // (0 ms: the spell's or item's own), Clear...Timer([id]) ends one (no id: all of the kind)
    for (get, set, clear, kind) in [
        (
            "GetSpellRecastTimer",
            "SetSpellRecastTimer",
            "ClearSpellRecastTimer",
            0u8,
        ),
        (
            "GetDisciplineReuseTimer",
            "SetDisciplineReuseTimer",
            "ClearDisciplineReuseTimer",
            1,
        ),
        (
            "GetItemReuseTimer",
            "SetItemReuseTimer",
            "ClearItemReuseTimer",
            2,
        ),
    ] {
        m.add_method(get, move |_, e, id: Option<u32>| {
            bot_only(e, get)?;
            let id = id.unwrap_or(0);
            op(
                e,
                MobOp::BotTimer {
                    op: 0,
                    kind,
                    id,
                    value: 0,
                },
            );
            Ok(e.host
                .mob_get(
                    e.r.id,
                    "BotTimerRemaining",
                    [f64::from(kind), f64::from(id)],
                )
                .map_or(0, |v| v as u32))
        });
        m.add_method(set, move |_, e, (id, ms): (u32, Option<u32>)| {
            bot_only(e, set)?;
            op(
                e,
                MobOp::BotTimer {
                    op: 1,
                    kind,
                    id,
                    value: ms.unwrap_or(0),
                },
            );
            Ok(())
        });
        m.add_method(clear, move |_, e, id: Option<u32>| {
            bot_only(e, clear)?;
            op(
                e,
                MobOp::BotTimer {
                    op: 2,
                    kind,
                    id: id.unwrap_or(0),
                    value: 0,
                },
            );
            Ok(())
        });
    }
    // the getters a client answers from its profile and a bot from its own: the zone reads the base stats, the
    // abbreviations and the instrument modifier by the entity (get_api.rs rows)
    for name in [
        "GetBaseSTR",
        "GetBaseSTA",
        "GetBaseAGI",
        "GetBaseDEX",
        "GetBaseINT",
        "GetBaseWIS",
        "GetBaseCHA",
        "GetInstrumentMod",
        "GetClassAbbreviation",
        "GetRaceAbbreviation",
    ] {
        crate::get_api::add_getter(m, name);
    }
    // Bot::GetHealAmt / GetSpellDmg: the item bonuses' heal amount and spell damage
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
    // ApplySpell / ApplySpellGroup / ApplySpellRaid(spell[, duration[, level[, allow_pets[, is_raid_group_only]]]]) and the
    // SetSpellDuration trio: a bot's (`Bot::ApplySpell`, `Bot::SetSpellDuration`) - a client's keep their own script
    // functions (`bindings.rs`). shortcut: the level is not passed on, as in `Bot::ApplySpell`'s port. The C++ quirk: the
    // raid forms with a duration of `ApplySpell` allow pets.
    for (name, kind, set_duration) in [
        ("ApplySpell", 0u8, false),
        ("ApplySpellGroup", 1, false),
        ("ApplySpellRaid", 2, false),
        ("SetSpellDuration", 0, true),
        ("SetSpellDurationGroup", 1, true),
        ("SetSpellDurationRaid", 2, true),
    ] {
        m.add_method(name, move |lua, e, args: mlua::MultiValue| {
            if !crate::api::info(e).is_some_and(|i| i.bot_id != 0) {
                // not a bot: the class's own script function (a client's `ApplySpell` ...)
                let chain: &[&str] = if e.r.kind == EntKind::Client {
                    &["Client", "Mob", "Entity"]
                } else {
                    &["NPC", "Mob", "Entity"]
                };
                return match crate::bindings::class_lookup(lua, chain, name.into_lua(lua)?)? {
                    mlua::Value::Function(f) => {
                        let me = crate::api::mk(lua, &e.host, e.r)?;
                        let mut all = vec![mlua::Value::UserData(me)];
                        all.extend(args);
                        f.call::<()>(mlua::MultiValue::from_iter(all))
                    }
                    _ => Err(mlua::Error::runtime(format!(
                        "attempt to call method '{name}' (a nil value)"
                    ))),
                };
            }
            let n = |i: usize| match args.iter().nth(i) {
                Some(mlua::Value::Integer(v)) => *v,
                Some(mlua::Value::Number(v)) => *v as i64,
                _ => 0,
            };
            let flag = |i: usize, default: bool| match args.iter().nth(i) {
                Some(mlua::Value::Boolean(b)) => *b,
                _ => default,
            };
            // Lua_Bot::ApplySpellRaid(spell, duration) and up: pets are allowed (an upstream quirk of ApplySpell)
            let pets_default = kind == 2 && !set_duration && args.len() >= 2;
            op(
                e,
                MobOp::BotApplySpell {
                    spell: n(0) as i32,
                    duration: n(1) as i32,
                    // the C++ default level is -1
                    level: if args.len() > 2 { n(2) as i32 } else { -1 },
                    kind,
                    allow_pets: flag(3, pets_default),
                    raid_group_only: flag(4, true),
                    set_duration,
                },
            );
            Ok(())
        });
    }
    // Signal(id) and SendPayload(id[, value]) of a bot raise EVENT_SIGNAL / EVENT_PAYLOAD for its script
    m.add_method("Signal", |_, e, signal: i32| {
        crate::api::signal_call(e, signal)
    });
    m.add_method("SendPayload", |_, e, (id, value): (i32, Option<String>)| {
        crate::mob_api::send_payload(e, id, value)
    });
    // GetGroup(): the group of the bot (a null one for none); IsGrouped
    m.add_method("GetGroup", |lua, e, ()| crate::api::get_group(lua, e));
    m.add_method("IsGrouped", |_, e, ()| {
        Ok(crate::api::info(e).is_some_and(|i| i.group_id != 0))
    });
    // DeleteBot(): the bot's rows go (`Bot::DeleteBot`); ReloadBotSpells(): the spell lists again (`AI_AddBotSpells`, true
    // with a list); ReloadBotSpellSettings(): `bot_spell_settings` again
    m.add_method("DeleteBot", move |_, e, ()| {
        bot_only(e, "DeleteBot")?;
        op(e, MobOp::BotReload { what: 0 });
        Ok(())
    });
    m.add_method("ReloadBotSpells", move |_, e, ()| {
        bot_only(e, "ReloadBotSpells")?;
        op(e, MobOp::BotReload { what: 1 });
        Ok(e.host
            .mob_get(e.r.id, "BotHasSpellList", [0.0; 2])
            .is_some_and(|v| v != 0.0))
    });
    m.add_method("ReloadBotSpellSettings", move |_, e, ()| {
        bot_only(e, "ReloadBotSpellSettings")?;
        op(e, MobOp::BotReload { what: 2 });
        Ok(())
    });
    m.add_method("GetBotID", |_, e, ()| {
        Ok(crate::api::info(e).map_or(0, |i| i.bot_id))
    });
}

/// The item (or the augment of a socket) a bot holds in a slot as a script's item instance; a null one for none.
fn bot_item_inst(
    lua: &Lua,
    e: &Ent,
    slot: i32,
    socket: Option<usize>,
) -> mlua::Result<mlua::AnyUserData> {
    use crate::api::ItemInst;
    let bot = (e.r.kind == EntKind::Npc && crate::api::info(e).is_some_and(|i| i.bot_id != 0))
        .then(|| e.host.bot_item_at(e.r.id, slot as i16))
        .flatten();
    lua.create_userdata(match (bot, socket) {
        (Some(s), None) => ItemInst {
            info: Some(s.item),
            augments: s.augments,
            ..Default::default()
        },
        (Some(s), Some(i)) => ItemInst {
            info: s.augments.into_iter().nth(i).flatten(),
            ..Default::default()
        },
        (None, _) => ItemInst::default(),
    })
}
