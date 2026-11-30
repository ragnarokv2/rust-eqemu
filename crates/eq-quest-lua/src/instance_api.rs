//! The instance functions of lua_general.cpp (`eq.create_instance` .. `eq.remove_all_from_instance`),
//! kept apart from api.rs. The host does the database work (`QuestHost::instance_call`) and answers
//! at once: scripts use the id they get back in the next line.

use std::rc::{Rc, Weak};

use mlua::{Lua, Variadic};

use crate::Inner;
use crate::host::InstanceCall;

fn int(v: &mlua::Value) -> i64 {
    match v {
        mlua::Value::Integer(i) => *i,
        mlua::Value::Number(n) => *n as i64,
        mlua::Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let inner = move || -> mlua::Result<Rc<Inner>> {
        me.upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    // the initiator's character id (the C++ `initiator->CharacterID()`), 0 without a client
    fn initiator(inn: &Inner) -> u32 {
        inn.st
            .borrow()
            .running
            .last()
            .and_then(|r| r.initiator)
            .and_then(|e| inn.host.mob_info(e.id))
            .map_or(0, |m| m.character_id)
    }
    macro_rules! def {
        ($name:literal, |$inn:ident, $a:ident, $arg:ident| $body:expr) => {{
            let i = inner.clone();
            eq.set(
                $name,
                lua.create_function(move |_, $a: Variadic<mlua::Value>| {
                    let $inn = i()?;
                    let $arg = |k: usize| $a.get(k).map_or(0, int);
                    let _ = &$arg;
                    $body
                })?,
            )?;
        }};
    }
    let call = |inn: &Inner, c: InstanceCall| inn.host.instance_call(c);
    def!("create_instance", |inn, a, arg| {
        let zone = match a.first() {
            Some(mlua::Value::String(s)) => s.to_str()?.to_string(),
            _ => String::new(),
        };
        Ok(call(
            &inn,
            InstanceCall::Create {
                zone,
                version: arg(1) as i32,
                duration: arg(2) as u32,
            },
        ))
    });
    def!("destroy_instance", |inn, a, arg| {
        call(&inn, InstanceCall::Destroy(arg(0) as u32));
        Ok(())
    });
    def!("update_instance_timer", |inn, a, arg| {
        call(
            &inn,
            InstanceCall::SetDuration {
                instance: arg(0) as u32,
                duration: arg(1) as u32,
            },
        );
        // the zone running the instance restarts its timer (ServerOP_InstanceUpdateTime)
        inn.host.act(crate::host::HostAction::InstanceUpdateTime {
            instance_id: arg(0) as u32,
            seconds: arg(1) as u32,
        });
        Ok(())
    });
    def!("get_instance_id", |inn, a, arg| {
        let zone = match a.first() {
            Some(mlua::Value::String(s)) => s.to_str()?.to_string(),
            _ => String::new(),
        };
        let character = initiator(&inn);
        Ok(if character == 0 {
            0
        } else {
            call(
                &inn,
                InstanceCall::IdOf {
                    zone,
                    character,
                    version: arg(1) as i32,
                },
            )
        })
    });
    def!("get_instance_id_by_char_id", |inn, a, arg| {
        let zone = match a.first() {
            Some(mlua::Value::String(s)) => s.to_str()?.to_string(),
            _ => String::new(),
        };
        Ok(call(
            &inn,
            InstanceCall::IdOf {
                zone,
                character: arg(2) as u32,
                version: arg(1) as i32,
            },
        ))
    });
    def!("get_instance_timer", |inn, a, arg| {
        // the zone's own timer, in milliseconds
        let (_, instance, _) = inn.host.zone_ids();
        Ok(if instance == 0 {
            0
        } else {
            call(&inn, InstanceCall::TimerSeconds(instance)).saturating_mul(1000)
        })
    });
    def!("get_instance_timer_by_id", |inn, a, arg| {
        Ok(call(&inn, InstanceCall::TimerSeconds(arg(0) as u32)))
    });
    def!("get_instance_version_by_id", |inn, a, arg| {
        Ok(call(&inn, InstanceCall::Version(arg(0) as u32)))
    });
    def!("get_instance_zone_id_by_id", |inn, a, arg| {
        Ok(call(&inn, InstanceCall::ZoneId(arg(0) as u32)))
    });
    def!("assign_to_instance", |inn, a, arg| {
        let character = initiator(&inn);
        if character != 0 {
            call(
                &inn,
                InstanceCall::Assign {
                    instance: arg(0) as u32,
                    character,
                },
            );
        }
        Ok(())
    });
    def!("assign_to_instance_by_char_id", |inn, a, arg| {
        call(
            &inn,
            InstanceCall::Assign {
                instance: arg(0) as u32,
                character: arg(1) as u32,
            },
        );
        Ok(())
    });
    def!("assign_group_to_instance", |inn, a, arg| {
        let character = initiator(&inn);
        if character != 0 {
            call(
                &inn,
                InstanceCall::AssignGroup {
                    instance: arg(0) as u32,
                    character,
                },
            );
        }
        Ok(())
    });
    def!("assign_raid_to_instance", |inn, a, arg| {
        let character = initiator(&inn);
        if character != 0 {
            call(
                &inn,
                InstanceCall::AssignRaid {
                    instance: arg(0) as u32,
                    character,
                },
            );
        }
        Ok(())
    });
    def!("remove_from_instance", |inn, a, arg| {
        let character = initiator(&inn);
        if character != 0 {
            call(
                &inn,
                InstanceCall::Remove {
                    instance: arg(0) as u32,
                    character,
                },
            );
        }
        Ok(())
    });
    def!("remove_from_instance_by_char_id", |inn, a, arg| {
        call(
            &inn,
            InstanceCall::Remove {
                instance: arg(0) as u32,
                character: arg(1) as u32,
            },
        );
        Ok(())
    });
    def!("remove_all_from_instance", |inn, a, arg| {
        call(&inn, InstanceCall::RemoveAll(arg(0) as u32));
        Ok(())
    });
    def!("check_instance_by_char_id", |inn, a, arg| {
        Ok(call(
            &inn,
            InstanceCall::CheckByChar {
                instance: arg(0) as u32,
                character: arg(1) as u32,
            },
        ) != 0)
    });
    Ok(())
}
