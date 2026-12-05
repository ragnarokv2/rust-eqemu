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
pub(crate) const CLASSES: [&str; 19] = [
    "Entity",
    "Mob",
    "Client",
    "NPC",
    "Corpse",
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
    fn live(&self) -> bool {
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

impl UserData for Ent {
    // Lua_Ptr's `null` / `valid` properties
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, e| Ok(e.live()));
        f.add_field_method_get("null", |_, e| Ok(!e.live()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(MetaMethod::Index, |lua, e, key: Value| {
            let chain: &[&str] = match e.r.kind {
                EntKind::Client => &["Client", "Mob", "Entity"],
                EntKind::Npc => &["NPC", "Mob", "Entity"],
                EntKind::Corpse => &["Corpse", "Mob", "Entity"],
                EntKind::Null => &["Mob", "Entity"],
            };
            class_lookup(lua, chain, key)
        });
        // Lua_Safe_Call_*: a null object returns the type's default (host is not asked).
        m.add_method("GetName", |_, e, ()| {
            Ok(if e.live() {
                e.host.mob_name(e.r.id)
            } else {
                String::new()
            })
        });
        m.add_method("GetID", |_, e, ()| Ok(if e.live() { e.r.id } else { 0 }));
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
            Ok(if e.r.kind == EntKind::Npc {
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
        m.add_method("AddEXP", |_, e, exp: u32| {
            e.client_only("AddEXP")?;
            e.host.client_add_exp(e.r.id, exp);
            Ok(())
        });
        // ReturnItem(item_id[, charges[, aug1 ..]]) is Client::SummonItem upstream too
        for name in ["SummonItem", "ReturnItem"] {
            m.add_method(name, move |lua, e, args: Variadic<i64>| {
                e.client_only(name)?;
                // SummonItem(item_id[, charges[, aug1 .. aug5]]); charges is an int16 upstream (default -1)
                let arg = |i: usize| args.get(i).copied();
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
pub(crate) fn install(lua: &Lua, me: Weak<Inner>) {
    let r: mlua::Result<()> = (|| {
        let g = lua.globals();

        for c in CLASSES {
            g.set(c, lua.create_table()?)?;
        }
        // luabind::constructor<>(): `Client()`, `NPC()`, `Mob()` ... make a null object
        for c in ["Entity", "Mob", "Client", "NPC", "Corpse"] {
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
        // register_spell_event / unregister_spell_event have the npc forms' shape (`spell_<id>`)
        for kind in ["npc", "spell"] {
            let i = inner.clone();
            eq.set(
                format!("register_{kind}_event"),
                lua.create_function(move |_, args: Variadic<Value>| {
                    let inn = i(&format!("register_{kind}_event"))?;
                    let (name, evt, npc, func) = match &args[..] {
                        [Value::String(n), e, p, Value::Function(f)] => {
                            (n.to_str()?.to_string(), num(e), num(p), f.clone())
                        }
                        [e, p, Value::Function(f)] => {
                            (inn.running_encounter(), num(e), num(p), f.clone())
                        }
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "register_{kind}_event: no matching overload"
                            )));
                        }
                    };
                    inn.register_event(&format!("{kind}_{npc}"), &name, evt, func);
                    Ok(())
                })?,
            )?;
            let i = inner.clone();
            eq.set(
                format!("unregister_{kind}_event"),
                lua.create_function(move |_, args: Variadic<Value>| {
                    let inn = i(&format!("unregister_{kind}_event"))?;
                    let (name, evt, npc) = match &args[..] {
                        [Value::String(n), e, p] => (n.to_str()?.to_string(), num(e), num(p)),
                        [e, p] => (inn.running_encounter(), num(e), num(p)),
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
                    [Value::String(n), e, Value::Function(f)] => {
                        (n.to_str()?.to_string(), num(e), f.clone())
                    }
                    [e, Value::Function(f)] => (inn.running_encounter(), num(e), f.clone()),
                    _ => {
                        return Err(mlua::Error::runtime(
                            "register_player_event: no matching overload",
                        ));
                    }
                };
                inn.register_event("player", &name, evt, func);
                Ok(())
            })?,
        )?;
        let i = inner.clone();
        eq.set(
            "unregister_player_event",
            lua.create_function(move |_, args: Variadic<Value>| {
                let inn = i("unregister_player_event")?;
                let (name, evt) = match &args[..] {
                    [Value::String(n), e] => (n.to_str()?.to_string(), num(e)),
                    [e] => (inn.running_encounter(), num(e)),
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
        lua.load(EQ_LUA).set_name("eq_general").exec()
    })();
    if let Err(e) = r {
        // cannot happen with a fresh state; surfaced rather than swallowed
        eprintln!("[quests] installing the Lua bindings failed: {e}");
    }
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
function eq.scribe_spells(max_level, min_level)
    local c = initiator()
    if c then c:ScribeSpells(min_level or 1, max_level) end
end
-- the initiator's faction with the owner as 1 (ally) .. 9 (scowls), 0 without both
function eq.faction_value()
    local c, o = initiator(), eq.get_owner()
    if not c or not o.valid or not o:IsNPC() then return 0 end
    local n = o:CastToNPC()
    return c:GetFactionLevel(c:CharacterID(), n:GetID(), c:GetRace(), c:GetClass(), c:GetDeity(),
        n:GetPrimaryFaction(), n)
end
-- Client:AssignToInstance(instance_id): Client::AssignToInstance (the character joins the instance)
function Client:AssignToInstance(instance_id)
    eq.assign_to_instance_by_char_id(instance_id, self:CharacterID())
end
-- Client::GetApplySpellList: the client (and its pet), or the clients of its group, or of its raid (the raid
-- group only with `raid_group_only`) that are in this zone, each with the pet when `allow_pets`.
-- shortcut: bots are not taken (allow_bots has no list here), the buff level is not passed on
local function apply_list(c, kind, allow_pets, raid_group_only)
    local l = {}
    local function add(m)
        l[#l + 1] = m
        if allow_pets then
            local p = m:GetPet()
            if p.valid then l[#l + 1] = p end
        end
    end
    if kind == "raid" and c:IsRaidGrouped() then
        local r = c:GetRaid()
        local gid = r.valid and r:GetGroup(c) or -1
        if gid >= 0 and gid < 12 then
            for i = 0, r:RaidCount() - 1 do
                local m = r:GetMember(i)
                if m.valid and m:IsClient() and (not raid_group_only or r:GetGroup(m:CastToClient()) == gid) then
                    add(m)
                end
            end
        end
    elseif kind == "group" and c:IsGrouped() then
        local g = c:GetGroup()
        if g.valid then
            for i = 0, g:GroupCount() - 1 do
                local m = g:GetMember(i)
                if m.valid and m:IsClient() then add(m) end
            end
        end
    else
        add(c)
    end
    return l
end
-- Client:ApplySpell / ApplySpellGroup / ApplySpellRaid(spell[, duration[, level[, allow_pets[, raid_group_only[, allow_bots]]]]])
-- and SetSpellDuration / SetSpellDurationGroup / SetSpellDurationRaid(spell[, duration[, level[, allow_pets[, ...]]]]):
-- ApplySpellBuff / SetBuffDuration on each mob of the list. As Lua_Client the solo forms take allow_pets and
-- allow_bots only, the group form allow_pets only, the raid form allow_pets and raid_group_only.
for _, kind in ipairs({ "solo", "group", "raid" }) do
    local suffix = kind == "solo" and "" or (kind == "group" and "Group" or "Raid")
    Client["ApplySpell" .. suffix] = function(self, spell_id, duration, level, allow_pets, raid_group_only)
        if kind == "solo" then raid_group_only = false end
        for _, m in ipairs(apply_list(self, kind, allow_pets, kind == "raid" and (raid_group_only ~= false))) do
            m:ApplySpellBuff(spell_id, duration or 0)
        end
    end
    Client["SetSpellDuration" .. suffix] = function(self, spell_id, duration, level, allow_pets, raid_group_only)
        for _, m in ipairs(apply_list(self, kind, allow_pets, kind == "raid" and (raid_group_only ~= false))) do
            m:SetBuffDuration(spell_id, duration or 0)
        end
    end
end
-- Client:GetRaidOrGroupOrSelf([clients_only]): the raid members in this zone, or the group's members (the
-- clients only when asked), or the client alone
function Client:GetRaidOrGroupOrSelf(clients_only)
    local v = {}
    if self:IsRaidGrouped() then
        local r = self:GetRaid()
        if r.valid then
            for i = 0, r:RaidCount() - 1 do
                local m = r:GetMember(i)
                if m.valid then v[#v + 1] = m end
            end
        end
    elseif self:IsGrouped() then
        local g = self:GetGroup()
        if g.valid then
            for i = 0, g:GroupCount() - 1 do
                local m = g:GetMember(i)
                if m.valid and (m:IsClient() or not clients_only) then v[#v + 1] = m end
            end
        end
    else
        v[1] = self
    end
    return v
end
-- Client:GetAugmentIDsBySlotID(slot): the Inventory call on the client's own inventory
function Client:GetAugmentIDsBySlotID(slot)
    return self:GetInventory():GetAugmentIDsBySlotID(slot)
end
-- Client:SendToInstance(instance_type, zone_short_name, instance_version, x, y, z, heading, instance_identifier,
-- duration): Client::SendToInstance. The instance of "<type>_<owner>_<identifier>_<zone>" is kept in a data bucket
-- (created for the duration when there is none), the client is assigned to it and moved there.
-- shortcut: a failure to create the instance gives the one message (the C++ has a second one for no free id)
function Client:SendToInstance(instance_type, zone_short_name, instance_version, x, y, z, heading, instance_identifier, duration)
    local zone_id = eq.get_zone_id_by_name(zone_short_name)
    local t = string.lower(instance_type)
    local owner = "public"
    if t:find("solo", 1, true) then
        owner = self:GetCleanName()
    elseif t:find("group", 1, true) then
        local g = self:GetGroup()
        owner = tostring(g.valid and g:GetID() or 0)
    elseif t:find("raid", 1, true) then
        local r = self:GetRaid()
        owner = tostring(r.valid and r:GetID() or 0)
    elseif t:find("guild", 1, true) then
        owner = tostring(self:GuildID() > 0 and self:GuildID() or 0)
    end
    local key = t .. "_" .. owner .. "_" .. instance_identifier .. "_" .. zone_short_name
    local current = eq.get_data(key)
    local instance_id
    if #current > 0 then
        instance_id = tonumber(current) or 0
    else
        instance_id = eq.create_instance(zone_short_name, instance_version, duration)
        if instance_id == 0 then
            self:Message(0, "Server was unable to create a new instance.")
            return
        end
        eq.set_data(key, tostring(instance_id), tostring(duration))
    end
    self:AssignToInstance(instance_id)
    self:MovePCInstance(zone_id, instance_id, x, y, z, heading)
end
-- Client:ReloadDataBuckets(): Client::LoadDataBucketsCache. Every bucket call reads the table, there is no
-- cache to load (see data_bucket.rs)
function Client:ReloadDataBuckets()
    return true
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
