//! Data the scripts keep: data buckets (`GetBucket` / `SetBucket` / `DeleteBucket` and the account
//! variants of Lua_Client, `eq.get_data` / `set_data` / `delete_data`, Lua_Zone's buckets), quest
//! globals (`Mob:GetGlobal` / `SetGlobal` / `DelGlobal` / `TarGlobal`), entity variables of a mob and
//! the `Zone` object (`eq.get_zone()`) with its variables.
//!
//! The tables are the zone's: the host answers every call at once (`QuestHost::data_call`). Entity
//! and zone variables live here, for the life of the mob and of the zone, as upstream's do.

use crate::Inner;
use crate::bindings::Ent;
use crate::host::{BucketScope, DataCall, EntKind, QuestHost};
use mlua::{Lua, UserData, UserDataMethods, Value};
use std::rc::{Rc, Weak};

/// `Lua_Zone`
pub(crate) struct Zone {
    me: Weak<Inner>,
    host: Rc<dyn QuestHost>,
}

impl Zone {
    fn inn(&self) -> mlua::Result<Rc<Inner>> {
        self.me
            .upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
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

fn get(host: &Rc<dyn QuestHost>, scope: BucketScope, key: String) -> String {
    host.data_call(DataCall::BucketGet { scope, key })
        .unwrap_or_default()
}

fn set(host: &Rc<dyn QuestHost>, scope: BucketScope, key: String, value: String, expires: String) {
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
        m.add_method("GetVariable", |_, z, name: String| {
            Ok(z.inn()?
                .st
                .borrow()
                .zone_vars
                .get(&name)
                .cloned()
                .unwrap_or_default())
        });
        m.add_method("SetVariable", |_, z, (name, value): (String, Value)| {
            if !name.is_empty() {
                z.inn()?.st.borrow_mut().zone_vars.insert(name, text(value));
            }
            Ok(())
        });
        m.add_method("DeleteVariable", |_, z, name: String| {
            Ok(z.inn()?.st.borrow_mut().zone_vars.remove(&name).is_some())
        });
        m.add_method("VariableExists", |_, z, name: String| {
            Ok(z.inn()?.st.borrow().zone_vars.contains_key(&name))
        });
        m.add_method("GetZoneID", |_, z, ()| Ok(z.host.zone_ids().0));
        m.add_method("GetInstanceID", |_, z, ()| Ok(z.host.zone_ids().1));
        m.add_method("GetLongName", |_, z, ()| Ok(z.host.zone_ids().2));
        m.add_method("GetShortName", |_, z, ()| Ok(z.host.zone_short_name()));
        m.add_method("GetInstanceVersion", |_, z, ()| {
            Ok(z.host.instance_version())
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
        m.add_method("DeleteBucket", |_, z, key: String| {
            Ok(delete(&z.host, z.scope(), key))
        });
    }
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
            lua.create_userdata(Zone {
                me: m.clone(),
                host,
            })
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
    let m = me;
    eq.set(
        "delete_data",
        lua.create_function(move |_, key: String| {
            Ok(delete(&host(&m)?, BucketScope::default(), key))
        })?,
    )?;
    Ok(())
}

/// What a mob's scope is for its own buckets and globals: a client's character, an NPC's type.
fn mob_scope(e: &Ent) -> Option<BucketScope> {
    let i = e.host.mob_info(e.r.id)?;
    match e.r.kind {
        EntKind::Client => Some(BucketScope {
            character_id: i.character_id,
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
    let Some(i) = e.host.mob_info(e.r.id) else {
        return (0, 0);
    };
    match e.r.kind {
        EntKind::Client => (0, i.character_id as i32),
        EntKind::Npc => (i.npc_type_id, 0),
        _ => (0, 0),
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // ---- data buckets of the mob (character or npc) and the account of a client ----
    m.add_method("GetBucket", |_, e, key: String| {
        Ok(mob_scope(e).map_or(String::new(), |s| get(&e.host, s, key)))
    });
    m.add_method(
        "SetBucket",
        |_, e, (key, value, expires): (String, Value, Option<Value>)| {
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
    m.add_method("DeleteBucket", |_, e, key: String| {
        Ok(mob_scope(e).is_some_and(|s| delete(&e.host, s, key)))
    });
    let account = |e: &Ent| -> Option<BucketScope> {
        (e.r.kind == EntKind::Client).then_some(())?;
        let i = e.host.mob_info(e.r.id)?;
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
    m.add_method("DeleteAccountBucket", move |_, e, key: String| {
        Ok(account(e).is_some_and(|s| delete(&e.host, s, key)))
    });

    // ---- quest globals ----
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
        |_, e, (name, value): (String, Value)| {
            if e.r.kind != EntKind::Null {
                e.host.set_entity_var(e.r.id, &name, &text(value));
            }
            Ok(())
        },
    );
    m.add_method("GetEntityVariable", |_, e, name: String| {
        Ok(e.host.entity_var(e.r.id, &name).unwrap_or_default())
    });
    m.add_method("EntityVariableExists", |_, e, name: String| {
        Ok(e.host.entity_var(e.r.id, &name).is_some())
    });
    m.add_method("DeleteEntityVariable", |_, e, name: String| {
        Ok(e.host.delete_entity_var(e.r.id, &name))
    });
}
