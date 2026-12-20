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
    /// `Mob:DamageHateList*`: filter 0 every mob, 1 clients, 2 NPCs (no bots), 3 bots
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
    /// `Mob:SetBuffDuration(spell, duration[, level])`; `level` is the caster level of the refresh (-1: none)
    SetBuffDuration {
        spell: i32,
        duration: i32,
        level: i32,
    },
    SetSeeInvisible {
        level: u8,
        undead: bool,
    },
    /// `Mob:Attack(other[, hand[, from_riposte[, is_strikethrough[, is_from_spell[, options]]]]])`
    Attack {
        target: u32,
        hand: i32,
        from_riposte: bool,
        /// `is_from_spell`: a swing a casting player may make (the check of attack.cpp:1578)
        from_spell: bool,
        /// the `ExtraAttackOptions` table of the 6th argument
        opts: Option<AttackOptions>,
    },
    /// `Mob:RangedAttack(other)` (false) / `ThrowingAttack(other)` (true)
    RangedAttack {
        target: u32,
        throwing: bool,
    },
    /// `Mob:DoSpecialAttackDamage(other, skill, max_damage[, min_damage[, hate_override[, reuse_time]]])`
    SpecialAttackDamage {
        target: u32,
        skill: i32,
        max_damage: i64,
        min_damage: i64,
        hate_override: i64,
        /// seconds (the skill proc window), 10 when not given
        reuse_time: i32,
    },
    /// `Mob:AreaAttack(distance[, slot[, count[, is_from_spell[, rounds]]]])`
    AreaAttack {
        distance: f32,
        slot: i32,
        count: i32,
        from_spell: bool,
        rounds: i32,
    },
    /// `Mob:DoKnockback(caster, push_back, push_up)`: the mob is pushed away from the caster
    Knockback {
        caster: u32,
        push_back: u32,
        push_up: u32,
    },
    Spin,
    Mesmerize,
    Npc(NpcOp),
    /// `eq.add_area`: id, type, then min and max of x, y, z (a swapped pair is put in order by the zone)
    AddArea {
        id: i32,
        kind: i32,
        bounds: [f32; 6],
    },
    /// `eq.remove_area(id)`
    RemoveArea(i32),
    /// `Mob:AreaSpell(center, spell[, affect_caster[, resist_adjust[, max_targets]]])`
    AreaSpell {
        center: u32,
        spell: u32,
        affect_caster: bool,
        resist_adjust: i32,
        max_targets: i32,
    },
    /// `Mob:MassGroupBuff(center, spell[, affect_caster])`
    MassGroupBuff {
        center: u32,
        spell: u32,
        affect_caster: bool,
    },
    /// `Client:AreaTaunt([range[, bonus_hate]])`
    AreaTaunt {
        range: f32,
        bonus_hate: i64,
    },
    /// `eq.clear_areas()`
    ClearAreas,
}

/// The `Lua_NPC` calls of the waypoint, roam box, scale, swarm and taunt families
#[derive(Debug, Clone, PartialEq)]
pub enum NpcOp {
    UpdateWaypoint(i32),
    CalculateNewWaypoint,
    NextGuardPosition,
    SetSimpleRoamBox {
        size: f32,
        distance: f32,
        delay: u32,
    },
    ScaleNpc {
        level: u8,
        override_special_abilities: bool,
    },
    SetSwarmTarget(i32),
    StartSwarmTimer(u32),
    SetTaunting(bool),
    /// `NPC:ReloadSpells()`: the spell list and the spell effects list are read again
    ReloadSpells,
    /// `NPC:PickPocket(thief)`: the client tries to steal from the NPC
    PickPocket(u32),
    /// `NPC:DoClassAttacks(target)`: the knight spell, the pet taunt and the class attack when their timers are up
    DoClassAttacks(u32),
    /// `Mob:NPCSpecialAttacks(letters, permtag[, reset = true[, remove = false]])`
    SpecialAttacks {
        letters: String,
        perm: i32,
        reset: bool,
        remove: bool,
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

/// The area calls of `Lua_EntityList` and of `Lua_Mob` / `Lua_Client` share their ops: `who` runs it
pub(crate) fn area_op(host: &std::rc::Rc<dyn crate::host::QuestHost>, who: EntRef, op: ActOp) {
    if who.kind != EntKind::Null {
        host.act(HostAction::Act { id: who.id, op });
    }
}

/// `(affect_caster, resist_adjust, max_targets)` of an `AreaSpell` call
/// The `ExtraAttackOptions` of `Mob:Attack`'s table (lua_mob.cpp:134): damage, armor penetration and hate; the table also
/// reads `crit_percent` and `crit_flat`, which no attack code reads upstream.
#[derive(Clone, Debug, PartialEq)]
pub struct AttackOptions {
    pub damage_percent: f32,
    pub damage_flat: i64,
    pub armor_pen_percent: f32,
    pub armor_pen_flat: i32,
    pub hate_percent: f32,
    pub hate_flat: i32,
}

impl Default for AttackOptions {
    fn default() -> Self {
        Self {
            damage_percent: 1.0,
            damage_flat: 0,
            armor_pen_percent: 0.0,
            armor_pen_flat: 0,
            hate_percent: 1.0,
            hate_flat: 0,
        }
    }
}

pub(crate) type AreaSpellRest = (Option<bool>, Option<i32>, Option<i32>);

pub(crate) fn area_spell_op(center: EntRef, spell: u32, rest: AreaSpellRest) -> ActOp {
    ActOp::AreaSpell {
        center: center.id,
        spell,
        affect_caster: rest.0.unwrap_or(true),
        resist_adjust: rest.1.unwrap_or(0),
        max_targets: rest.2.unwrap_or(0),
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    m.add_method(
        "AreaSpell",
        |_, e, (c, spell, rest): (Option<AnyUserData>, u32, AreaSpellRest)| {
            let center = other(c);
            if center.kind != EntKind::Null {
                area_op(&e.host, e.r, area_spell_op(center, spell, rest));
            }
            Ok(())
        },
    );
    m.add_method(
        "MassGroupBuff",
        |_, e, (c, spell, affect): (Option<AnyUserData>, u32, Option<bool>)| {
            let center = other(c);
            if center.kind != EntKind::Null {
                area_op(
                    &e.host,
                    e.r,
                    ActOp::MassGroupBuff {
                        center: center.id,
                        spell,
                        affect_caster: affect.unwrap_or(true),
                    },
                );
            }
            Ok(())
        },
    );
    m.add_method(
        "AreaTaunt",
        |_, e, (range, bonus): (Option<f32>, Option<i64>)| {
            client_only(e, "AreaTaunt")?;
            area_op(
                &e.host,
                e.r,
                ActOp::AreaTaunt {
                    range: range.unwrap_or(0.0),
                    bonus_hate: bonus.unwrap_or(0),
                },
            );
            Ok(())
        },
    );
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
        ("DamageHateListBots", 3, false),
        // QUIRK: lua_mob.cpp:3677 binds DamageHateListBotsPercentage to the plain DamageHateListBots
        ("DamageHateListBotsPercentage", 3, false),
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
    // Attack(other[, hand[, from_riposte[, is_strikethrough[, is_from_spell[, options]]]]]) (lua_mob.cpp:109 .. 134);
    // shortcut: is_strikethrough is read and dropped
    #[allow(clippy::type_complexity)]
    m.add_method(
        "Attack",
        |_,
         e,
         (o, hand, from_riposte, _strikethrough, from_spell, options): (
            Option<AnyUserData>,
            Option<i32>,
            Option<bool>,
            Option<bool>,
            Option<bool>,
            Option<mlua::Table>,
        )| {
            let t = other(o);
            // shortcut: true when the target is a live mob other than this one, the engine's own checks
            // (reach, immunity) decide the swing
            let ok = t.kind != EntKind::Null && t.id != e.r.id && e.r.kind != EntKind::Null;
            if ok {
                let opts = options.map(|t| {
                    let mut o = AttackOptions::default();
                    // a key of the wrong type keeps its default, as a failed `object_cast` does
                    if let Ok(Some(v)) = t.get::<Option<f32>>("damage_percent") {
                        o.damage_percent = v;
                    }
                    if let Ok(Some(v)) = t.get::<Option<i64>>("damage_flat") {
                        o.damage_flat = v;
                    }
                    if let Ok(Some(v)) = t.get::<Option<f32>>("armor_pen_percent") {
                        o.armor_pen_percent = v;
                    }
                    if let Ok(Some(v)) = t.get::<Option<i32>>("armor_pen_flat") {
                        o.armor_pen_flat = v;
                    }
                    if let Ok(Some(v)) = t.get::<Option<f32>>("hate_percent") {
                        o.hate_percent = v;
                    }
                    if let Ok(Some(v)) = t.get::<Option<i32>>("hate_flat") {
                        o.hate_flat = v;
                    }
                    o
                });
                act(
                    e,
                    ActOp::Attack {
                        target: t.id,
                        hand: hand.unwrap_or(13),
                        from_riposte: from_riposte.unwrap_or(false),
                        from_spell: from_spell.unwrap_or(false),
                        opts,
                    },
                );
            }
            Ok(ok)
        },
    );
    for (name, throwing) in [("RangedAttack", false), ("ThrowingAttack", true)] {
        m.add_method(name, move |_, e, o: Option<AnyUserData>| {
            let t = other(o);
            if t.kind != EntKind::Null {
                act(
                    e,
                    ActOp::RangedAttack {
                        target: t.id,
                        throwing,
                    },
                );
            }
            Ok(())
        });
    }
    m.add_method(
        "DoSpecialAttackDamage",
        |_,
         e,
         (o, skill, max_damage, min_damage, hate, reuse): (
            Option<AnyUserData>,
            i32,
            i64,
            Option<i64>,
            Option<i64>,
            Option<i32>,
        )| {
            let t = other(o);
            if t.kind != EntKind::Null {
                act(
                    e,
                    ActOp::SpecialAttackDamage {
                        target: t.id,
                        skill,
                        max_damage,
                        min_damage: min_damage.unwrap_or(0),
                        hate_override: hate.unwrap_or(-1),
                        reuse_time: reuse.unwrap_or(10),
                    },
                );
            }
            Ok(())
        },
    );
    m.add_method(
        "AreaAttack",
        |_,
         e,
         (distance, slot, count, from_spell, rounds): (
            f32,
            Option<i32>,
            Option<i32>,
            Option<bool>,
            Option<i32>,
        )| {
            act(
                e,
                ActOp::AreaAttack {
                    distance,
                    slot: slot.unwrap_or(13),
                    count: count.unwrap_or(0),
                    from_spell: from_spell.unwrap_or(false),
                    rounds: rounds.unwrap_or(1),
                },
            );
            Ok(())
        },
    );
    m.add_method(
        "DoKnockback",
        |_, e, (o, push_back, push_up): (Option<AnyUserData>, u32, u32)| {
            let t = other(o);
            if t.kind != EntKind::Null {
                act(
                    e,
                    ActOp::Knockback {
                        caster: t.id,
                        push_back,
                        push_up,
                    },
                );
            }
            Ok(())
        },
    );
    m.add_method("Spin", |_, e, ()| {
        act(e, ActOp::Spin);
        Ok(())
    });
    m.add_method("Mesmerize", |_, e, ()| {
        act(e, ActOp::Mesmerize);
        Ok(())
    });
    npc_calls(m);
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
        |_, e, (spell, duration, level): (i32, Option<i32>, Option<i32>)| {
            act(
                e,
                ActOp::SetBuffDuration {
                    spell,
                    duration: duration.unwrap_or(0),
                    level: level.unwrap_or(-1),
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

/// `Lua_NPC` calls that only mean something on an NPC (a client or a null NPC is ignored by the zone)
fn npc_calls<M: UserDataMethods<Ent>>(m: &mut M) {
    let op = |e: &Ent, o: NpcOp| {
        if e.r.kind == EntKind::Npc {
            act(e, ActOp::Npc(o));
        }
    };
    m.add_method("UpdateWaypoint", move |_, e, wp: i32| {
        op(e, NpcOp::UpdateWaypoint(wp));
        Ok(())
    });
    m.add_method("CalculateNewWaypoint", move |_, e, ()| {
        op(e, NpcOp::CalculateNewWaypoint);
        Ok(())
    });
    m.add_method("NextGuardPosition", move |_, e, ()| {
        op(e, NpcOp::NextGuardPosition);
        Ok(())
    });
    m.add_method(
        "SetSimpleRoamBox",
        move |_, e, (size, distance, delay): (f32, Option<f32>, Option<u32>)| {
            op(
                e,
                NpcOp::SetSimpleRoamBox {
                    size,
                    distance: distance.unwrap_or(0.0),
                    delay: delay.unwrap_or(0),
                },
            );
            Ok(())
        },
    );
    m.add_method(
        "ScaleNPC",
        move |_, e, (level, override_sa): (u8, Option<bool>)| {
            op(
                e,
                NpcOp::ScaleNpc {
                    level,
                    override_special_abilities: override_sa.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    m.add_method("SetSwarmTarget", move |_, e, target: i32| {
        op(e, NpcOp::SetSwarmTarget(target));
        Ok(())
    });
    m.add_method("StartSwarmTimer", move |_, e, ms: u32| {
        op(e, NpcOp::StartSwarmTimer(ms));
        Ok(())
    });
    m.add_method("SetTaunting", move |_, e, on: bool| {
        op(e, NpcOp::SetTaunting(on));
        Ok(())
    });
    m.add_method("ReloadSpells", move |_, e, ()| {
        op(e, NpcOp::ReloadSpells);
        Ok(())
    });
    m.add_method("PickPocket", move |_, e, thief: Option<AnyUserData>| {
        let t = other(thief);
        if t.kind == EntKind::Client {
            op(e, NpcOp::PickPocket(t.id));
        }
        Ok(())
    });
    m.add_method(
        "DoClassAttacks",
        move |_, e, target: Option<AnyUserData>| {
            let t = other(target);
            if t.kind != EntKind::Null {
                op(e, NpcOp::DoClassAttacks(t.id));
            }
            Ok(())
        },
    );
    m.add_method(
        "NPCSpecialAttacks",
        move |_, e, (letters, perm, reset, remove): (String, i32, Option<bool>, Option<bool>)| {
            op(
                e,
                NpcOp::SpecialAttacks {
                    letters,
                    perm,
                    reset: reset.unwrap_or(true),
                    remove: remove.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    m.add_method("IsTaunting", |_, e, ()| {
        Ok(crate::api::info(e).is_some_and(|i| i.taunting))
    });
}
