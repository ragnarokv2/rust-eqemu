//! The `Lua_Mob` / `Lua_Client` / `Lua_NPC` methods added after the first wave (see api.rs): reads of the
//! snapshot and of the live zone (`MobQuery`), and the state changes (`MobOp`).

use mlua::{AnyUserData, UserDataMethods};

use crate::api::{info, kind_of, mk, null};
use crate::bindings::Ent;
use crate::host::{
    BuffFadeKind, CorpseOp, EntKind, EntRef, HostAction, ItemVal, MobOp, MobQuery,
    STATE_MELEE_DISABLED,
};
use crate::item_fields::ITEM_FIELDS;

/// The entity `o` of an `AnyUserData` argument (a null object when it is none).
fn target(o: Option<AnyUserData>) -> EntRef {
    o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
        .unwrap_or_else(null)
}

/// `Mob::MobAngle(other, ourx, oury)`: the angle at `other` (x, y, z, heading) toward the point.
#[allow(clippy::approx_constant)] // the C++ uses 3.1415
fn mob_angle(pos: [f32; 4], ourx: f32, oury: f32) -> f32 {
    let (mobx, moby) = (-pos[0], pos[1]);
    let mut heading = pos[3] * 360.0 / 512.0;
    heading += if heading < 270.0 { 90.0 } else { -270.0 };
    let heading = heading * 3.1415 / 180.0;
    let (vx, vy) = (mobx + 10.0 * heading.cos(), moby + 10.0 * heading.sin());
    let len = ((-ourx - mobx).powi(2) + (oury - moby).powi(2)).sqrt();
    let dotp = ((vx - mobx) * (-ourx - mobx) + (vy - moby) * (oury - moby)) / (10.0 * len);
    if dotp > 1.0 {
        0.0
    } else if dotp < -1.0 {
        180.0
    } else {
        dotp.acos() * 180.0 / 3.1415
    }
}

/// `GetItemStatValue`'s identifier against an item field name: the lower-cased name with the `_` of
/// `Click_Effect` and its kind dropped (`CastTime_` keeps its own).
/// InventoryProfile::GetItemStatValue (Mob:GetItemStat, eq.get_item_stat): the item's field by its
/// lower-case name, 0 for none
pub(crate) fn item_stat(host: &dyn crate::host::QuestHost, item: u32, name: &str) -> i32 {
    let want = name.to_ascii_lowercase();
    // augslot1type .. augslot6visible: AugSlotType[0..5] / AugSlotVisible[0..5], not properties of Lua_Item
    if let Some(rest) = want.strip_prefix("augslot")
        && let Some((n, kind)) = rest.split_at_checked(1)
        && let Some(slot) = n.parse::<usize>().ok().filter(|n| (1..=6).contains(n))
        && matches!(kind, "type" | "visible")
    {
        let field = format!(
            "AugSlot{}:{}",
            if kind == "type" { "Type" } else { "Visible" },
            slot - 1
        );
        return match host.item_field(item, &field) {
            Some(ItemVal::Int(n)) => n as i32,
            _ => 0,
        };
    }
    let Some(field) = ITEM_FIELDS.iter().find(|f| stat_name(f) == want) else {
        return 0;
    };
    match host.item_field(item, field) {
        Some(ItemVal::Int(n)) => n as i32,
        Some(ItemVal::Float(f)) => f as i32,
        Some(ItemVal::Bool(b)) => i32::from(b),
        // IDFile answers its number: the text after the two letters
        Some(ItemVal::Str(s)) if want == "idfile" => {
            s.get(2..).and_then(|t| t.parse().ok()).unwrap_or(0)
        }
        _ => 0,
    }
}

fn stat_name(field: &str) -> String {
    let l = field.to_ascii_lowercase();
    if l.ends_with('_') {
        l
    } else {
        l.replace('_', "")
    }
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // Mob::BuffCount([beneficial = true[, detrimental = true]])
    m.add_method(
        "BuffCount",
        |_, e, (ben, det): (Option<bool>, Option<bool>)| {
            let (ben, det) = (ben.unwrap_or(true), det.unwrap_or(true));
            Ok(info(e).map_or(0, |i| {
                i.buffs
                    .iter()
                    .filter(|(spell, _)| {
                        let b = e.host.spell_is_beneficial(u32::from(*spell));
                        *spell != 0 && ((ben && b) || (det && !b))
                    })
                    .count() as u32
            }))
        },
    );
    // Mob::BehindMob([other[, x[, y]]]): the angle at `other` from (x, y) (0, 0 when left out) is over 90
    m.add_method(
        "BehindMob",
        |_, e, (o, x, y): (Option<AnyUserData>, Option<f32>, Option<f32>)| {
            let t = target(o);
            if t.kind == EntKind::Null || t.id == e.r.id {
                return Ok(true);
            }
            Ok(e.host
                .mob(t.id)
                .is_some_and(|i| mob_angle(i.pos, x.unwrap_or(0.0), y.unwrap_or(0.0)) > 90.0))
        },
    );
    m.add_method("CombatRange", |_, e, o: Option<AnyUserData>| {
        let t = target(o);
        Ok(e.r.kind != EntKind::Null
            && t.kind != EntKind::Null
            && e.host.mob_query(e.r.id, MobQuery::CombatRange(t.id)) != 0)
    });
    // Mob::FindType(type[, offensive = false[, threshold = 100]])
    m.add_method(
        "FindType",
        |_, e, (kind, offensive, threshold): (i64, Option<bool>, Option<i64>)| {
            Ok(e.r.kind != EntKind::Null
                && e.host.mob_query(
                    e.r.id,
                    MobQuery::FindType {
                        kind: kind as u16,
                        offensive: offensive.unwrap_or(false),
                        threshold: threshold.unwrap_or(100) as u16,
                    },
                ) != 0)
        },
    );
    // Entity::CastToCorpse / CastToDoor / CastToObject: a corpse is itself, anything else is the null object
    m.add_method("CastToCorpse", |lua, e, ()| {
        mk(
            lua,
            &e.host,
            if e.r.kind == EntKind::Corpse {
                e.r
            } else {
                null()
            },
        )
    });
    m.add_method("CastToDoor", |lua, e, ()| {
        crate::data_api::door_object(lua, &e.host, 0)
    });
    m.add_method("CastToObject", |lua, e, ()| {
        crate::object_api::object(lua, &e.host, 0)
    });
    // Client::AddCrystals(radiant, ebon): both counts go up (the unsigned arguments are never negative)
    m.add_method("AddCrystals", |_, e, (radiant, ebon): (u32, u32)| {
        if e.r.kind == EntKind::Client {
            for (key, n) in [("AddRadiantCrystals", radiant), ("AddEbonCrystals", ebon)] {
                if n != 0 {
                    e.host.act(HostAction::MobOp {
                        id: e.r.id,
                        op: MobOp::Set {
                            key,
                            args: [f64::from(n), 0.0, 0.0, 0.0],
                        },
                    });
                }
            }
        }
        Ok(())
    });
    // NPC::GetSpawn(): the spawn point the NPC came from (id 0 for none); GetSpawnKillCount(): its kills
    m.add_method("GetSpawn", |lua, e, ()| {
        let id = if e.r.kind == EntKind::Npc {
            info(e).map_or(0, |i| i.spawn_point_id)
        } else {
            0
        };
        lua.create_userdata(crate::api::Spawn {
            host: e.host.clone(),
            id,
        })
    });
    // NPC::GetSpawnKillCount: the kill count of the NPC's spawn2 (0 without one)
    m.add_method("GetSpawnKillCount", |_, e, ()| {
        let id = if e.r.kind == EntKind::Npc {
            info(e).map_or(0, |i| i.spawn_point_id)
        } else {
            0
        };
        Ok(if id == 0 {
            0
        } else {
            e.host.spawn_info(id).map_or(0, |s| s.kill_count)
        })
    });
    // NPC::SendPayload is the NPC case
    // SendPayload(payload_id, payload_value): EVENT_PAYLOAD of the NPC or the client
    m.add_method(
        "SendPayload",
        |_, e, (payload_id, value): (i32, Option<String>)| send_payload(e, payload_id, value),
    );
    // Mob::TryMoveAlong(distance, angle[, send])
    m.add_method(
        "TryMoveAlong",
        |_, e, (distance, angle, _send): (f32, f32, Option<bool>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::TryMoveAlong { distance, angle },
                });
            }
            Ok(())
        },
    );
    // Mob::DoMeleeSkillAttackDmg(other, weapon_damage, skill[, chance_mod = 0[, focus = 0[, can_riposte = false]]])
    #[allow(clippy::type_complexity)]
    m.add_method(
        "DoMeleeSkillAttackDmg",
        |_,
         e,
         (o, weapon_damage, skill, chance_mod, focus, can_riposte): (
            Option<AnyUserData>,
            i32,
            i32,
            Option<i32>,
            Option<i32>,
            Option<bool>,
        )| {
            let t = target(o);
            if e.r.kind != EntKind::Null && t.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::MeleeSkillAttack {
                        target: t.id,
                        weapon_damage,
                        skill,
                        chance_mod: chance_mod.unwrap_or(0),
                        focus: focus.unwrap_or(0),
                        can_riposte: can_riposte.unwrap_or(false),
                    },
                });
            }
            Ok(())
        },
    );
    // Mob::ProjectileAnimation(to, item_id[, is_arrow[, speed[, angle[, tilt[, arc]]]]])
    #[allow(clippy::type_complexity)]
    m.add_method(
        "ProjectileAnimation",
        |_,
         e,
         (o, item_id, is_arrow, speed, angle, tilt, arc): (
            Option<AnyUserData>,
            u32,
            Option<bool>,
            Option<f32>,
            Option<f32>,
            Option<f32>,
            Option<f32>,
        )| {
            let t = target(o);
            if e.r.kind != EntKind::Null && t.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::ProjectileAnimation {
                        to: t.id,
                        item_id,
                        is_arrow: is_arrow.unwrap_or(false),
                        speed: speed.unwrap_or(0.0),
                        angle: angle.unwrap_or(0.0),
                        tilt: tilt.unwrap_or(0.0),
                        arc: arc.unwrap_or(0.0),
                    },
                });
            }
            Ok(())
        },
    );
    // Mob::AttackAnimation(hand, weapon): the swing's animation goes out, the answer is the skill of the weapon
    // (an NPC without a common weapon: 1H Blunt; a client: Hand to Hand). shortcut: the dual wield animation of
    // two same delay weapons (GetDualWieldingSameDelayWeapons) is not drawn.
    m.add_method(
        "AttackAnimation",
        |_, e, (hand, weapon): (i32, Option<AnyUserData>)| {
            if e.r.kind == EntKind::Null {
                return Ok(0);
            }
            let id = weapon
                .and_then(|w| {
                    w.borrow::<crate::api::ItemInst>()
                        .ok()
                        .and_then(|i| i.info.clone())
                })
                .map_or(0, |i| i.id);
            let num = |f: &str| match e.host.item_field(id, f) {
                Some(crate::host::ItemVal::Int(v)) => Some(v),
                _ => None,
            };
            let common = id != 0 && num("ItemClass") == Some(0);
            // (skill, animation): anim1HWeapon 5, anim2HSlashing 3, anim1HPiercing 2, anim2HWeapon 4,
            // animHand2Hand 8, animDualWield 6
            let (skill, mut anim) = if common {
                match num("ItemType").unwrap_or(-1) {
                    0 => (1, 5),
                    1 => (3, 3),
                    2 => (36, 2),
                    3 => (0, 5),
                    4 => {
                        let classic =
                            e.host.rule("Combat:Classic2HBAnimation").as_deref() == Some("true");
                        (2, if classic { 4 } else { 3 })
                    }
                    35 => (77, 4),
                    _ => (28, 8),
                }
            } else if e.r.kind == EntKind::Npc {
                (0, 5)
            } else {
                (28, 8)
            };
            // EQ::invslot::slotSecondary
            if hand == 14 {
                anim = 6;
            }
            e.host.act(HostAction::DoAnim {
                id: e.r.id,
                anim,
                speed: 0,
            });
            Ok(skill)
        },
    );
    // DoArcheryAttackDmg(other[, range_weapon[, ammo[, weapon_damage[, chance_mod[, focus]]]]]) (ItemInsts) and
    // DoThrowingAttackDmg(other[, range_weapon[, item[, ...]]]) (an ItemInst and an Item)
    for (name, throwing) in [("DoArcheryAttackDmg", false), ("DoThrowingAttackDmg", true)] {
        #[allow(clippy::type_complexity)]
        m.add_method(
            name,
            move |_,
                  e,
                  (o, range, ammo, weapon_damage, chance_mod, focus): (
                Option<AnyUserData>,
                Option<AnyUserData>,
                Option<AnyUserData>,
                Option<i32>,
                Option<i32>,
                Option<i32>,
            )| {
                let id_of = |u: Option<AnyUserData>| {
                    u.map_or(0, |u| {
                        u.borrow::<crate::api::ItemInst>()
                            .ok()
                            .and_then(|i| i.info.as_ref().map(|i| i.id))
                            .or_else(|| u.borrow::<crate::item_api::Item>().ok().map(|i| i.id))
                            .unwrap_or(0)
                    })
                };
                let t = target(o);
                if e.r.kind != EntKind::Null && t.kind != EntKind::Null {
                    e.host.act(HostAction::MobOp {
                        id: e.r.id,
                        op: MobOp::RangedAttackDmg {
                            target: t.id,
                            throwing,
                            range_id: id_of(range),
                            ammo_id: id_of(ammo),
                            weapon_damage: weapon_damage.unwrap_or(0),
                            chance_mod: chance_mod.unwrap_or(0),
                            focus: focus.unwrap_or(0),
                        },
                    });
                }
                Ok(())
            },
        );
    }
    // the reads that are worked out on the zone's live state (a roll, the numhits of a focus): MobQuery
    let ask = |e: &Ent, q: MobQuery| {
        if e.r.kind == EntKind::Null {
            0
        } else {
            e.host.mob_query(e.r.id, q)
        }
    };
    let ent = |o: Option<AnyUserData>| target(o).id;
    // GetActSpellDamage(spell, value[, target]) / GetActDoTDamage(spell, value, target[, from_buff_tic]) /
    // GetActSpellHealing(spell, value[, target[, from_buff_tic]]). shortcut: from_buff_tic is not passed on
    // (the DoT counts as a tick, the heal as a direct one)
    for name in ["GetActSpellDamage", "GetActDoTDamage", "GetActSpellHealing"] {
        m.add_method(
            name,
            move |_, e, (spell, value, t, _tic): (u32, i64, Option<AnyUserData>, Option<bool>)| {
                let target = ent(t);
                Ok(ask(
                    e,
                    match name {
                        "GetActSpellDamage" => MobQuery::ActSpellDamage {
                            spell,
                            value,
                            target,
                        },
                        "GetActDoTDamage" => MobQuery::ActDotDamage {
                            spell,
                            value,
                            target,
                        },
                        _ => MobQuery::ActSpellHealing {
                            spell,
                            value,
                            target,
                        },
                    },
                ))
            },
        );
    }
    m.add_method(
        "GetActReflectedSpellDamage",
        move |_, e, (spell, value, effectiveness): (u32, i64, i32)| {
            Ok(ask(
                e,
                MobQuery::ActReflectedSpellDamage {
                    spell,
                    value,
                    effectiveness,
                },
            ))
        },
    );
    m.add_method("GetActSpellCost", move |_, e, (spell, cost): (u32, i32)| {
        Ok(ask(e, MobQuery::ActSpellCost { spell, cost }))
    });
    m.add_method(
        "CheckAggroAmount",
        move |_, e, (spell, is_proc): (u32, Option<bool>)| {
            let is_proc = is_proc.unwrap_or(false);
            Ok(ask(e, MobQuery::CheckAggroAmount { spell, is_proc }))
        },
    );
    m.add_method(
        "CheckHealAggroAmount",
        move |_, e, (spell, heal): (u32, Option<u32>)| {
            let heal = i64::from(heal.unwrap_or(0));
            Ok(ask(e, MobQuery::CheckHealAggroAmount { spell, heal }))
        },
    );
    m.add_method(
        "IsImmuneToSpell",
        move |_, e, (spell, caster): (u32, Option<AnyUserData>)| {
            let caster = ent(caster);
            Ok(ask(e, MobQuery::IsImmuneToSpell { spell, caster }) != 0)
        },
    );
    // ResistSpell(resist_type, spell, caster[, use_resist_override[, resist_override[, charisma_check]]])
    #[allow(clippy::type_complexity)]
    m.add_method(
        "ResistSpell",
        move |_,
              e,
              (resist_type, spell, caster, use_override, resist_override, charisma): (
            u8,
            u32,
            Option<AnyUserData>,
            Option<bool>,
            Option<i32>,
            Option<bool>,
        )| {
            if e.r.kind == EntKind::Null {
                return Ok(0.0);
            }
            let bits = ask(
                e,
                MobQuery::ResistSpell {
                    resist_type,
                    spell,
                    caster: ent(caster),
                    use_resist_override: use_override.unwrap_or(false),
                    resist_override: resist_override.unwrap_or(0),
                    charisma_check: charisma.unwrap_or(false),
                },
            );
            Ok(f64::from(f32::from_bits(bits as u32)))
        },
    );
    m.add_method(
        "TryFinishingBlow",
        move |_, e, (defender, damage): (Option<AnyUserData>, i64)| {
            let defender = ent(defender);
            Ok(ask(e, MobQuery::TryFinishingBlow { defender, damage }) != 0)
        },
    );
    // Client::UseDiscipline(spell_id, target_id): false when the client may not use it now; else the
    // discipline is cast at the target (its reuse timer starts with the cast)
    m.add_method("UseDiscipline", move |_, e, (spell, target): (u32, u32)| {
        // Lua_Merc::UseDiscipline: Merc::UseDiscipline checks and casts in one call, the host's answer is its result
        if e.r.kind == EntKind::Npc && e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0) {
            return Ok(ask(e, MobQuery::UseDiscipline { spell, target }) != 0);
        }
        crate::api::client_only(e, "UseDiscipline")?;
        let ok = ask(e, MobQuery::UseDiscipline { spell, target }) != 0;
        if ok {
            e.host.act(crate::host::HostAction::MobOp {
                id: e.r.id,
                op: crate::MobOp::Set {
                    key: "UseDiscipline",
                    args: [f64::from(spell), f64::from(target), 0.0, 0.0],
                },
            });
        }
        Ok(ok)
    });
    m.add_method(
        "GetFcDamageAmtIncoming",
        move |_, e, (caster, spell): (Option<AnyUserData>, u32)| {
            let caster = ent(caster);
            Ok(ask(e, MobQuery::FcDamageAmtIncoming { caster, spell }))
        },
    );
    m.add_method(
        "GetWeaponDamage",
        move |_, e, (against, weapon): (Option<AnyUserData>, Option<AnyUserData>)| {
            let item_id = weapon
                .and_then(|w| {
                    w.borrow::<crate::api::ItemInst>()
                        .ok()
                        .and_then(|i| i.info.as_ref().map(|i| i.id))
                })
                .unwrap_or(0);
            let against = ent(against);
            Ok(ask(e, MobQuery::WeaponDamage { against, item_id }))
        },
    );
    // SpellEffect(caster, spell_id, partial)
    m.add_method(
        "SpellEffect",
        |_, e, (caster, spell, partial): (Option<AnyUserData>, u32, f64)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SpellEffect {
                        caster: target(caster).id,
                        spell,
                        partial: partial as f32,
                    },
                });
            }
            Ok(())
        },
    );
    // NPC::SetNPCFactionID(id)
    m.add_method("SetNPCFactionID", |_, e, id: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetNpcFaction(id),
            });
        }
        Ok(())
    });
    // Mob::GetHateDamageTop(other): the one on the hate list with the most damage
    m.add_method("GetHateDamageTop", |lua, e, _o: Option<AnyUserData>| {
        let id = if e.r.kind == EntKind::Null {
            0
        } else {
            e.host.mob_query(e.r.id, MobQuery::HateDamageTop) as u32
        };
        mk(lua, &e.host, kind_of(&e.host, id))
    });
    // Mob::GetItemStat(item_id, identifier): the item's field by its lower-case name (0 for none)
    m.add_method("GetItemStat", |_, e, (item, name): (u32, String)| {
        Ok(item_stat(&*e.host, item, &name))
    });

    let op = |e: &Ent, op: MobOp| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp { id: e.r.id, op });
        }
    };
    // ---- Lua_Corpse (a corpse reads as the defaults for anything else) ----
    let corpse = |e: &Ent| {
        (e.r.kind == EntKind::Corpse)
            .then(|| e.host.corpse_info(e.r.id))
            .flatten()
    };
    let cop = |e: &Ent, op: CorpseOp| {
        if e.r.kind == EntKind::Corpse {
            e.host.act(HostAction::CorpseOp { id: e.r.id, op });
        }
    };
    m.add_method("GetCharID", move |_, e, ()| {
        Ok(corpse(e).map_or(0, |c| c.char_id))
    });
    m.add_method("GetDBID", move |_, e, ()| {
        Ok(corpse(e).map_or(0, |c| c.db_id))
    });
    m.add_method("GetOwnerName", move |_, e, ()| {
        Ok(corpse(e).map_or(String::new(), |c| c.owner))
    });
    m.add_method("GetDecayTime", move |_, e, ()| {
        Ok(corpse(e).map_or(0, |c| c.decay_ms))
    });
    m.add_method("IsRezzed", move |_, e, ()| {
        Ok(corpse(e).is_some_and(|c| c.rezzed))
    });
    m.add_method("IsLocked", move |_, e, ()| {
        Ok(corpse(e).is_some_and(|c| c.locked))
    });
    m.add_method("IsEmpty", move |_, e, ()| {
        Ok(corpse(e).is_some_and(|c| c.empty))
    });
    m.add_method("CountItems", move |_, e, ()| {
        Ok(corpse(e).map_or(0, |c| c.items.len() as u32))
    });
    // GetWornItem(equip_slot): the item worn in that slot of the NPC it came from
    m.add_method("GetWornItem", move |_, e, slot: i16| {
        Ok(corpse(e)
            .and_then(|c| c.items.iter().find(|i| i.1 == slot).map(|i| i.0))
            .unwrap_or(0))
    });
    m.add_method("GetItemIDBySlot", move |_, e, slot: u16| {
        Ok(corpse(e)
            .and_then(|c| c.items.iter().find(|i| i.2 == slot).map(|i| i.0))
            .unwrap_or(0))
    });
    m.add_method("GetFirstSlotByItemID", move |_, e, item: u32| {
        Ok(corpse(e)
            .and_then(|c| c.items.iter().find(|i| i.0 == item).map(|i| i.2))
            .unwrap_or(0))
    });
    // GetLootList: a list with `entries` (an iterable) of the item ids; an NPC's (NPCLootList, `NPC::GetLootList`)
    // names each item once
    m.add_method("GetLootList", move |lua, e, ()| {
        let t = lua.create_table()?;
        let entries = lua.create_table()?;
        let ids: Vec<u32> = if e.r.kind == crate::host::EntKind::Npc {
            let mut ids = vec![];
            for (id, _) in e
                .host
                .mob(e.r.id)
                .map(|m| m.loot.clone())
                .unwrap_or_default()
            {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            ids
        } else {
            corpse(e)
                .map(|c| c.items)
                .unwrap_or_default()
                .into_iter()
                .map(|i| i.0)
                .collect()
        };
        for (i, id) in ids.into_iter().enumerate() {
            entries.set(i + 1, id)?;
        }
        crate::api::iterable(lua, &entries)?;
        t.set("entries", entries)?;
        Ok(t)
    });
    m.add_method("CanMobLoot", move |_, e, char_id: u32| {
        Ok(corpse(e).is_some_and(|c| c.looters.is_empty() || c.looters.contains(&char_id)))
    });
    m.add_method("Lock", move |_, e, ()| {
        cop(e, CorpseOp::Lock(true));
        Ok(())
    });
    m.add_method("UnLock", move |_, e, ()| {
        cop(e, CorpseOp::Lock(false));
        Ok(())
    });
    m.add_method("Bury", move |_, e, ()| {
        cop(e, CorpseOp::Bury);
        Ok(())
    });
    // Summon(client[, spell[, check_distance]]): the answer of the C++ is not known when the call returns
    m.add_method(
        "Summon",
        move |_, e, (who, spell, check): (Option<AnyUserData>, Option<bool>, Option<bool>)| {
            let Some(c) = who
                .and_then(|w| w.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind == EntKind::Client)
            else {
                return Ok(false);
            };
            cop(
                e,
                CorpseOp::Summon {
                    client: c.id,
                    spell: spell.unwrap_or(false),
                    check_distance: check.unwrap_or(true),
                },
            );
            Ok(true)
        },
    );
    m.add_method("SetDecayTimer", move |_, e, ms: u32| {
        cop(e, CorpseOp::SetDecayTimer(ms));
        Ok(())
    });
    m.add_method("ResetDecayTimer", move |_, e, ()| {
        cop(e, CorpseOp::ResetDecayTimer);
        Ok(())
    });
    m.add_method(
        "SetCash",
        move |_, e, (copper, silver, gold, platinum): (u32, u32, u32, u32)| {
            cop(
                e,
                CorpseOp::SetCash {
                    copper,
                    silver,
                    gold,
                    platinum,
                },
            );
            Ok(())
        },
    );
    m.add_method("RemoveCash", move |_, e, ()| {
        cop(e, CorpseOp::RemoveCash);
        Ok(())
    });
    m.add_method(
        "RemoveItemByID",
        move |_, e, (item_id, quantity): (u32, Option<u32>)| {
            cop(
                e,
                CorpseOp::RemoveItemById {
                    item_id,
                    quantity: quantity.unwrap_or(0),
                },
            );
            Ok(())
        },
    );
    m.add_method("ResetLooter", move |_, e, ()| {
        cop(e, CorpseOp::ResetLooter);
        Ok(())
    });
    m.add_method("AddLooter", move |_, e, who: Option<AnyUserData>| {
        if let Some(c) = who
            .and_then(|w| w.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind == EntKind::Client)
            && let Some(i) = e.host.mob(c.id)
        {
            cop(e, CorpseOp::AddLooter(i.character_id));
        }
        Ok(())
    });
    m.add_method(
        "AllowMobLoot",
        move |_, e, (who, slot): (Option<AnyUserData>, u8)| {
            if let Some(c) = who
                .and_then(|w| w.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind == EntKind::Client)
                && let Some(i) = e.host.mob(c.id)
            {
                cop(
                    e,
                    CorpseOp::AllowLooter {
                        slot,
                        char_id: i.character_id,
                    },
                );
            }
            Ok(())
        },
    );
    // Mob::Damage(from, damage, spell_id, skill[, avoidable[, buffslot[, buff_tic]]])
    #[allow(clippy::type_complexity)]
    m.add_method(
        "Damage",
        move |_,
              e,
              (from, damage, spell_id, skill, avoidable, buffslot, buff_tic): (
            Option<AnyUserData>,
            i64,
            i32,
            i32,
            Option<bool>,
            Option<i32>,
            Option<bool>,
        )| {
            op(
                e,
                MobOp::Damage {
                    from: target(from).id,
                    damage,
                    spell_id,
                    skill,
                    avoidable: avoidable.unwrap_or(true),
                    buffslot: buffslot.unwrap_or(-1),
                    buff_tic: buff_tic.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    // Mob::HealDamage(amount[, caster])
    m.add_method(
        "HealDamage",
        move |_, e, (amount, caster): (u64, Option<AnyUserData>)| {
            op(
                e,
                MobOp::HealDamage {
                    amount,
                    caster: target(caster).id,
                },
            );
            Ok(())
        },
    );
    // Mob::DamageArea*(damage[, distance]): every mob (0), the clients (1), the NPCs (2, no bots) or the bots (3) around
    for (name, filter, percent) in [
        ("DamageArea", 0u8, false),
        ("DamageAreaPercentage", 0, true),
        ("DamageAreaClients", 1, false),
        ("DamageAreaClientsPercentage", 1, true),
        ("DamageAreaNPCs", 2, false),
        ("DamageAreaNPCsPercentage", 2, true),
        ("DamageAreaBots", 3, false),
        ("DamageAreaBotsPercentage", 3, true),
    ] {
        m.add_method(name, move |_, e, (damage, distance): (i64, Option<u32>)| {
            op(
                e,
                MobOp::DamageArea {
                    damage,
                    distance: distance.unwrap_or(0),
                    filter,
                    percent,
                },
            );
            Ok(())
        });
    }
    // Client faction hits and the compass
    m.add_method(
        "SetFactionLevel2",
        |_,
         e,
         (_char, faction, _class, _race, _deity, value, temp): (
            u32,
            i32,
            i32,
            i32,
            i32,
            i32,
            i32,
        )| {
            if e.r.kind == EntKind::Client {
                e.host.act(HostAction::Faction {
                    client: e.r.id,
                    faction,
                    value,
                    temp: temp.clamp(0, 255) as u8,
                });
            }
            Ok(())
        },
    );
    m.add_method(
        "SetFactionLevel",
        |_, e, (_char, npc_faction, _class, _race, _deity): (u32, i32, i32, i32, i32)| {
            if e.r.kind == EntKind::Client {
                e.host.act(HostAction::NpcFactionHits {
                    client: e.r.id,
                    npc_faction,
                });
            }
            Ok(())
        },
    );
    m.add_method("RewardFaction", |_, e, (faction, amount): (i32, i32)| {
        if e.r.kind == EntKind::Client {
            e.host.act(HostAction::RewardFaction {
                client: e.r.id,
                faction,
                amount,
            });
        }
        Ok(())
    });
    m.add_method("ClearCompassMark", move |_, e, ()| {
        if e.r.kind == EntKind::Client {
            op(
                e,
                MobOp::MarkCompass {
                    pos: [0.0; 3],
                    count: 0,
                },
            );
        }
        Ok(())
    });
    m.add_method(
        "MarkSingleCompassLoc",
        move |_, e, (x, y, z, count): (f32, f32, f32, Option<u8>)| {
            if e.r.kind == EntKind::Client {
                op(
                    e,
                    MobOp::MarkCompass {
                        pos: [x, y, z],
                        count: count.unwrap_or(1),
                    },
                );
            }
            Ok(())
        },
    );
    // Client::Enable/DisableArea{HP,Mana,End}Regen and the three together
    for (name, which, enable) in [
        ("EnableAreaHPRegen", 0u8, true),
        ("EnableAreaManaRegen", 1, true),
        ("EnableAreaEndRegen", 2, true),
        ("EnableAreaRegens", 3, true),
        ("DisableAreaHPRegen", 0, false),
        ("DisableAreaManaRegen", 1, false),
        ("DisableAreaEndRegen", 2, false),
        ("DisableAreaRegens", 3, false),
    ] {
        m.add_method(name, move |_, e, value: Option<i32>| {
            if e.r.kind == EntKind::Client {
                op(
                    e,
                    MobOp::AreaRegen {
                        which,
                        value: enable.then(|| value.unwrap_or(0)),
                    },
                );
            }
            Ok(())
        });
    }
    // Client::PushItemOnCursor(inst) (shortcut: the SummonItem path puts it there)
    m.add_method("PushItemOnCursor", |_, e, inst: AnyUserData| {
        let item = inst.borrow::<crate::api::ItemInst>().ok().and_then(|i| {
            i.info.as_ref().map(|x| crate::host::SummonItem {
                item_id: x.id,
                charges: x.charges as i16,
                augments: std::array::from_fn(|n| {
                    i.augments.get(n).cloned().flatten().map_or(0, |a| a.id)
                }),
                attuned: false,
                to_slot: -1,
            })
        });
        match item {
            Some(it) if e.r.kind == EntKind::Client => {
                e.host.client_summon_item(e.r.id, &it);
                Ok(true)
            }
            _ => Ok(false),
        }
    });
    for (name, kind) in [
        ("BuffFadeBeneficial", BuffFadeKind::Beneficial),
        ("BuffFadeDetrimental", BuffFadeKind::Detrimental),
        ("BuffFadeSongs", BuffFadeKind::Songs),
    ] {
        m.add_method(name, move |_, e, ()| {
            op(e, MobOp::BuffFade(kind));
            Ok(())
        });
    }
    // BuffFadeBySlot(slot[, recalc_bonuses = true]) (lua_mob.cpp:2178, 2183)
    m.add_method(
        "BuffFadeBySlot",
        move |_, e, (slot, recalc): (i64, Option<bool>)| {
            if let Ok(slot) = u32::try_from(slot) {
                let kind = if recalc.unwrap_or(true) {
                    BuffFadeKind::Slot(slot)
                } else {
                    BuffFadeKind::SlotNoRecalc(slot)
                };
                op(e, MobOp::BuffFade(kind));
            }
            Ok(())
        },
    );
    m.add_method(
        "BuffFadeDetrimentalByCaster",
        move |_, e, caster: Option<AnyUserData>| {
            let c = target(caster);
            if c.kind != EntKind::Null {
                op(e, MobOp::BuffFade(BuffFadeKind::DetrimentalByCaster(c.id)));
            }
            Ok(())
        },
    );
    // Mob::GetBuffSpellIDs
    // GetBuffSpellIDs: the spell of every buff, in slot order
    m.add_method("GetBuffSpellIDs", |lua, e, ()| {
        let t = lua.create_table()?;
        for (n, (spell, _)) in info(e)
            .map(|i| i.buffs.clone())
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            t.set(n + 1, spell)?;
        }
        Ok(t)
    });
    m.add_method("SetDisableMelee", move |_, e, on: bool| {
        op(e, MobOp::SetDisableMelee(on));
        Ok(())
    });
    m.add_method("IsMeleeDisabled", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.state & STATE_MELEE_DISABLED != 0))
    });
    m.add_method("AddNimbusEffect", move |_, e, effect: i32| {
        op(e, MobOp::Nimbus { effect, add: true });
        Ok(())
    });
    m.add_method("RemoveNimbusEffect", move |_, e, effect: i32| {
        op(e, MobOp::Nimbus { effect, add: false });
        Ok(())
    });
    m.add_method("RemoveAllNimbusEffects", move |_, e, ()| {
        op(e, MobOp::RemoveAllNimbus);
        Ok(())
    });
    for (name, i) in [
        ("GetNimbusEffect1", 0),
        ("GetNimbusEffect2", 1),
        ("GetNimbusEffect3", 2),
    ] {
        m.add_method(name, move |_, e, ()| Ok(info(e).map_or(0, |m| m.nimbus[i])));
    }
}

/// `SendPayload(payload_id, payload_value)`: EVENT_PAYLOAD of the NPC (a bot too: `Bot::SendPayload`) or the client.
pub(crate) fn send_payload(
    e: &crate::bindings::Ent,
    payload_id: i32,
    value: Option<String>,
) -> mlua::Result<()> {
    let kind = match e.r.kind {
        crate::host::EntKind::Npc => 0,
        crate::host::EntKind::Client => 1,
        _ => return Ok(()),
    };
    e.host.act(crate::host::HostAction::Payload {
        kind,
        id: e.r.id,
        payload_id,
        value: value.unwrap_or_default(),
    });
    Ok(())
}
