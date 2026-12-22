//! Data the scripts keep: data buckets (`GetBucket` / `SetBucket` / `DeleteBucket` and the account
//! variants of Lua_Client, `eq.get_data` / `set_data` / `delete_data`, Lua_Zone's buckets), quest
//! globals (`Mob:GetGlobal` / `SetGlobal` / `DelGlobal` / `TarGlobal`), entity variables of a mob and
//! the `Zone` object (`eq.get_zone()`) with its variables.
//!
//! The tables are the zone's: the host answers every call at once (`QuestHost::data_call`). Entity
//! and zone variables live here, for the life of the mob and of the zone, as upstream's do.

use crate::Inner;
use crate::api::{CORPSE_VAR, dying_corpse_name};
use crate::bindings::Ent;
use crate::host::{BucketScope, DataCall, DoorInfo, DoorOp, EntKind, HostAction, QuestHost};
use mlua::{Lua, UserData, UserDataMethods, Value};
use std::rc::{Rc, Weak};

/// `Lua_Zone`
pub(crate) struct Zone {
    host: Rc<dyn QuestHost>,
}

impl Zone {
    pub(crate) fn host(&self) -> Rc<dyn QuestHost> {
        self.host.clone()
    }
}

impl Zone {
    pub(crate) fn new(host: Rc<dyn QuestHost>) -> Self {
        Self { host }
    }

    fn scope(&self) -> BucketScope {
        let (zone_id, instance_id, _) = self.host.zone_ids();
        BucketScope {
            zone_id,
            instance_id,
            ..Default::default()
        }
    }
}

pub(crate) fn get(host: &Rc<dyn QuestHost>, scope: BucketScope, key: String) -> String {
    host.data_call(DataCall::BucketGet { scope, key })
        .unwrap_or_default()
}

/// `GetBucketExpires` (`remaining` false) and `GetBucketRemaining`
fn expiry(host: &Rc<dyn QuestHost>, scope: BucketScope, key: String, remaining: bool) -> String {
    let call = if remaining {
        DataCall::BucketRemaining { scope, key }
    } else {
        DataCall::BucketExpires { scope, key }
    };
    host.data_call(call).unwrap_or_else(|| {
        if remaining {
            "0".to_string()
        } else {
            String::new()
        }
    })
}

pub(crate) fn set(
    host: &Rc<dyn QuestHost>,
    scope: BucketScope,
    key: String,
    value: String,
    expires: String,
) {
    host.data_call(DataCall::BucketSet {
        scope,
        key,
        value,
        expires,
    });
}

fn delete(host: &Rc<dyn QuestHost>, scope: BucketScope, key: String) -> bool {
    host.data_call(DataCall::BucketDelete { scope, key })
        .as_deref()
        == Some("1")
}

/// The bucket value a script passes: a string or a number
/// The stored name of an entity variable (see `CORPSE_VAR`)
fn var_key(e: &Ent, name: String) -> String {
    match dying_corpse_name(e) {
        Some(_) => format!("{CORPSE_VAR}{name}"),
        None => name,
    }
}

/// The stored names of the variables this side of the id has
fn var_names(e: &Ent) -> Vec<String> {
    let corpse = dying_corpse_name(e).is_some();
    let mut names = e.host.entity_var_names(e.r.id);
    names.retain(|n| n.starts_with(CORPSE_VAR) == corpse);
    names
}

fn text(v: Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Boolean(b) => b.to_string(),
        _ => String::new(),
    }
}

impl UserData for Zone {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Zone"], key)
        });
        crate::exp_mod_api::add_zone_methods(m);
        // IsSpecialBindLocation(x, y, z, heading): the boxes of the zones that allow a bind outside a city
        m.add_method(
            "IsSpecialBindLocation",
            |_, z, (x, y, _z, _h): (f64, f64, Option<f64>, Option<f64>)| {
                Ok(z.host.mob_get(0, "IsSpecialBindLocation", [x, y]) == Some(1.0))
            },
        );
        // Signal(id) queues a zone signal; Set/GetInstanceTimeRemaining; the spawn timer calls
        for (name, key) in [
            ("Signal", "signal"),
            ("SetInstanceTimeRemaining", "instance_time_remaining"),
        ] {
            m.add_method(name, move |_, z, v: i64| {
                z.host.act(HostAction::ZoneSet { key, value: v });
                Ok(())
            });
        }
        for (name, key) in [
            ("ClearSpawnTimers", "clear_spawn_timers"),
            ("DisableRespawnTimers", "disable_respawn_timers"),
        ] {
            m.add_method(name, move |_, z, ()| {
                z.host.act(HostAction::ZoneSet { key, value: 0 });
                Ok(())
            });
        }
        crate::eq_lookup_api::add_zone_methods(m);
        // Zone::Depop(start_spawn_timer) / Repop(is_forced) / SetIsHotzone / SetInstanceTimer
        m.add_method("Depop", |_, z, start: Option<bool>| {
            z.host.act(HostAction::DepopZone {
                start_timer: start.unwrap_or(false),
            });
            Ok(())
        });
        m.add_method("Repop", |_, z, forced: Option<bool>| {
            z.host.act(HostAction::RepopZone {
                forced: forced.unwrap_or(false),
            });
            Ok(())
        });
        // Zone::ShowZoneGlobalLoot(client): the zone's global loot table to that client
        m.add_method("ShowZoneGlobalLoot", |_, z, c: mlua::AnyUserData| {
            let c = c.borrow::<Ent>()?;
            if c.r.kind == EntKind::Client {
                z.host.act(HostAction::MobOp {
                    id: c.r.id,
                    op: crate::host::MobOp::ShowZoneGlobalLoot,
                });
            }
            Ok(())
        });
        // Zone::Despawn(spawn2_id): Spawn2::ForceDespawn on that spawn point
        m.add_method("Despawn", |_, z, spawn2_id: u32| {
            z.host.act(HostAction::SpawnOp {
                spawn2_id,
                op: crate::host::SpawnOp::ForceDespawn,
            });
            Ok(())
        });
        m.add_method("SetIsHotzone", |_, z, on: bool| {
            z.host.act(HostAction::ZoneSet {
                key: "hotzone",
                value: i64::from(on),
            });
            Ok(())
        });
        m.add_method("SetInstanceTimer", |_, z, seconds: u32| {
            z.host.act(HostAction::ZoneSet {
                key: "instance_timer",
                value: i64::from(seconds),
            });
            Ok(())
        });
        m.add_method("GetVariable", |_, z, name: String| {
            Ok(z.host.zone_var(&name).unwrap_or_default())
        });
        m.add_method("SetVariable", |_, z, (name, value): (String, Value)| {
            if !name.is_empty() {
                z.host.set_zone_var(&name, &text(value));
            }
            Ok(())
        });
        m.add_method("DeleteVariable", |_, z, name: String| {
            Ok(!name.is_empty() && z.host.delete_zone_var(&name))
        });
        m.add_method("VariableExists", |_, z, name: String| {
            Ok(!name.is_empty() && z.host.zone_var(&name).is_some())
        });
        m.add_method("ClearVariables", |_, z, ()| Ok(z.host.clear_zone_vars()));
        for &name in crate::item_fields::ZONE_FIELDS {
            m.add_method(name, move |lua, z, ()| {
                Ok(match z.host.zone_field(name) {
                    Some(crate::ItemVal::Int(n)) => Value::Integer(n),
                    Some(crate::ItemVal::Float(n)) => Value::Number(n),
                    Some(crate::ItemVal::Bool(b)) => Value::Boolean(b),
                    Some(crate::ItemVal::Str(s)) => Value::String(lua.create_string(&s)?),
                    None => Value::Integer(0),
                })
            });
        }
        m.add_method(
            "IsSpellBlocked",
            |_, z, (id, x, y, zz): (u32, f32, f32, f32)| {
                Ok(z.host.zone_spell_blocked(id, [x, y, zz]))
            },
        );
        // Zone::IsWaterZone(z): Kedge Keep, and the Plane of Water below z 0
        m.add_method("IsWaterZone", |_, z, height: f32| {
            Ok(match z.host.zone_ids().0 {
                64 => true,
                216 => height < 0.0,
                _ => false,
            })
        });
        m.add_method(
            "SendPayload",
            |_, z, (payload_id, value): (i32, Option<String>)| {
                z.host.act(HostAction::Payload {
                    kind: 2,
                    id: 0,
                    payload_id,
                    value: value.unwrap_or_default(),
                });
                Ok(())
            },
        );
        m.add_method("GetVariables", |lua, z, ()| {
            lua.create_sequence_from(z.host.zone_var_names())
        });
        m.add_method("GetZoneID", |_, z, ()| Ok(z.host.zone_ids().0));
        m.add_method("GetInstanceID", |_, z, ()| Ok(z.host.zone_ids().1));
        m.add_method("GetLongName", |_, z, ()| Ok(z.host.zone_ids().2));
        m.add_method("GetShortName", |_, z, ()| Ok(z.host.zone_short_name()));
        m.add_method("GetInstanceVersion", |_, z, ()| {
            Ok(z.host.instance_version())
        });
        // Zone::GetZoneDescription (a script only runs in a loaded zone)
        m.add_method("GetZoneDescription", |_, z, ()| {
            let (zone_id, instance_id, long_name) = z.host.zone_ids();
            let version = z.host.instance_version();
            let mut d = format!("PID ({}) {long_name} ({zone_id})", std::process::id());
            if instance_id != 0 {
                d += &format!(" (Instance ID {instance_id})");
            }
            if version != 0 {
                d += &format!(" (Version {version})");
            }
            Ok(d)
        });
        m.add_method("GetBucket", |_, z, key: String| {
            Ok(get(&z.host, z.scope(), key))
        });
        m.add_method(
            "SetBucket",
            |_, z, (key, value, expires): (String, Value, Option<Value>)| {
                set(
                    &z.host,
                    z.scope(),
                    key,
                    text(value),
                    expires.map(text).unwrap_or_default(),
                );
                Ok(())
            },
        );
        m.add_method("GetBucketExpires", |_, z, key: String| {
            Ok(expiry(&z.host, z.scope(), key, false))
        });
        m.add_method("GetBucketRemaining", |_, z, key: String| {
            Ok(expiry(&z.host, z.scope(), key, true))
        });
        m.add_method("DeleteBucket", |_, z, key: String| {
            Ok(delete(&z.host, z.scope(), key))
        });
    }
}

/// `Lua_Door`: a door by its `GetDoorID`; a door that is not in the zone reads as nothing.
pub(crate) struct Door {
    host: Rc<dyn QuestHost>,
    door_id: u32,
}

impl Door {
    pub(crate) fn new(host: Rc<dyn QuestHost>, door_id: u32) -> Self {
        Self { host, door_id }
    }

    fn info(&self) -> Option<DoorInfo> {
        self.host.door_info(self.door_id)
    }

    fn act(&self, op: DoorOp) {
        if self.info().is_some() {
            self.host.act(HostAction::DoorOp {
                door_id: self.door_id,
                op,
            });
        }
    }
}

impl UserData for Door {
    // Lua_Ptr's `valid` / `null`: the door is in the zone
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, d| Ok(d.info().is_some()));
        f.add_field_method_get("null", |_, d| Ok(d.info().is_none()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Door", "Doors"], key)
        });
        macro_rules! read {
            ($name:literal, $default:expr, |$i:ident| $body:expr) => {
                m.add_method($name, |_, d, ()| Ok(d.info().map_or($default, |$i| $body)));
            };
        }
        read!("GetDoorID", 0u32, |i| i.door_id);
        read!("GetID", 0u32, |i| i.door_id);
        read!("GetDoorDBID", 0u32, |i| i.db_id);
        read!("GetDoorName", String::new(), |i| i.name);
        read!("GetOpenType", 0u32, |i| i.open_type);
        read!("GetLockPick", 0u32, |i| i.lockpick);
        read!("GetKeyItem", 0u32, |i| i.key_item);
        read!("GetTriggerDoorID", 0u32, |i| i.trigger_door);
        read!("GetTriggerType", 0u32, |i| i.trigger_type);
        read!("GetX", 0.0f32, |i| i.pos[0]);
        read!("GetY", 0.0f32, |i| i.pos[1]);
        read!("GetZ", 0.0f32, |i| i.pos[2]);
        read!("GetHeading", 0.0f32, |i| i.pos[3]);
        read!("GetSize", 0u32, |i| i.size);
        read!("GetIncline", 0u32, |i| i.incline);
        read!("GetInvertState", 0u32, |i| i.invert_state);
        read!("GetDisableTimer", false, |i| i.disable_timer);
        read!("GetDzSwitchID", 0i32, |i| i.dz_switch_id);
        read!("GetNoKeyring", 0u8, |i| i.no_keyring);
        read!("IsLDoNDoor", false, |i| i.ldon);
        read!("GetClientVersionMask", 0u32, |i| i.client_version_mask);
        read!("GetDoorParam", 0i32, |i| i.door_param);
        read!("GetGuildID", 0u32, |i| i.guild_id);
        read!("HasDestinationZone", false, |i| i.has_dest);
        read!("IsDestinationZoneSame", false, |i| i.same_dest);
        read!("GetDestinationZoneName", String::new(), |i| i.dest_zone);
        read!("GetDestinationInstanceID", 0u32, |i| i.dest_instance);
        read!("GetDestinationX", 0.0f32, |i| i.dest[0]);
        read!("GetDestinationY", 0.0f32, |i| i.dest[1]);
        read!("GetDestinationZ", 0.0f32, |i| i.dest[2]);
        read!("GetDestinationHeading", 0.0f32, |i| i.dest[3]);
        // a door is only blacklisted by the NPC pathing, which is not ported
        read!("IsDoorBlacklisted", false, |_i| false);
        m.add_method("SetX", |_, d, v: f32| {
            d.act(DoorOp::SetPos {
                x: Some(v),
                y: None,
                z: None,
            });
            Ok(())
        });
        m.add_method("SetY", |_, d, v: f32| {
            d.act(DoorOp::SetPos {
                x: None,
                y: Some(v),
                z: None,
            });
            Ok(())
        });
        m.add_method("SetZ", |_, d, v: f32| {
            d.act(DoorOp::SetPos {
                x: None,
                y: None,
                z: Some(v),
            });
            Ok(())
        });
        m.add_method("SetHeading", |_, d, v: f32| {
            d.act(DoorOp::SetHeading(v));
            Ok(())
        });
        m.add_method("SetLocation", |_, d, (x, y, z): (f32, f32, f32)| {
            d.act(DoorOp::SetPos {
                x: Some(x),
                y: Some(y),
                z: Some(z),
            });
            Ok(())
        });
        m.add_method("SetSize", |_, d, v: u32| {
            d.act(DoorOp::SetSize(v));
            Ok(())
        });
        m.add_method("SetIncline", |_, d, v: i32| {
            d.act(DoorOp::SetIncline(v));
            Ok(())
        });
        m.add_method("SetDoorName", |_, d, v: String| {
            d.act(DoorOp::SetName(v));
            Ok(())
        });
        m.add_method("SetInvertState", |_, d, v: i32| {
            d.act(DoorOp::SetInvertState(v));
            Ok(())
        });
        m.add_method("SetNoKeyring", |_, d, v: u8| {
            d.act(DoorOp::SetNoKeyring(v));
            Ok(())
        });
        m.add_method("SetDisableTimer", |_, d, v: bool| {
            d.act(DoorOp::SetDisableTimer(v));
            Ok(())
        });
        m.add_method("CreateDatabaseEntry", |_, d, ()| {
            d.act(DoorOp::CreateDatabaseEntry);
            Ok(())
        });
        m.add_method("SetLockPick", |_, d, v: i64| {
            d.act(DoorOp::SetLockPick(v as u32));
            Ok(())
        });
        m.add_method("SetKeyItem", |_, d, v: u32| {
            d.act(DoorOp::SetKeyItem(v));
            Ok(())
        });
        m.add_method("SetOpenType", |_, d, v: u32| {
            d.act(DoorOp::SetOpenType(v));
            Ok(())
        });
        // ForceOpen(sender[, alt_mode]) / ForceClose(sender[, alt_mode])
        for (name, open) in [("ForceOpen", true), ("ForceClose", false)] {
            m.add_method(
                name,
                move |_, d, (sender, alt): (mlua::AnyUserData, Option<bool>)| {
                    let sender = sender.borrow::<Ent>().map_or(0, |e| e.r.id);
                    let alt = alt.unwrap_or(false);
                    d.act(if open {
                        DoorOp::ForceOpen { sender, alt }
                    } else {
                        DoorOp::ForceClose { sender, alt }
                    });
                    Ok(())
                },
            );
        }
    }
}

/// A door by its `GetDoorID` as a script object (`EntityList:FindDoor`)
pub(crate) fn door_object(
    lua: &Lua,
    host: &Rc<dyn QuestHost>,
    door_id: u32,
) -> mlua::Result<mlua::AnyUserData> {
    // door 0 and a door that is not in the zone are the null object
    let id = if door_id != 0 && host.door_info(door_id).is_some() {
        door_id
    } else {
        0
    };
    lua.create_userdata(Door::new(host.clone(), id))
}

/// `eq.get_zone` and the global bucket functions.
pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let host = |me: &Weak<Inner>| -> mlua::Result<Rc<dyn QuestHost>> {
        me.upgrade()
            .map(|i| i.host.clone())
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    let m = me.clone();
    eq.set(
        "get_zone",
        lua.create_function(move |lua, ()| {
            let host = host(&m)?;
            lua.create_userdata(Zone { host })
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "get_data",
        lua.create_function(move |_, key: String| {
            Ok(get(&host(&m)?, BucketScope::default(), key))
        })?,
    )?;
    let m = me.clone();
    eq.set(
        "set_data",
        lua.create_function(
            move |_, (key, value, expires): (String, Value, Option<Value>)| {
                set(
                    &host(&m)?,
                    BucketScope::default(),
                    key,
                    text(value),
                    expires.map(text).unwrap_or_default(),
                );
                Ok(())
            },
        )?,
    )?;
    // get_data_expires(key) / get_data_remaining(key): DataBucket::GetDataExpires / GetDataRemaining
    for (name, remaining) in [("get_data_expires", false), ("get_data_remaining", true)] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |_, key: String| {
                Ok(expiry(&host(&m)?, BucketScope::default(), key, remaining))
            })?,
        )?;
    }
    let m = me;
    eq.set(
        "delete_data",
        lua.create_function(move |_, key: String| {
            Ok(delete(&host(&m)?, BucketScope::default(), key))
        })?,
    )?;
    Ok(())
}

/// (Mob::GetScopedBucketKeys)
/// What a mob's scope is for its own buckets and globals: a client's character, an NPC's type.
pub(crate) fn mob_scope(e: &Ent) -> Option<BucketScope> {
    let i = e.host.mob(e.r.id)?;
    match e.r.kind {
        EntKind::Client => Some(BucketScope {
            character_id: i.character_id,
            ..Default::default()
        }),
        // `Mob::GetScopedBucketKeys`: a bot is no NPC there (`Bot::IsNPC` is false), its key is its bot id
        EntKind::Npc if i.bot_id != 0 => Some(BucketScope {
            bot_id: i.bot_id,
            ..Default::default()
        }),
        EntKind::Npc => Some(BucketScope {
            npc_id: i.npc_type_id,
            ..Default::default()
        }),
        _ => None,
    }
}

/// The ids a global is keyed by: (npc type id, character id) of a mob; 0 for what it is not.
fn global_ids(e: &Ent) -> (u32, i32) {
    let Some(i) = e.host.mob(e.r.id) else {
        return (0, 0);
    };
    match e.r.kind {
        EntKind::Client => (0, i.character_id as i32),
        EntKind::Npc => (i.npc_type_id, 0),
        _ => (0, 0),
    }
}

/// The buckets of a mob (`Mob::GetBucket`, `SetBucket`, `DeleteBucket`, `GetBucketExpires`, `GetBucketRemaining`) under
/// its scope: a client's character, an NPC's type, a bot's id. `bot_api` registers them for the `Bot` class too.
pub(crate) fn add_bucket_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    m.add_method("GetBucket", |_, e, key: String| {
        Ok(mob_scope(e).map_or(String::new(), |s| get(&e.host, s, key)))
    });
    m.add_method(
        "SetBucket",
        |_, e, (key, value, expires): (String, Value, Option<Value>)| {
            // Mob::SetBucket: the key in the mob's scope
            if let Some(s) = mob_scope(e) {
                set(
                    &e.host,
                    s,
                    key,
                    text(value),
                    expires.map(text).unwrap_or_default(),
                );
            }
            Ok(())
        },
    );
    // Mob::DeleteBucket: the key under the mob's scope
    // (`Lua_Mob::DeleteBucket` is void: the script gets nothing back; differential run, DIFF_QUEST.md)
    m.add_method("DeleteBucket", |_, e, key: String| {
        if let Some(s) = mob_scope(e) {
            delete(&e.host, s, key);
        }
        Ok(())
    });
    // Mob::GetBucketExpires / Mob::GetBucketRemaining under the mob's scope
    for (name, remaining) in [("GetBucketExpires", false), ("GetBucketRemaining", true)] {
        m.add_method(name, move |_, e, key: String| {
            Ok(mob_scope(e).map_or_else(
                || {
                    if remaining {
                        "0".to_string()
                    } else {
                        String::new()
                    }
                },
                |s| expiry(&e.host, s, key, remaining),
            ))
        });
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // ---- data buckets of the mob (character or npc) and the account of a client ----
    add_bucket_methods(m);
    let account = |e: &Ent| -> Option<BucketScope> {
        (e.r.kind == EntKind::Client).then_some(())?;
        let i = e.host.mob(e.r.id)?;
        Some(BucketScope {
            account_id: i.account_id,
            ..Default::default()
        })
    };
    m.add_method("GetAccountBucket", move |_, e, key: String| {
        Ok(account(e).map_or(String::new(), |s| get(&e.host, s, key)))
    });
    m.add_method(
        "SetAccountBucket",
        move |_, e, (key, value, expires): (String, Value, Option<Value>)| {
            if let Some(s) = account(e) {
                set(
                    &e.host,
                    s,
                    key,
                    text(value),
                    expires.map(text).unwrap_or_default(),
                );
            }
            Ok(())
        },
    );
    for (name, remaining) in [
        ("GetAccountBucketExpires", false),
        ("GetAccountBucketRemaining", true),
    ] {
        m.add_method(name, move |_, e, key: String| {
            Ok(account(e).map_or_else(
                || {
                    if remaining {
                        "0".to_string()
                    } else {
                        String::new()
                    }
                },
                |s| expiry(&e.host, s, key, remaining),
            ))
        });
    }
    m.add_method("DeleteAccountBucket", move |_, e, key: String| {
        Ok(account(e).is_some_and(|s| delete(&e.host, s, key)))
    });

    // ---- quest globals ----
    // Mob::GetGlobal
    m.add_method("GetGlobal", |_, e, name: String| {
        let (npc_id, char_id) = global_ids(e);
        let zone_id = e.host.zone_ids().0;
        Ok(e.host
            .data_call(DataCall::GlobalGet {
                name,
                npc_id,
                char_id,
                zone_id,
            })
            .unwrap_or_else(|| "Undefined".to_string()))
    });
    // Mob::SetGlobal
    // SetGlobal(name, value, options, duration[, other])
    m.add_method(
        "SetGlobal",
        |_,
         e,
         (name, value, options, duration, other): (
            String,
            Value,
            i32,
            String,
            Option<mlua::AnyUserData>,
        )| {
            if e.r.kind == EntKind::Null {
                return Ok(());
            }
            let (mut npc_id, mut char_id) = global_ids(e);
            let mut zone_id = e.host.zone_ids().0;
            let other = other
                .and_then(|o| o.borrow::<Ent>().ok().map(|o| global_ids(&o)))
                .unwrap_or((0, 0));
            if e.r.kind != EntKind::Npc {
                npc_id = other.0;
            }
            if e.r.kind != EntKind::Client {
                char_id = if other.1 != 0 {
                    other.1
                } else {
                    -(npc_id as i32)
                };
            }
            let options = if (0..=7).contains(&options) {
                options
            } else {
                0
            };
            if options & 1 != 0 {
                npc_id = 0;
            }
            if options & 2 != 0 {
                char_id = 0;
            }
            if options & 4 != 0 {
                zone_id = 0;
            }
            e.host.data_call(DataCall::GlobalSet {
                name,
                value: text(value),
                npc_id,
                char_id,
                zone_id,
                duration,
            });
            Ok(())
        },
    );
    // Mob::DelGlobal
    m.add_method("DelGlobal", |_, e, name: String| {
        let (npc_id, mut char_id) = global_ids(e);
        if e.r.kind != EntKind::Client {
            char_id = -(npc_id as i32);
        }
        let zone_id = e.host.zone_ids().0;
        e.host.data_call(DataCall::GlobalDelete {
            name,
            npc_id,
            char_id,
            zone_id,
        });
        Ok(())
    });
    // Mob::TarGlobal: InsertQuestGlobal with the given ids
    // TarGlobal(name, value, duration, npc_id, char_id, zone_id)
    m.add_method(
        "TarGlobal",
        |_,
         e,
         (name, value, duration, npc_id, char_id, zone_id): (
            String,
            Value,
            String,
            u32,
            i32,
            u32,
        )| {
            e.host.data_call(DataCall::GlobalSet {
                name,
                value: text(value),
                npc_id,
                char_id,
                zone_id,
                duration,
            });
            Ok(())
        },
    );

    // ---- entity variables: kept for the life of the mob ----
    m.add_method(
        "SetEntityVariable",
        |lua, e, (name, value): (String, Value)| {
            if e.r.kind != EntKind::Null && !name.is_empty() {
                let name = var_key(e, name);
                let value = text(value);
                let q = lua.app_data_ref::<Weak<Inner>>().and_then(|w| w.upgrade());
                if let Some(q) = q {
                    match e.host.entity_var(e.r.id, &name) {
                        None => q.entity_variable_event(
                            e.r,
                            crate::Event::EntityVariableSet,
                            &[&name, &value],
                        ),
                        Some(old) => q.entity_variable_event(
                            e.r,
                            crate::Event::EntityVariableUpdate,
                            &[&name, &old, &value],
                        ),
                    }
                }
                e.host.set_entity_var(e.r.id, &name, &value);
            }
            Ok(())
        },
    );
    // Mob::GetEntityVariable
    m.add_method("GetEntityVariable", |_, e, name: String| {
        let name = var_key(e, name);
        Ok(e.host.entity_var(e.r.id, &name).unwrap_or_default())
    });
    // Mob::EntityVariableExists
    m.add_method("EntityVariableExists", |_, e, name: String| {
        let name = var_key(e, name);
        Ok(e.host.entity_var(e.r.id, &name).is_some())
    });
    // Mob::DeleteEntityVariable
    m.add_method("DeleteEntityVariable", |lua, e, name: String| {
        let name = var_key(e, name);
        if let Some(old) = e.host.entity_var(e.r.id, &name)
            && let Some(q) = lua.app_data_ref::<Weak<Inner>>().and_then(|w| w.upgrade())
        {
            q.entity_variable_event(e.r, crate::Event::EntityVariableDelete, &[&name, &old]);
        }
        Ok(e.host.delete_entity_var(e.r.id, &name))
    });
    m.add_method("GetEntityVariables", |lua, e, ()| {
        let skip = var_key(e, String::new()).len();
        lua.create_sequence_from(var_names(e).into_iter().map(|n| n[skip..].to_string()))
    });
    // Mob::ClearEntityVariables: EVENT_ENTITY_VARIABLE_DELETE for each, then they go
    m.add_method("ClearEntityVariables", |lua, e, ()| {
        if e.r.kind == EntKind::Null {
            return Ok(false);
        }
        let names = var_names(e);
        let q = lua.app_data_ref::<Weak<Inner>>().and_then(|w| w.upgrade());
        if let Some(q) = q {
            for name in &names {
                if let Some(old) = e.host.entity_var(e.r.id, name) {
                    q.entity_variable_event(e.r, crate::Event::EntityVariableDelete, &[name, &old]);
                }
            }
        }
        // the other side's variables of this id (a dying NPC and its corpse) stay
        if names.len() == e.host.entity_var_names(e.r.id).len() {
            return Ok(e.host.clear_entity_vars(e.r.id));
        }
        for name in &names {
            e.host.delete_entity_var(e.r.id, name);
        }
        Ok(!names.is_empty())
    });
}
