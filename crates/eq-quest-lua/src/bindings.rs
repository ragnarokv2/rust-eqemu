//! The Lua-visible surface: `Mob`/`Client`/`NPC` objects (one userdata type, `EntKind` decides which
//! methods exist, like Lua_Mob / Lua_Client / Lua_NPC), `Spell`, the `eq` table and the `Event` table.
//!
//! Mob:    GetName GetID GetHP GetLevel GetNPCTypeID Say Shout Emote Message
//! Client: AddEXP SummonItem (calling them on a non-client is the luabind "nil value" error)
//! Spell:  .valid .null ID()          (only what `e.spell` of the death events needs)
//! eq:     set_timer stop_timer load_encounter unload_encounter load_encounter_with_data
//!         unload_encounter_with_data register_npc_event unregister_npc_event register_player_event
//!         unregister_player_event

use crate::host::{EntKind, EntRef, QuestHost, SummonItem};
use crate::saylink_inject::inject_if;
use crate::{Event, Inner, RegEvent, TimerOwner};
use mlua::{
    AnyUserData, Function, Lua, MetaMethod, Table, UserData, UserDataMethods, Value, Variadic,
};
use std::rc::{Rc, Weak};

pub(crate) struct Ent {
    pub r: EntRef,
    pub host: Rc<dyn QuestHost>,
}

pub(crate) struct Spell {
    pub id: u32,
    pub valid: bool,
}

/// luabind classes are global tables that scripts and Lua modules extend (`function Client:Foo()`):
/// every bound class gets one, and a method missing on the userdata falls back to the tables of its
/// class chain (Client -> Mob -> Entity), like luabind's class inheritance.
pub(crate) const CLASSES: [&str; 21] = [
    "Entity",
    "Mob",
    "Client",
    "NPC",
    "Merc",
    "Corpse",
    "Bot",
    "Spell",
    "ItemInst",
    "Item",
    "EntityList",
    "Group",
    "Raid",
    "Doors",
    "Object",
    "Database",
    "Zone",
    "Spawn",
    "Inventory",
    "StatBonuses",
    "Buff",
];

pub(crate) fn class_lookup(lua: &Lua, chain: &[&str], key: Value) -> mlua::Result<Value> {
    let g = lua.globals();
    for c in chain {
        if let Ok(Value::Table(t)) = g.get::<Value>(*c) {
            let v: Value = t.get(key.clone())?;
            if !v.is_nil() {
                return Ok(v);
            }
        }
    }
    Ok(Value::Nil)
}

impl UserData for Spell {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, s| Ok(s.valid));
        f.add_field_method_get("null", |_, s| Ok(!s.valid));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(MetaMethod::Index, |lua, _, key: Value| {
            class_lookup(lua, &["Spell"], key)
        });
        m.add_method("ID", |_, s, ()| Ok(if s.valid { s.id } else { 0 }));
        for &name in crate::item_fields::SPELL_FIELDS
            .iter()
            .filter(|n| **n != "ID")
        {
            m.add_method(name, move |lua, s, index: Option<usize>| {
                let host = lua
                    .app_data_ref::<Rc<dyn QuestHost>>()
                    .map(|h| Rc::clone(&h));
                let v = host
                    .filter(|_| s.valid)
                    .and_then(|h| h.spell_field(s.id, name, index.unwrap_or(0)));
                Ok(match v {
                    Some(crate::ItemVal::Int(n)) => Value::Integer(n),
                    Some(crate::ItemVal::Float(n)) => Value::Number(n),
                    Some(crate::ItemVal::Bool(b)) => Value::Boolean(b),
                    Some(crate::ItemVal::Str(s)) => Value::String(lua.create_string(&s)?),
                    None if name == "Name" || name == "TeleportZone" => {
                        Value::String(lua.create_string("")?)
                    }
                    None => Value::Integer(0),
                })
            });
        }
    }
}

impl Ent {
    pub(crate) fn live(&self) -> bool {
        self.r.kind != EntKind::Null
    }

    pub(crate) fn client_only(&self, method: &str) -> mlua::Result<()> {
        if self.r.kind == EntKind::Client {
            Ok(())
        } else {
            Err(mlua::Error::runtime(format!(
                "attempt to call method '{method}' (a nil value)"
            )))
        }
    }
}

/// The class tables a userdata of `e` answers from, its own class first.
fn class_chain(e: &Ent) -> &'static [&'static str] {
    match e.r.kind {
        EntKind::Client => &["Client", "Mob", "Entity"],
        // a bot is a Lua_Bot (a Lua_Mob), not an NPC
        EntKind::Npc if e.host.mob(e.r.id).is_some_and(|i| i.bot_id != 0) => {
            &["Bot", "Mob", "Entity"]
        }
        EntKind::Npc if e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0) => {
            &["Merc", "Mob", "Entity"]
        }
        EntKind::Npc => &["NPC", "Mob", "Entity"],
        EntKind::Corpse => &["Corpse", "Mob", "Entity"],
        EntKind::Null => &["Mob", "Entity"],
    }
}

/// luabind keeps a class's bound methods in the class table itself, so a script's
/// `function Client:HasItem()` replaces the bound one for clients. Only the object's own class
/// counts: derived classes got their copy of a base's methods at registration. `over` collects the
/// names scripts add to the class tables, so every other call costs one table read more.
/// shortcut: reassigning a name Rust itself put into a class table is not seen; none of those is
/// also a bound method.
fn scripts_override_methods(lua: &Lua, any: AnyUserData) -> mlua::Result<()> {
    let g = lua.globals();
    let over = lua.create_table()?;
    let names = over.clone();
    let note = lua.create_function(move |_, (t, k, v): (Table, Value, Value)| {
        names.raw_set(k.clone(), true)?;
        t.raw_set(k, v)
    })?;
    for c in ["Entity", "Mob", "Client", "NPC", "Merc", "Corpse", "Bot"] {
        let t: Table = g.get(c)?;
        if let Some(mt) = t.metatable() {
            mt.set("__newindex", note.clone())?;
        }
    }
    let own = lua.create_function(|lua, (ud, key): (AnyUserData, Value)| {
        let class = class_chain(&*ud.borrow::<Ent>()?)[0];
        lua.globals().get::<Table>(class)?.raw_get::<Value>(key)
    })?;
    // mlua lets a metatable's `__index` be replaced only from Lua
    lua.load(
        "local ud, over, own = ...
         local mt = debug.getmetatable(ud)
         local bound = mt.__index
         mt.__index = function(self, key)
             if over[key] then
                 local f = own(self, key)
                 if f ~= nil then return f end
             end
             return bound(self, key)
         end",
    )
    .set_name("class_override")
    .call((any, over, own))
}

impl UserData for Ent {
    // Lua_Ptr's `null` / `valid` properties
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, e| Ok(e.live()));
        f.add_field_method_get("null", |_, e| Ok(!e.live()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(MetaMethod::Index, |lua, e, key: Value| {
            class_lookup(lua, class_chain(e), key)
        });
        // Lua_Safe_Call_*: a null object returns the type's default (host is not asked).
        m.add_method("GetName", |_, e, ()| {
            Ok(if !e.live() {
                String::new()
            } else if let Some(name) = crate::api::dying_corpse_name(e) {
                name
            } else {
                e.host.mob_name(e.r.id)
            })
        });
        // a dying NPC that left a corpse has had its id zeroed in its death events (`SetID(0)`)
        m.add_method("GetID", |_, e, ()| {
            let zeroed =
                e.r.kind == EntKind::Npc && e.host.mob(e.r.id).is_some_and(|m| m.id_zeroed);
            Ok(if e.live() && !zeroed { e.r.id } else { 0 })
        });
        m.add_method("GetHP", |_, e, ()| {
            Ok(if e.live() { e.host.mob_hp(e.r.id) } else { 0 })
        });
        m.add_method("GetLevel", |_, e, ()| {
            Ok(if e.live() {
                e.host.mob_level(e.r.id)
            } else {
                0
            })
        });
        m.add_method("GetNPCTypeID", |_, e, ()| {
            Ok(if matches!(e.r.kind, EntKind::Npc | EntKind::Corpse) {
                e.host.npc_type_id(e.r.id)
            } else {
                0
            })
        });
        m.add_method("Say", |_, e, (msg, lang): (String, Option<u8>)| {
            if e.live() {
                // Lua_Mob::Say(msg) is Mob::Say (injects); with a language it is a channel message (does not)
                // (with Chat:QuestDialogueUsesDialogueWindow the text goes to a dialogue window as it is)
                let window = e
                    .host
                    .rule("Chat:QuestDialogueUsesDialogueWindow")
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                let msg = match lang {
                    None if !window => inject_if(&*e.host, "Chat:AutoInjectSaylinksToSay", msg),
                    _ => msg,
                };
                e.host.mob_say(e.r.id, &msg, lang);
            }
            Ok(())
        });
        m.add_method("Shout", |_, e, (msg, lang): (String, Option<u8>)| {
            if e.live() {
                e.host.mob_shout(e.r.id, &msg, lang);
            }
            Ok(())
        });
        m.add_method("Emote", |_, e, msg: String| {
            if e.live() {
                e.host.mob_emote(e.r.id, &msg);
            }
            Ok(())
        });
        m.add_method("Message", |_, e, (ty, msg): (u32, String)| {
            if e.live() {
                let window = e.r.kind == EntKind::Client
                    && e.host
                        .rule("Chat:QuestDialogueUsesDialogueWindow")
                        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                let msg = if window {
                    msg
                } else {
                    inject_if(&*e.host, "Chat:AutoInjectSaylinksToClientMessage", msg)
                };
                e.host.mob_message(e.r.id, ty, &msg);
            }
            Ok(())
        });
        // AddEXP(exp[, conlevel[, resexp]]) (lua_client.cpp:271 .. 285)
        m.add_method(
            "AddEXP",
            |_, e, (exp, conlevel, resexp): (u32, Option<i32>, Option<bool>)| {
                e.client_only("AddEXP")?;
                match conlevel {
                    Some(c) => e.host.act(crate::host::HostAction::MobOp {
                        id: e.r.id,
                        op: crate::MobOp::AddExpCon {
                            exp,
                            conlevel: c as u8,
                            resexp: resexp.unwrap_or(false),
                        },
                    }),
                    None => e.host.client_add_exp(e.r.id, exp),
                }
                Ok(())
            },
        );
        // ReturnItem(item_id[, charges[, aug1 ..]]) is Client::SummonItem upstream too
        for name in ["SummonItem", "ReturnItem"] {
            m.add_method(name, move |lua, e, args: Variadic<Value>| {
                e.client_only(name)?;
                // SummonItem(item_id[, charges[, aug1 .. aug5[, attuned[, to_slot]]]]); charges is an int16 upstream
                // (default -1); the attuned flag and the slot (default the cursor) are the 8th and 9th arguments
                let arg = |i: usize| match args.get(i) {
                    Some(Value::Integer(n)) => Some(*n),
                    Some(Value::Number(n)) => Some(*n as i64),
                    Some(Value::String(s)) => s.to_str().ok().and_then(|s| s.parse().ok()),
                    _ => None,
                };
                let attuned = matches!(args.get(7), Some(Value::Boolean(true)));
                let item_id = arg(0)
                    .ok_or_else(|| mlua::Error::runtime("SummonItem: item_id expected"))?
                    as u32;
                let charges = arg(1).map_or(-1, |c| c as i16);
                let augments = [2, 3, 4, 5, 6].map(|i| arg(i).map_or(0, |v| v as u32));
                e.host.client_summon_item(
                    e.r.id,
                    &SummonItem {
                        item_id,
                        charges,
                        augments,
                        attuned,
                        to_slot: arg(8).map_or(-1, |s| s as i32),
                    },
                );
                // Client::SummonItem records the item as returned to the player outside the hand-in
                crate::handin::note_summoned(lua, e.r.id, item_id);
                Ok(())
            });
        }
        crate::api::add_ent_methods(m);
        crate::handin::add_ent_methods(m);
        crate::data_api::add_ent_methods(m);
        crate::bot_api::add_ent_methods(m);
        crate::bot_api::add_bot_methods(m);
        crate::mob_api::add_ent_methods(m);
        crate::act_api::add_ent_methods(m);
        crate::get_api::add_ent_methods(m);
        crate::mob_misc_api::add_ent_methods(m);
        crate::hate_api::add_ent_methods(m);
        crate::buff_api::add_ent_methods(m);
        crate::packet_api::add_ent_methods(m);
        m.add_method("AssignTask", |_, e, args: Variadic<Value>| {
            e.client_only("AssignTask")?;
            let task_id = match args.first() {
                Some(Value::Integer(i)) => *i as u32,
                Some(Value::Number(n)) => *n as u32,
                _ => return Err(mlua::Error::runtime("AssignTask: task_id expected")),
            };
            let npc_id = match args.get(1) {
                Some(Value::Integer(i)) => Some(*i as u32),
                Some(Value::Number(n)) => Some(*n as u32),
                _ => None,
            };
            let enforce = match args.get(2) {
                Some(Value::Boolean(b)) => *b,
                _ => false,
            };
            e.host
                .assign_task(e.r.id, npc_id.unwrap_or(0), task_id, enforce);
            Ok(())
        });
        m.add_method("AreTasksCompleted", |_, e, t: Value| {
            e.client_only("AreTasksCompleted")?;
            Ok(match t {
                Value::Table(t) => crate::task_api::tasks_completed(&*e.host, e.r.id, &t),
                _ => false,
            })
        });
        m.add_method("CompleteTask", |_, e, task: i32| {
            e.client_only("CompleteTask")?;
            Ok(crate::task_api::complete_task(
                &*e.host,
                e.r.id,
                task as u32,
            ))
        });
        m.add_method("UncompleteTask", |_, e, task: i32| {
            e.client_only("UncompleteTask")?;
            Ok(crate::task_api::uncomplete_task(
                &*e.host,
                e.r.id,
                task as u32,
            ))
        });
        // Client:TaskSelector(tasks[, ignore_cooldown]): `TaskQuestSetSelector(self, tasks)` with the
        // client as its own "mob"; a non-table argument does nothing
        m.add_method(
            "TaskSelector",
            |_, e, (table, ignore_cooldown): (Value, Option<bool>)| {
                e.client_only("TaskSelector")?;
                let Value::Table(table) = table else {
                    return Ok(());
                };
                let tasks: Vec<u32> = (1..=40)
                    .filter_map(|i| match table.get::<Value>(i) {
                        Ok(Value::Integer(n)) => Some(n as u32),
                        Ok(Value::Number(n)) => Some(n as u32),
                        _ => None,
                    })
                    .collect();
                e.host
                    .task_selector(e.r.id, e.r.id, &tasks, ignore_cooldown.unwrap_or(false));
                Ok(())
            },
        );
        // the grants are applied after the script (the result is not known when the call returns)
        m.add_method(
            "GrantAlternateAdvancementAbility",
            |_, e, (aa_id, points, ignore_cost): (i32, i32, Option<bool>)| {
                e.client_only("GrantAlternateAdvancementAbility")?;
                e.host.act(crate::host::HostAction::GrantAa {
                    id: e.r.id,
                    aa_id,
                    points,
                    ignore_cost: ignore_cost.unwrap_or(false),
                });
                Ok(true)
            },
        );
        m.add_method(
            "GrantAllAAPoints",
            |_, e, (unlock_level, skip_grant_only): (Option<u8>, Option<bool>)| {
                e.client_only("GrantAllAAPoints")?;
                e.host.act(crate::host::HostAction::GrantAllAa {
                    id: e.r.id,
                    unlock_level: unlock_level.unwrap_or(0),
                    skip_grant_only: skip_grant_only.unwrap_or(false),
                });
                Ok(())
            },
        );
        // luabind objects compare by the wrapped pointer
        m.add_meta_method(MetaMethod::Eq, |_, e, other: AnyUserData| {
            Ok(other
                .borrow::<Ent>()
                .map(|o| o.r.id == e.r.id && o.r.kind == e.r.kind)
                .unwrap_or(false))
        });
    }
}

/// `luabind::module(L, "eq")` + the `Event` class, as globals.
/// (LuaParser::MapFunctions: the classes and functions a fresh state gets)
pub(crate) fn install(lua: &Lua, me: Weak<Inner>) {
    let r: mlua::Result<()> = (|| {
        let g = lua.globals();
        let host = me.upgrade().map(|i| i.host.clone());

        for c in CLASSES {
            g.set(c, lua.create_table()?)?;
        }
        if let Some(inn) = me.upgrade() {
            crate::ctor::install(lua, inn.host.clone())?;
        }
        // luabind::constructor<>(): `Client()`, `NPC()`, `Mob()` ... make a null object
        for c in ["Entity", "Mob", "Client", "NPC", "Merc", "Corpse", "Bot"] {
            let Some(inn) = me.upgrade() else { break };
            let host = inn.host.clone();
            let mt = lua.create_table()?;
            mt.set(
                "__call",
                lua.create_function(move |lua, _: Variadic<Value>| {
                    crate::api::mk(lua, &host, crate::api::null())
                })?,
            )?;
            if let Value::Table(t) = g.get::<Value>(c)? {
                t.set_metatable(Some(mt));
            }
        }
        let ev = lua.create_table()?;
        for e in Event::ALL.into_iter().filter(|e| e.lua_event() == *e) {
            ev.set(e.table_name(), e.id())?;
        }
        // the names lua_general.cpp gives three events in `Event`, besides their handler names
        ev.set("aa_gained", Event::AaGain.id())?;
        ev.set("aa_exp_gained", Event::AaExpGain.id())?;
        ev.set("read", Event::ReadItem.id())?;
        // bot events: ids of lua_general.cpp; with bots out of scope none is raised
        ev.set("bot_create", 113)?;
        ev.set("equip_item_bot", 116)?;
        ev.set("unequip_item_bot", 117)?;
        g.set("Event", ev)?;
        crate::packet_api::install(lua)?;
        // MT, Class, Faction, Slot, Zone, ... (lua_register_message_types and the other constant tables)
        for (name, values) in crate::constants::TABLES {
            let t = lua.create_table()?;
            for (k, v) in *values {
                t.set(*k, *v)?;
            }
            g.set(*name, t)?;
        }

        let eq = lua.create_table()?;
        crate::api::install_eq(lua, &eq, me.clone())?;
        let inner = move |lua_err: &str| -> mlua::Result<Rc<Inner>> {
            me.upgrade()
                .ok_or_else(|| mlua::Error::runtime(format!("{lua_err}: quest engine is gone")))
        };
        let timer_owner = |v: Option<AnyUserData>| -> Option<TimerOwner> {
            v.and_then(|u| u.borrow::<Ent>().ok().map(|e| TimerOwner::Mob(e.r)))
        };

        // Zone:SetTimer(name, ms) and the rest of the zone's timers (`zone_timers`)
        if let Value::Table(t) = g.get::<Value>("Zone")? {
            let i = inner.clone();
            t.set(
                "SetTimer",
                lua.create_function(move |_, (_this, name, ms): (Value, String, u32)| {
                    i("SetTimer")?.zone_set_timer(&name, ms);
                    Ok(())
                })?,
            )?;
            for (name, stop) in [("StopTimer", true), ("PauseTimer", false)] {
                let i = inner.clone();
                t.set(
                    name,
                    lua.create_function(move |_, (_this, timer): (Value, String)| {
                        i(name)?.zone_pause_stop(&timer, stop);
                        Ok(())
                    })?,
                )?;
            }
            let i = inner.clone();
            t.set(
                "ResumeTimer",
                lua.create_function(move |_, (_this, timer): (Value, String)| {
                    i("ResumeTimer")?.resume_timer(&timer, Some(TimerOwner::Zone));
                    Ok(())
                })?,
            )?;
            let i = inner.clone();
            t.set(
                "StopAllTimers",
                lua.create_function(move |_, _this: Value| {
                    i("StopAllTimers")?.stop_all_timers(TimerOwner::Zone);
                    Ok(())
                })?,
            )?;
            let i = inner.clone();
            t.set(
                "HasTimer",
                lua.create_function(move |_, (_this, timer): (Value, String)| {
                    Ok(i("HasTimer")?.timer_of(&timer, TimerOwner::Zone).is_some())
                })?,
            )?;
            let i = inner.clone();
            t.set(
                "IsPausedTimer",
                lua.create_function(move |_, (_this, timer): (Value, String)| {
                    Ok(i("IsPausedTimer")?.is_paused_timer(&timer, Some(TimerOwner::Zone)))
                })?,
            )?;
            for (name, remaining) in [("GetTimerRemainingTime", true), ("GetTimerDuration", false)]
            {
                let i = inner.clone();
                t.set(
                    name,
                    lua.create_function(move |_, (_this, timer): (Value, String)| {
                        Ok(i(name)?.timer_of(&timer, TimerOwner::Zone).map_or(
                            0,
                            |(left, interval)| if remaining { left } else { interval },
                        ))
                    })?,
                )?;
            }
            for (name, paused) in [("GetTimers", false), ("GetPausedTimers", true)] {
                let i = inner.clone();
                t.set(
                    name,
                    lua.create_function(move |lua, _this: Value| {
                        lua.create_sequence_from(i(name)?.timer_names(&TimerOwner::Zone, paused))
                    })?,
                )?;
            }
        }
        let i = inner.clone();
        eq.set(
            "set_timer",
            lua.create_function(
                move |_, (name, ms, mob): (String, u32, Option<AnyUserData>)| {
                    i("set_timer")?.set_timer(&name, ms, timer_owner(mob));
                    Ok(())
                },
            )?,
        )?;
        // Mob:SetTimer(name, seconds) / SetTimerMS(name, ms): a timer of that mob
        for (name, mult) in [("SetTimer", 1000.0f64), ("SetTimerMS", 1.0)] {
            let i = inner.clone();
            if let Value::Table(t) = g.get::<Value>("Mob")? {
                t.set(
                    name,
                    lua.create_function(move |_, (this, timer, n): (AnyUserData, String, f64)| {
                        i("SetTimer")?.set_timer(
                            &timer,
                            (n * mult) as u32,
                            timer_owner(Some(this)),
                        );
                        Ok(())
                    })?,
                )?;
            }
        }
        // Mob:StopTimer / PauseTimer / ResumeTimer(name), IsPausedTimer(name): the timers of that mob
        for name in ["StopTimer", "PauseTimer", "ResumeTimer", "IsPausedTimer"] {
            let i = inner.clone();
            if let Value::Table(t) = g.get::<Value>("Mob")? {
                t.set(
                    name,
                    lua.create_function(move |_, (this, timer): (AnyUserData, String)| {
                        let q = i(name)?;
                        let owner = timer_owner(Some(this));
                        Ok(match name {
                            "StopTimer" => {
                                q.stop_timer(&timer, owner);
                                false
                            }
                            "PauseTimer" => {
                                q.pause_timer(&timer, owner);
                                false
                            }
                            "ResumeTimer" => {
                                q.resume_timer(&timer, owner);
                                false
                            }
                            _ => q.is_paused_timer(&timer, owner),
                        })
                    })?,
                )?;
            }
        }
        // Mob:HasTimer(name), GetRemainingTimeMS(name), GetTimerDurationMS(name), GetTimers(),
        // GetPausedTimers(), StopAllTimers()
        if let Value::Table(t) = g.get::<Value>("Mob")? {
            let i = inner.clone();
            t.set(
                "HasTimer",
                lua.create_function(move |_, (this, timer): (AnyUserData, String)| {
                    Ok(timer_owner(Some(this)).is_some_and(|o| {
                        i("HasTimer").is_ok_and(|q| q.timer_of(&timer, o).is_some())
                    }))
                })?,
            )?;
            for (name, remaining) in [("GetRemainingTimeMS", true), ("GetTimerDurationMS", false)] {
                let i = inner.clone();
                t.set(
                    name,
                    lua.create_function(move |_, (this, timer): (AnyUserData, String)| {
                        let q = i(name)?;
                        Ok(timer_owner(Some(this))
                            .and_then(|o| q.timer_of(&timer, o))
                            .map_or(
                                0,
                                |(left, interval)| if remaining { left } else { interval },
                            ))
                    })?,
                )?;
            }
            for (name, paused) in [("GetTimers", false), ("GetPausedTimers", true)] {
                let i = inner.clone();
                t.set(
                    name,
                    lua.create_function(move |lua, this: AnyUserData| {
                        let q = i(name)?;
                        let names = timer_owner(Some(this))
                            .map(|o| q.timer_names(&o, paused))
                            .unwrap_or_default();
                        lua.create_sequence_from(names)
                    })?,
                )?;
            }
            let i = inner.clone();
            t.set(
                "StopAllTimers",
                lua.create_function(move |_, this: AnyUserData| {
                    if let Some(o) = timer_owner(Some(this)) {
                        i("StopAllTimers")?.stop_all_timers(o);
                    }
                    Ok(())
                })?,
            )?;
        }
        let i = inner.clone();
        eq.set(
            "stop_timer",
            lua.create_function(move |_, (name, mob): (String, Option<AnyUserData>)| {
                i("stop_timer")?.stop_timer(&name, timer_owner(mob));
                Ok(())
            })?,
        )?;

        let i = inner.clone();
        eq.set(
            "pause_timer",
            lua.create_function(move |_, name: String| {
                i("pause_timer")?.pause_timer(&name, None);
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "resume_timer",
            lua.create_function(move |_, name: String| {
                i("resume_timer")?.resume_timer(&name, None);
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "is_paused_timer",
            lua.create_function(move |_, name: String| {
                Ok(i("is_paused_timer")?.is_paused_timer(&name, None))
            })?,
        )?;

        let i = inner.clone();
        eq.set(
            "load_encounter",
            lua.create_function(move |_, name: String| {
                i("load_encounter")?.load_encounter(&name, None);
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "load_encounter_with_data",
            lua.create_function(move |_, (name, info): (String, String)| {
                i("load_encounter_with_data")?.load_encounter(&name, Some(&info));
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "unload_encounter",
            lua.create_function(move |_, name: String| {
                i("unload_encounter")?.unload_encounter(&name, None);
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "unload_encounter_with_data",
            lua.create_function(move |_, (name, info): (String, String)| {
                i("unload_encounter_with_data")?.unload_encounter(&name, Some(&info));
                Ok(())
            })?,
        )?;

        // register_npc_event([name,] evt, npc_id, func) / register_player_event([name,] evt, func):
        // the name-less forms use the encounter that is currently running (quest_manager.GetEncounter()).
        // register_spell_event / unregister_spell_event and register_item_event / unregister_item_event have the
        // npc forms' shape (`spell_<id>`, `item_<id>`). A handler that is not a function (nil) registers nothing
        // (lua_general.cpp:208-291, `luabind::type(func) == LUA_TFUNCTION`).
        for kind in ["npc", "spell", "item"] {
            let i = inner.clone();
            eq.set(
                format!("register_{kind}_event"),
                lua.create_function(move |_, args: Variadic<Value>| {
                    let inn = i(&format!("register_{kind}_event"))?;
                    let (name, evt, npc, func) = match &args[..] {
                        [Value::String(n), e, p, f] if numbers(&[e, p]) => {
                            (n.to_str()?.to_string(), num(e), num(p), f)
                        }
                        [e, p, f] if numbers(&[e, p]) => {
                            (inn.running_encounter(), num(e), num(p), f)
                        }
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "register_{kind}_event: no matching overload"
                            )));
                        }
                    };
                    // lua_general.cpp: only a function is registered
                    if let Value::Function(f) = func {
                        inn.register_event(&format!("{kind}_{npc}"), &name, evt, f.clone());
                    }
                    Ok(())
                })?,
            )?;
            let i = inner.clone();
            eq.set(
                format!("unregister_{kind}_event"),
                lua.create_function(move |_, args: Variadic<Value>| {
                    let inn = i(&format!("unregister_{kind}_event"))?;
                    let (name, evt, npc) = match &args[..] {
                        [Value::String(n), e, p] if numbers(&[e, p]) => {
                            (n.to_str()?.to_string(), num(e), num(p))
                        }
                        [e, p] if numbers(&[e, p]) => (inn.running_encounter(), num(e), num(p)),
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "unregister_{kind}_event: no matching overload"
                            )));
                        }
                    };
                    inn.unregister_event(&format!("{kind}_{npc}"), &name, evt);
                    Ok(())
                })?,
            )?;
        }
        let i = inner.clone();
        eq.set(
            "register_player_event",
            lua.create_function(move |_, args: Variadic<Value>| {
                let inn = i("register_player_event")?;
                let (name, evt, func) = match &args[..] {
                    [Value::String(n), e, f] if numbers(&[e]) => {
                        (n.to_str()?.to_string(), num(e), f)
                    }
                    [e, f] if numbers(&[e]) => (inn.running_encounter(), num(e), f),
                    _ => {
                        return Err(mlua::Error::runtime(
                            "register_player_event: no matching overload",
                        ));
                    }
                };
                if let Value::Function(f) = func {
                    inn.register_event("player", &name, evt, f.clone());
                }
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "unregister_player_event",
            lua.create_function(move |_, args: Variadic<Value>| {
                let inn = i("unregister_player_event")?;
                let (name, evt) = match &args[..] {
                    [Value::String(n), e] if numbers(&[e]) => (n.to_str()?.to_string(), num(e)),
                    [e] if numbers(&[e]) => (inn.running_encounter(), num(e)),
                    _ => {
                        return Err(mlua::Error::runtime(
                            "unregister_player_event: no matching overload",
                        ));
                    }
                };
                inn.unregister_event("player", &name, evt);
                Ok(())
            })?,
        )?;

        let i = inner.clone();
        eq.set(
            "task_selector",
            lua.create_function(move |_, (table, ignore_cooldown): (Table, Option<bool>)| {
                let mut tasks = Vec::new();
                for idx in 1..=40 {
                    if let Ok(tid) = table.get::<i64>(idx) {
                        tasks.push(tid as u32);
                    }
                }
                i("task_selector")?.task_selector(&tasks, ignore_cooldown.unwrap_or(false));
                Ok(())
            })?,
        )?;
        let i = inner;
        eq.set(
            "assign_task",
            lua.create_function(move |_, (task_id, enforce_level): (u32, Option<bool>)| {
                i("assign_task")?.assign_task(task_id, enforce_level.unwrap_or(false));
                Ok(())
            })?,
        )?;

        g.set("eq", eq)?;
        // lua_general.cpp functions that act on the initiator or the owner through QuestManager:
        // written over the methods those call
        lua.load(EQ_LUA).set_name("eq_general").exec()?;
        // last, so what Rust put into the class tables does not count as a script's
        match host {
            Some(h) => scripts_override_methods(lua, crate::api::mk(lua, &h, crate::api::null())?),
            None => Ok(()),
        }
    })();
    if let Err(e) = r {
        // cannot happen with a fresh state; surfaced rather than swallowed
        eprintln!("[quests] installing the Lua bindings failed: {e}");
    }
}

/// luabind's `int` takes a number only
fn numbers(v: &[&Value]) -> bool {
    v.iter()
        .all(|v| matches!(v, Value::Integer(_) | Value::Number(_)))
}

fn num(v: &Value) -> i32 {
    match v {
        Value::Integer(i) => *i as i32,
        Value::Number(n) => *n as i32,
        _ => 0,
    }
}

impl Inner {
    /// `quest_manager.GetEncounter()`.
    pub(crate) fn running_encounter(&self) -> String {
        self.st
            .borrow()
            .running
            .last()
            .map(|r| r.encounter.clone())
            .unwrap_or_default()
    }

    /// `register_event`: only for an encounter that is loaded; replaces an existing registration of the
    /// same (encounter, event) under that package.
    pub(crate) fn register_event(&self, package: &str, name: &str, event: i32, func: Function) {
        if !self.st.borrow().encounters_loaded.contains(name) {
            return;
        }
        self.unregister_event(package, name, event);
        self.st
            .borrow_mut()
            .registered
            .entry(package.to_string())
            .or_default()
            .push(RegEvent {
                event,
                encounter: name.to_string(),
                func,
            });
        self.host.handlers_changed();
    }

    pub(crate) fn unregister_event(&self, package: &str, name: &str, event: i32) {
        let mut st = self.st.borrow_mut();
        if let Some(list) = st.registered.get_mut(package)
            && let Some(pos) = list
                .iter()
                .position(|r| r.event == event && r.encounter == name)
        {
            list.remove(pos);
        }
    }
}

/// `fail_task`, `scribe_spells`, `faction_value` and `set_proximity_range` of lua_general.cpp
/// (QuestManager::failtask, scribespells, FactionValue, set_proximity_range), and the methods
/// `Client:AssignToInstance`, `Client:ApplySpell` and `Client:ApplySpellGroup`, written over the bindings
/// they call.
const EQ_LUA: &str = r#"
local function initiator()
    local c = eq.get_initiator()
    if c.valid and c:IsClient() then return c:CastToClient() end
end
function eq.fail_task(task_id)
    local c = initiator()
    if c then c:FailTask(task_id) end
end
-- eq.spawn_circle(npc_id, x, y, z, h, radius, points) / eq.spawn_grid(npc_id, x, y, z, h, spacing, count):
-- QuestManager::SpawnCircle / SpawnGrid, each NPC as eq.spawn2 makes it (loot, global loot), then put on the
-- ground (the C++'s FixZ: SendToFixZ at its own spot)
local function spawn_fixed(npc_id, x, y, z, h)
    local n = eq.spawn2(npc_id, 0, 0, x, y, z, h)
    if n.valid then n:SendToFixZ(x, y, z) end
end
function eq.spawn_circle(npc_id, x, y, z, h, radius, points)
    for i = 0, points - 1 do
        local angle = 2 * math.pi * i / points
        spawn_fixed(npc_id, x + radius * math.cos(angle), y + radius * math.sin(angle), z, h)
    end
end
function eq.spawn_grid(npc_id, x, y, z, h, spacing, count)
    if count <= 0 then return end
    local columns = math.ceil(math.sqrt(count))
    -- std::ceil(spawn_count / columns) of two uint32: an integer division
    local rows = math.floor(count / columns)
    local start_x, start_y = x - (columns - 1) * spacing / 2, y - (rows - 1) * spacing / 2
    local spawned = 0
    for row = 0, rows - 1 do
        for column = 0, columns - 1 do
            if spawned >= count then break end
            spawn_fixed(npc_id, start_x + column * spacing, start_y + row * spacing, z, h)
            spawned = spawned + 1
        end
    end
end
-- eq.flag_instance_by_group_leader(zone_id, version) / eq.flag_instance_by_raid_leader(zone_id, version):
-- QuestManager::FlagInstanceBy*Leader, Database::FlagInstanceBy*Leader: an initiator with no instance of the
-- zone joins its group's (raid's) leader's instance of it
local function flag_by_leader(c, zone_id, version, leader)
    local zone = eq.get_zone_short_name_by_id(zone_id)
    if eq.get_instance_id_by_char_id(zone, version, c:CharacterID()) ~= 0 then return end
    local id = eq.get_instance_id_by_char_id(zone, version, eq.get_char_id_by_name(leader))
    if id ~= 0 then eq.assign_to_instance_by_char_id(id, c:CharacterID()) end
end
function eq.flag_instance_by_group_leader(zone_id, version)
    local c = initiator()
    if not c then return end
    local g = c:GetGroup()
    if g.valid then flag_by_leader(c, zone_id, version, g:GetLeaderName()) end
end
function eq.flag_instance_by_raid_leader(zone_id, version)
    local c = initiator()
    if not c then return end
    local r = c:GetRaid()
    if r.valid then flag_by_leader(c, zone_id, version, r:GetLeaderName()) end
end
function eq.scribe_spells(max_level, min_level)
    local c = initiator()
    if not c then return 0 end
    return c:ScribeSpells(min_level or 1, max_level)
end
-- QuestManager::FactionValue: the initiator's faction with the owner reordered so that higher is better, 1 (scowls)
-- .. 9 (ally); 0 without both (`FACTION_VALUE` counts the other way: 1 ally .. 9 scowls)
function eq.faction_value()
    local c, o = initiator(), eq.get_owner()
    if not c or not o.valid or not o:IsNPC() then return 0 end
    local n = o:CastToNPC()
    local level = c:GetFactionLevel(c:CharacterID(), n:GetID(), c:GetRace(), c:GetClass(), c:GetDeity(),
        n:GetPrimaryFaction(), n)
    if level < 1 or level > 9 then return 0 end
    return 10 - level
end
-- Client:AssignToInstance(instance_id): Client::AssignToInstance (the character joins the instance)
function Client:AssignToInstance(instance_id)
    eq.assign_to_instance_by_char_id(instance_id, self:CharacterID())
end
-- Client:ApplySpell(spell[, duration]) / ApplySpellGroup(spell[, duration]): Client::ApplySpell
-- with ApplySpellType::Solo / Group: ApplySpellBuff on the client, or on each group member in this
-- zone (the client alone when it has no group). shortcut: level, allow_pets and allow_bots are not taken
function Client:ApplySpell(spell_id, duration)
    self:ApplySpellBuff(spell_id, duration or 0)
end
function Client:ApplySpellGroup(spell_id, duration)
    local g = self:GetGroup()
    if not g.valid then
        self:ApplySpellBuff(spell_id, duration or 0)
        return
    end
    for i = 0, g:GroupCount() - 1 do
        local m = g:GetMember(i)
        if m.valid then m:ApplySpellBuff(spell_id, duration or 0) end
    end
end
-- Client::GetApplySpellList(apply_type, allow_pets, is_raid_group_only): with "raid" and a raid the
-- clients of the raid (of the client's raid group when group_only), with "group" and a group its
-- clients, else the client; each followed by its pet when pets. Bots are not ported.
local function apply_spell_list(c, kind, pets, group_only)
    local l = {}
    local function add(m)
        l[#l + 1] = m
        if pets then
            local p = m:GetPet()
            if p.valid then l[#l + 1] = p end
        end
    end
    local r = c:GetRaid()
    if kind == "raid" and c:IsRaidGrouped() and r.valid then
        local gid = r:GetGroup(c)
        if gid >= 0 and gid < 12 then
            for i = 0, r:RaidCount() - 1 do
                local m = r:GetMember(i)
                if m.valid and m:IsClient() and (not group_only or r:GetGroup(m) == gid) then add(m) end
            end
        end
        return l
    end
    local g = c:GetGroup()
    if kind == "group" and g.valid then
        for i = 0, g:GroupCount() - 1 do
            local m = g:GetMember(i)
            if m.valid and m:IsClient() then add(m) end
        end
        return l
    end
    add(c)
    return l
end
-- Client:ApplySpellRaid(spell[, duration[, level[, allow_pets[, is_raid_group_only]]]]):
-- Client::ApplySpell with ApplySpellType::Raid. shortcut: the level is not taken (as ApplySpell)
function Client:ApplySpellRaid(spell_id, duration, level, pets, group_only)
    for _, m in ipairs(apply_spell_list(self, "raid", pets, group_only ~= false)) do
        m:ApplySpellBuff(spell_id, duration or 0)
    end
end
-- Client:SetSpellDuration / SetSpellDurationGroup / SetSpellDurationRaid(spell[, duration[, level[,
-- allow_pets[, ...]]]]): Client::SetSpellDuration, SetBuffDuration on each of the list. The six
-- argument Raid form is Group in the C++, kept.
function Client:SetSpellDuration(spell_id, duration, level, pets)
    for _, m in ipairs(apply_spell_list(self, "solo", pets, true)) do
        m:SetBuffDuration(spell_id, duration or 0)
    end
end
function Client:SetSpellDurationGroup(spell_id, duration, level, pets)
    for _, m in ipairs(apply_spell_list(self, "group", pets, true)) do
        m:SetBuffDuration(spell_id, duration or 0)
    end
end
function Client:SetSpellDurationRaid(spell_id, duration, level, pets, group_only, bots)
    local kind = bots == nil and "raid" or "group"
    for _, m in ipairs(apply_spell_list(self, kind, pets, group_only ~= false)) do
        m:SetBuffDuration(spell_id, duration or 0)
    end
end
-- Client:SendToInstance(type, zone, version, x, y, z, heading, identifier, duration): Client::SendToInstance,
-- the instance kept in the data bucket "<type>_<who>_<identifier>_<zone>" (who: the name for solo, else
-- the group / raid / guild id, else public), made when there is none, then the client is moved in.
-- shortcut: both failures of the instance creation give the second message
function Client:SendToInstance(instance_type, zone_short_name, version, x, y, z, heading, identifier, duration)
    local zone_id = eq.get_zone_id_by_name(zone_short_name)
    local t = string.lower(instance_type)
    local who = "public"
    if t:find("solo", 1, true) then
        who = self:GetCleanName()
    elseif t:find("group", 1, true) then
        local g = self:GetGroup()
        who = tostring(g.valid and g:GetID() or 0)
    elseif t:find("raid", 1, true) then
        local r = self:GetRaid()
        who = tostring(r.valid and r:GetID() or 0)
    elseif t:find("guild", 1, true) then
        who = tostring(self:GuildID())
    end
    local bucket = string.format("%s_%s_%s_%s", t, who, identifier, zone_short_name)
    local value = eq.get_data(bucket)
    local instance_id
    if value ~= "" then
        instance_id = math.floor(tonumber(value:match("^%s*-?%d+")) or 0)
    else
        instance_id = eq.create_instance(zone_short_name, version, duration)
        if instance_id == 0 then
            self:Message(0, "Server was unable to create a new instance.")
            return
        end
        eq.set_data(bucket, tostring(instance_id), tostring(duration))
    end
    self:AssignToInstance(instance_id)
    self:MovePCInstance(zone_id, instance_id, x, y, z, heading)
end
-- Client:IsNameChangeAllowed(): Client::IsNameChangeAllowed, the rule Character:AlwaysAllowNameChange or the
-- character's NameChangesAllowed bucket (GrantNameChange sets it, a rename or ClearNameChange takes it)
function Client:IsNameChangeAllowed()
    if eq.get_rule("Character:AlwaysAllowNameChange") == "true" then return true end
    return self:GetBucket("NameChangesAllowed") ~= ""
end
-- Client:IsPetNameChangeAllowed(): Client::IsPetNameChangeAllowed, the rule Pets:AlwaysAllowPetRename or
-- the character's PetNameChangesAllowed bucket (GrantPetNameChange)
function Client:IsPetNameChangeAllowed()
    if eq.get_rule("Pets:AlwaysAllowPetRename") == "true" then return true end
    return self:GetBucket("PetNameChangesAllowed") ~= ""
end
-- eq.message(color, text): QuestManager::message, a message to the initiator (a client)
function eq.message(color, text)
    local c = eq.get_initiator()
    if c.valid then c:Message(color, text) end
end
-- eq.resume(): QuestManager::resume, the owner NPC walks its grid again
function eq.resume()
    local o = eq.get_owner()
    if o.valid and o:IsNPC() then o:CastToNPC():ResumeWandering() end
end
-- eq.respawn(npc_type_id, grid): QuestManager::respawn, the owner is depopped (no spawn timer) and an NPC
-- of that type takes its place, on the grid when it is above 0
function eq.respawn(npc_type_id, grid)
    local o = eq.get_owner()
    if not o.valid or not o:IsNPC() then return end
    eq.spawn2(npc_type_id, grid or 0, 0, o:GetX(), o:GetY(), o:GetZ(), o:GetHeading())
    eq.depop()
end
-- set_proximity_range(x_range, y_range[, z_range[, enable_say]]): a box around the owner
-- shortcut: with no z_range the box has no z bound
function eq.set_proximity_range(x_range, y_range, z_range, enable_say)
    local o = eq.get_owner()
    if not o.valid or not o:IsNPC() then return end
    local x, y, z = o:GetX(), o:GetY(), o:GetZ()
    if z_range == nil then
        eq.set_proximity(x - x_range, x + x_range, y - y_range, y + y_range)
    else
        eq.set_proximity(x - x_range, x + x_range, y - y_range, y + y_range, z - z_range, z + z_range,
            enable_say == true)
    end
end
"#;
