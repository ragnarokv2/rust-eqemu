//! lua_expedition.cpp: `eq.create_expedition`, `Client:CreateExpedition`, `eq.get_expedition*`,
//! `Client:GetExpedition` and the `Expedition` object. The database work (a new expedition is
//! validated and written at once, the script uses the object on the next line) is the host's
//! (`QuestHost::expedition_call`); what changes the zone is queued as `HostAction::DzOp`.

use std::rc::{Rc, Weak};

use mlua::{Lua, UserData, UserDataMethods, Value, Variadic};

use crate::Inner;
use crate::bindings::Ent;
use crate::host::{DzLocArg, DzOpKind, EntKind, ExpCall, HostAction, QuestHost};

/// Lua's `Expedition`
pub(crate) struct Expedition {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

fn string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.to_str().map(|s| s.to_string()).unwrap_or_default(),
        Some(v) => num(v).to_string(),
        None => String::new(),
    }
}

/// null object (nil) or the expedition object
fn object(lua: &Lua, host: &Rc<dyn QuestHost>, id: u32) -> mlua::Result<Value> {
    // a missing expedition is an object with `valid` false (a null Lua_Expedition), not nil
    Ok(Value::UserData(lua.create_userdata(Expedition {
        host: host.clone(),
        id,
    })?))
}

impl Expedition {
    fn info(&self) -> crate::host::DzInfo {
        self.host
            .expedition_call(ExpCall::Info(self.id))
            .info
            .unwrap_or_default()
    }
    fn op(&self, op: DzOpKind) {
        self.host.act(HostAction::DzOp { dz_id: self.id, op });
    }
}

impl UserData for Expedition {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, e| Ok(e.id != 0));
        f.add_field_method_get("null", |_, e| Ok(e.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("GetID", |_, e, _: ()| Ok(e.id));
        m.add_method("GetDynamicZoneID", |_, e, _: ()| Ok(e.id));
        m.add_method("GetName", |_, e, _: ()| Ok(e.info().name));
        m.add_method("GetLeaderName", |_, e, _: ()| Ok(e.info().leader));
        m.add_method("GetZoneID", |_, e, _: ()| Ok(e.info().zone_id));
        m.add_method("GetInstanceID", |_, e, _: ()| Ok(e.info().instance_id));
        m.add_method("GetZoneVersion", |_, e, _: ()| Ok(e.info().version));
        m.add_method("GetMemberCount", |_, e, _: ()| {
            Ok(e.info().members.len() as u32)
        });
        m.add_method("GetMinPlayers", |_, e, _: ()| Ok(e.info().min_players));
        m.add_method("GetMaxPlayers", |_, e, _: ()| Ok(e.info().max_players));
        m.add_method("GetSecondsRemaining", |_, e, _: ()| {
            Ok(e.info().seconds_remaining)
        });
        m.add_method("IsLocked", |_, e, _: ()| Ok(e.info().locked));
        // Get/SetLootEventByNPCTypeID / BySpawnID: DynamicZone::Get/SetLootEvent (DzLootEvent::Type
        // NpcType 0, Entity 1); only the dynamic zone of this zone keeps them
        for (name, kind) in [
            ("GetLootEventByNPCTypeID", 0u8),
            ("GetLootEventBySpawnID", 1),
        ] {
            m.add_method(name, move |_, e, id: u32| {
                let a = [f64::from(id), f64::from(e.id) * 2.0 + f64::from(kind)];
                Ok(e.host
                    .mob_get_str(0, "Dz:GetLootEvent", a)
                    .unwrap_or_default())
            });
        }
        for (name, kind) in [
            ("SetLootEventByNPCTypeID", 0u8),
            ("SetLootEventBySpawnID", 1),
        ] {
            m.add_method(name, move |_, e, (id, event): (u32, String)| {
                e.op(DzOpKind::SetLootEvent { id, kind, event });
                Ok(())
            });
        }
        m.add_method("HasMember", |_, e, name: String| {
            Ok(e.info()
                .members
                .iter()
                .any(|(m, _)| m.eq_ignore_ascii_case(&name)))
        });
        m.add_method("GetMembers", |lua, e, _: ()| {
            let t = lua.create_table()?;
            // Lua_Expedition::GetMembers: name -> character id
            for (name, id) in e.info().members {
                t.set(name, id)?;
            }
            Ok(t)
        });
        m.add_method("GetZoneName", |_, e, ()| {
            Ok(e.host
                .zone_short_name_by_id(e.info().zone_id)
                .unwrap_or_default())
        });
        m.add_method("GetUUID", |_, e, ()| Ok(e.info().uuid));
        // GetLockouts: event name -> seconds left
        m.add_method("GetLockouts", |lua, e, ()| {
            let t = lua.create_table()?;
            for (event, secs) in e.info().lockout_secs {
                t.set(event, secs)?;
            }
            Ok(t)
        });
        m.add_method("RemoveLockout", |_, e, event: String| {
            e.op(DzOpKind::RemoveLockout(event));
            Ok(())
        });
        m.add_method(
            "UpdateLockoutDuration",
            |_, e, (event, seconds, members_only): (String, u32, Option<bool>)| {
                e.op(DzOpKind::UpdateLockoutDuration {
                    event,
                    seconds,
                    members_only: members_only.unwrap_or(false),
                });
                Ok(())
            },
        );
        m.add_method(
            "AddLockoutDuration",
            |_, e, (event, seconds, members_only): (String, i32, Option<bool>)| {
                e.op(DzOpKind::AddLockoutDuration {
                    event,
                    seconds,
                    members_only: members_only.unwrap_or(false),
                });
                Ok(())
            },
        );
        m.add_method("SetSwitchID", |_, e, id: i32| {
            e.op(DzOpKind::SetSwitchId(id));
            Ok(())
        });
        // RemoveCompass: SetCompass(0, 0, 0, 0)
        m.add_method("RemoveCompass", |_, e, ()| {
            e.op(DzOpKind::SetCompass {
                zone: "0".into(),
                x: 0.0,
                y: 0.0,
                z: 0.0,
            });
            Ok(())
        });
        m.add_method("HasLockout", |_, e, event: String| {
            Ok(e.info().lockouts.contains(&event))
        });
        m.add_method("HasReplayLockout", |_, e, _: ()| {
            Ok(e.info().lockouts.iter().any(|l| l == "Replay Timer"))
        });
        m.add_method("AddLockout", |_, e, (event, seconds): (String, u32)| {
            e.op(DzOpKind::AddLockout { event, seconds });
            Ok(())
        });
        m.add_method("AddReplayLockout", |_, e, seconds: u32| {
            e.op(DzOpKind::AddLockout {
                event: "Replay Timer".into(),
                seconds,
            });
            Ok(())
        });
        m.add_method(
            "AddReplayLockoutDuration",
            |_, e, (seconds, members_only): (i32, Option<bool>)| {
                e.op(DzOpKind::AddLockoutDuration {
                    event: "Replay Timer".into(),
                    seconds,
                    members_only: members_only.unwrap_or(false),
                });
                Ok(())
            },
        );
        m.add_method("SetLocked", |_, e, v: Variadic<Value>| {
            let locked = !matches!(v.first(), Some(Value::Boolean(false)) | Some(Value::Nil));
            // (lock, ExpeditionLockMessage = None, colour = Chat::Yellow)
            let msg = v.get(1).map_or(0.0, num) as u8;
            let color = v.get(2).map_or(15.0, num) as u32;
            e.op(DzOpKind::SetLocked(locked, msg, color));
            Ok(())
        });
        m.add_method("SetReplayLockoutOnMemberJoin", |_, e, on: bool| {
            e.op(DzOpKind::SetReplayOnJoin(on));
            Ok(())
        });
        m.add_method("SetCompass", |_, e, a: Variadic<Value>| {
            // (zone, x, y, z) with a zone id or short name
            e.op(DzOpKind::SetCompass {
                zone: string(a.first()),
                x: a.get(1).map_or(0.0, num) as f32,
                y: a.get(2).map_or(0.0, num) as f32,
                z: a.get(3).map_or(0.0, num) as f32,
            });
            Ok(())
        });
        m.add_method("SetSafeReturn", |_, e, a: Variadic<Value>| {
            e.op(DzOpKind::SetSafeReturn {
                zone: string(a.first()),
                x: a.get(1).map_or(0.0, num) as f32,
                y: a.get(2).map_or(0.0, num) as f32,
                z: a.get(3).map_or(0.0, num) as f32,
                heading: a.get(4).map_or(0.0, num) as f32,
            });
            Ok(())
        });
        m.add_method("SetZoneInLocation", |_, e, a: Variadic<Value>| {
            e.op(DzOpKind::SetZoneIn {
                x: a.first().map_or(0.0, num) as f32,
                y: a.get(1).map_or(0.0, num) as f32,
                z: a.get(2).map_or(0.0, num) as f32,
                heading: a.get(3).map_or(0.0, num) as f32,
            });
            Ok(())
        });
        m.add_method("RemoveAllMembers", |_, e, _: ()| {
            e.op(DzOpKind::RemoveAllMembers);
            Ok(())
        });
        m.add_method("SetSecondsRemaining", |_, e, seconds: u32| {
            e.op(DzOpKind::SetDuration(seconds));
            Ok(())
        });
    }
}

/// The initiator's entity: the client a script call is about
fn initiator(inn: &Inner) -> Option<crate::host::EntRef> {
    inn.st.borrow().running.last().and_then(|r| r.initiator)
}

/// A `compass` / `safereturn` / `zonein` table of the expedition table: zone (name or id) and x, y, z, h, a missing
/// key is 0 (GetDynamicZoneLocationFromHash)
fn loc(t: &mlua::Table, name: &str) -> Option<DzLocArg> {
    let Ok(Value::Table(l)) = t.get::<Value>(name) else {
        return None;
    };
    let n = |k: &str| l.get::<Value>(k).map_or(0.0, |v| num(&v)) as f32;
    Some(DzLocArg {
        zone: l
            .get::<Value>("zone")
            .map_or_else(|_| String::new(), |v| string(Some(&v))),
        x: n("x"),
        y: n("y"),
        z: n("z"),
        h: n("h"),
    })
}

/// `Client:CreateExpedition(table)` / `eq.create_expedition(table)` (Perl_Client_CreateExpedition(Client*, reference)):
/// `{expedition = {name, min_players, max_players}, instance = {zone, version, duration}, compass, safereturn,
/// zonein, switchid}`. The compass, safe return, zone-in and switch id are set once the expedition exists.
fn create_from_table(
    lua: &Lua,
    host: &Rc<dyn QuestHost>,
    client: u32,
    t: &mlua::Table,
) -> mlua::Result<Value> {
    let (Ok(Value::Table(exp)), Ok(Value::Table(inst))) =
        (t.get::<Value>("expedition"), t.get::<Value>("instance"))
    else {
        return object(lua, host, 0);
    };
    let get = |t: &mlua::Table, k: &str| t.get::<Value>(k).ok();
    let n = |t: &mlua::Table, k: &str| get(t, k).as_ref().map_or(0.0, num);
    let info = host.mob(client);
    let id = host
        .expedition_call(ExpCall::Create {
            requester: client,
            character_id: info.as_ref().map_or(0, |m| m.character_id),
            character_name: info.as_ref().map_or_else(String::new, |m| m.name.clone()),
            gm: info.as_ref().is_some_and(|m| m.gm),
            zone: string(get(&inst, "zone").as_ref()),
            version: n(&inst, "version") as i32,
            duration: n(&inst, "duration") as u32,
            name: string(get(&exp, "name").as_ref()),
            min_players: n(&exp, "min_players") as u32,
            max_players: n(&exp, "max_players") as u32,
            disable_messages: matches!(get(&exp, "disable_messages"), Some(Value::Boolean(true))),
        })
        .id;
    if id != 0 {
        let mut ops = vec![];
        if let Some(l) = loc(t, "compass") {
            ops.push(DzOpKind::SetCompass {
                zone: l.zone,
                x: l.x,
                y: l.y,
                z: l.z,
            });
        }
        if let Some(l) = loc(t, "safereturn") {
            ops.push(DzOpKind::SetSafeReturn {
                zone: l.zone,
                x: l.x,
                y: l.y,
                z: l.z,
                heading: l.h,
            });
        }
        if let Some(l) = loc(t, "zonein") {
            ops.push(DzOpKind::SetZoneIn {
                x: l.x,
                y: l.y,
                z: l.z,
                heading: l.h,
            });
        }
        if matches!(
            get(t, "switchid"),
            Some(Value::Integer(_) | Value::Number(_))
        ) {
            ops.push(DzOpKind::SetSwitchId(n(t, "switchid") as i32));
        }
        for op in ops {
            host.act(HostAction::DzOp { dz_id: id, op });
        }
    }
    object(lua, host, id)
}

fn create(lua: &Lua, host: &Rc<dyn QuestHost>, client: u32, a: &[Value]) -> mlua::Result<Value> {
    if let Some(Value::Table(t)) = a.first() {
        return create_from_table(lua, host, client, t);
    }
    // (zone name or id, version, duration, expedition name, min players, max players)
    let info = host.mob(client);
    let id = host
        .expedition_call(ExpCall::Create {
            requester: client,
            character_id: info.as_ref().map_or(0, |m| m.character_id),
            character_name: info.as_ref().map_or_else(String::new, |m| m.name.clone()),
            gm: info.as_ref().is_some_and(|m| m.gm),
            zone: string(a.first()),
            version: a.get(1).map_or(0.0, num) as i32,
            duration: a.get(2).map_or(0.0, num) as u32,
            name: string(a.get(3)),
            min_players: a.get(4).map_or(0.0, num) as u32,
            max_players: a.get(5).map_or(0.0, num) as u32,
            disable_messages: matches!(a.get(6), Some(Value::Boolean(true))),
        })
        .id;
    object(lua, host, id)
}

/// `Client:CreateExpedition`, `Client:GetExpedition`, `Client:MovePCDynamicZone`
pub(crate) fn add_client_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    m.add_method("CreateExpedition", |lua, e, a: Variadic<Value>| {
        if e.r.kind != EntKind::Client {
            return Ok(Value::Nil);
        }
        create(lua, &e.host, e.r.id, &a)
    });
    // CreateExpeditionFromTemplate(template_id): Client::CreateExpeditionFromTemplate, a null expedition
    // for an unknown template or a refused request
    m.add_method(
        "CreateExpeditionFromTemplate",
        |lua, e, template_id: u32| {
            if e.r.kind != EntKind::Client {
                return Ok(Value::Nil);
            }
            let info = e.host.mob(e.r.id);
            let id = e
                .host
                .expedition_call(ExpCall::CreateFromTemplate {
                    requester: e.r.id,
                    character_id: info.as_ref().map_or(0, |m| m.character_id),
                    character_name: info.as_ref().map_or_else(String::new, |m| m.name.clone()),
                    gm: info.as_ref().is_some_and(|m| m.gm),
                    template_id,
                })
                .id;
            object(lua, &e.host, id)
        },
    );
    m.add_method("GetExpedition", |lua, e, _: ()| {
        let cid = e.host.mob(e.r.id).map_or(0, |m| m.character_id);
        let id = e.host.expedition_call(ExpCall::ByCharacter(cid)).id;
        object(lua, &e.host, id)
    });
    // (task_id, {instance = {zone, version}, compass, safereturn, zonein, switchid}): a missing or bad
    // instance table does nothing, as the cast exception of the C++ does
    m.add_method(
        "CreateTaskDynamicZone",
        |_, e, (task_id, t): (i32, Value)| {
            let Value::Table(t) = t else {
                return Ok(());
            };
            let Ok(Value::Table(inst)) = t.get::<Value>("instance") else {
                return Ok(());
            };
            let (Ok(zone), Ok(version)) = (inst.get::<Value>("zone"), inst.get::<Value>("version"))
            else {
                return Ok(());
            };
            if !matches!(version, Value::Integer(_) | Value::Number(_)) {
                return Ok(());
            }
            let loc = |name: &str| match t.get::<Value>(name) {
                Ok(Value::Table(l)) => {
                    let n = |k: &str| l.get::<Value>(k).map_or(0.0, |v| num(&v)) as f32;
                    Some(DzLocArg {
                        zone: l
                            .get::<Value>("zone")
                            .map_or_else(|_| String::new(), |v| string(Some(&v))),
                        x: n("x"),
                        y: n("y"),
                        z: n("z"),
                        h: n("h"),
                    })
                }
                _ => None,
            };
            let switch_id = match t.get::<Value>("switchid") {
                Ok(v @ (Value::Integer(_) | Value::Number(_))) => Some(num(&v) as i32),
                _ => None,
            };
            e.host.act(HostAction::CreateTaskDynamicZone {
                client: e.r.id,
                task_id,
                zone: string(Some(&zone)),
                version: num(&version) as u32,
                compass: loc("compass"),
                safe_return: loc("safereturn"),
                zone_in: loc("zonein"),
                switch_id,
            });
            Ok(())
        },
    );
    m.add_method("MovePCDynamicZone", |_, e, a: Variadic<Value>| {
        // (zone name or id [, zone_version, message_if_invalid])
        e.host.act(HostAction::MovePcDynamicZone {
            client: e.r.id,
            zone: string(a.first()),
            version: a.get(1).map_or(-1, |v| num(v) as i32),
            msg_if_invalid: matches!(a.get(2), Some(Value::Boolean(true))),
        });
        Ok(())
    });
}

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let inner = move || -> mlua::Result<Rc<Inner>> {
        me.upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    let i = inner.clone();
    eq.set(
        "create_expedition",
        lua.create_function(move |lua, a: Variadic<Value>| {
            let inn = i()?;
            let Some(init) = initiator(&inn).filter(|r| r.kind == EntKind::Client) else {
                return Ok(Value::Nil);
            };
            create(lua, &inn.host, init.id, &a)
        })?,
    )?;
    let i = inner.clone();
    eq.set(
        "get_expedition",
        lua.create_function(move |lua, _: ()| {
            let inn = i()?;
            let (zone, instance, _) = inn.host.zone_ids();
            let id = inn
                .host
                .expedition_call(ExpCall::ByZoneInstance { zone, instance })
                .id;
            object(lua, &inn.host, id)
        })?,
    )?;
    let i = inner.clone();
    eq.set(
        "get_expedition_by_char_id",
        lua.create_function(move |lua, cid: u32| {
            let inn = i()?;
            let id = inn.host.expedition_call(ExpCall::ByCharacter(cid)).id;
            object(lua, &inn.host, id)
        })?,
    )?;
    let i = inner.clone();
    eq.set(
        "get_expedition_by_dz_id",
        lua.create_function(move |lua, dz: u32| {
            let inn = i()?;
            let id = inn.host.expedition_call(ExpCall::Exists(dz)).id;
            object(lua, &inn.host, id)
        })?,
    )?;
    let i = inner.clone();
    eq.set(
        "get_expedition_by_zone_instance",
        lua.create_function(move |lua, (zone, instance): (u32, u32)| {
            let inn = i()?;
            let id = inn
                .host
                .expedition_call(ExpCall::ByZoneInstance { zone, instance })
                .id;
            object(lua, &inn.host, id)
        })?,
    )?;
    Ok(())
}
