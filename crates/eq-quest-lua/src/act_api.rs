//! `Lua_Client` / `Lua_Mob` calls that move, hurt or buff (W4f): the zone moves and the mob actions.
//! One action (`ActOp`) carries them all so the host and the zone have a single arm each.

use mlua::{AnyUserData, UserDataMethods, Variadic};

use crate::bindings::Ent;
use crate::host::{EntKind, EntRef, HostAction};

/// What a script asks the zone to do (`HostAction::Act`).
#[derive(Debug, Clone, PartialEq)]
pub enum ActOp {
    /// `Client:MoveZone*`: `zone` is a short name, or `instance` is not 0; scope 0 the client, 1 its group, 2 its raid
    MoveZone {
        zone: String,
        instance: u32,
        pos: [f32; 4],
        scope: u8,
    },
    /// `Mob:DamageHateList*`: filter 0 every mob, 1 clients, 2 NPCs
    DamageHateList {
        damage: i64,
        distance: u32,
        filter: u8,
        percent: bool,
    },
    /// `Mob:HalveAggro` (false) / `DoubleAggro` (true) of `other` on this NPC
    ScaleAggro {
        other: u32,
        double: bool,
    },
    Stun(i32),
    /// `Mob:InterruptSpell([spell_id])`
    InterruptSpell(i32),
    /// `Mob:SendTo` (fix_z false) / `SendToFixZ`
    SendTo {
        pos: [f32; 3],
        fix_z: bool,
    },
    ApplySpellBuff {
        spell: i32,
        duration: i32,
    },
    SetBuffDuration {
        spell: i32,
        duration: i32,
    },
    SetSeeInvisible {
        level: u8,
        undead: bool,
    },
}

fn client_only(e: &Ent, name: &str) -> mlua::Result<()> {
    if e.r.kind == EntKind::Client {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{name}' (a nil value)"
        )))
    }
}

fn act(e: &Ent, op: ActOp) {
    if e.r.kind != EntKind::Null {
        e.host.act(HostAction::Act { id: e.r.id, op });
    }
}

fn other(o: Option<AnyUserData>) -> EntRef {
    o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
        .unwrap_or_else(crate::api::null)
}

/// The trailing `(x, y, z[, heading])` of a `MoveZone*` call: all zero when absent
fn at(args: &[f32]) -> [f32; 4] {
    let mut p = [0.0; 4];
    for (d, s) in p.iter_mut().zip(args) {
        *d = *s;
    }
    p
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // MoveZone(short_name[, x, y, z[, heading]]) and the group / raid forms
    for (name, scope) in [("MoveZone", 0u8), ("MoveZoneGroup", 1), ("MoveZoneRaid", 2)] {
        m.add_method(name, move |_, e, (zone, rest): (String, Variadic<f32>)| {
            client_only(e, name)?;
            act(
                e,
                ActOp::MoveZone {
                    zone,
                    instance: 0,
                    pos: at(&rest),
                    scope,
                },
            );
            Ok(())
        });
    }
    for (name, scope) in [
        ("MoveZoneInstance", 0u8),
        ("MoveZoneInstanceGroup", 1),
        ("MoveZoneInstanceRaid", 2),
    ] {
        m.add_method(name, move |_, e, (instance, rest): (u32, Variadic<f32>)| {
            client_only(e, name)?;
            act(
                e,
                ActOp::MoveZone {
                    zone: String::new(),
                    instance: instance.max(1),
                    pos: at(&rest),
                    scope,
                },
            );
            Ok(())
        });
    }
    // Mob::DamageHateList*(damage[, distance])
    for (name, filter, percent) in [
        ("DamageHateList", 0u8, false),
        ("DamageHateListPercentage", 0, true),
        ("DamageHateListClients", 1, false),
        ("DamageHateListClientsPercentage", 1, true),
        ("DamageHateListNPCs", 2, false),
        ("DamageHateListNPCsPercentage", 2, true),
    ] {
        m.add_method(name, move |_, e, (damage, distance): (i64, Option<u32>)| {
            act(
                e,
                ActOp::DamageHateList {
                    damage,
                    distance: distance.unwrap_or(0),
                    filter,
                    percent,
                },
            );
            Ok(())
        });
    }
    for (name, double) in [("HalveAggro", false), ("DoubleAggro", true)] {
        m.add_method(name, move |_, e, o: Option<AnyUserData>| {
            let t = other(o);
            if t.kind != EntKind::Null {
                act(
                    e,
                    ActOp::ScaleAggro {
                        other: t.id,
                        double,
                    },
                );
            }
            Ok(())
        });
    }
    m.add_method("Stun", |_, e, duration: i32| {
        act(e, ActOp::Stun(duration));
        Ok(())
    });
    m.add_method("InterruptSpell", |_, e, spell: Option<i32>| {
        act(e, ActOp::InterruptSpell(spell.unwrap_or(0)));
        Ok(())
    });
    for (name, fix_z) in [("SendTo", false), ("SendToFixZ", true)] {
        m.add_method(name, move |_, e, (x, y, z): (f32, f32, f32)| {
            act(
                e,
                ActOp::SendTo {
                    pos: [x, y, z],
                    fix_z,
                },
            );
            Ok(())
        });
    }
    // ApplySpellBuff(spell[, duration[, level]]): the C++ binding passes the level where the duration goes
    // in the three argument form, kept
    m.add_method(
        "ApplySpellBuff",
        |_, e, (spell, duration, level): (i32, Option<i32>, Option<i32>)| {
            let duration = if level.is_some() {
                level.unwrap_or(0)
            } else {
                duration.unwrap_or(0)
            };
            act(e, ActOp::ApplySpellBuff { spell, duration });
            Ok(())
        },
    );
    m.add_method(
        "SetBuffDuration",
        |_, e, (spell, duration): (i32, Option<i32>)| {
            act(
                e,
                ActOp::SetBuffDuration {
                    spell,
                    duration: duration.unwrap_or(0),
                },
            );
            Ok(())
        },
    );
    for (name, undead) in [
        ("SetSeeInvisibleLevel", false),
        ("SetSeeInvisibleUndeadLevel", true),
    ] {
        m.add_method(name, move |_, e, level: u8| {
            act(e, ActOp::SetSeeInvisible { level, undead });
            Ok(())
        });
    }
}
