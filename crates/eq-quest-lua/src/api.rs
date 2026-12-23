//! The broader Lua surface (zone/lua_mob.cpp, lua_client.cpp, lua_npc.cpp, lua_entity_list.cpp,
//! lua_general.cpp): the Mob/Client/NPC methods and `eq.*` functions the converted quests call most.
//! Reads come from the host's `mob_info` snapshot; changes are `HostAction`s the zone applies after the
//! event returns. A call on a null object returns the type's default, a Client-only method on an NPC
//! is the luabind "nil value" error, like `bindings.rs`.
//!
//! Mob:    GetX GetY GetZ GetHeading GetCleanName ID GetMaxHP GetHPRatio GetRace GetClass GetGender
//!         GetBodyType GetSize GetTarget IsClient IsNPC IsPet IsEngaged IsCorpse CastToClient CastToNPC
//!         CastToMob GetOwner GetHateTop GetHateRandom CountHateList WipeHateList AddToHateList
//!         CalculateDistance GetGrid GetSpawnPointX/Y/Z/H Depop SetHP SetLevel GMMove MoveTo CastSpell
//!         SetAppearance Signal SignalNPC
//! Client: GetGM CharacterID AccountID MovePC GiveCash QuestReward Faction Ding HasItem GotoBind
//! eq:     spawn2 unique_spawn depop depop_all depop_with_timer signal ChooseRandom get_entity_list
//!         say_link silent_say_link set_global get_qglobals delete_global zone_emote world_emote
//!         set_next_hp_event set_next_inc_hp_event get_zone_* debug seconds get_rule split commify
//!         stop_all_timers has_timer attack move_to is_npc_spawned
//! EntityList: GetMobByNpcTypeID IsMobSpawnedByNpcTypeID GetNPCByNPCTypeID GetClientByID GetClientByName
//!         GetNPCList GetClientList GetRandomClient
//! ItemInst: GetID GetCharges GetName IsStackable

use crate::Inner;
use crate::bindings::Ent;
use crate::host::{
    DataCall, EntKind, EntRef, HostAction, ItemInfo, ItemVal, MobInfo, MobOp, QuestHost, SpawnOp,
};
use mlua::{AnyUserData, Lua, UserData, UserDataMethods, Value, Variadic};
use std::rc::{Rc, Weak};

/// `Lua_Spawn`: a spawn point by its spawn2 id
pub(crate) struct Spawn {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
}

impl UserData for Spawn {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        // GetSpawnByID answers a null spawn for a point the zone does not have
        f.add_field_method_get("valid", |_, s| Ok(s.host.spawn_info(s.id).is_some()));
        f.add_field_method_get("null", |_, s| Ok(s.host.spawn_info(s.id).is_none()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Spawn"], key)
        });
        m.add_method("GetID", |_, s, ()| Ok(s.id));
        // the getters read the zone's spawn point; a point that is not there answers 0
        macro_rules! read {
            ($name:literal, |$i:ident| $body:expr) => {
                m.add_method($name, |_, s, ()| {
                    Ok(s.host
                        .spawn_info(s.id)
                        .map_or_else(Default::default, |$i| $body))
                });
            };
        }
        read!("Enabled", |i| i.enabled);
        read!("GetVariance", |i| i.variance);
        read!("RespawnTimer", |i| i.respawn_time);
        read!("SpawnGroupID", |i| i.spawn_group_id);
        read!("CurrentNPCID", |i| i.current_npc_id);
        read!("GetSpawnCondition", |i| i.condition_id);
        read!("GetKillCount", |i| i.kill_count);
        read!("GetX", |i| i.pos[0]);
        read!("GetY", |i| i.pos[1]);
        read!("GetZ", |i| i.pos[2]);
        read!("GetHeading", |i| i.pos[3]);
        // Spawn2::SetTimer(duration): the point's respawn timer runs for that many ms from now
        m.add_method("SetTimer", |_, s, ms: u32| {
            s.host.act(HostAction::UpdateSpawnTimer {
                spawn2_id: s.id,
                ms,
            });
            Ok(())
        });
        for (name, op) in [
            ("SetVariance", SpawnOp::SetVariance as fn(u32) -> SpawnOp),
            ("SetRespawnTimer", SpawnOp::SetRespawnTimer),
            ("SetCurrentNPCID", SpawnOp::SetCurrentNpcId),
        ] {
            m.add_method(name, move |_, s, v: u32| {
                s.host.act(HostAction::SpawnOp {
                    spawn2_id: s.id,
                    op: op(v),
                });
                Ok(())
            });
        }
        // SetNPCPointer(npc): the point's NPC is that one
        m.add_method("SetNPCPointer", |_, s, npc: Option<AnyUserData>| {
            let id = npc
                .and_then(|n| n.borrow::<Ent>().ok().map(|e| e.r.id))
                .unwrap_or(0);
            s.host.act(HostAction::SpawnOp {
                spawn2_id: s.id,
                op: SpawnOp::SetNpcPointer(id),
            });
            Ok(())
        });
        // NPCPointerValid(): the point's `npcthis` is set (Reset, Depop and the NPC's death clear it)
        read!("NPCPointerValid", |i| i.npc_pointer);
        // Repop() / Repop(delay)
        m.add_method("Repop", |_, s, delay: Option<u32>| {
            s.host.act(HostAction::SpawnOp {
                spawn2_id: s.id,
                op: SpawnOp::Repop(delay.unwrap_or(0)),
            });
            Ok(())
        });
        for (name, op) in [
            ("Depop", SpawnOp::Depop),
            ("Reset", SpawnOp::Reset),
            ("ForceDespawn", SpawnOp::ForceDespawn),
            ("Enable", SpawnOp::Enable(true)),
            ("Disable", SpawnOp::Enable(false)),
            ("LoadGrid", SpawnOp::LoadGrid),
        ] {
            m.add_method(name, move |_, s, ()| {
                s.host.act(HostAction::SpawnOp {
                    spawn2_id: s.id,
                    op: op.clone(),
                });
                Ok(())
            });
        }
    }
}

/// `Group:/Raid:DoesAnyMemberHaveExpeditionLockout(expedition, event[, max_check_count])`: some member of the
/// group or raid, in this zone or not, has the lockout (the count is deprecated upstream)
fn any_member_has_lockout(
    host: &Rc<dyn QuestHost>,
    raid: bool,
    id: u32,
    expedition: &str,
    event: &str,
) -> bool {
    id != 0
        && host
            .data_call(DataCall::MembersHaveDzLockout {
                raid,
                id,
                expedition: expedition.to_string(),
                event: event.to_string(),
            })
            .as_deref()
            == Some("1")
}

/// `Lua_Raid`: the raid the zone sent with the client (id 0 = a null raid)
pub(crate) struct Raid {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
    pub(crate) members: Vec<(String, u32, u32)>,
}

impl UserData for Raid {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, r| Ok(r.id != 0));
        f.add_field_method_get("null", |_, r| Ok(r.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Raid"], key)
        });
        crate::group_api::add_raid_methods(m);
        crate::group_api::add_raid_actions(m);
        // Lua_Raid::BalanceHP(penalty, group_id) calls Raid::BalanceHP without a caster, which
        // returns at once: nothing happens.
        m.add_method("BalanceHP", |_, _, _: (i32, u32)| Ok(()));
        m.add_method("GetID", |_, r, ()| Ok(r.id));
        m.add_method(
            "DoesAnyMemberHaveExpeditionLockout",
            |_, r, (expedition, event, _max): (String, String, Option<i32>)| {
                Ok(any_member_has_lockout(
                    &r.host,
                    true,
                    r.id,
                    &expedition,
                    &event,
                ))
            },
        );
        m.add_method("RaidCount", |_, r, ()| Ok(r.members.len()));
        // GroupCount(group_id)
        m.add_method("GroupCount", |_, r, g: u32| {
            Ok(r.members.iter().filter(|m| m.2 == g).count())
        });
        // GetMember(index): the member in that slot, a null object when it is not in this zone
        m.add_method("GetMember", |lua, r, i: usize| {
            let id = r.members.get(i).map_or(0, |m| m.1);
            mk(
                lua,
                &r.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&r.host, id)
                },
            )
        });
        // GetGroup(client | name): the raid group number, 0xFFFFFFFF when none
        // GetGroupNumber(member_index): the raid group of that member, -1 when none or out of range
        m.add_method("GetGroupNumber", |_, r, i: i64| {
            Ok(usize::try_from(i)
                .ok()
                .filter(|&i| i < 72)
                .and_then(|i| r.members.get(i))
                .map_or(-1, |m| if m.2 == u32::MAX { -1 } else { m.2 as i64 }))
        });
        // IsRaidMember(name | client)
        m.add_method("IsRaidMember", |_, r, who: Value| {
            let name = match who {
                Value::String(s) => s.to_str()?.to_string(),
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .and_then(|e| e.host.mob(e.r.id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(!name.is_empty() && r.members.iter().any(|m| m.0.eq_ignore_ascii_case(&name)))
        });
        // GetHighestLevel: the highest level of the members in the zone (1 for none)
        m.add_method("GetHighestLevel", |_, r, ()| {
            Ok(r.members
                .iter()
                .filter_map(|m| r.host.mob(m.1))
                .map(|i| i.level)
                .max()
                .unwrap_or(1)
                .max(1))
        });
        // GetClientByIndex(i): the client in that slot (null when out of range or elsewhere)
        m.add_method("GetClientByIndex", |lua, r, i: i64| {
            let id = usize::try_from(i)
                .ok()
                .and_then(|i| r.members.get(i))
                .map_or(0, |m| m.1);
            mk(
                lua,
                &r.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&r.host, id)
                },
            )
        });
        // TeleportRaid(sender, zone, instance, x, y, z, h) and TeleportGroup(..., group_id)
        for name in ["TeleportRaid", "TeleportGroup"] {
            m.add_method(
                name,
                move |_,
                      r,
                      (sender, zone_id, instance_id, x, y, z, h, group): (
                    Option<AnyUserData>,
                    u32,
                    u32,
                    f32,
                    f32,
                    f32,
                    f32,
                    Option<u32>,
                )| {
                    // Raid::TeleportRaid / TeleportGroup move every client of the raid (group), the sender
                    // too (unlike Group::TeleportGroup)
                    let _ = sender;
                    for m in r
                        .members
                        .iter()
                        .filter(|m| m.1 != 0 && (name == "TeleportRaid" || group == Some(m.2)))
                    {
                        if r.host
                            .mob(m.1)
                            .is_some_and(|i| i.kind == Some(EntKind::Client))
                        {
                            r.host.act(HostAction::MovePcInstance {
                                client: m.1,
                                zone_id,
                                instance_id,
                                pos: [x, y, z, h],
                            });
                        }
                    }
                    Ok(())
                },
            );
        }
        m.add_method("GetGroup", |_, r, who: Value| {
            let name = match who {
                Value::String(s) => s.to_str()?.to_string(),
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .and_then(|e| e.host.mob(e.r.id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(r.members
                .iter()
                .find(|m| m.0.eq_ignore_ascii_case(&name))
                .map_or(u32::MAX, |m| m.2))
        });
    }
}

/// `Lua_Group`: the members the zone sent with the client
pub(crate) struct Group {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
    pub(crate) members: Vec<u32>,
}

impl UserData for Group {
    // Lua_Ptr's `null` / `valid`: GetGroup of an ungrouped client is a null group, not nil
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, g| Ok(g.id != 0));
        f.add_field_method_get("null", |_, g| Ok(g.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Group"], key)
        });
        crate::group_api::add_group_methods(m);
        m.add_method("GetID", |_, g, ()| Ok(g.id));
        m.add_method(
            "DoesAnyMemberHaveExpeditionLockout",
            |_, g, (expedition, event, _max): (String, String, Option<i32>)| {
                Ok(any_member_has_lockout(
                    &g.host,
                    false,
                    g.id,
                    &expedition,
                    &event,
                ))
            },
        );
        m.add_method("GroupCount", |_, g, ()| Ok(g.members.len()));
        // GetHighestLevel: the highest level in the zone (1 for none, as the C++)
        m.add_method("GetHighestLevel", |_, g, ()| {
            Ok(g.members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .max()
                .unwrap_or(1)
                .max(1))
        });
        // GetAverageLevel: the mean level of the members in the zone, rounded (0 for none)
        m.add_method("GetAverageLevel", |_, g, ()| {
            let levels: Vec<i32> = g
                .members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .collect();
            Ok(if levels.is_empty() {
                0
            } else {
                (f64::from(levels.iter().sum::<i32>()) / levels.len() as f64 + 0.5) as u32
            })
        });
        // TeleportGroup(sender, zone_id, instance_id, x, y, z, h): every client member but the sender
        m.add_method(
            "TeleportGroup",
            |_,
             g,
             (sender, zone_id, instance_id, x, y, z, h): (
                Option<AnyUserData>,
                u32,
                u32,
                f32,
                f32,
                f32,
                f32,
            )| {
                let sender = sender
                    .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r.id))
                    .unwrap_or(0);
                for &m in g.members.iter().filter(|&&m| m != 0 && m != sender) {
                    if g.host
                        .mob(m)
                        .is_some_and(|i| i.kind == Some(EntKind::Client))
                    {
                        g.host.act(HostAction::MovePcInstance {
                            client: m,
                            zone_id,
                            instance_id,
                            pos: [x, y, z, h],
                        });
                    }
                }
                Ok(())
            },
        );
        // GetLowestLevel: the lowest level of the members in the zone (255 for none, as the C++)
        m.add_method("GetLowestLevel", |_, g, ()| {
            Ok(g.members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .min()
                .unwrap_or(255))
        });
        // GetMember(index): the member in that slot, a null object when it is not in this zone
        m.add_method("GetMember", |lua, g, i: usize| {
            let id = g.members.get(i).copied().unwrap_or(0);
            mk(
                lua,
                &g.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&g.host, id)
                },
            )
        });
        // IsGroupMember(mob) / IsGroupMember(name) (lua_group.cpp:37-44): the name form is a strcmp
        // over the group's member names, in the zone or not
        m.add_method("IsGroupMember", |_, g, o: Value| {
            Ok(match o {
                Value::String(n) => {
                    let n = n.to_str()?.to_string();
                    g.id != 0
                        && g.host
                            .mob_get_str(0, "Group:MemberNames", [f64::from(g.id), 0.0])
                            .is_some_and(|l| l.split('\n').any(|m| m == n))
                }
                Value::UserData(u) => {
                    let id = u.borrow::<Ent>().map(|e| e.r.id).unwrap_or(0);
                    id != 0 && g.members.contains(&id)
                }
                _ => false,
            })
        });
    }
}

/// `Lua_Inventory` of a client (`Client:GetInventory()`): HasItem reads the live inventory
pub(crate) struct Inventory {
    pub(crate) host: Rc<dyn QuestHost>,
    /// 0 = a null inventory (its calls answer 0, Lua_Safe_Call_Int)
    pub(crate) client: u32,
}

impl UserData for Inventory {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, i| Ok(i.client != 0));
        f.add_field_method_get("null", |_, i| Ok(i.client == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Inventory"], key)
        });
        // GetItem(slot[, bag_index]): InventoryProfile::GetItem (the int arguments cast to int16 /
        // uint8 as in the C++ call); a null instance when the slot is empty
        // the slot arithmetic (static functions of the C++ class) and the reads of the worn items
        m.add_method("CalcSlotId", |_, i, (slot, bag): (i32, Option<i32>)| {
            Ok(match bag {
                Some(b) => i.host.inventory_calc(1, slot, b),
                None => i.host.inventory_calc(0, slot, 0),
            })
        });
        for (name, kind) in [
            ("CalcBagIdx", 2u8),
            ("CalcSlotFromMaterial", 3),
            ("CalcMaterialFromSlot", 4),
        ] {
            m.add_method(name, move |_, i, a: i32| {
                Ok(i.host.inventory_calc(kind, a, 0))
            });
        }
        // GetSlotByItemInst(inst): the slot of an instance this inventory handed out (GetItem), -1 for any other.
        // shortcut: the C++ compares instance pointers, so an event's item that sits in the inventory is found
        // there too; here only an instance that came from this inventory is
        m.add_method("GetSlotByItemInst", |_, i, inst: Option<AnyUserData>| {
            let origin = inst.and_then(|u| {
                let it = u.borrow::<ItemInst>().ok()?;
                it.info.as_ref().and(it.origin)
            });
            Ok(match origin {
                Some((c, slot, bag)) if c == i.client && i.client != 0 => match bag {
                    Some(b) => i.host.inventory_calc(1, i32::from(slot), i32::from(b)),
                    None => i32::from(slot),
                },
                _ => -1,
            })
        });
        // the equipment slots are 0 ..= 22 (EQUIPMENT_BEGIN .. EQUIPMENT_END); a stack in the ammo slot counts 1
        macro_rules! worn {
            ($name:literal, |$items:ident, $id:ident| $body:expr) => {
                m.add_method($name, |_, i, $id: u32| {
                    let $items: Vec<(i16, u32, [u32; 6])> = i
                        .host
                        .mob(i.client)
                        .map(|m| {
                            m.slot_items
                                .iter()
                                .filter(|s| (0..=22).contains(&s.0))
                                .copied()
                                .collect()
                        })
                        .unwrap_or_default();
                    Ok($body)
                });
            };
        }
        worn!(
            "CountItemEquippedByID",
            |items, id| items.iter().filter(|s| s.1 == id).count() as u32
        );
        worn!("HasItemEquippedByID", |items, id| items
            .iter()
            .any(|s| s.1 == id));
        worn!("CountAugmentEquippedByID", |items, id| {
            items
                .iter()
                .flat_map(|s| s.2)
                .filter(|&a| a == id && id != 0)
                .count() as u32
        });
        worn!("HasAugmentEquippedByID", |items, id| {
            id != 0 && items.iter().any(|s| s.2.contains(&id))
        });
        // GetAugmentIDsBySlotID(slot): the six socket contents of the item there (0 for an empty one)
        m.add_method("GetAugmentIDsBySlotID", |lua, i, slot: i16| {
            let t = lua.create_table()?;
            if let Some(m) = i.host.mob(i.client)
                && let Some(s) = m.slot_items.iter().find(|s| s.0 == slot)
            {
                for (n, a) in s.2.iter().enumerate() {
                    t.set(n + 1, *a)?;
                }
            }
            Ok(t)
        });
        m.add_method("GetItem", |lua, i, (slot, bag): (i64, Option<i64>)| {
            let got = (i.client != 0)
                .then(|| {
                    i.host
                        .client_item_at(i.client, slot as i16, bag.map(|b| b as u8))
                })
                .flatten();
            lua.create_userdata(match got {
                Some(s) => ItemInst {
                    info: Some(s.item),
                    augments: s.augments,
                    origin: Some((i.client, slot as i16, bag.map(|b| b as u8))),
                    ..Default::default()
                },
                None => ItemInst::default(),
            })
        });
        // PutItem(slot, inst) / PushCursor(inst) / PopItem(slot) / SwapItem(source, destination): the raw
        // InventoryProfile calls: the live inventory changes in memory (once the event is over) and nothing is saved or
        // sent, as in the C++. The answers are those of the inventory as the event found it (a PutItem or a SwapItem
        // after an earlier one of the same event does not see it); an instance that is null answers 0.
        let inst_of = |inst: &AnyUserData| -> Option<(u32, i32, [u32; 6], bool)> {
            let i = inst.borrow::<ItemInst>().ok()?;
            let info = i.info.as_ref()?;
            Some((
                info.id,
                info.charges,
                std::array::from_fn(|n| i.augments.get(n).cloned().flatten().map_or(0, |a| a.id)),
                info.ext.as_ref().is_some_and(|x| x.attuned),
            ))
        };
        m.add_method("PutItem", move |_, i, (slot, inst): (i32, AnyUserData)| {
            let Some((item_id, charges, augments, attuned)) =
                (i.client != 0).then(|| inst_of(&inst)).flatten()
            else {
                return Ok(0i32);
            };
            // InventoryProfile::PutItem answers the slot, or SLOT_INVALID for a slot this client has not got
            let answer = i
                .host
                .mob_get(i.client, "Inv:PutSlot", [f64::from(slot), 0.0])
                .map_or(-1, |v| v as i32);
            i.host.act(HostAction::InvPut {
                client: i.client,
                slot: slot as i16,
                item_id,
                charges,
                augments,
                attuned,
            });
            Ok(answer)
        });
        m.add_method("PushCursor", move |_, i, inst: AnyUserData| {
            let Some((item_id, charges, augments, attuned)) =
                (i.client != 0).then(|| inst_of(&inst)).flatten()
            else {
                return Ok(0i32);
            };
            i.host.act(HostAction::InvPushCursor {
                client: i.client,
                item_id,
                charges,
                augments,
                attuned,
            });
            // invslot::slotCursor
            Ok(33)
        });
        m.add_method("PopItem", |lua, i, slot: i64| {
            let got = (i.client != 0)
                .then(|| i.host.client_item_at(i.client, slot as i16, None))
                .flatten();
            if got.is_some() {
                i.host.act(HostAction::InvPop {
                    client: i.client,
                    slot: slot as i16,
                });
            }
            lua.create_userdata(match got {
                Some(s) => ItemInst {
                    info: Some(s.item),
                    augments: s.augments,
                    ..Default::default()
                },
                None => ItemInst::default(),
            })
        });
        m.add_method("SwapItem", |_, i, (source, dest): (i32, i32)| {
            if i.client == 0 {
                return Ok(false);
            }
            let ok = i.host.mob_get(
                i.client,
                "Inv:SwapItem",
                [f64::from(source), f64::from(dest)],
            ) == Some(1.0);
            if ok {
                i.host.act(HostAction::InvSwap {
                    client: i.client,
                    source: source as i16,
                    dest: dest as i16,
                });
            }
            Ok(ok)
        });
        // DeleteItem(slot[, quantity]): the item (or `quantity` of its stack) leaves the slot, the client is told
        m.add_method(
            "DeleteItem",
            |_, i, (slot, quantity): (i32, Option<i32>)| {
                if i.client == 0 {
                    return Ok(false);
                }
                i.host.act(HostAction::InvDelete {
                    client: i.client,
                    slot,
                    quantity: quantity.unwrap_or(0),
                });
                Ok(true)
            },
        );
        // the read calls of the profile, answered by the zone from the client's inventory; a null inventory
        // (Lua_Safe_Call) answers 0 / false
        for (name, key) in [
            ("CheckNoDrop", "Inv:CheckNoDrop"),
            ("SupportsContainers", "Inv:SupportsContainers"),
        ] {
            m.add_method(name, move |_, i, slot: i32| {
                Ok(i.client != 0
                    && i.host.mob_get(i.client, key, [f64::from(slot), 0.0]) == Some(1.0))
            });
        }
        // FindFreeSlot(for_bag, try_cursor[, min_size[, is_arrow]]): the slot, -1 (SLOT_INVALID) for none
        m.add_method(
            "FindFreeSlot",
            |_, i, (bag, cursor, min, arrow): (bool, bool, Option<u8>, Option<bool>)| {
                let flags =
                    u8::from(bag) | u8::from(cursor) << 1 | u8::from(arrow.unwrap_or(false)) << 2;
                Ok(if i.client == 0 {
                    0
                } else {
                    i.host
                        .mob_get(
                            i.client,
                            "Inv:FindFreeSlot",
                            [f64::from(flags), f64::from(min.unwrap_or(0))],
                        )
                        .map_or(0, |v| v as i32)
                })
            },
        );
        // HasItemByUse(use[, quantity[, where]]): the slot, -1 for none (defaults quantity 0, where 0xFF)
        m.add_method(
            "HasItemByUse",
            |_, i, (use_, qty, wh): (i64, Option<u8>, Option<u8>)| {
                let b = u32::from(qty.unwrap_or(0)) << 8 | u32::from(wh.unwrap_or(0xFF));
                Ok(if i.client == 0 {
                    0
                } else {
                    i.host
                        .mob_get(i.client, "Inv:HasItemByUse", [use_ as f64, f64::from(b)])
                        .map_or(0, |v| v as i32)
                })
            },
        );
        // HasSpaceForItem(item, quantity) / CanItemFitInContainer(item, container): the Lua_Item arguments
        m.add_method(
            "HasSpaceForItem",
            |_, i, (item, qty): (mlua::AnyUserData, i32)| {
                let Ok(it) = item.borrow::<crate::item_api::Item>() else {
                    return Ok(false);
                };
                Ok(i.client != 0
                    && i.host.mob_get(
                        i.client,
                        "Inv:HasSpaceForItem",
                        [f64::from(it.id), f64::from(qty)],
                    ) == Some(1.0))
            },
        );
        m.add_method(
            "CanItemFitInContainer",
            |_, i, (item, bag): (mlua::AnyUserData, mlua::AnyUserData)| {
                let (Ok(it), Ok(b)) = (
                    item.borrow::<crate::item_api::Item>(),
                    bag.borrow::<crate::item_api::Item>(),
                ) else {
                    return Ok(false);
                };
                Ok(i.client != 0
                    && i.host.mob_get(
                        i.client,
                        "Inv:CanItemFitInContainer",
                        [f64::from(it.id), f64::from(b.id)],
                    ) == Some(1.0))
            },
        );
        // HasItemByLoreGroup(loregroup[, where]): the slot holding an item of the lore group, -1 for none
        // (where defaults to 0xFF, every place)
        m.add_method(
            "HasItemByLoreGroup",
            |_, i, (group, wh): (u32, Option<i64>)| {
                Ok(if i.client == 0 {
                    -1
                } else {
                    i.host
                        .client_inv_has_lore_group(i.client, group, wh.unwrap_or(0xFF) as u8)
                })
            },
        );
        // HasItem(item_id[, quantity[, where]]): InventoryProfile::HasItem defaults quantity 0, where 0xFF;
        // the int arguments are cast to uint8 as in the C++ call
        m.add_method(
            "HasItem",
            |_, i, (item, quantity, wh): (i64, Option<i64>, Option<i64>)| {
                Ok(if i.client == 0 {
                    0
                } else {
                    i.host.client_inv_has_item(
                        i.client,
                        item as u32,
                        quantity.unwrap_or(0) as u8,
                        wh.unwrap_or(0xFF) as u8,
                    )
                })
            },
        );
    }
}

/// `Lua_ItemInst`
/// `Lua_ItemInst`: `None` is a null instance (an empty trade slot). `trade_slot` is the NPC trade
/// slot (0-3) the instance came from, so a hand-in can give that very item back.
#[derive(Clone, Debug, Default)]
pub(crate) struct ItemInst {
    pub info: Option<ItemInfo>,
    pub trade_slot: Option<u8>,
    /// the inventory slot the instance came from (`Inventory:GetItem`): client, slot, bag index. The setters write there.
    pub origin: Option<(u32, i16, Option<u8>)>,
    /// what sits in the augment sockets (`GetAugment`), known for an inventory item
    pub augments: Vec<Option<ItemInfo>>,
    /// `ItemInstance::m_exp`: the scale factor of a scaling item (10000 is full stats), shared with
    /// the engine so an item event can hand the new value back
    pub exp: std::rc::Rc<std::cell::Cell<u32>>,
}

impl ItemInst {
    pub(crate) fn new(info: ItemInfo) -> ItemInst {
        ItemInst {
            info: Some(info),
            ..Default::default()
        }
    }
}

impl UserData for ItemInst {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, i| Ok(i.info.is_some()));
        f.add_field_method_get("null", |_, i| Ok(i.info.is_none()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["ItemInst"], key)
        });
        // Lua_Safe_Call_*: a null instance answers the type's default
        m.add_method("GetID", |_, i, ()| Ok(i.info.as_ref().map_or(0, |x| x.id)));
        m.add_method("GetCharges", |_, i, ()| {
            Ok(i.info.as_ref().map_or(0, |x| x.charges))
        });
        m.add_method("GetName", |_, i, ()| {
            Ok(i.info.as_ref().map_or(String::new(), |x| x.name.clone()))
        });
        m.add_method("IsStackable", |_, i, ()| {
            Ok(i.info.as_ref().is_some_and(|x| x.stackable))
        });
        // GetItem(): the item; GetItem(slot): ItemInstance::GetItem(uint8), the item in that socket
        m.add_method("GetItemID", |_, i, ()| {
            Ok(i.info.as_ref().map_or(0, |x| x.id))
        });
        // the item's own columns, read through the host (a null instance answers 0)
        for (name, field) in [("GetItemType", "ItemType"), ("GetAugmentType", "AugType")] {
            m.add_method(name, move |lua, i, ()| {
                let host = lua
                    .app_data_ref::<Rc<dyn QuestHost>>()
                    .map(|h| Rc::clone(&h));
                Ok(match (i.info.as_ref(), host) {
                    (Some(x), Some(h)) => match h.item_field(x.id, field) {
                        Some(ItemVal::Int(n)) => n,
                        _ => 0,
                    },
                    _ => 0,
                })
            });
        }
        // the sockets (known for an inventory item): GetAugmentItemID(slot), GetAugmentIDs, IsAugmented,
        // ContainsAugmentByID, CountAugmentByID
        m.add_method("GetAugmentItemID", |_, i, slot: usize| {
            Ok(i.augments.get(slot).cloned().flatten().map_or(0, |a| a.id))
        });
        m.add_method("GetAugmentIDs", |lua, i, ()| {
            let t = lua.create_table()?;
            for n in 0..6 {
                t.set(
                    n + 1,
                    i.augments.get(n).cloned().flatten().map_or(0, |a| a.id),
                )?;
            }
            Ok(t)
        });
        m.add_method("IsAugmented", |_, i, ()| {
            Ok(i.augments.iter().any(Option::is_some))
        });
        m.add_method("ContainsAugmentByID", |_, i, id: u32| {
            Ok(id != 0 && i.augments.iter().flatten().any(|a| a.id == id))
        });
        m.add_method("CountAugmentByID", |_, i, id: u32| {
            Ok(if id == 0 {
                0
            } else {
                i.augments.iter().flatten().filter(|a| a.id == id).count()
            })
        });
        m.add_method("GetItem", |lua, i, slot: Option<u8>| match slot {
            // the item's data (`Lua_Item`)
            None => {
                let host = lua
                    .app_data_ref::<Rc<dyn QuestHost>>()
                    .map(|h| Rc::clone(&h));
                lua.create_userdata(crate::item_api::Item {
                    id: i.info.as_ref().map_or(0, |x| x.id),
                    host,
                })
            }
            Some(s) => {
                let info = i
                    .info
                    .as_ref()
                    .and(i.augments.get(usize::from(s)).cloned().flatten());
                lua.create_userdata(ItemInst {
                    info,
                    ..Default::default()
                })
            }
        });
        // GetAugment(index): ItemInstance::GetAugment, the item in that socket of a common item
        // (a null instance otherwise)
        m.add_method("GetAugment", |lua, i, index: u8| {
            let aug = i
                .info
                .as_ref()
                .and(i.augments.get(usize::from(index)).cloned().flatten());
            lua.create_userdata(ItemInst {
                info: aug,
                ..Default::default()
            })
        });
        crate::item_inst_api::add_methods(m);
        crate::item_inst_api::add_setters(m);

        m.add_method("GetExp", |_, i, ()| Ok(i.exp.get()));
        m.add_method("SetExp", |_, i, exp: u32| {
            i.exp.set(exp);
            Ok(())
        });
        m.add_method("AddExp", |_, i, exp: u32| {
            i.exp.set(i.exp.get().wrapping_add(exp));
            Ok(())
        });
        // SetExp((int)(scale_factor * 10000 + .5))
        m.add_method("SetScale", |_, i, factor: f64| {
            i.exp.set((factor as f32 * 10000.0 + 0.5) as i32 as u32);
            Ok(())
        });
    }
}

/// luabind's return_stl_iterator: `for c in list.entries do` works (the table is callable)
pub(crate) fn iterable(lua: &Lua, entries: &mlua::Table) -> mlua::Result<()> {
    let mt = lua.create_table()?;
    let idx = std::cell::Cell::new(0i64);
    mt.set(
        "__call",
        // the table is the first argument: a handle to it kept in here would be a root that keeps
        // the table, this function and the handle alive for good, and the handles run out
        lua.create_function(
            move |_, (this, _state, control): (mlua::Table, Value, Value)| {
                // the control variable is the last element: nil starts again
                let n = if matches!(control, Value::Nil) {
                    0
                } else {
                    idx.get()
                };
                idx.set(n + 1);
                this.get::<Value>(n + 1)
            },
        )?,
    )?;
    entries.set_metatable(Some(mt));
    Ok(())
}

pub(crate) fn npc_stat(i: &MobInfo, name: &str) -> f32 {
    i.npc_stats
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(0.0, |(_, v)| *v)
}

/// `Client::GetIPString`: the dotted address of `GetIP` (in_addr.s_addr, the first octet in the low byte)
fn ip_string(e: &Ent) -> String {
    let ip = e.host.mob_get(e.r.id, "GetIP", [0.0; 2]).unwrap_or(0.0) as u32;
    std::net::Ipv4Addr::from(ip.to_le_bytes()).to_string()
}

pub(crate) fn info(e: &Ent) -> Option<Rc<MobInfo>> {
    if e.r.kind == EntKind::Null {
        None
    } else {
        e.host.mob(e.r.id)
    }
}

/// In a death event `e.corpse` has the dying NPC's id: its entity variables are kept apart under
/// this prefix until the NPC's own are gone
pub const CORPSE_VAR: &str = "\u{1}corpse:";

/// The name `e.corpse` of a death event answers to (the corpse and the dying NPC have one entity id)
pub(crate) fn dying_corpse_name(e: &Ent) -> Option<String> {
    (e.r.kind == EntKind::Corpse)
        .then(|| info(e))
        .flatten()
        .filter(|i| !i.corpse_name.is_empty())
        .map(|i| i.corpse_name.clone())
}

/// `EntityList::npc_list`: the NPCs without the bots (`Bot::IsNPC()` is false; a bot is in `bot_list` and `mob_list`), and
/// without a dying NPC that left a corpse, in its death events (the death code takes it out of `npc_list` and zeroes its id; it
/// stays in `mob_list`)
pub(crate) fn npc_list(h: &Rc<dyn QuestHost>) -> Vec<EntRef> {
    h.entities(EntKind::Npc)
        .into_iter()
        .filter(|r| h.mob(r.id).is_none_or(|i| i.bot_id == 0 && !i.id_zeroed))
        .collect()
}

pub(crate) fn mk(lua: &Lua, host: &Rc<dyn QuestHost>, r: EntRef) -> mlua::Result<AnyUserData> {
    lua.create_userdata(Ent {
        r,
        host: host.clone(),
    })
}

pub(crate) fn null() -> EntRef {
    EntRef {
        id: 0,
        kind: EntKind::Null,
    }
}

/// An entity id as the right kind of script object
pub(crate) fn kind_of(host: &Rc<dyn QuestHost>, id: u32) -> EntRef {
    match host.mob(id).and_then(|i| i.kind) {
        Some(EntKind::Client) => EntRef::client(id),
        Some(EntKind::Corpse) => EntRef::corpse(id),
        Some(EntKind::Npc) => EntRef::npc(id),
        _ => null(),
    }
}

/// the augment keys of an item table (`SummonItemIntoInventory`, `SummonBaggedItems`)
const AUGMENT_KEYS: [&str; 6] = [
    "augment_one",
    "augment_two",
    "augment_three",
    "augment_four",
    "augment_five",
    "augment_six",
];

/// `Client:Fling` and `Bot:Fling`: the speed is worked out from `Fling(x, y, z[, ignore_los[, clip_through_walls]])`,
/// `Fling(value, x, y, z[, ignore_los[, clip_through_walls]])` takes `value` for it.
pub(crate) fn fling_call(e: &Ent, a: Variadic<Value>) -> mlua::Result<()> {
    if e.r.kind != EntKind::Client && !info(e).is_some_and(|i| i.bot_id != 0) {
        return client_only(e, "Fling");
    }
    let f = |i: usize| match a.get(i) {
        Some(Value::Integer(n)) => *n as f32,
        Some(Value::Number(n)) => *n as f32,
        _ => 0.0,
    };
    let b = |i: usize| matches!(a.get(i), Some(Value::Boolean(true)));
    let with_value = matches!(a.get(3), Some(Value::Integer(_) | Value::Number(_)));
    let op = if with_value {
        MobOp::Fling {
            value: f(0),
            pos: [f(1), f(2), f(3)],
            ignore_los: b(4),
            clip_through_walls: b(5),
            calculate_speed: false,
        }
    } else {
        MobOp::Fling {
            value: 0.0,
            pos: [f(0), f(1), f(2)],
            ignore_los: b(3),
            clip_through_walls: b(4),
            calculate_speed: true,
        }
    };
    e.host.act(HostAction::MobOp { id: e.r.id, op });
    Ok(())
}

/// `Client:AddItem(table)`, `NPC:AddItem(item_id, charges[, equip[, augments]])` and `Corpse:AddItem(...)`.
pub(crate) fn add_item(e: &Ent, args: mlua::MultiValue) -> mlua::Result<()> {
    if e.r.kind == EntKind::Npc {
        // NPC:AddItem(item_id, charges[, equip[, aug1 .. aug6]])
        let n = |i: usize| match args.iter().nth(i) {
            Some(Value::Integer(v)) => *v,
            Some(Value::Number(v)) => *v as i64,
            _ => 0,
        };
        let equip = match args.iter().nth(2) {
            Some(Value::Boolean(b)) => *b,
            // the Lua binding's overloads without the flag leave it at the C++ default (true)
            None => true,
            _ => false,
        };
        let item_id = u32::try_from(n(0)).unwrap_or(0);
        if item_id != 0 {
            let mut augments = [0u32; 6];
            for (k, a) in augments.iter_mut().enumerate() {
                *a = u32::try_from(n(3 + k)).unwrap_or(0);
            }
            e.host.act(HostAction::NpcAddItem {
                npc: e.r.id,
                item_id,
                // a script's number is not trusted: it fits the 16 bits of the C++ argument
                charges: u16::try_from(n(1)).unwrap_or(0),
                equip,
                augments,
            });
        }
        return Ok(());
    }
    if e.r.kind == EntKind::Corpse {
        // Corpse:AddItem(item_id, charges[, slot[, aug1 .. aug5]])
        let n = |i: usize| match args.iter().nth(i) {
            Some(Value::Integer(v)) => *v,
            Some(Value::Number(v)) => *v as i64,
            _ => 0,
        };
        e.host.act(HostAction::CorpseOp {
            id: e.r.id,
            op: crate::host::CorpseOp::AddItem {
                item_id: n(0) as u32,
                charges: n(1) as u16,
                slot: n(2) as i16,
                augs: [
                    n(3) as u32,
                    n(4) as u32,
                    n(5) as u32,
                    n(6) as u32,
                    n(7) as u32,
                ],
            },
        });
        return Ok(());
    }
    client_only(e, "AddItem")?;
    let t = match args.into_iter().next() {
        Some(Value::Table(t)) => Some(t),
        _ => None,
    };
    let Some(t) = t else { return Ok(()) };
    let get = |k: &str| t.get::<Option<u32>>(k).ok().flatten();
    let Some(item_id) = get("item_id") else {
        return Ok(());
    };
    let names = [
        "augment_one",
        "augment_two",
        "augment_three",
        "augment_four",
        "augment_five",
        "augment_six",
    ];
    let mut augments = [0u32; 6];
    for (a, n) in augments.iter_mut().zip(names) {
        *a = get(n).unwrap_or(0);
    }
    e.host.act(HostAction::AddItem {
        client: e.r.id,
        item_id,
        charges: i16::try_from(get("charges").unwrap_or(0)).unwrap_or(i16::MAX),
        augments,
        attuned: t
            .get::<Option<bool>>("attuned")
            .ok()
            .flatten()
            .unwrap_or(false),
        // EQ::invslot::slotCursor
        slot: t.get::<Option<i32>>("slot_id").ok().flatten().unwrap_or(33),
    });
    Ok(())
}

/// `Mob::Signal` of an NPC (a bot's too: `Bot::Signal` raises EVENT_SIGNAL for a bot script) and of a client.
pub(crate) fn signal_call(e: &Ent, signal: i32) -> mlua::Result<()> {
    match e.r.kind {
        EntKind::Npc => e.host.act(HostAction::SignalNpc {
            npc: e.r.id,
            signal,
        }),
        EntKind::Client => e.host.act(HostAction::SignalClient {
            client: e.r.id,
            signal,
        }),
        _ => {}
    }
    Ok(())
}

/// `Lua_Client::GetGroup`, `Lua_Merc::GetGroup` and `Lua_Bot::GetGroup`.
pub(crate) fn get_group(lua: &Lua, e: &Ent) -> mlua::Result<Value> {
    if e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) != Some(1.0) {
        client_or_bot(e, "GetGroup")?;
    }
    group_call(lua, e)
}

/// The group of a client, a merc or a bot (a null group for none).
pub(crate) fn group_call(lua: &Lua, e: &Ent) -> mlua::Result<Value> {
    let g = info(e).filter(|i| i.group_id != 0);
    match g {
        Some(i) => Ok(Value::UserData(lua.create_userdata(Group {
            host: e.host.clone(),
            id: i.group_id,
            members: i.group_members.clone(),
        })?)),
        None => Ok(Value::UserData(lua.create_userdata(Group {
            host: e.host.clone(),
            id: 0,
            members: vec![],
        })?)),
    }
}

/// A client or a bot (`Client::GetInv` and `Bot::GetInv` answer the same Lua calls).
pub(crate) fn client_or_bot(e: &Ent, method: &str) -> mlua::Result<()> {
    if e.r.kind == EntKind::Client || info(e).is_some_and(|i| i.bot_id != 0) {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{method}' (a nil value)"
        )))
    }
}

pub(crate) fn count_item_equipped(e: &Ent, id: u32) -> mlua::Result<u32> {
    client_or_bot(e, "CountItemEquippedByID")?;
    Ok(worn_of(e).iter().filter(|s| s.1 == id).count() as u32)
}

pub(crate) fn count_augment_equipped(e: &Ent, id: u32) -> mlua::Result<u32> {
    client_or_bot(e, "CountAugmentEquippedByID")?;
    Ok(worn_of(e)
        .iter()
        .flat_map(|s| s.2)
        .filter(|&a| a == id && id != 0)
        .count() as u32)
}

pub(crate) fn has_augment_equipped(e: &Ent, id: u32) -> mlua::Result<bool> {
    client_or_bot(e, "HasAugmentEquippedByID")?;
    Ok(id != 0 && worn_of(e).iter().any(|s| s.2.contains(&id)))
}

pub(crate) fn has_item_equipped(e: &Ent, item: u32) -> mlua::Result<bool> {
    client_or_bot(e, "HasItemEquippedByID")?;
    Ok(info(e).is_some_and(|i| i.equipped.contains(&item)))
}

/// `MobInfo::slot_items` is in slot order: `client_ext.lua`'s `HasItem` asks some 3,000 times.
fn slot_item(i: &crate::MobInfo, slot: i32) -> Option<&(i16, u32, [u32; 6])> {
    let slot = i16::try_from(slot).ok()?;
    let at = i.slot_items.binary_search_by_key(&slot, |s| s.0).ok()?;
    Some(&i.slot_items[at])
}

/// The item id in the slot, -1 for none.
pub(crate) fn item_id_at(e: &Ent, slot: i32) -> mlua::Result<i64> {
    client_or_bot(e, "GetItemIDAt")?;
    Ok(info(e).map_or(-1i64, |i| {
        slot_item(&i, slot).map_or(-1, |s| i64::from(s.1))
    }))
}

/// The augment id in a socket of the item in the slot, -1 for none.
pub(crate) fn augment_id_at(e: &Ent, slot: i32, aug: usize) -> mlua::Result<i64> {
    client_or_bot(e, "GetAugmentIDAt")?;
    Ok(info(e).map_or(-1i64, |i| {
        slot_item(&i, slot)
            .and_then(|s| s.2.get(aug))
            .filter(|a| **a != 0)
            .map_or(-1, |a| i64::from(*a))
    }))
}

/// The six sockets' item ids (0 for an empty one), none without an item.
pub(crate) fn augment_ids_by_slot(lua: &Lua, e: &Ent, slot: i32) -> mlua::Result<mlua::Table> {
    client_or_bot(e, "GetAugmentIDsBySlotID")?;
    let augs = info(e).and_then(|i| {
        i.slot_items
            .iter()
            .find(|s| i32::from(s.0) == slot)
            .map(|s| s.2)
    });
    lua.create_sequence_from(augs.into_iter().flatten())
}

/// The worn items (slots 0 to 22) as the Inventory calls read them
pub(crate) fn worn_of(e: &Ent) -> Vec<(i16, u32, [u32; 6])> {
    info(e)
        .map(|m| {
            m.slot_items
                .iter()
                .filter(|s| (0..=22).contains(&s.0))
                .copied()
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn client_only(e: &Ent, method: &str) -> mlua::Result<()> {
    if e.r.kind == EntKind::Client {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{method}' (a nil value)"
        )))
    }
}

fn dist(a: [f32; 4], x: f32, y: f32, z: Option<f32>) -> f32 {
    let (dx, dy) = (a[0] - x, a[1] - y);
    let dz = z.map_or(0.0, |z| a[2] - z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    macro_rules! read {
        ($name:literal, $default:expr, |$i:ident| $body:expr) => {
            m.add_method($name, |_, e, ()| Ok(info(e).map_or($default, |$i| $body)));
        };
    }
    read!("GetX", 0.0f32, |i| i.pos[0]);
    read!("GetY", 0.0f32, |i| i.pos[1]);
    read!("GetZ", 0.0f32, |i| i.pos[2]);
    read!("GetHeading", 0.0f32, |i| i.pos[3]);
    // GetSTR .. GetCHA: a client's base plus item bonuses (the host), an NPC's type values
    for (name, idx, key) in [
        ("GetSTR", 0usize, "str"),
        ("GetSTA", 1, "sta"),
        ("GetDEX", 2, "dex"),
        ("GetAGI", 3, "agi"),
        ("GetINT", 4, "int"),
        ("GetWIS", 5, "wis"),
        ("GetCHA", 6, "cha"),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(match e.r.kind {
                EntKind::Client => e.host.client_stat(e.r.id, idx),
                _ => info(e).map_or(0, |i| npc_stat(&i, key) as i32),
            })
        });
    }
    // GetMR .. GetDR: the totals the resist checks use; a dying NPC is gone from the zone and keeps its own
    for (name, key) in [
        ("GetMR", "mr"),
        ("GetFR", "fr"),
        ("GetCR", "cr"),
        ("GetPR", "pr"),
        ("GetDR", "dr"),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(info(e).map_or(0, |i| {
                e.host
                    .mob_get(e.r.id, name, [0.0; 2])
                    .map_or_else(|| npc_stat(&i, key) as i32, |v| v as i32)
            }))
        });
    }
    read!("GetTexture", 0i32, |i| i32::from(i.texture));
    read!("GetHelmTexture", 0i32, |i| i32::from(i.helmtexture));
    read!("GetFollowID", 0u32, |i| i.follow_id);
    read!("GetCopper", 0u32, |i| i.coin[0]);
    read!("GetSilver", 0u32, |i| i.coin[1]);
    read!("GetGold", 0u32, |i| i.coin[2]);
    read!("GetPlatinum", 0u32, |i| i.coin[3]);
    read!("GetCarriedMoney", 0u64, |i| i.carried_money);
    read!("GetAllMoney", 0u64, |i| i.all_money);
    read!("GetMaxMana", 0i64, |i| i.max_mana);
    read!("GetMaxEndurance", 0i64, |i| i.max_end);
    read!("IsSitting", false, |i| i.posture == 1);
    read!("GetEyeColor1", 0i32, |i| i32::from(i.eyes[0]));
    read!("GetEyeColor2", 0i32, |i| i32::from(i.eyes[1]));
    read!("GetBeard", 0i32, |i| i32::from(i.beard));
    read!("GetDrakkinHeritage", 0u32, |i| i.drakkin[0]);
    read!("GetDrakkinTattoo", 0u32, |i| i.drakkin[1]);
    read!("GetDrakkinDetails", 0u32, |i| i.drakkin[2]);
    read!("GetSpentAA", 0u32, |i| i.aa_spent);
    read!("GetDeityBitmask", 0u32, |i| i.deity_bitmask);
    read!("GetRaceBitmask", 0u32, |i| u32::from(i.race_bit));
    read!("IsRunning", false, |i| i.running);
    read!("GetHairColor", 0i32, |i| i32::from(i.look[0]));
    read!("GetHairStyle", 0i32, |i| i32::from(i.look[1]));
    read!("GetBeardColor", 0i32, |i| i32::from(i.look[2]));
    read!("GetLuclinFace", 0i32, |i| i32::from(i.look[3]));
    read!("GetWaypointX", 0.0f32, |i| i.cur_wp[0]);
    read!("GetWaypointY", 0.0f32, |i| i.cur_wp[1]);
    read!("GetWaypointZ", 0.0f32, |i| i.cur_wp[2]);
    read!("GetWaypointH", 0.0f32, |i| i.cur_wp[3]);
    read!("GetWaypointPause", 0.0f32, |i| i.cur_wp_pause as f32);
    read!("GetWaypointID", 0i32, |i| i.cur_wp_id);
    read!("GetSpawnPointX", 0.0f32, |i| i.spawn_point[0]);
    read!("GetSpawnPointY", 0.0f32, |i| i.spawn_point[1]);
    read!("GetSpawnPointZ", 0.0f32, |i| i.spawn_point[2]);
    read!("GetSpawnPointH", 0.0f32, |i| i.spawn_point[3]);
    read!("GetMaxHP", 0i64, |i| i.max_hp);
    read!("GetRace", 0u16, |i| i.race);
    read!("GetClass", 0u8, |i| i.class);
    // GetClassIDName(class, level 1): the base class names
    read!("GetClassName", String::new(), |i| class_name(i.class)
        .to_string());
    read!("GetGender", 0u8, |i| i.gender);
    read!("GetDeity", 0u32, |i| i.deity);
    read!("GetBaseRace", 0u16, |i| i.base_race);
    read!("GetBodyType", 0u8, |i| i.bodytype);
    read!("GetSize", 0.0f32, |i| i.size);
    read!("GetGrid", 0i32, |i| i.grid);
    read!("IsEngaged", false, |i| i.engaged);
    read!("IsPet", false, |i| i.is_pet);
    read!("GetHPRatio", 0.0f32, |i| if i.max_hp > 0 {
        i.hp as f32 * 100.0 / i.max_hp as f32
    } else {
        0.0
    });
    // CountHateList([cond]): the server's Lua version counts the entries `cond(ent, hate, damage,
    // frenzy)` accepts (all of them without one)
    m.add_method("CountHateList", |lua, e, cond: Option<mlua::Function>| {
        let i = info(e).unwrap_or_default();
        let Some(cond) = cond else {
            return Ok(i.hate_list.len());
        };
        let mut n = 0;
        for &(id, damage, hate) in &i.hate_entries {
            let ent = mk(lua, &e.host, kind_of(&e.host, id))?;
            let v: Value = cond.call((ent, hate, damage, false))?;
            if !matches!(v, Value::Nil | Value::Boolean(false)) {
                n += 1;
            }
        }
        Ok(n)
    });
    // NPC::CountLoot: the number of loot entries
    read!("CountLoot", 0usize, |i| i.loot.len());
    read!("GetLoottableID", 0u32, |i| i.loottable_id);
    m.add_method("GetLootItemIDBySlot", |_, e, slot: u16| {
        Ok(info(e).map_or(0, |i| {
            i.loot.iter().find(|l| l.1 == slot).map_or(0, |l| l.0)
        }))
    });
    m.add_method("GetFirstLootSlotByItemID", |_, e, item_id: u32| {
        Ok(info(e).map_or(0, |i| {
            i.loot.iter().find(|l| l.0 == item_id).map_or(0, |l| l.1)
        }))
    });
    m.add_method("GetCleanName", |_, e, ()| {
        Ok(match dying_corpse_name(e) {
            Some(name) => clean_name(&name),
            None => info(e).map_or_else(String::new, |i| clean_name(&i.name)),
        })
    });
    read!("GetPrimaryFaction", 0i32, |i| i.primary_faction);
    m.add_method("SetRunning", |_, e, running: bool| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetRunning {
                id: e.r.id,
                running,
            });
        }
        Ok(())
    });
    m.add_method("ModifyNPCStat", |_, e, (stat, value): (String, String)| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::ModifyNpcStat {
                id: e.r.id,
                stat,
                value,
            });
        }
        Ok(())
    });
    m.add_method("ID", |_, e, ()| {
        Ok(if e.r.kind != EntKind::Null { e.r.id } else { 0 })
    });
    m.add_method("IsClient", |_, e, ()| Ok(e.r.kind == EntKind::Client));
    // Bot::IsNPC() is false
    m.add_method("IsNPC", |_, e, ()| {
        Ok(e.r.kind == EntKind::Npc && e.host.mob(e.r.id).is_none_or(|i| i.bot_id == 0))
    });
    m.add_method("IsCorpse", |_, e, ()| Ok(e.r.kind == EntKind::Corpse));
    // Corpse:Delete(): Corpse::Delete
    m.add_method("Delete", |_, e, ()| {
        if e.r.kind == EntKind::Corpse {
            e.host.act(HostAction::CorpseDelete { corpse: e.r.id });
        }
        Ok(())
    });
    // IsPlayerCorpse / IsNPCCorpse: a corpse's owner kind
    m.add_method("IsPlayerCorpse", |_, e, ()| {
        Ok(e.r.kind == EntKind::Corpse && info(e).is_some_and(|i| i.player_corpse))
    });
    m.add_method("IsNPCCorpse", |_, e, ()| {
        Ok(e.r.kind == EntKind::Corpse && info(e).is_some_and(|i| !i.player_corpse))
    });
    // Cast*: the same pointer as the other class; a wrong kind is a null object
    for (name, kind) in [
        ("CastToClient", EntKind::Client),
        ("CastToNPC", EntKind::Npc),
    ] {
        m.add_method(name, move |lua, e, ()| {
            let r = if e.r.kind == kind { e.r } else { null() };
            mk(lua, &e.host, r)
        });
    }
    m.add_method("CastToMob", |lua, e, ()| mk(lua, &e.host, e.r));
    m.add_method("GetTarget", |lua, e, ()| {
        let t = info(e).map_or(0, |i| i.target);
        mk(
            lua,
            &e.host,
            if t == 0 { null() } else { kind_of(&e.host, t) },
        )
    });
    // GetDefaultRaceSize([race[, gender]]): the mob's own race / gender when not given
    m.add_method(
        "GetDefaultRaceSize",
        |_, e, (race, gender): (Option<i32>, Option<i32>)| {
            let i = info(e);
            let race = race
                .filter(|r| *r > 0)
                .unwrap_or(i.as_ref().map_or(0, |i| i32::from(i.race)));
            let gender = gender
                .filter(|g| *g >= 0)
                .unwrap_or(i.as_ref().map_or(0, |i| i32::from(i.gender)));
            Ok(e.host.default_race_size(race, gender))
        },
    );
    m.add_method(
        "FindGroundZ",
        |_, e, (x, y, off): (f32, f32, Option<f32>)| {
            Ok(e.host.find_ground_z(e.r.id, x, y, off.unwrap_or(0.0)))
        },
    );
    // CheckLoS(other) / CheckLoSToLoc(x, y, z[, mob_size = 6]): Mob::CheckLosFN (a null mob: false)
    m.add_method("CheckLoS", |_, e, other: Option<AnyUserData>| {
        let to = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null);
        Ok(match to {
            Some(t) if e.r.kind != EntKind::Null => {
                e.host.check_los(e.r.id, crate::host::LosTarget::Mob(t.id))
            }
            _ => false,
        })
    });
    m.add_method(
        "CheckLoSToLoc",
        |_, e, (x, y, z, size): (f64, f64, f64, Option<f64>)| {
            if e.r.kind == EntKind::Null {
                return Ok(false);
            }
            Ok(e.host.check_los(
                e.r.id,
                crate::host::LosTarget::Loc {
                    pos: [x as f32, y as f32, z as f32],
                    size: size.map_or(6.0, |s| s as f32),
                },
            ))
        },
    );
    m.add_method("GetOwner", |lua, e, ()| {
        // a bot's owner is the client of its owner's character (`Bot::GetOwner`)
        if let Some(i) = info(e).filter(|i| i.bot_id != 0) {
            let r = crate::bot_api::client_of(&e.host, i.bot_owner_character_id);
            return mk(lua, &e.host, r);
        }
        let mut t = info(e).map_or(0, |i| i.owner);
        if t == 0 {
            // a swarm pet has no owner id; its swarm info has the owner (`Mob::GetOwner`)
            t = (e.host.mob_get(e.r.id, "GetSwarmOwner", [0.0; 2])).map_or(0, |v| v as u32);
        }
        mk(
            lua,
            &e.host,
            if t == 0 { null() } else { kind_of(&e.host, t) },
        )
    });
    m.add_method(
        "CloneAppearance",
        |_, e, (other, clone_name): (Option<AnyUserData>, Option<bool>)| {
            let other = other
                .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r.id))
                .unwrap_or(0);
            if e.r.kind != EntKind::Null && other != 0 {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::CloneAppearance {
                        other,
                        clone_name: clone_name.unwrap_or(false),
                    },
                });
            }
            Ok(())
        },
    );
    // GetBuffStatValueBySlot / BySpell(slot | spell, identifier): luabind binds them as void, so a script
    // always gets nothing back
    m.add_method("GetBuffStatValueBySlot", |_, _, _: (u8, String)| Ok(()));
    m.add_method("GetBuffStatValueBySpell", |_, _, _: (i32, String)| Ok(()));
    // GetBucketKey(): the Lua binding answers an empty string, as in the C++
    m.add_method("GetBucketKey", |_, _, ()| Ok(String::new()));
    // GetHateList(): { entries = {{ent = , damage = , hate = , frenzy = }, ...} }
    m.add_method("GetHateList", |lua, e, ()| {
        let t = lua.create_table()?;
        let entries = lua.create_table()?;
        for (k, (id, damage, hate)) in info(e)
            .map_or(vec![], |i| i.hate_entries.clone())
            .into_iter()
            .enumerate()
        {
            let h = lua.create_table()?;
            h.set("ent", mk(lua, &e.host, kind_of(&e.host, id))?)?;
            h.set("damage", damage)?;
            h.set("hate", hate)?;
            h.set("frenzy", false)?;
            h.set("null", false)?;
            h.set("valid", true)?;
            entries.set(k + 1, h)?;
        }
        crate::api::iterable(lua, &entries)?;
        t.set("entries", entries)?;
        Ok(t)
    });
    // SetHate(other[, hate[, damage]])
    m.add_method(
        "SetHate",
        |_, e, (o, hate, damage): (AnyUserData, Option<i64>, Option<i64>)| {
            let Some(t) = o
                .borrow::<Ent>()
                .ok()
                .map(|t| t.r)
                .filter(|t| t.kind != EntKind::Null)
            else {
                return Ok(());
            };
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SetHate {
                        target: t.id,
                        hate: hate.unwrap_or(0),
                        damage: damage.unwrap_or(0),
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method("GetHateTop", |lua, e, ()| {
        let t = info(e).and_then(|i| i.hate_list.first().copied());
        mk(lua, &e.host, t.map_or(null(), |t| kind_of(&e.host, t)))
    });
    // GetHateClosestClient(): the client on the hate list that is nearest to this mob
    m.add_method("GetHateClosestClient", |lua, e, ()| {
        let Some(me) = info(e) else {
            return mk(lua, &e.host, null());
        };
        let best = me
            .hate_list
            .iter()
            .filter_map(|&t| {
                let i = e.host.mob(t)?;
                (i.kind == Some(EntKind::Client)).then(|| {
                    let d: f32 = (0..3).map(|k| (i.pos[k] - me.pos[k]).powi(2)).sum();
                    (t, d)
                })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(t, _)| t);
        mk(
            lua,
            &e.host,
            best.map_or(null(), |t| EntRef {
                kind: EntKind::Client,
                id: t,
            }),
        )
    });
    m.add_method("GetHateRandom", |lua, e, ()| {
        let l = info(e).map_or(vec![], |i| i.hate_list.clone());
        let t = if l.is_empty() {
            None
        } else {
            // the engine has no RNG of its own: the hate list rotates with the host clock
            Some(l[(e.host.now_ms() as usize) % l.len()])
        };
        mk(lua, &e.host, t.map_or(null(), |t| kind_of(&e.host, t)))
    });
    // CalculateDistance(x, y, z) or CalculateDistance(mob): the 3D distance (Mob::CalculateDistance, waypoints.cpp:596)
    m.add_method("CalculateDistance", |_, e, a: Variadic<Value>| {
        let Some(me) = info(e) else { return Ok(0.0) };
        if let Some(Value::UserData(o)) = a.first() {
            let other = o.borrow::<Ent>().ok().and_then(|t| e.host.mob(t.r.id));
            return Ok(other.map_or(0.0, |t| dist(me.pos, t.pos[0], t.pos[1], Some(t.pos[2]))));
        }
        let n = |i: usize| a.get(i).map_or(0.0, num) as f32;
        Ok(dist(me.pos, n(0), n(1), Some(n(2))))
    });
    m.add_method("HasItem", |_, e, id: u32| {
        // NPC::HasItem: an item of the loot
        if e.r.kind == EntKind::Npc {
            return Ok(id != 0 && info(e).is_some_and(|i| i.loot.iter().any(|l| l.0 == id)));
        }
        // Corpse::HasItem: an item of the loot
        if e.r.kind == EntKind::Corpse {
            let items = e.host.corpse_info(e.r.id).map(|c| c.items);
            return Ok(id != 0 && items.is_some_and(|v| v.iter().any(|i| i.0 == id)));
        }
        client_only(e, "HasItem")?;
        Ok(e.host.client_has_item(e.r.id, id))
    });
    m.add_method("CountItem", |_, e, id: u32| {
        // NPC::CountItem: as the corpse's, over the NPC's loot
        if e.r.kind == EntKind::Npc {
            let Some(i) = info(e) else { return Ok(0) };
            let charges = i.loot_charges.iter().chain(std::iter::repeat(&0));
            return Ok(i
                .loot
                .iter()
                .zip(charges)
                .filter(|(l, _)| id != 0 && l.0 == id)
                .map(|(_, &n)| u32::from(n.max(1)))
                .sum());
        }
        // Corpse::CountItem: a stack of the loot counts its charges, anything else 1
        if e.r.kind == EntKind::Corpse {
            let Some(c) = e.host.corpse_info(e.r.id) else {
                return Ok(0);
            };
            let charges = c.charges.iter().chain(std::iter::repeat(&0));
            return Ok(c
                .items
                .iter()
                .zip(charges)
                .filter(|(i, _)| id != 0 && i.0 == id)
                .map(|(_, &n)| u32::from(n.max(1)))
                .sum());
        }
        client_only(e, "CountItem")?;
        Ok(e.host.client_count_item(e.r.id, id))
    });
    m.add_method("GetGMStatus", |_, e, ()| {
        client_only(e, "GetGMStatus")?;
        Ok(info(e).map_or(0, |i| i.admin))
    });
    // EnableTitleSet(title_set): Client::EnableTitle, as eq.enable_title for this client
    m.add_method("EnableTitleSet", |_, e, set: i32| {
        client_only(e, "EnableTitleSet")?;
        if let Some(i) = info(e) {
            e.host.data_call(DataCall::TitleEnable {
                char_id: i.character_id,
                title_set: set,
            });
        }
        Ok(())
    });
    m.add_method("Admin", |_, e, ()| {
        client_only(e, "Admin")?;
        Ok(info(e).map_or(0, |i| i.admin))
    });
    m.add_method("GetFeigned", |_, e, ()| {
        client_only(e, "GetFeigned")?;
        Ok(info(e).is_some_and(|i| i.feigned))
    });
    m.add_method("GetGM", |_, e, ()| {
        client_only(e, "GetGM")?;
        Ok(info(e).is_some_and(|i| i.gm))
    });
    m.add_method("IsTaskActive", |_, e, task: i64| {
        client_only(e, "IsTaskActive")?;
        Ok(info(e).is_some_and(|i| i.tasks_active.iter().any(|&t| i64::from(t) == task)))
    });
    m.add_method("IsTaskCompleted", |_, e, task: i64| {
        client_only(e, "IsTaskCompleted")?;
        Ok(info(e).is_some_and(|i| i.tasks_completed.iter().any(|&t| i64::from(t) == task)))
    });
    m.add_method(
        "IsTaskActivityActive",
        |_, e, (task, activity): (i64, i64)| {
            client_only(e, "IsTaskActivityActive")?;
            Ok(info(e).is_some_and(|i| {
                i.task_activities_active
                    .iter()
                    .any(|&(t, a)| i64::from(t) == task && i64::from(a) == activity)
            }))
        },
    );
    // AddLevelBasedExp([percent[, max_level[, ignore_mods]]]): percent defaults to 100
    m.add_method("GetCharacterFactionLevel", |_, e, faction: i32| {
        client_only(e, "GetCharacterFactionLevel")?;
        Ok(if faction <= 0 {
            0
        } else {
            info(e).map_or(0, |i| {
                i.char_factions
                    .iter()
                    .find(|f| f.0 == faction)
                    .map_or(0, |f| f.1)
            })
        })
    });
    m.add_method("GetModCharacterFactionLevel", |_, e, faction: i32| {
        client_only(e, "GetModCharacterFactionLevel")?;
        Ok(e.host.client_mod_faction_level(e.r.id, faction))
    });
    m.add_method("GetPVP", |_, e, ()| {
        client_only(e, "GetPVP")?;
        Ok(info(e).is_some_and(|i| i.pvp))
    });
    m.add_method("SetPVP", |_, e, on: bool| {
        client_only(e, "SetPVP")?;
        e.host.act(HostAction::SetPvp { client: e.r.id, on });
        Ok(())
    });
    m.add_method("SendPath", |_, e, other: Option<AnyUserData>| {
        client_only(e, "SendPath")?;
        let target = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null)
            .map(|t| t.id);
        e.host.act(HostAction::SendPath {
            client: e.r.id,
            target,
        });
        Ok(())
    });
    m.add_method("GrantPetNameChange", |_, e, ()| {
        client_only(e, "GrantPetNameChange")?;
        e.host
            .act(HostAction::GrantPetNameChange { client: e.r.id });
        Ok(())
    });
    m.add_method(
        "AddLevelBasedExp",
        |_, e, (pct, max, ign): (Option<u8>, Option<u8>, Option<bool>)| {
            client_only(e, "AddLevelBasedExp")?;
            e.host.act(HostAction::AddLevelBasedExp {
                client: e.r.id,
                percent: pct.unwrap_or(100),
                max_level: max.unwrap_or(0),
                ignore_mods: ign.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method(
        "UpdateTaskActivity",
        |_, e, (task, activity, count): (u32, i64, i32)| {
            client_only(e, "UpdateTaskActivity")?;
            // an activity below 0 is refused like upstream's sanity check
            if let Ok(activity_id) = u32::try_from(activity) {
                e.host.act(HostAction::TaskActivity {
                    client: e.r.id,
                    task_id: task,
                    activity_id,
                    count,
                });
            }
            Ok(())
        },
    );
    m.add_method("CharacterID", |_, e, ()| {
        client_only(e, "CharacterID")?;
        Ok(info(e).map_or(0, |i| i.character_id))
    });
    m.add_method("AccountName", |_, e, ()| {
        client_only(e, "AccountName")?;
        Ok(info(e).map(|i| i.account_name.clone()).unwrap_or_default())
    });
    m.add_method("AccountID", |_, e, ()| {
        client_only(e, "AccountID")?;
        Ok(info(e).map_or(0, |i| i.account_id))
    });
    read!("GetSp2", 0u32, |i| i.spawn_group_id);
    // NPC::GetSpawnPointID: the spawn2 id (0 without respawn2)
    read!("GetSpawnPointID", 0u32, |i| i.spawn_point_id);
    read!("GetGuardPointX", 0.0f32, |i| i.guard_point[0]);
    read!("GetGuardPointY", 0.0f32, |i| i.guard_point[1]);
    read!("GetGuardPointZ", 0.0f32, |i| i.guard_point[2]);
    // GetRaceIDName / GetClassIDName of the zone crate's tables come through the host
    m.add_method("GetRaceName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| e.host.race_name(i.race)))
    });
    m.add_method("GetBaseRaceName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| e.host.race_name(i.base_race)))
    });
    m.add_method("GetClassName", |_, e, ()| {
        Ok(info(e).map_or(String::new(), |i| {
            // the zone host knows the names; the built-in table covers a host without them
            let n = e.host.class_name(i.class);
            if n.is_empty() {
                class_name(i.class).to_string()
            } else {
                n
            }
        }))
    });
    // Client::GuildRank, IsStanding, IsCrouching
    m.add_method("GuildRank", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i64::from(i.guild_rank)))
    });
    m.add_method("IsStanding", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.posture == 0))
    });
    m.add_method("IsCrouching", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.posture == 2))
    });
    // Client::GetWeight, Hungry, Thirsty (a GM or a server without the food requirement is never
    // hungry)
    m.add_method("GetWeight", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.weight as u32))
    });
    for (name, thirst) in [("Hungry", false), ("Thirsty", true)] {
        m.add_method(name, move |_, e, ()| {
            let required = matches!(
                e.host.rule("Character:EnableFoodRequirement").as_deref(),
                Some("true" | "1")
            );
            Ok(info(e).is_some_and(|i| {
                !i.gm && required && (if thirst { i.thirst } else { i.hunger }) <= 3000
            }))
        });
    }
    // Mob::GetItemBonuses / GetSpellBonuses / GetAABonuses
    for (name, kind) in [
        ("GetItemBonuses", 0u8),
        ("GetSpellBonuses", 1),
        ("GetAABonuses", 2),
    ] {
        m.add_method(name, move |lua, e, ()| {
            let b = (e.r.kind != EntKind::Null)
                .then(|| e.host.stat_bonuses(e.r.id, kind))
                .flatten();
            lua.create_userdata(crate::stat_bonuses_api::LuaStatBonuses(b))
        });
    }
    // Mob::IsRooted / IsStunned / IsFeared / IsMezzed / IsSilenced / IsAmnesiad / DivineAura / IsEnraged
    for (name, bit) in [
        ("IsRooted", crate::host::STATE_ROOTED),
        ("IsStunned", crate::host::STATE_STUNNED),
        ("IsFeared", crate::host::STATE_FEARED),
        ("IsMezzed", crate::host::STATE_MEZZED),
        ("IsSilenced", crate::host::STATE_SILENCED),
        ("IsAmnesiad", crate::host::STATE_AMNESIAC),
        ("DivineAura", crate::host::STATE_DIVINE_AURA),
        ("IsDead", crate::host::STATE_DEAD),
        ("IsLD", crate::host::STATE_LINKDEAD),
        ("IsInAGuild", crate::host::STATE_IN_GUILD),
        ("IsDueling", crate::host::STATE_DUELING),
        ("IsEXPEnabled", crate::host::STATE_EXP_ENABLED),
        ("IsAutoAttackEnabled", crate::host::STATE_AUTO_ATTACK),
        ("IsEnraged", crate::host::STATE_ENRAGED),
    ] {
        m.add_method(name, move |_, e, ()| {
            Ok(info(e).is_some_and(|i| i.state & bit != 0))
        });
    }
    // ---- state changes of one mob (HostAction::MobOp) ----
    let op = |e: &Ent, op: MobOp| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp { id: e.r.id, op });
        }
    };
    m.add_method(
        "SetSpecialAbility",
        move |_, e, (ability, level): (i32, i32)| {
            op(e, MobOp::SetSpecialAbility { ability, level });
            Ok(())
        },
    );
    m.add_method(
        "SetSpecialAbilityParam",
        move |_, e, (ability, param, value): (i32, i32, i32)| {
            op(
                e,
                MobOp::SetSpecialAbilityParam {
                    ability,
                    param,
                    value,
                },
            );
            Ok(())
        },
    );
    // MessageString(type, string_id[, distance]) and its alias Message_StringID
    for name in ["MessageString", "Message_StringID"] {
        m.add_method(
            name,
            move |_, e, (typ, string_id, distance): (u32, u32, Option<u32>)| {
                op(
                    e,
                    MobOp::MessageString {
                        typ,
                        string_id,
                        distance: distance.unwrap_or(0),
                    },
                );
                Ok(())
            },
        );
    }
    // SetFlurryChance(value) is SetSpecialAbilityParam(Flurry, 0, value)
    m.add_method("SetFlurryChance", move |_, e, value: i32| {
        op(
            e,
            MobOp::SetSpecialAbilityParam {
                ability: 5,
                param: 0,
                value,
            },
        );
        Ok(())
    });
    m.add_method(
        "ModSkillDmgTaken",
        move |_, e, (skill, value): (i32, i32)| {
            op(e, MobOp::ModSkillDmgTaken { skill, value });
            Ok(())
        },
    );
    m.add_method("TempName", move |_, e, name: Option<String>| {
        op(e, MobOp::TempName(name));
        Ok(())
    });
    m.add_method(
        "SetBodyType",
        move |_, e, (bodytype, overwrite_orig): (u8, Option<bool>)| {
            op(
                e,
                MobOp::SetBodyType {
                    bodytype,
                    overwrite_orig: overwrite_orig.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    m.add_method(
        "ChangeSize",
        move |_, e, (size, unrestricted): (f32, Option<bool>)| {
            op(
                e,
                MobOp::ChangeSize {
                    size,
                    unrestricted: unrestricted.unwrap_or(false),
                },
            );
            Ok(())
        },
    );
    // SaveGuardSpot(), SaveGuardSpot(clear), SaveGuardSpot(x, y, z, heading): an NPC's
    m.add_method("SaveGuardSpot", move |_, e, a: Variadic<Value>| {
        if e.r.kind != EntKind::Npc {
            return Ok(());
        }
        let n = |v: Option<&Value>| match v {
            Some(Value::Number(n)) => *n as f32,
            Some(Value::Integer(i)) => *i as f32,
            _ => 0.0,
        };
        let (pos, clear) = if a.len() >= 4 {
            (
                Some([n(a.first()), n(a.get(1)), n(a.get(2)), n(a.get(3))]),
                false,
            )
        } else {
            (None, matches!(a.first(), Some(Value::Boolean(true))))
        };
        op(e, MobOp::SaveGuardSpot { pos, clear });
        Ok(())
    });
    // SendIllusionPacket({race = , gender = , texture = , ...}): a table of what to change
    m.add_method("SendIllusionPacket", |_, e, t: Option<mlua::Table>| {
        let Some(t) = t else { return Ok(()) };
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        fn get<T: mlua::FromLua>(t: &mlua::Table, k: &str) -> Option<T> {
            t.get::<Option<T>>(k).ok().flatten()
        }
        e.host.act(HostAction::Illusion {
            id: e.r.id,
            args: crate::host::IllusionArgs {
                race: get(&t, "race"),
                gender: get(&t, "gender"),
                texture: get(&t, "texture"),
                helmtexture: get(&t, "helmtexture"),
                haircolor: get(&t, "haircolor"),
                beardcolor: get(&t, "beardcolor"),
                eyecolor1: get(&t, "eyecolor1"),
                eyecolor2: get(&t, "eyecolor2"),
                hairstyle: get(&t, "hairstyle"),
                luclinface: get(&t, "luclinface"),
                beard: get(&t, "beard"),
                drakkin_heritage: get(&t, "drakkin_heritage"),
                drakkin_tattoo: get(&t, "drakkin_tattoo"),
                drakkin_details: get(&t, "drakkin_details"),
                size: get(&t, "size"),
            },
        });
        Ok(())
    });
    // SpellFinished(spell_id, target[, slot[, mana_used[, inventory_slot[, resist_adjust[, proc]]]]]): the spell lands at
    // once (lua_mob.cpp:945 .. 973); the resist adjust (default 0) and the proc flag are kept
    m.add_method(
        "SpellFinished",
        |_, e, (spell, target, rest): (u32, Option<AnyUserData>, Variadic<Value>)| {
            let Some(t) = target
                .and_then(|t| t.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind != EntKind::Null)
            else {
                return Ok(false);
            };
            if e.r.kind == EntKind::Null || !e.host.is_valid_spell(spell) {
                return Ok(false);
            }
            // the arguments after the target: slot, mana_used, inventory_slot, resist_adjust, proc
            let int = |i: usize, default: i32| match rest.get(i) {
                Some(Value::Integer(n)) => *n as i32,
                Some(Value::Number(n)) => *n as i32,
                _ => default,
            };
            // the C++ defaults: CastingSlot::Item (22), no mana
            let (slot, mana_used, resist_adjust) = (int(0, 22), int(1, 0), int(3, 0));
            let is_proc = matches!(rest.get(4), Some(Value::Boolean(true)));
            e.host.act(HostAction::SpellFinished {
                caster: e.r.id,
                target: t.id,
                spell,
                resist_adjust,
                is_proc,
                slot,
                mana_used,
            });
            Ok(true)
        },
    );
    m.add_method("SetHeading", |_, e, h: f32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetHeading(h),
            });
        }
        Ok(())
    });
    // FaceTarget([mob]): a null mob means the mob's own target
    m.add_method("FaceTarget", |_, e, other: Option<AnyUserData>| {
        if e.r.kind != EntKind::Null {
            let to = other
                .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind != EntKind::Null)
                .map(|t| t.id);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::FaceTarget(to),
            });
        }
        Ok(())
    });
    // NPC:AddAISpell / RemoveAISpell / SetWaypointPause / SetNPCAggro
    m.add_method(
        "AddAISpell",
        |_,
         e,
         (priority, spell_id, kind, mana_cost, recast_delay, resist_adjust, min_hp, max_hp): (
            i32,
            i32,
            u32,
            i32,
            i32,
            i32,
            Option<i32>,
            Option<i32>,
        )| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::AddAiSpell {
                        priority: priority as i16,
                        spell_id: spell_id as u16,
                        kind,
                        mana_cost: mana_cost as i16,
                        recast_delay,
                        resist_adjust: resist_adjust as i16,
                        min_hp: min_hp.unwrap_or(0) as i8,
                        max_hp: max_hp.unwrap_or(0) as i8,
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method("RemoveAISpell", |_, e, spell_id: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::RemoveAiSpell(spell_id as u16),
            });
        }
        Ok(())
    });
    // Mob:Heal(): the HP back to the maximum
    m.add_method("Heal", |_, e, ()| {
        if let Some(i) = info(e) {
            e.host.act(HostAction::SetHp {
                id: e.r.id,
                hp: i.max_hp,
            });
        }
        Ok(())
    });
    m.add_method("CopyHateList", |_, e, to: Option<mlua::AnyUserData>| {
        let to = to
            .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r))
            .filter(|o| o.kind == EntKind::Npc);
        if let (Some(to), true) = (to, e.r.kind != EntKind::Null) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::CopyHateList(to.id),
            });
        }
        Ok(())
    });
    m.add_method("SetInvisible", |_, e, state: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetInvisible(state.clamp(0, 255) as u8),
            });
        }
        Ok(())
    });
    m.add_method(
        "BuffFadeByEffect",
        |_, e, (effect, skip): (i32, Option<i32>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::BuffFadeByEffect {
                        effect,
                        skip: skip.and_then(|s| usize::try_from(s).ok()),
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method("SetGMStatus", |_, e, status: i32| {
        client_only(e, "SetGMStatus")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetGmStatus(status),
        });
        Ok(())
    });
    m.add_method("UpdateAdmin", |_, e, from_db: Option<bool>| {
        client_only(e, "UpdateAdmin")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UpdateAdmin(from_db.unwrap_or(true)),
        });
        Ok(())
    });
    m.add_method("QuestReadBook", |_, e, (text, ty): (mlua::String, i32)| {
        client_only(e, "QuestReadBook")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::QuestReadBook {
                text: text.as_bytes().to_vec(),
                ty: ty as u8,
            },
        });
        Ok(())
    });
    m.add_method("ReadBookByName", |_, e, (name, ty): (String, u8)| {
        client_only(e, "ReadBookByName")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ReadBookByName { name, ty },
        });
        Ok(())
    });
    m.add_method("GetGuildPublicNote", |_, e, ()| {
        client_only(e, "GetGuildPublicNote")?;
        Ok(info(e)
            .filter(|i| i.guild_id != 0)
            .and_then(|i| {
                e.host.data_call(DataCall::GuildPublicNote {
                    char_id: i.character_id,
                })
            })
            .unwrap_or_default())
    });
    m.add_method("ResetAlternateAdvancementRank", |_, e, aa_id: i32| {
        client_only(e, "ResetAlternateAdvancementRank")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ResetAaRank(aa_id),
        });
        Ok(())
    });
    m.add_method(
        "SendOPTranslocateConfirm",
        |_, e, (caster, spell_id): (AnyUserData, i32)| {
            client_only(e, "SendOPTranslocateConfirm")?;
            let caster = caster.borrow::<Ent>()?.r.id;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::TranslocateConfirm {
                    caster,
                    spell_id: spell_id as u16,
                },
            });
            Ok(())
        },
    );
    // CanEnterZone(zone_short_name[, instance_version]): "" is this zone, -1 this zone's version
    m.add_method(
        "CanEnterZone",
        |_, e, (name, version): (String, Option<i32>)| {
            client_only(e, "CanEnterZone")?;
            let zone_id = if name.is_empty() {
                -1.0
            } else {
                f64::from(e.host.zone_id_by_name(&name))
            };
            let a = [zone_id, f64::from(version.unwrap_or(-1))];
            Ok(e.host
                .mob_get(e.r.id, "CanEnterZone", a)
                .is_some_and(|v| v != 0.0))
        },
    );
    m.add_method("UpdateGroupAAs", |_, e, (points, kind): (i32, u32)| {
        client_only(e, "UpdateGroupAAs")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UpdateGroupAas { points, kind },
        });
        Ok(())
    });
    for name in ["DialogueWindow", "DiaWind"] {
        m.add_method(name, move |_, e, markdown: String| {
            client_only(e, name)?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::DialogueWindow(markdown),
            });
            Ok(())
        });
    }
    // SendGMCommand(message[, ignore_status]): Client::SendGMCommand, true when command_dispatch runs
    // it. The command itself runs after the script's call returns. shortcut: before the zone has
    // loaded its commands (the first command of the zone) the answer is true.
    m.add_method(
        "SendGMCommand",
        |_, e, (message, ignore): (String, Option<bool>)| {
            client_only(e, "SendGMCommand")?;
            let ignore_status = ignore.unwrap_or(false);
            let code = e
                .host
                .gm_command_check(e.r.id, &message, ignore_status)
                .unwrap_or(0);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::GmCommand {
                    message,
                    ignore_status,
                },
            });
            Ok(code >= 0)
        },
    );
    // Fling(x, y, z[, ignore_los[, clip_through_walls]]): the speed is worked out; Fling(value, x, y, z[,
    // ignore_los[, clip_through_walls]]): `value` is the speed
    m.add_method("Fling", |_, e, a: Variadic<Value>| fling_call(e, a));
    m.add_method("ShowZoneShardMenu", |_, e, ()| {
        client_only(e, "ShowZoneShardMenu")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ShowZoneShardMenu,
        });
        Ok(())
    });
    // SendItemScale(inst): Client::SendItemScale, an instance of this client's inventory is scaled again and
    // sent (GetSlotByItemInst: another instance is not found, as in GetSlotByItemInst above)
    m.add_method("SendItemScale", |_, e, inst: AnyUserData| {
        client_only(e, "SendItemScale")?;
        let it = inst.borrow::<ItemInst>()?;
        if let (Some(_), Some((client, slot, bag))) = (it.info.as_ref(), it.origin)
            && client == e.r.id
        {
            e.host.act(HostAction::ItemSet {
                client,
                slot: i32::from(slot),
                bag: bag.map_or(-1, i32::from),
                key: "SendItemScale",
                num: 0,
                text: String::new(),
            });
        }
        Ok(())
    });
    m.add_method("UseAugmentContainer", |_, e, slot: i32| {
        client_only(e, "UseAugmentContainer")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::UseAugmentContainer(slot),
        });
        Ok(())
    });
    m.add_method("LockSharedTask", |_, e, lock: bool| {
        client_only(e, "LockSharedTask")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SharedTaskLockEnd {
                end: false,
                flag: lock,
            },
        });
        Ok(())
    });
    m.add_method("EndSharedTask", |_, e, send_fail: Option<bool>| {
        client_only(e, "EndSharedTask")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SharedTaskLockEnd {
                end: true,
                flag: send_fail.unwrap_or(false),
            },
        });
        Ok(())
    });
    // ReloadDataBuckets(): Mob::LoadDataBucketsCache. The port keeps no bucket cache (data_bucket.rs reads
    // the table each time), so there is nothing to reload: true for a client with a character
    m.add_method("ReloadDataBuckets", |_, e, ()| {
        client_only(e, "ReloadDataBuckets")?;
        Ok(info(e).is_some_and(|i| i.character_id != 0))
    });
    m.add_method(
        "SetEXP",
        |_, e, (exp, aa_exp, resexp): (u64, u64, Option<bool>)| {
            client_only(e, "SetEXP")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetExp {
                    exp,
                    aa_exp,
                    resexp: resexp.unwrap_or(false),
                },
            });
            Ok(())
        },
    );
    m.add_method("ResetTrade", |_, e, ()| {
        client_only(e, "ResetTrade")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ResetTrade,
        });
        Ok(())
    });
    m.add_method("SetGM", |_, e, on: bool| {
        if e.r.kind == EntKind::Client {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetGm(on),
            });
        }
        Ok(())
    });
    // Mob::IsInvisible([other]): without a mob it is false (the C++ default argument)
    m.add_method("IsInvisible", |_, e, other: Option<mlua::AnyUserData>| {
        let other = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|o| o.r))
            .filter(|o| o.kind != EntKind::Null);
        Ok(match other {
            Some(o) if e.r.kind != EntKind::Null => e.host.is_invisible_to(e.r.id, o.id),
            _ => false,
        })
    });
    m.add_method("SetWaypointPause", |_, e, ()| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetWaypointPause,
            });
        }
        Ok(())
    });
    m.add_method("SetNPCAggro", |_, e, on: bool| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetNpcAggro(on),
            });
        }
        Ok(())
    });
    m.add_method(
        "SendAppearanceEffect",
        |_, e, (p1, p2, p3, p4, p5, to): (u32, u32, u32, u32, u32, Option<mlua::AnyUserData>)| {
            if e.r.kind != EntKind::Null {
                // a target that is not a client sends nothing (the C++ checks IsClient)
                let to = match to {
                    None => None,
                    Some(u) => match u.borrow::<Ent>().map(|o| o.r) {
                        Ok(r) if r.kind == EntKind::Client => Some(r.id),
                        _ => return Ok(()),
                    },
                };
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::AppearanceEffect {
                        parms: [p1, p2, p3, p4, p5],
                        to,
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method(
        "FilteredMessage",
        |_, e, (sender, typ, filter, text): (Option<AnyUserData>, u32, i32, String)| {
            client_only(e, "FilteredMessage")?;
            let sender = sender
                .and_then(|o| o.borrow::<Ent>().ok().map(|s| s.r.id))
                .unwrap_or(0);
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::FilteredMessage {
                    sender,
                    typ,
                    filter,
                    text,
                },
            });
            Ok(())
        },
    );
    m.add_method("SendWebLink", |_, e, site: String| {
        if e.r.kind == EntKind::Client && !site.is_empty() {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::WebLink(site),
            });
        }
        Ok(())
    });
    m.add_method("SetFlyMode", |_, e, mode: i32| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetFlyMode(mode.clamp(0, 5) as i8),
            });
        }
        Ok(())
    });
    m.add_method("IsResumedFromZoneSuspend", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.resumed_from_suspend))
    });
    // Mob::SetOOCRegen(percent): the NPC's out-of-combat regen, in place of NPC:OOCRegen
    m.add_method("SetOOCRegen", |_, e, percent: f64| {
        e.host.act(crate::host::HostAction::MobOp {
            id: e.r.id,
            op: crate::MobOp::Set {
                key: "SetOOCRegen",
                args: [percent, 0.0, 0.0, 0.0],
            },
        });
        Ok(())
    });
    // Mob::SetPseudoRoot(on): the mob stands its ground (no walk or run speed) until it is turned off
    m.add_method("SetPseudoRoot", |_, e, on: bool| {
        e.host.act(crate::host::HostAction::MobOp {
            id: e.r.id,
            op: crate::MobOp::Set {
                key: "SetPseudoRoot",
                args: [f64::from(u8::from(on)), 0.0, 0.0, 0.0],
            },
        });
        Ok(())
    });
    // GetMinDMG() / GetMaxDMG(): an NPC's damage range
    m.add_method("GetMinDMG", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| npc_stat(&i, "min_hit") as u32))
    });
    m.add_method("GetMaxDMG", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| npc_stat(&i, "max_hit") as u32))
    });
    m.add_method("IsCasting", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.casting))
    });
    read!("GetAppearance", 0u8, |i| i.appearance);
    // NPC::GetNPCStat: the stat by lower-case name
    m.add_method("GetNPCStat", |_, e, name: String| {
        Ok(info(e).map_or(0.0f32, |i| {
            let n = name.to_lowercase();
            i.npc_stats
                .iter()
                .find(|(k, _)| *k == n)
                .map_or(0.0, |(_, v)| *v)
        }))
    });
    m.add_method("SendSound", |_, e, ()| {
        client_only(e, "SendSound")?;
        e.host.act(HostAction::SendSound { client: e.r.id });
        Ok(())
    });
    m.add_method("ProcessSpecialAbilities", |_, e, s: String| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ProcessSpecialAbilities(s),
            });
        }
        Ok(())
    });
    m.add_method("ChangeRace", |_, e, race: u16| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeRace(race),
        });
        Ok(())
    });
    m.add_method("ChangeGender", |_, e, gender: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeGender(gender),
        });
        Ok(())
    });
    m.add_method("BuffFadeBySpellID", |_, e, spell: u32| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::BuffFadeBySpell(spell),
        });
        Ok(())
    });
    // GetBaseGender: Mob::base_gender, which an illusion (ChangeGender, SetGender) does not change
    m.add_method("GetBaseGender", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.base_gender))
    });
    m.add_method("GetLastName", |_, e, ()| {
        Ok(info(e).map(|i| i.lastname.clone()).unwrap_or_default())
    });
    m.add_method("IsOnHatelist", |_, e, o: Option<AnyUserData>| {
        let t = o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r.id));
        Ok(t.is_some_and(|t| info(e).is_some_and(|i| i.hate_list.contains(&t))))
    });
    m.add_method("GetOwnerID", |_, e, ()| Ok(info(e).map_or(0, |i| i.owner)));
    m.add_method("SetRace", |_, e, race: u16| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetRace(race),
        });
        Ok(())
    });
    m.add_method("SetTexture", |_, e, texture: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetTexture(texture),
        });
        Ok(())
    });
    m.add_method("GetHateListCount", |_, e, ()| {
        Ok(info(e).map_or(0, |i| i.hate_list.len() as u32))
    });
    m.add_method("AssignWaypoints", |_, e, grid: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AssignWaypoints(grid),
            });
        }
        Ok(())
    });
    m.add_method("StopWandering", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::StopWandering,
            });
        }
        Ok(())
    });
    m.add_method("SetTargetable", |_, e, on: bool| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetTargetable(on),
            });
        }
        Ok(())
    });
    // GetPlayerClassBit(class)
    m.add_method("GetClassBitmask", |_, e, ()| {
        Ok(info(e).map_or(0u32, |i| {
            if (1..=16).contains(&i.class) {
                1u32 << (i.class - 1)
            } else {
                0
            }
        }))
    });
    // DropItem(slot): Client::DropItem(slot) (recurse = true): the item becomes a ground object at the client's feet
    m.add_method("DropItem", |_, e, slot: i32| {
        client_only(e, "DropItem")?;
        e.host.act(HostAction::DropItem {
            client: e.r.id,
            slot: slot as i16,
        });
        Ok(())
    });
    // DecreaseByID(item_id, quantity): true when the possessions hold that many (Client::DecreaseByID); the count is
    // the client's own (the bank counts here, the deletion leaves the bank alone, as the C++ does)
    m.add_method("DecreaseByID", |_, e, (item_id, quantity): (u32, i32)| {
        client_only(e, "DecreaseByID")?;
        let have = e.host.client_count_item(e.r.id, item_id);
        if i64::from(have) < i64::from(quantity) {
            return Ok(false);
        }
        e.host.act(HostAction::DecreaseByID {
            client: e.r.id,
            item_id,
            quantity: quantity as i16,
        });
        Ok(true)
    });
    // PutItemInInventory(slot, inst): the instance's item goes into the slot
    m.add_method(
        "PutItemInInventory",
        |_, e, (slot, inst): (i32, mlua::AnyUserData)| {
            client_only(e, "PutItemInInventory")?;
            let Ok(i) = inst.borrow::<ItemInst>() else {
                return Ok(false);
            };
            let Some(info) = i.info.as_ref() else {
                return Ok(false);
            };
            e.host.act(HostAction::PutItemInInventory {
                client: e.r.id,
                slot: slot as i16,
                item_id: info.id,
                charges: info.charges,
                augments: std::array::from_fn(|n| {
                    i.augments.get(n).cloned().flatten().map_or(0, |a| a.id)
                }),
                attuned: info.ext.as_ref().is_some_and(|x| x.attuned),
            });
            Ok(true)
        },
    );
    // DeleteItemInInventory(slot[, quantity[, update_client]])
    m.add_method(
        "DeleteItemInInventory",
        |_, e, (slot, quantity, update): (i32, Option<i32>, Option<bool>)| {
            client_only(e, "DeleteItemInInventory")?;
            e.host.act(HostAction::DeleteItem {
                client: e.r.id,
                slot,
                quantity: quantity.unwrap_or(0),
                update_client: update.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method("Signal", |_, e, signal: i32| signal_call(e, signal));
    m.add_method("CalculateHeadingToTarget", |_, e, (x, y): (f32, f32)| {
        Ok(info(e).map_or(0.0, |i| {
            e.host.heading_angle([i.pos[0], i.pos[1]], [x, y]) as f64
        }))
    });
    // Mob::FindBuff
    // FindBuff(spell_id[, caster_id])
    m.add_method("FindBuff", |_, e, (spell, caster): (u16, Option<u16>)| {
        Ok(info(e).is_some_and(|i| {
            i.buffs
                .iter()
                .any(|b| b.0 == spell && caster.is_none_or(|c| b.1 == c))
        }))
    });
    m.add_method("BuffFadeAll", |_, e, ()| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::BuffFadeAll,
            });
        }
        Ok(())
    });
    // CameraEffect(duration, intensity[, client[, global]])
    m.add_method(
        "CameraEffect",
        |_, e, (duration, intensity, c, _global): (u32, f32, Option<AnyUserData>, Option<bool>)| {
            let client = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .filter(|r| r.kind == EntKind::Client)
                .map(|r| r.id);
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::CameraEffect {
                    client,
                    duration,
                    intensity,
                });
            }
            Ok(())
        },
    );
    m.add_method("SetGrid", |_, e, grid: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetGrid(grid),
            });
        }
        Ok(())
    });
    // `Corpse::Death` does nothing
    m.add_method("Kill", |_, e, ()| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Kill,
            });
        }
        Ok(())
    });
    m.add_method("SetFollowID", |_, e, id: u32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetFollowId(id),
            });
        }
        Ok(())
    });
    m.add_method("StopNavigation", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::StopNavigation,
            });
        }
        Ok(())
    });
    m.add_method("SetGender", |_, e, gender: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetGender(gender),
        });
        Ok(())
    });
    m.add_method("SetEndurance", |_, e, endurance: i64| {
        client_only(e, "SetEndurance")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetEndurance(endurance),
        });
        Ok(())
    });
    m.add_method("SetBaseGender", |_, e, gender: u8| {
        client_only(e, "SetBaseGender")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetBaseGender(gender),
        });
        Ok(())
    });
    m.add_method("PlayMP3", |_, e, file: String| {
        client_only(e, "PlayMP3")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::PlayMp3(file),
        });
        Ok(())
    });
    m.add_method("SendColoredText", |_, e, (color, msg): (u32, String)| {
        client_only(e, "SendColoredText")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ColoredText { color, msg },
        });
        Ok(())
    });
    m.add_method("Disconnect", |_, e, ()| {
        client_only(e, "Disconnect")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Disconnect,
        });
        Ok(())
    });
    m.add_method("ChangeTexture", |_, e, texture: u8| {
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ChangeTexture(texture),
        });
        Ok(())
    });
    m.add_method(
        "HasExpeditionLockout",
        |_, e, (expedition, event): (String, String)| {
            client_only(e, "HasExpeditionLockout")?;
            let cid = info(e).map_or(0, |i| i.character_id);
            Ok(e.host
                .data_call(DataCall::HasDzLockout {
                    char_id: cid,
                    expedition,
                    event,
                })
                .as_deref()
                == Some("1"))
        },
    );
    m.add_method("SetCurrentWP", |_, e, wp: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetCurrentWP(wp),
            });
        }
        Ok(())
    });
    m.add_method("ResumeWandering", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ResumeWandering,
            });
        }
        Ok(())
    });
    for (name, run) in [
        ("NavigateTo", None),
        ("RunTo", Some(true)),
        ("WalkTo", Some(false)),
    ] {
        m.add_method(name, move |_, e, (x, y, z): (f32, f32, f32)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::NavigateTo { x, y, z, run },
                });
            }
            Ok(())
        });
    }
    m.add_method("PauseWandering", |_, e, seconds: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::PauseWandering(seconds),
            });
        }
        Ok(())
    });
    // AI_SetRoambox(distance, max_x, min_x, max_y, min_y[, delay, min_delay])
    m.add_method(
        "AI_SetRoambox",
        |_, e, a: (f32, f32, f32, f32, f32, Option<u32>, Option<u32>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SetRoambox {
                        distance: a.0,
                        max_x: a.1,
                        min_x: a.2,
                        max_y: a.3,
                        min_y: a.4,
                        delay: a.5.unwrap_or(2500),
                        min_delay: a.6.unwrap_or(1000),
                    },
                });
            }
            Ok(())
        },
    );
    // the Inventory reads of a client (`Client::GetInv`) and of a bot (`Bot::GetInv`): `bot_api` registers them too
    m.add_method("CountItemEquippedByID", |_, e, id: u32| {
        count_item_equipped(e, id)
    });
    m.add_method("CountAugmentEquippedByID", |_, e, id: u32| {
        count_augment_equipped(e, id)
    });
    m.add_method("HasAugmentEquippedByID", |_, e, id: u32| {
        has_augment_equipped(e, id)
    });
    m.add_method("HasItemEquippedByID", |_, e, item: u32| {
        has_item_equipped(e, item)
    });
    m.add_method("GetItemIDAt", |_, e, slot: i32| item_id_at(e, slot));
    m.add_method("GetAugmentIDAt", |_, e, (slot, aug): (i32, usize)| {
        augment_id_at(e, slot, aug)
    });
    m.add_method("GetAugmentIDsBySlotID", |lua, e, slot: i32| {
        augment_ids_by_slot(lua, e, slot)
    });
    // HasSkill(skill): Client::HasSkill = GetSkill(skill) > 0 && CanHaveSkill(skill) (a skill cap
    // above 0 for the class at Character:MaxLevel)
    m.add_method("HasSkill", |_, e, skill: u32| {
        client_only(e, "HasSkill")?;
        let have = info(e)
            .and_then(|i| i.skills.get(skill as usize).copied())
            .unwrap_or(0)
            > 0;
        Ok(have && e.host.client_can_have_skill(e.r.id, skill))
    });
    for name in ["GetSkill", "GetRawSkill"] {
        m.add_method(name, move |_, e, skill: usize| {
            client_only(e, name)?;
            Ok(info(e)
                .and_then(|i| i.skills.get(skill).copied())
                .unwrap_or(0))
        });
    }
    m.add_method("GetLanguageSkill", |_, e, lang: usize| {
        client_only(e, "GetLanguageSkill")?;
        Ok(info(e)
            .and_then(|i| i.languages.get(lang).copied())
            .unwrap_or(0))
    });
    m.add_method("IsGrouped", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.group_id != 0))
    });
    // EQ::versions::ClientVersion::RoF2 is 7 (Unknown, Client62, Titanium, SoF, SoD, UF, RoF, RoF2: the
    // `ClientVersion` table of the same name) and its ClientVersionBit 1 << 6
    m.add_method("GetClientVersion", |_, e, ()| {
        client_only(e, "GetClientVersion")?;
        Ok(7u32)
    });
    m.add_method("GetClientVersionBit", |_, e, ()| {
        client_only(e, "GetClientVersionBit")?;
        Ok(64u32)
    });
    m.add_method("HasZoneFlag", |_, e, zone: u32| {
        client_only(e, "HasZoneFlag")?;
        Ok(info(e).is_some_and(|i| i.zone_flags.contains(&zone)))
    });
    for (name, set) in [("SetZoneFlag", true), ("ClearZoneFlag", false)] {
        m.add_method(name, move |_, e, zone: u32| {
            client_only(e, name)?;
            e.host.act(HostAction::ZoneFlag {
                client: e.r.id,
                zone,
                set,
            });
            Ok(())
        });
    }
    m.add_method("AddAAPoints", |_, e, points: u32| {
        client_only(e, "AddAAPoints")?;
        e.host.act(HostAction::AddAaPoints {
            client: e.r.id,
            points,
        });
        Ok(())
    });
    m.add_method("NotifyNewTitlesAvailable", |_, e, ()| {
        client_only(e, "NotifyNewTitlesAvailable")?;
        e.host.act(HostAction::NotifyNewTitles { client: e.r.id });
        Ok(())
    });
    m.add_method("KeyRingCheck", |_, e, item: u32| {
        client_only(e, "KeyRingCheck")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingCheck {
                char_id: cid,
                item_id: item,
            })
            .as_deref()
            == Some("1"))
    });
    // The spell book and the gems (IsValidSpell: shortcut, not 0, not 0xFFFFFFFF and below 65536)
    // Client::MemmedCount: the gems that hold a valid spell
    m.add_method("MemmedCount", |_, e, ()| {
        client_only(e, "MemmedCount")?;
        Ok(e.host
            .client_spells(e.r.id)
            .mem
            .iter()
            .filter(|&&s| valid_spell(s))
            .count())
    });
    m.add_method("GetMemmedSpells", |lua, e, ()| {
        client_only(e, "GetMemmedSpells")?;
        let t = lua.create_table()?;
        for s in e
            .host
            .client_spells(e.r.id)
            .mem
            .into_iter()
            .filter(|&s| valid_spell(s))
        {
            t.push(s)?;
        }
        Ok(t)
    });
    // Client::FindSpellBookSlotBySpellID
    m.add_method("FindSpellBookSlotBySpellID", |_, e, spell: u32| {
        client_only(e, "FindSpellBookSlotBySpellID")?;
        Ok(e.host
            .client_spells(e.r.id)
            .book
            .iter()
            .position(|&s| s == spell)
            .map_or(-1, |p| p as i32))
    });
    m.add_method("HasSpellScribed", |_, e, spell: u32| {
        client_only(e, "HasSpellScribed")?;
        Ok(e.host.client_spells(e.r.id).book.contains(&spell))
    });
    m.add_method(
        "GetNextAvailableSpellBookSlot",
        |_, e, start: Option<usize>| {
            client_only(e, "GetNextAvailableSpellBookSlot")?;
            Ok(e.host
                .client_spells(e.r.id)
                .book
                .iter()
                .enumerate()
                .skip(start.unwrap_or(0))
                .find(|(_, s)| !valid_spell(**s))
                .map_or(-1, |(i, _)| i as i32))
        },
    );
    // Client::HasDisciplineLearned
    m.add_method("HasDisciplineLearned", |_, e, spell: u32| {
        client_only(e, "HasDisciplineLearned")?;
        Ok(spell != 0 && e.host.client_spells(e.r.id).disciplines.contains(&spell))
    });
    m.add_method(
        "AddExpeditionLockout",
        |_, e, (expedition, event, seconds, uuid): (String, String, u32, Option<String>)| {
            client_only(e, "AddExpeditionLockout")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AddDzLockout {
                    expedition,
                    event,
                    seconds,
                    uuid: uuid.unwrap_or_default(),
                },
            });
            Ok(())
        },
    );
    m.add_method("CanHaveSkill", |_, e, skill: u32| {
        client_only(e, "CanHaveSkill")?;
        Ok(e.host.client_can_have_skill(e.r.id, skill))
    });
    // GetDeityName: Deity::GetName of the mob's deity
    m.add_method("GetDeityName", |_, e, ()| {
        Ok(match info(e).map_or(0, |i| i.deity) {
            140 | 396 => "Agnostic",
            201 => "Bertoxxulous",
            202 => "Brell Serilis",
            203 => "Cazic-Thule",
            204 => "Erollisi Marr",
            205 => "Bristlebane",
            206 => "Innoruuk",
            207 => "Karana",
            208 => "Mithaniel Marr",
            209 => "Prexus",
            210 => "Quellious",
            211 => "Rallos Zek",
            212 => "Rodcet Nife",
            213 => "Solusek Ro",
            214 => "The Tribunal",
            215 => "Tunare",
            216 => "Veeshan",
            _ => "UNKNOWN DEITY",
        })
    });
    m.add_method("MaxSkill", |_, e, skill: u32| {
        client_only(e, "MaxSkill")?;
        Ok(e.host.client_max_skill(e.r.id, skill))
    });
    m.add_method("GuildID", |_, e, ()| {
        client_only(e, "GuildID")?;
        Ok(info(e).map_or(0, |i| i.guild_id))
    });
    m.add_method(
        "CashReward",
        |lua, e, (copper, silver, gold, platinum): (u32, u32, u32, u32)| {
            client_only(e, "CashReward")?;
            crate::handin::note_money(lua, e.r.id, copper, silver, gold, platinum);
            e.host.act(HostAction::CashReward {
                client: e.r.id,
                copper,
                silver,
                gold,
                platinum,
            });
            Ok(())
        },
    );
    m.add_method("Save", |_, e, _commit: Option<i32>| {
        client_only(e, "Save")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::ClientSave,
        });
        Ok(())
    });
    // NukeItem(item_id[, where]): where is a bit set (worn 1, personal 2, bank 4, ..., cursor 32), 0xFF = all
    m.add_method("NukeItem", |_, e, (item_id, wh): (u32, Option<u8>)| {
        client_only(e, "NukeItem")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::NukeItem {
                item_id,
                wh: wh.unwrap_or(0xFF),
            },
        });
        Ok(())
    });
    m.add_method("GetAlternateCurrencyValue", |_, e, currency: u32| {
        client_only(e, "GetAlternateCurrencyValue")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::AltCurrencyValue {
                char_id: cid,
                currency_id: currency,
            })
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0))
    });
    m.add_method(
        "AddAlternateCurrencyValue",
        |_, e, (c, amount): (u32, i64)| {
            client_only(e, "AddAlternateCurrencyValue")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencyAdd {
                    currency: c,
                    amount,
                },
            });
            Ok(())
        },
    );
    m.add_method(
        "SetAlternateCurrencyValue",
        |_, e, (c, value): (u32, u32)| {
            client_only(e, "SetAlternateCurrencyValue")?;
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencySet { currency: c, value },
            });
            Ok(())
        },
    );
    // RemoveAlternateCurrencyValue(currency, amount): true when the balance covered it
    m.add_method(
        "RemoveAlternateCurrencyValue",
        |_, e, (c, amount): (u32, u32)| {
            client_only(e, "RemoveAlternateCurrencyValue")?;
            let cid = info(e).map_or(0, |i| i.character_id);
            let have = e
                .host
                .data_call(DataCall::AltCurrencyValue {
                    char_id: cid,
                    currency_id: c,
                })
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            if have < amount {
                return Ok(false);
            }
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::AltCurrencyAdd {
                    currency: c,
                    amount: -i64::from(amount),
                },
            });
            Ok(true)
        },
    );
    m.add_method("SetBaseRace", |_, e, race: u16| {
        client_only(e, "SetBaseRace")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetBaseRace(race),
        });
        Ok(())
    });
    m.add_method("SetDeity", |_, e, deity: u32| {
        client_only(e, "SetDeity")?;
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetDeity(deity),
        });
        Ok(())
    });
    // HasClassID(class): the class, or a class of the fork's class mask
    m.add_method("HasClassID", |_, e, class: u32| {
        client_only(e, "HasClassID")?;
        Ok(info(e).is_some_and(|i| {
            if i.class_mask == 0 {
                u32::from(i.class) == class
            } else {
                class < 32 && i.class_mask & (1u32 << class) != 0
            }
        }))
    });
    m.add_method("LearnRecipe", |_, e, recipe: u32| {
        client_only(e, "LearnRecipe")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        if let Some(name) = e.host.data_call(DataCall::LearnRecipe {
            char_id: cid,
            recipe_id: recipe,
        }) {
            // MessageString(Chat::LightBlue, TRADESKILL_LEARN_RECIPE, name)
            e.host
                .mob_message(e.r.id, 4, &format!("You have learned the recipe {name}!"));
        }
        Ok(())
    });
    m.add_method("GetRecipeMadeCount", |_, e, id: u32| {
        client_only(e, "GetRecipeMadeCount")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(crate::recipe_api::char_recipe(
            &*e.host,
            "recipe_made",
            cid,
            id,
        ))
    });
    m.add_method("HasRecipeLearned", |_, e, id: u32| {
        client_only(e, "HasRecipeLearned")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(crate::recipe_api::char_recipe(&*e.host, "recipe_learned", cid, id) != 0)
    });
    // the account's flags, age and auto login character name (`account_flags`, `account`)
    fn acct(e: &Ent, what: &'static str, name: String) -> Option<String> {
        e.host.data_call(DataCall::NameLookup {
            what,
            id: info(e).map_or(0, |i| i.account_id),
            name,
        })
    }
    m.add_method("GetAccountFlag", |_, e, flag: String| {
        client_only(e, "GetAccountFlag")?;
        Ok(acct(e, "acct_flag_get", flag).unwrap_or_default())
    });
    m.add_method("GetAccountFlags", |lua, e, ()| {
        client_only(e, "GetAccountFlags")?;
        let v = acct(e, "acct_flags", String::new()).unwrap_or_default();
        lua.create_sequence_from(
            v.split('\u{1f}')
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        )
    });
    m.add_method("SetAccountFlag", |_, e, (flag, value): (String, String)| {
        client_only(e, "SetAccountFlag")?;
        acct(e, "acct_flag_set", format!("{flag}\u{1f}{value}"));
        Ok(())
    });
    m.add_method("ClearAccountFlag", |_, e, flag: String| {
        client_only(e, "ClearAccountFlag")?;
        acct(e, "acct_flag_clear", flag);
        Ok(())
    });
    m.add_method("GetAccountAge", |_, e, ()| {
        client_only(e, "GetAccountAge")?;
        Ok(acct(e, "acct_age", String::new())
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0) as i32)
    });
    m.add_method("GetAutoLoginCharacterName", |_, e, ()| {
        client_only(e, "GetAutoLoginCharacterName")?;
        Ok(acct(e, "acct_auto_login_get", String::new()).unwrap_or_default())
    });
    // SetAutoLoginCharacterName([name]): this character's clean name by default
    m.add_method("SetAutoLoginCharacterName", |_, e, name: Option<String>| {
        client_only(e, "SetAutoLoginCharacterName")?;
        let name = name.unwrap_or_else(|| info(e).map_or(String::new(), |i| clean_name(&i.name)));
        Ok(acct(e, "acct_auto_login_set", name).as_deref() == Some("1"))
    });
    // the PEQ zone flags (`character_peqzone_flags`): the database is the state
    fn peq(e: &Ent, what: &'static str, zone: u32) -> Option<String> {
        e.host.data_call(DataCall::NameLookup {
            what,
            id: info(e).map_or(0, |i| i.character_id),
            name: zone.to_string(),
        })
    }
    m.add_method("HasPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "HasPEQZoneFlag")?;
        Ok(peq(e, "peq_flag_has", zone).as_deref() == Some("1"))
    });
    m.add_method("GetPEQZoneFlags", |lua, e, ()| {
        client_only(e, "GetPEQZoneFlags")?;
        let v = peq(e, "peq_flags", 0).unwrap_or_default();
        lua.create_sequence_from(v.split(',').filter_map(|s| s.parse::<u32>().ok()))
    });
    m.add_method("SetPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "SetPEQZoneFlag")?;
        peq(e, "peq_flag_set", zone);
        Ok(())
    });
    m.add_method("ClearPEQZoneFlag", |_, e, zone: u32| {
        client_only(e, "ClearPEQZoneFlag")?;
        peq(e, "peq_flag_clear", zone);
        Ok(())
    });
    // SendZoneFlagInfo(to) / SendPEQZoneFlagInfo(to): the flags of this client, told to `to`
    for name in ["SendZoneFlagInfo", "SendPEQZoneFlagInfo"] {
        m.add_method(name, move |_, e, to: AnyUserData| {
            client_only(e, name)?;
            let Ok(to) = to.borrow::<Ent>() else {
                return Ok(());
            };
            if to.r.kind == EntKind::Client {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: name,
                        args: [f64::from(to.r.id), 0.0, 0.0, 0.0],
                    },
                });
            }
            Ok(())
        });
    }
    // the zone reads the flags from the database each time: nothing to reload
    m.add_method("LoadPEQZoneFlags", |_, e, ()| {
        client_only(e, "LoadPEQZoneFlags")
    });
    // RemoveAAPoints(points): false when the client has fewer
    m.add_method("RemoveAAPoints", |_, e, points: u32| {
        client_only(e, "RemoveAAPoints")?;
        let have = e
            .host
            .mob_get(e.r.id, "GetAAPoints", [0.0; 2])
            .unwrap_or(0.0) as u32;
        if have < points {
            return Ok(false);
        }
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Set {
                key: "RemoveAAPoints",
                args: [f64::from(points), 0.0, 0.0, 0.0],
            },
        });
        Ok(true)
    });
    // TakePlatinum(platinum[, update_client]): false when the client carries less
    m.add_method(
        "TakePlatinum",
        |_, e, (platinum, update): (u32, Option<bool>)| {
            client_only(e, "TakePlatinum")?;
            // the host checks the purse against the copper of the platinum, counting what this event queued
            Ok(e.host.client_take_money(
                e.r.id,
                u64::from(platinum) * 1000,
                update.unwrap_or(false),
            ))
        },
    );
    // ScribeSpells(min_level, max_level): Client::ScribeSpells, the count it scribes: the scribeable spells
    // (gates included) that fit the free spell book slots, read before the scribing runs. The levels are uint8
    m.add_method("ScribeSpells", |_, e, (min, max): (i64, i64)| {
        client_only(e, "ScribeSpells")?;
        let (min, max) = (min as u8, max as u8);
        let packed = f64::from(u32::from(min) * 256 + u32::from(max));
        let n = e
            .host
            .mob_get(e.r.id, "LearnListCount", [packed, 0.0])
            .unwrap_or(0.0) as usize;
        let free = e
            .host
            .client_spells(e.r.id)
            .book
            .iter()
            .filter(|s| !valid_spell(**s))
            .count();
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::Set {
                key: "ScribeSpells",
                args: [f64::from(min), f64::from(max), 0.0, 0.0],
            },
        });
        Ok(n.min(free))
    });
    // GetLearnableDisciplines / GetScribeableSpells([min_level[, max_level]]): the spell ids, ascending
    for (name, kind) in [
        ("GetLearnableDisciplines", 1u32),
        ("GetScribeableSpells", 0),
    ] {
        m.add_method(name, move |lua, e, (min, max): (Option<u8>, Option<u8>)| {
            client_only(e, name)?;
            let packed = f64::from(
                kind * 65536 + u32::from(min.unwrap_or(0)) * 256 + u32::from(max.unwrap_or(0)),
            );
            let n = e
                .host
                .mob_get(e.r.id, "LearnListCount", [packed, 0.0])
                .unwrap_or(0.0) as usize;
            let t = lua.create_table()?;
            for i in 0..n.min(100_000) {
                if let Some(v) = e.host.mob_get(e.r.id, "LearnListAt", [packed, i as f64]) {
                    t.set(i + 1, v as u32)?;
                }
            }
            Ok(t)
        });
    }
    // GetCorpseCount() / GetCorpseID(nth): the character corpse rows (GetCorpseItemAt is not ported)
    m.add_method("GetCorpseCount", |_, e, ()| {
        client_only(e, "GetCorpseCount")?;
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_count",
                id: info(e).map_or(0, |i| i.character_id),
                name: String::new(),
            })
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0))
    });
    // GetCorpseItemAt(corpse_id, slot): Client::GetCorpseItemAt, the item id in that equip slot of the
    // corpse (0 for corpse 0 or an empty slot)
    m.add_method("GetCorpseItemAt", |_, e, (corpse, slot): (i32, i32)| {
        client_only(e, "GetCorpseItemAt")?;
        if corpse == 0 {
            return Ok(0);
        }
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_item_at",
                id: corpse as u32,
                name: (slot as u16).to_string(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0))
    });
    m.add_method("GetCorpseID", |_, e, nth: i32| {
        client_only(e, "GetCorpseID")?;
        Ok(e.host
            .data_call(DataCall::NameLookup {
                what: "corpse_nth",
                id: info(e).map_or(0, |i| i.character_id),
                name: nth.to_string(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0))
    });
    // Client::KeyRingLoad order: the item ids ascending
    fn key_ring(e: &Ent) -> Vec<u32> {
        let cid = info(e).map_or(0, |i| i.character_id);
        e.host
            .data_call(DataCall::KeyRingList { char_id: cid })
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.parse().ok())
            .collect()
    }
    m.add_method("GetKeyRing", |lua, e, ()| {
        client_only(e, "GetKeyRing")?;
        lua.create_sequence_from(key_ring(e))
    });
    m.add_method("KeyRingClear", |_, e, ()| {
        client_only(e, "KeyRingClear")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingClear { char_id: cid })
            .is_some())
    });
    m.add_method("KeyRingRemove", |_, e, item: u32| {
        client_only(e, "KeyRingRemove")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingRemove {
                char_id: cid,
                item_id: item,
            })
            .is_some())
    });
    // KeyRingList([client]): the keys to the target (default: self), an item that does not exist is skipped
    m.add_method("KeyRingList", |_, e, to: Option<mlua::AnyUserData>| {
        client_only(e, "KeyRingList")?;
        let to = match to {
            Some(u) => match u.borrow::<Ent>() {
                Ok(t) if t.r.kind == EntKind::Client => t.r.id,
                _ => return Ok(()),
            },
            None => e.r.id,
        };
        let mut head = "Keys on Keyring:".to_string();
        if to != e.r.id {
            head = format!(
                "Keys on Keyring for {}:",
                info(e).map_or(String::new(), |i| clean_name(&i.name))
            );
        }
        e.host.mob_message(to, 4, &head);
        let links = e.host.rule("World:UseItemLinksForKeyRing").as_deref() == Some("true");
        for id in key_ring(e) {
            let Some(ItemVal::Str(name)) = e.host.item_field(id, "Name") else {
                continue;
            };
            e.host
                .mob_message(to, 4, &if links { e.host.item_link(id) } else { name });
        }
        Ok(())
    });
    m.add_method("KeyRingAdd", |_, e, item: u32| {
        client_only(e, "KeyRingAdd")?;
        let cid = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::KeyRingAdd {
                char_id: cid,
                item_id: item,
            })
            .as_deref()
            == Some("1"))
    });
    // AddItem({item_id = , charges = , augment_one = ..., attuned = , slot_id = })
    m.add_method("AddItem", |_, e, args: mlua::MultiValue| add_item(e, args));
    // GetRaid(): a null raid (`valid` false) when the client is in none
    m.add_method("GetRaid", |lua, e, ()| {
        let i = info(e).unwrap_or_default();
        lua.create_userdata(Raid {
            host: e.host.clone(),
            id: i.raid_id,
            members: i.raid_members.clone(),
        })
    });
    // GetLDoNWins / GetLDoNLosses (the five themes summed as uint32) and the *Theme(theme) getters
    // (0 for a theme outside GUK..TAK), read live from the profile
    fn ldon(e: &Ent) -> crate::LdonStats {
        e.host.client_ldon_stats(e.r.id).unwrap_or_default()
    }
    fn theme(v: &[i32; 5], t: i64) -> i64 {
        if (1..=5).contains(&t) {
            i64::from(v[t as usize - 1] as u32 as i32)
        } else {
            0
        }
    }
    fn sum(v: &[i32; 5]) -> i64 {
        i64::from(v.iter().fold(0u32, |a, b| a.wrapping_add(*b as u32)) as i32)
    }
    m.add_method("GetLDoNWins", |_, e, ()| {
        client_only(e, "GetLDoNWins")?;
        Ok(sum(&ldon(e).wins))
    });
    m.add_method("GetLDoNLosses", |_, e, ()| {
        client_only(e, "GetLDoNLosses")?;
        Ok(sum(&ldon(e).losses))
    });
    m.add_method("GetLDoNWinsTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNWinsTheme")?;
        Ok(theme(&ldon(e).wins, t))
    });
    m.add_method("GetLDoNLossesTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNLossesTheme")?;
        Ok(theme(&ldon(e).losses, t))
    });
    m.add_method("GetLDoNPointsTheme", |_, e, t: i64| {
        client_only(e, "GetLDoNPointsTheme")?;
        Ok(theme(&ldon(e).points, t))
    });
    m.add_method("UpdateLDoNPoints", |_, e, (t, points): (u32, i32)| {
        client_only(e, "UpdateLDoNPoints")?;
        e.host.act(HostAction::LdonPoints {
            client: e.r.id,
            theme: t,
            points,
        });
        Ok(())
    });
    // GetInventorySlots(): every slot id of the possessions, bank and shared bank and of their bags
    m.add_method("GetInventorySlots", |lua, e, ()| {
        client_only(e, "GetInventorySlots")?;
        const RANGES: [(i16, i16); 7] = [
            (0, 33),
            (4010, 6009),
            (6010, 6209),
            (2000, 2023),
            (6210, 11009),
            (2500, 2501),
            (11010, 11409),
        ];
        lua.create_sequence_from(RANGES.iter().flat_map(|&(b, e)| b..=e))
    });
    // GetRaidOrGroupOrSelf([clients_only]): the raid's members in this zone, else the group's, else the
    // client itself (clients_only leaves out bots and mercenaries)
    m.add_method(
        "GetRaidOrGroupOrSelf",
        |lua, e, clients_only: Option<bool>| {
            client_only(e, "GetRaidOrGroupOrSelf")?;
            let i = info(e).unwrap_or_default();
            let ids: Vec<u32> = if i.raid_id != 0 {
                i.raid_members.iter().map(|m| m.1).collect()
            } else if i.group_id != 0 {
                i.group_members.clone()
            } else {
                vec![e.r.id]
            };
            let refs = ids
                .into_iter()
                .filter(|&id| id != 0)
                .map(|id| kind_of(&e.host, id))
                .filter(|r| !clients_only.unwrap_or(false) || r.kind == EntKind::Client);
            let t = lua.create_table()?;
            for r in refs {
                t.push(mk(lua, &e.host, r)?)?;
            }
            Ok(t)
        },
    );
    m.add_method("IsRaidGrouped", |_, e, ()| {
        Ok(info(e).is_some_and(|i| i.raid_id != 0))
    });
    m.add_method("GetGroup", |lua, e, ()| get_group(lua, e));
    // GetFactionLevel(char_id, npc_id, race, class, deity, faction, npc): Client::GetFactionLevel
    // with the faction values of this client and the race / class / deity given
    m.add_method(
        "GetFactionLevel",
        |_,
         e,
         (char_id, _npc_id, race, class, deity, faction, npc): (
            u32,
            u32,
            u32,
            u32,
            u32,
            i32,
            Value,
        )| {
            client_only(e, "GetFactionLevel")?;
            let npc = match npc {
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .filter(|n| n.r.kind != EntKind::Null)
                    .map(|n| n.r.id),
                _ => None,
            };
            Ok(e.host.client_faction_level(
                e.r.id,
                crate::host::FactionArgs {
                    char_id,
                    race,
                    class,
                    deity,
                    faction,
                    npc,
                },
            ))
        },
    );
    // HasItemOnCorpse(item_id): an item (or augment) on any of the character's corpses
    m.add_method("HasItemOnCorpse", |_, e, item_id: u32| {
        client_only(e, "HasItemOnCorpse")?;
        let char_id = info(e).map_or(0, |i| i.character_id);
        Ok(e.host
            .data_call(DataCall::ItemOnCorpse { char_id, item_id })
            .as_deref()
            == Some("1"))
    });
    // GetIPString(): Client::GetIPString, the address of GetIP (in_addr: the first octet is the low byte)
    m.add_method("GetIPString", |_, e, ()| {
        client_only(e, "GetIPString")?;
        Ok(ip_string(e))
    });
    // GetIPExemption(): Database::GetIPExemption, the `ip_exemptions` amount of the address, else the
    // rule World:MaxClientsPerIP
    m.add_method("GetIPExemption", |_, e, ()| {
        client_only(e, "GetIPExemption")?;
        let row = e.host.data_call(DataCall::IpExemption { ip: ip_string(e) });
        Ok(row.and_then(|v| v.parse::<i32>().ok()).unwrap_or_else(|| {
            e.host
                .rule("World:MaxClientsPerIP")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        }))
    });
    m.add_method("SetIPExemption", |_, e, amount: i32| {
        client_only(e, "SetIPExemption")?;
        e.host.data_call(DataCall::SetIpExemption {
            ip: ip_string(e),
            amount,
        });
        Ok(())
    });
    m.add_method("GetInventory", |lua, e, ()| {
        client_only(e, "GetInventory")?;
        lua.create_userdata(Inventory {
            host: e.host.clone(),
            client: e.r.id,
        })
    });
    // GetBindX/Y/Z/Heading/ZoneID([index]): m_pp.binds[index] (index 0 by default)
    for (name, field) in [
        ("GetBindX", 0usize),
        ("GetBindY", 1),
        ("GetBindZ", 2),
        ("GetBindHeading", 3),
    ] {
        m.add_method(name, move |_, e, index: Option<u32>| {
            client_only(e, name)?;
            Ok(e.host
                .client_bind(e.r.id, index.unwrap_or(0))
                .map_or(0.0, |b| b.1[field]))
        });
    }
    m.add_method("GetBindZoneID", |_, e, index: Option<u32>| {
        client_only(e, "GetBindZoneID")?;
        Ok(e.host
            .client_bind(e.r.id, index.unwrap_or(0))
            .map_or(0, |b| b.0))
    });
    // Popup(title, text[, popup_id[, negative_id[, buttons[, duration[, button0, button1[, sound]]]]]])
    m.add_method("Popup", |_, e, a: Variadic<Value>| {
        client_only(e, "Popup")?;
        let text = |i: usize| match a.get(i) {
            Some(Value::String(s)) => Some(s.to_string_lossy()),
            Some(Value::Integer(n)) => Some(n.to_string()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        let n = |i: usize| a.get(i).map_or(0, |v| num(v) as u32);
        let (Some(title), Some(body)) = (text(0), text(1)) else {
            return Err(mlua::Error::runtime("Popup: no matching overload"));
        };
        e.host.act(HostAction::Popup {
            client: e.r.id,
            title,
            text: body,
            popup_id: n(2),
            negative_id: n(3),
            buttons: n(4),
            duration: n(5),
            button_names: text(6).zip(text(7)),
            sound_controls: n(8),
        });
        Ok(())
    });
    // SendMarqueeMessage / Marquee: (type, message[, duration]) or (type, priority, fade_in,
    // fade_out, duration, message); the short form is priority 510, fade in 0, fade out 3000,
    // duration 3000 by default
    for name in ["SendMarqueeMessage", "Marquee"] {
        m.add_method(name, move |_, e, a: Variadic<Value>| {
            client_only(e, name)?;
            let n = |i: usize| a.get(i).map_or(0, |v| num(v) as u32);
            let s = |i: usize| match a.get(i) {
                Some(Value::String(s)) => s.to_string_lossy(),
                Some(v) => num(v).to_string(),
                None => String::new(),
            };
            let (priority, fade_in, fade_out, duration, text) = if a.len() >= 6 {
                (n(1), n(2), n(3), n(4), s(5))
            } else {
                (510, 0, 3000, if a.len() >= 3 { n(2) } else { 3000 }, s(1))
            };
            e.host.act(HostAction::Marquee {
                client: e.r.id,
                typ: n(0),
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            });
            Ok(())
        });
    }
    // QuestSay(client, text[, {speak_mode, journal_mode, language, message_type}])
    m.add_method(
        "QuestSay",
        |_, e, (client, text, opts): (AnyUserData, String, Option<mlua::Table>)| {
            if e.r.kind != EntKind::Npc {
                return Ok(());
            }
            let Some(c) = client.borrow::<Ent>().ok().map(|c| c.r) else {
                return Ok(());
            };
            if c.kind != EntKind::Client {
                return Ok(());
            }
            let get = |k: &str, d: i32| {
                opts.as_ref()
                    .and_then(|t| t.get::<Option<i32>>(k).ok().flatten())
                    .unwrap_or(d)
            };
            // the rule turns the journal off whatever the script asks (Log2 = 2)
            let journal = if e
                .host
                .rule("NPC:EnableNPCQuestJournal")
                .is_some_and(|v| v == "true" || v == "1")
            {
                get("journal_mode", 2)
            } else {
                0
            };
            // EntityList::QuestJournalledSayClose: the saylinks go in unless the dialogue window shows it
            let window = e
                .host
                .rule("Chat:QuestDialogueUsesDialogueWindow")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let text = if window {
                text
            } else {
                crate::saylink_inject::inject_if(&*e.host, "Chat:AutoInjectSaylinksToSay", text)
            };
            e.host.act(HostAction::QuestSay {
                npc: e.r.id,
                client: c.id,
                text,
                // Journal::SpeakMode::Say, CommonTongue, Chat::NPCQuestSay
                speak_mode: get("speak_mode", 1),
                journal_mode: journal,
                language: get("language", 0),
                msg_type: get("message_type", 10) as u32,
            });
            Ok(())
        },
    );
    // ---- changes ----
    m.add_method(
        "RemoveFromHateList",
        |_, e, o: Option<mlua::AnyUserData>| {
            let target = o.and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r.id));
            if let (EntKind::Npc, Some(target)) = (e.r.kind, target.filter(|&t| t != 0)) {
                e.host.act(HostAction::RemoveFromHateList {
                    npc: e.r.id,
                    target,
                });
            }
            Ok(())
        },
    );
    m.add_method("WipeHateList", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::WipeHateList { npc: e.r.id });
        }
        Ok(())
    });
    // TypesTemporaryPets(type_id[, target[, name[, duration[, follow[, stick]]]]])
    m.add_method("TypesTemporaryPets", |_, e, args: Variadic<Value>| {
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        let int = |i: usize| match args.get(i) {
            Some(Value::Integer(v)) => *v as u32,
            Some(Value::Number(n)) => *n as u32,
            _ => 0,
        };
        let target = match args.get(1) {
            Some(Value::UserData(o)) => o.borrow::<Ent>().map_or(0, |o| o.r.id),
            _ => 0,
        };
        let name = match args.get(2) {
            Some(Value::String(s)) => s.to_str().map(|s| s.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        let flag = |i: usize, default: bool| match args.get(i) {
            Some(Value::Boolean(b)) => *b,
            _ => default,
        };
        e.host.act(HostAction::TypesTemporaryPets {
            owner: e.r.id,
            npc_type: int(0),
            target,
            name,
            duration: int(3),
            follow: flag(4, true),
            stick: flag(5, false),
        });
        Ok(())
    });
    m.add_method("AddToHateList", |_, e, args: Variadic<Value>| {
        // AddToHateList(other, hate = 0, damage = 0, yell_for_help = true, ...) (lua_mob.cpp:1057-1080)
        if let (true, Some(Value::UserData(o))) = (e.r.kind == EntKind::Npc, args.first())
            && let Ok(o) = o.borrow::<Ent>()
            && o.r.kind != EntKind::Null
        {
            let num = |i: usize| match args.get(i) {
                Some(Value::Integer(i)) => *i,
                Some(Value::Number(n)) => *n as i64,
                _ => 0,
            };
            e.host.act(HostAction::AddToHateList {
                npc: e.r.id,
                target: o.r.id,
                hate: num(1),
                damage: num(2),
                yell: !matches!(args.get(3), Some(Value::Boolean(false))),
            });
        }
        Ok(())
    });
    // the NPC's loot (NPC::AddLootTable, RemoveItem, ClearLootItems, AddLootCash, RemoveLootCash)
    m.add_method("AddLootTable", |_, e, id: Option<u32>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::NpcAddLootTable {
                npc: e.r.id,
                table: id,
            });
        }
        Ok(())
    });
    m.add_method(
        "RemoveItem",
        |_, e, (item_id, quantity, slot): (u32, Option<u16>, Option<u16>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcRemoveItem {
                    npc: e.r.id,
                    item_id,
                    quantity: quantity.unwrap_or(0),
                    slot: slot.unwrap_or(0),
                });
            } else if e.r.kind == EntKind::Client {
                // Client:RemoveItem(item_id[, quantity]): `Client::RemoveItem(item_id, quantity = 1)`
                e.host.act(HostAction::RemoveItem {
                    client: e.r.id,
                    item_id,
                    quantity: u32::from(quantity.unwrap_or(1)),
                });
            }
            Ok(())
        },
    );
    // ClearLootItems, and ClearItemList, its upstream Lua name
    for name in ["ClearLootItems", "ClearItemList"] {
        m.add_method(name, |_, e, ()| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcClearLoot { npc: e.r.id });
            }
            Ok(())
        });
    }
    m.add_method(
        "AddLootCash",
        |_, e, (copper, silver, gold, platinum): (u32, u32, u32, u32)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::NpcLootCash {
                    npc: e.r.id,
                    copper,
                    silver,
                    gold,
                    platinum,
                });
            }
            Ok(())
        },
    );
    m.add_method("RemoveLootCash", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::NpcLootCash {
                npc: e.r.id,
                copper: 0,
                silver: 0,
                gold: 0,
                platinum: 0,
            });
        }
        Ok(())
    });
    m.add_method("Depop", |_, e, start_timer: Option<bool>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::Depop {
                id: e.r.id,
                start_timer: start_timer.unwrap_or(true),
            });
        }
        Ok(())
    });
    // DoAnim(anim[, speed[, ackreq[, filter]]]): the ack request and the filter are the clients'
    m.add_method(
        "DoAnim",
        |_, e, (anim, speed, _ack, _filter): (i32, Option<i32>, Option<bool>, Option<i32>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::DoAnim {
                    id: e.r.id,
                    anim,
                    speed: speed.unwrap_or(0),
                });
            }
            Ok(())
        },
    );
    m.add_method("SetHP", |_, e, hp: i64| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetHp { id: e.r.id, hp });
        }
        Ok(())
    });
    m.add_method("SetLevel", |_, e, (level, _command): (u8, Option<bool>)| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::SetLevel { id: e.r.id, level });
        }
        Ok(())
    });
    // NPC:MoveTo(x, y, z, h, save_guard): NPC::MoveTo, the NPC walks there
    m.add_method(
        "MoveTo",
        |_, e, (x, y, z, h, save): (f32, f32, f32, Option<f32>, Option<bool>)| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::MoveTo {
                        pos: [x, y, z, h.unwrap_or(0.0)],
                        save_guard: save.unwrap_or(false),
                    },
                });
            }
            Ok(())
        },
    );
    m.add_method(
        "GMMove",
        |_, e, (x, y, z, h, save_guard_spot): (f32, f32, f32, Option<f32>, Option<bool>)| {
            if e.r.kind != EntKind::Null {
                // Mob::GMMove(x, y, z, heading = 0.01, save_guard_spot = true) (mob.h:734)
                let heading = h.unwrap_or(0.01);
                e.host.act(HostAction::Teleport {
                    id: e.r.id,
                    pos: [x, y, z, heading],
                });
                // an NPC that is moved keeps the new place as its guard spot
                if e.r.kind == EntKind::Npc && save_guard_spot.unwrap_or(true) {
                    e.host.act(HostAction::MobOp {
                        id: e.r.id,
                        op: MobOp::SaveGuardSpot {
                            pos: Some([x, y, z, heading]),
                            clear: false,
                        },
                    });
                }
            }
            Ok(())
        },
    );
    // CastSpell(spell_id, target_id[, slot[, cast_time[, mana_cost ...]]]): true when the cast started
    m.add_method(
        "CastSpell",
        |_, e, (spell, target, _slot, cast_time): (u32, Option<u32>, Option<i32>, Option<i32>)| {
            if e.r.kind == EntKind::Null || !e.host.is_valid_spell(spell) {
                return Ok(false);
            }
            e.host.act(HostAction::CastSpell {
                caster: e.r.id,
                target: target.unwrap_or(0),
                spell,
                cast_time: cast_time.unwrap_or(-1),
            });
            Ok(true)
        },
    );
    m.add_method(
        "SetAppearance",
        |_, e, (value, ignore_self): (u32, Option<bool>)| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::SetAppearance {
                    id: e.r.id,
                    value,
                    ignore_self: ignore_self.unwrap_or(true),
                });
            }
            Ok(())
        },
    );
    // SendSpellEffect(effect, duration, finish_delay, zone_wide, unk020[, perm_effect[, client]])
    m.add_method(
        "SendSpellEffect",
        |_,
         e,
         (effect, duration, finish_delay, zone_wide, unk020, perm, client): (
            u32,
            u32,
            u32,
            bool,
            u32,
            Option<bool>,
            Option<AnyUserData>,
        )| {
            if e.r.kind != EntKind::Null {
                e.host.act(HostAction::SendSpellEffect {
                    id: e.r.id,
                    effect,
                    duration,
                    finish_delay,
                    zone_wide,
                    unk020,
                    perm_effect: perm.unwrap_or(false),
                    client: client
                        .and_then(|c| crate::entity_ref(&c))
                        .map_or(0, |r| r.id),
                });
            }
            Ok(())
        },
    );
    m.add_method("SignalNPC", |_, e, signal: i32| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::SignalNpc {
                npc: e.r.id,
                signal,
            });
        }
        Ok(())
    });
    m.add_method(
        "MovePC",
        |_, e, (zone_id, x, y, z, h): (u32, f32, f32, f32, f32)| {
            client_only(e, "MovePC")?;
            e.host.act(HostAction::MovePc {
                client: e.r.id,
                zone_id,
                pos: [x, y, z, h],
            });
            Ok(())
        },
    );
    // SummonBaggedItems(bag_item_id, {{item_id, charges, attuned, augment_one .. augment_six}, ...}):
    // the rows in table order
    m.add_method(
        "SummonBaggedItems",
        |_, e, (bag_id, list): (u32, mlua::Table)| {
            client_only(e, "SummonBaggedItems")?;
            let mut items = Vec::new();
            for row in list.sequence_values::<mlua::Table>() {
                let t = row?;
                let mut augments = [0u32; 6];
                for (i, k) in AUGMENT_KEYS.iter().enumerate() {
                    augments[i] = t.get::<Option<u32>>(*k)?.unwrap_or(0);
                }
                items.push(crate::host::BagItem {
                    item_id: t.get::<Option<u32>>("item_id")?.unwrap_or(0),
                    charges: t.get::<Option<i16>>("charges")?.unwrap_or(0),
                    augments,
                    attuned: t.get::<Option<bool>>("attuned")?.unwrap_or(false),
                });
            }
            e.host.act(HostAction::SummonBaggedItems {
                client: e.r.id,
                bag_id,
                items,
            });
            Ok(())
        },
    );
    // SummonItemIntoInventory({item_id, charges, augment_one .. augment_six, attuned}): SummonItem
    // into the first free slot FindFreeSlot gives (the cursor when the bags are full)
    m.add_method("SummonItemIntoInventory", |lua, e, t: mlua::Table| {
        client_only(e, "SummonItemIntoInventory")?;
        let item_id: u32 = t.get::<Option<u32>>("item_id")?.unwrap_or(0);
        if item_id == 0 {
            return Ok(());
        }
        let charges: i16 = t.get::<Option<i16>>("charges")?.unwrap_or(-1);
        let mut augments = [0u32; 6];
        for (i, k) in AUGMENT_KEYS.iter().enumerate() {
            augments[i] = t.get::<Option<u32>>(*k)?.unwrap_or(0);
        }
        let attuned = t.get::<Option<bool>>("attuned")?.unwrap_or(false);
        e.host.act(HostAction::SummonItemIntoInventory {
            client: e.r.id,
            item_id,
            charges,
            augments,
            attuned,
        });
        crate::handin::note_summoned(lua, e.r.id, item_id);
        Ok(())
    });
    crate::expedition_api::add_client_methods(m);
    crate::move_api::add_methods(m);
    m.add_method(
        "MovePCInstance",
        |_, e, (zone_id, instance_id, x, y, z, h): (u32, u32, f32, f32, f32, f32)| {
            client_only(e, "MovePCInstance")?;
            e.host.act(HostAction::MovePcInstance {
                client: e.r.id,
                zone_id,
                instance_id,
                pos: [x, y, z, h],
            });
            Ok(())
        },
    );
    // SetSkill(skill_id, value): Client::SetSkill drops a skill above HIGHEST_SKILL (77; a negative id
    // indexes before the array in the C++; it is dropped here)
    m.add_method("SetSkill", |_, e, (skill, value): (i32, i32)| {
        client_only(e, "SetSkill")?;
        if (0..=77).contains(&skill) {
            e.host.act(HostAction::SetSkill {
                client: e.r.id,
                skill: skill as u32,
                value: value as u16,
            });
        }
        Ok(())
    });
    m.add_method(
        "AddMoneyToPP",
        |lua, e, (c, s, g, p, update): (u32, u32, u32, u32, Option<bool>)| {
            client_only(e, "AddMoneyToPP")?;
            crate::handin::note_money(lua, e.r.id, c, s, g, p);
            e.host.act(HostAction::AddMoneyToPP {
                client: e.r.id,
                copper: c,
                silver: s,
                gold: g,
                platinum: p,
                update_client: update.unwrap_or(false),
            });
            Ok(())
        },
    );
    m.add_method(
        "TakeMoneyFromPP",
        |_, e, (copper, update): (i64, Option<bool>)| {
            client_only(e, "TakeMoneyFromPP")?;
            Ok(e.host
                .client_take_money(e.r.id, copper as u64, update.unwrap_or(false)))
        },
    );
    m.add_method("GiveCash", |lua, e, (c, s, g, p): (u32, u32, u32, u32)| {
        client_only(e, "GiveCash")?;
        // givecash -> CashReward -> AddMoneyToPP, only for a non-zero amount
        if c | s | g | p != 0 {
            crate::handin::note_money(lua, e.r.id, c, s, g, p);
        }
        e.host.act(HostAction::GiveCash {
            client: e.r.id,
            copper: c,
            silver: s,
            gold: g,
            platinum: p,
        });
        Ok(())
    });
    // QuestReward(npc, copper, silver, gold, platinum, item_id, exp, faction): the call shape of the
    // converted quests (also QuestReward(npc, {table}) in newer scripts)
    // QuestReward(target[, copper, silver, gold, platinum, itemid, exp, faction]) / QuestReward(target, {copper =,
    // silver =, gold =, platinum =, itemid =, items = {..}, exp =, faction = bool or {faction, amount}}):
    // Client::QuestReward. The coin and the items go first (the hand-in keeps a note of the coin); the faction,
    // the experience and the reward window follow (HostAction::QuestReward).
    m.add_method("QuestReward", |lua, e, args: Variadic<Value>| {
        client_only(e, "QuestReward")?;
        let n = |i: usize| match args.get(i) {
            Some(Value::Integer(v)) => *v as u32,
            Some(Value::Number(v)) => *v as u32,
            _ => 0,
        };
        let target = match args.first() {
            Some(Value::UserData(u)) => crate::entity_ref(u).map_or(0, |r| r.id),
            _ => 0,
        };
        let mut items = [-1i32; 8];
        let mut faction = false;
        let mut reward_faction = (0u32, 0i32);
        let (copper, silver, gold, platinum, exp) = if let Some(Value::Table(t)) = args.get(1) {
            let g = |k: &str| t.get::<Option<u32>>(k).ok().flatten().unwrap_or(0);
            if let Some(id) = t.get::<Option<u32>>("itemid").ok().flatten() {
                items[0] = id as i32;
            }
            // an items table replaces itemid (as the C++ does), up to the first nil
            if let Ok(Some(list)) = t.get::<Option<mlua::Table>>("items") {
                for (i, slot) in items.iter_mut().enumerate() {
                    match list.get::<Option<u32>>(i + 1).ok().flatten() {
                        Some(id) => *slot = id as i32,
                        None => break,
                    }
                }
            }
            match t.get::<Value>("faction")? {
                Value::Table(f) => {
                    reward_faction = (
                        f.get::<Option<u32>>(1).ok().flatten().unwrap_or(0),
                        f.get::<Option<i32>>(2).ok().flatten().unwrap_or(0),
                    )
                }
                Value::Boolean(b) => faction = b,
                _ => {}
            }
            (g("copper"), g("silver"), g("gold"), g("platinum"), g("exp"))
        } else {
            // the positional overload's struct is zeroed (memset), the table one starts at -1
            items = [0; 8];
            items[0] = n(5) as i32;
            faction = matches!(args.get(7), Some(Value::Boolean(true)));
            (n(1), n(2), n(3), n(4), n(6))
        };
        if copper | silver | gold | platinum != 0 {
            crate::handin::note_money(lua, e.r.id, copper, silver, gold, platinum);
            // update_client false: the reward window carries the coin, no OP_MoneyUpdate
            e.host.act(HostAction::AddMoneyToPP {
                client: e.r.id,
                copper,
                silver,
                gold,
                platinum,
                update_client: false,
            });
        }
        for &item in items.iter().filter(|&&i| i > 0) {
            // Client::SummonItemIntoInventory(item, -1, 0 ...)
            e.host.act(HostAction::SummonItemIntoInventory {
                client: e.r.id,
                item_id: item as u32,
                charges: -1,
                augments: [0; 6],
                attuned: false,
            });
        }
        e.host.act(HostAction::QuestReward {
            client: e.r.id,
            target,
            coin: [copper, silver, gold, platinum],
            items,
            exp,
            faction,
            reward_faction,
        });
        Ok(())
    });
    m.add_method(
        "Faction",
        |_, e, (faction, value, temp): (i32, i32, Option<i32>)| {
            client_only(e, "Faction")?;
            e.host.act(HostAction::Faction {
                client: e.r.id,
                faction,
                value,
                temp: temp.unwrap_or(0).clamp(0, 255) as u8,
            });
            Ok(())
        },
    );
    // Ding(): the server's Lua Client:Ding is SendSound()
    m.add_method("Ding", |_, e, ()| {
        client_only(e, "Ding")?;
        e.host.act(HostAction::SendSound { client: e.r.id });
        Ok(())
    });
    // Mob::GoToBind is empty for everything but a client; NPC::GoToBind moves the NPC to its spawn point
    m.add_method("GotoBind", |_, e, _: Variadic<Value>| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Set {
                    key: "GotoBind",
                    args: [0.0; 4],
                },
            });
        }
        Ok(())
    });
    // SetInvul(on) / GetInvul(): an invulnerable NPC takes no damage
    m.add_method("SetInvul", |_, e, on: bool| {
        if matches!(e.r.kind, EntKind::Npc | EntKind::Client) {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::SetInvul(on),
            });
        }
        Ok(())
    });
    read!("GetInvul", false, |i| i.invul);
    // ClearSpecialAbilities(): Mob::ProcessSpecialAbilities("") starts from nothing
    m.add_method("ClearSpecialAbilities", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::ProcessSpecialAbilities(String::new()),
            });
        }
        Ok(())
    });
    // SendBeginCast(spell_id, cast_time)
    m.add_method("SendBeginCast", |_, e, (spell, cast_time): (u32, u32)| {
        if e.r.kind != EntKind::Null {
            e.host.act(HostAction::BeginCast {
                id: e.r.id,
                spell,
                cast_time,
            });
        }
        Ok(())
    });
    // MerchantOpenShop() / MerchantCloseShop()
    for (name, open) in [("MerchantOpenShop", true), ("MerchantCloseShop", false)] {
        m.add_method(name, move |_, e, ()| {
            if e.r.kind == EntKind::Npc {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::MerchantOpen(open),
                });
            }
            Ok(())
        });
    }
    // SetTarget(mob)
    m.add_method("SetTarget", |_, e, t: Option<AnyUserData>| {
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        let target = t
            .and_then(|t| t.borrow::<Ent>().ok().map(|t| t.r))
            .filter(|t| t.kind != EntKind::Null)
            .map_or(0, |t| t.id);
        e.host.act(HostAction::MobOp {
            id: e.r.id,
            op: MobOp::SetTarget(target),
        });
        Ok(())
    });
}

/// GetClassIDName(class_id) for the player classes (level 1 titles).
pub(crate) fn class_name(class: u8) -> &'static str {
    match class {
        1 => "Warrior",
        2 => "Cleric",
        3 => "Paladin",
        4 => "Ranger",
        5 => "Shadow Knight",
        6 => "Druid",
        7 => "Monk",
        8 => "Bard",
        9 => "Rogue",
        10 => "Shaman",
        11 => "Necromancer",
        12 => "Wizard",
        13 => "Magician",
        14 => "Enchanter",
        15 => "Beastlord",
        16 => "Berserker",
        _ => "UNKNOWN CLASS",
    }
}

pub(crate) fn clean_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| match c {
            '_' => Some(' '),
            c if c.is_ascii_alphabetic() || c == '`' => Some(c),
            _ => None,
        })
        .collect()
}

/// `Lua_EntityList`
pub(crate) struct EntityList {
    pub(crate) host: Rc<dyn QuestHost>,
    /// the running script's state (the NPCs this event has spawned); None for a list made outside an event
    pub(crate) inner: Option<Weak<Inner>>,
}

impl EntityList {
    /// An NPC this event has spawned (made once the event returns): found by its entity id
    fn reserved_id(&self, id: u32) -> bool {
        id != 0
            && self
                .inner
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|i| i.st.borrow().reserved.iter().any(|&(r, _)| r == id))
    }

    /// The first NPC of this type this event has spawned
    fn reserved_of_type(&self, npc_type: u32) -> Option<EntRef> {
        if npc_type == 0 {
            return None;
        }
        self.inner.as_ref().and_then(Weak::upgrade).and_then(|i| {
            i.st.borrow()
                .reserved
                .iter()
                .find(|&&(_, t)| t == npc_type)
                .map(|&(id, _)| EntRef::npc(id))
        })
    }

    /// How many NPCs of these types this event has spawned
    fn reserved_of_types(&self, types: &[u32]) -> usize {
        self.inner.as_ref().and_then(Weak::upgrade).map_or(0, |i| {
            i.st.borrow()
                .reserved
                .iter()
                .filter(|(_, t)| types.contains(t))
                .count()
        })
    }

    pub(crate) fn list(&self, lua: &Lua, refs: Vec<EntRef>) -> mlua::Result<mlua::Table> {
        let t = lua.create_table()?;
        let entries = lua.create_table()?;
        for (i, r) in refs.into_iter().enumerate() {
            entries.set(i + 1, mk(lua, &self.host, r)?)?;
        }
        iterable(lua, &entries)?;
        t.set("entries", entries)?;
        Ok(t)
    }
}

impl UserData for EntityList {
    // Lua_Ptr's `valid` / `null`: the entity list always exists
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, _| Ok(true));
        f.add_field_method_get("null", |_, _| Ok(false));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["EntityList"], key)
        });
        crate::entity_list_api::add_methods(m);
        crate::bot_api::add_entity_list_methods(m);
        let by_type = |h: &Rc<dyn QuestHost>, id: u32| {
            h.entities(EntKind::Npc)
                .into_iter()
                .find(|r| h.npc_type_id(r.id) == id)
        };
        // GetNPCByID(id): the NPC with that entity id (npc_list only)
        // GetRaidByClient(client): the raid the client is in (a null raid otherwise)
        m.add_method("GetRaidByClient", |lua, l, c: Option<AnyUserData>| {
            let i = c
                .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind == EntKind::Client)
                .and_then(|t| l.host.mob(t.id))
                .unwrap_or_default();
            lua.create_userdata(Raid {
                host: l.host.clone(),
                id: i.raid_id,
                members: i.raid_members.clone(),
            })
        });
        m.add_method("GetNPCByID", |lua, l, id: u32| {
            let r = npc_list(&l.host)
                .into_iter()
                .find(|r| id != 0 && r.id == id)
                .or_else(|| {
                    // an NPC this event has spawned: made once it returns
                    (id != 0 && l.reserved_id(id)).then(|| EntRef::npc(id))
                });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        // GetMob(id | name) and GetMobID(id): EntityList::GetMob, a mob (mob_list: NPCs and
        // clients) and then a corpse; the name compared case-blind with GetName
        let get_mob = |h: &Rc<dyn QuestHost>, key: Value| -> Option<EntRef> {
            let kinds = [EntKind::Npc, EntKind::Client, EntKind::Corpse];
            match key {
                Value::String(name) => {
                    let name = name.to_string_lossy();
                    let named = |r: &EntRef| {
                        h.mob(r.id)
                            .is_some_and(|i| i.name.eq_ignore_ascii_case(&name))
                    };
                    let mobs = h
                        .entities(EntKind::Npc)
                        .into_iter()
                        .chain(h.entities(EntKind::Client));
                    let mut mobs: Vec<EntRef> = mobs.collect();
                    mobs.sort_by_key(|r| r.id);
                    mobs.into_iter()
                        .find(named)
                        .or_else(|| h.entities(EntKind::Corpse).into_iter().find(named))
                }
                v => {
                    let id = match v {
                        Value::Integer(i) => i as u32,
                        Value::Number(n) => n as u32,
                        _ => 0,
                    } & 0xFFFF;
                    if id == 0 {
                        return None;
                    }
                    kinds
                        .into_iter()
                        .flat_map(|k| h.entities(k))
                        .find(|r| r.id == id)
                }
            }
        };
        // GetMob(id | name) and GetMobID(id) are both EntityList::GetMob: an NPC this event has spawned is found by its id
        let find_mob = move |l: &EntityList, key: Value| -> EntRef {
            let id = match &key {
                Value::Integer(n) => *n as u32,
                Value::Number(n) => *n as u32,
                _ => 0,
            } & 0xFFFF;
            get_mob(&l.host, key)
                .or_else(|| l.reserved_id(id).then(|| EntRef::npc(id)))
                .unwrap_or(null())
        };
        m.add_method("GetMob", move |lua, l, key: Value| {
            mk(lua, &l.host, find_mob(l, key))
        });
        m.add_method("GetMobID", move |lua, l, id: u32| {
            mk(lua, &l.host, find_mob(l, Value::Integer(i64::from(id))))
        });
        m.add_method("GetMobByNpcTypeID", move |lua, l, id: u32| {
            let r = by_type(&l.host, id).or_else(|| l.reserved_of_type(id));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetNPCByNPCTypeID", move |lua, l, id: u32| {
            let r = npc_list(&l.host)
                .into_iter()
                .find(|r| id != 0 && l.host.npc_type_id(r.id) == id)
                .or_else(|| l.reserved_of_type(id));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("IsMobSpawnedByNpcTypeID", move |_, l, id: u32| {
            Ok(id != 0
                && (l.reserved_of_types(&[id]) != 0
                    || npc_list(&l.host)
                        .into_iter()
                        .any(|r| l.host.npc_type_id(r.id) == id)))
        });
        // FilteredMessageClose(sender, skip_sender, distance, type, filter, message)
        m.add_method(
            "FilteredMessageClose",
            |_,
             l,
             (sender, skip_sender, dist, typ, filter, text): (
                AnyUserData,
                bool,
                f32,
                u32,
                i32,
                String,
            )| {
                if let Ok(s) = sender.borrow::<Ent>()
                    && s.r.kind != EntKind::Null
                {
                    l.host.act(HostAction::MobOp {
                        id: s.r.id,
                        op: MobOp::FilteredMessageClose {
                            skip_sender,
                            dist,
                            typ,
                            filter,
                            text,
                        },
                    });
                }
                Ok(())
            },
        );
        // MessageClose(sender, skip_sender, distance, type, message)
        m.add_method(
            "MessageClose",
            |_, l, (sender, skip_sender, dist, ty, msg): (AnyUserData, bool, f32, u32, String)| {
                if let Ok(s) = sender.borrow::<Ent>()
                    && s.r.kind != EntKind::Null
                {
                    let msg = crate::saylink_inject::inject_if(
                        &*l.host,
                        "Chat:AutoInjectSaylinksToClientMessage",
                        msg,
                    );
                    l.host.act(HostAction::MessageClose {
                        sender: s.r.id,
                        skip_sender,
                        dist,
                        ty,
                        msg,
                    });
                }
                Ok(())
            },
        );
        // MessageGroup(sender, skip_close, type, message): every other client within 100 of the sender
        // (nobody close when skip_close) or in the sender's group (the C++ compares the group pointers:
        // two ungrouped clients count as the same group)
        m.add_method(
            "MessageGroup",
            |_, l, (sender, skip_close, ty, msg): (AnyUserData, bool, u32, String)| {
                let Some(s) = sender.borrow::<Ent>().ok().map(|s| s.r) else {
                    return Ok(());
                };
                let Some(si) = l.host.mob(s.id).filter(|_| s.kind != EntKind::Null) else {
                    return Ok(());
                };
                let max = if skip_close { 0.0 } else { 100.0 };
                for r in l.host.entities(EntKind::Client) {
                    let Some(i) = l.host.mob(r.id) else { continue };
                    let d = (0..3)
                        .map(|k| (i.pos[k] - si.pos[k]).powi(2))
                        .sum::<f32>()
                        .sqrt();
                    if r.id != s.id && (d <= max || i.group_id == si.group_id) {
                        l.host.mob_message(r.id, ty, &msg);
                    }
                }
                Ok(())
            },
        );
        // FindDoor(door_id) / GetDoorsByDoorID(door_id): the door with that GetDoorID
        // GetDoorsList: every door of the zone (an iterable list of Door objects)
        m.add_method("GetDoorsList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.door_ids().into_iter().enumerate() {
                entries.set(i + 1, crate::data_api::door_object(lua, &l.host, id)?)?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        for name in ["FindDoor", "GetDoorsByDoorID"] {
            m.add_method(name, |lua, l, id: u32| {
                crate::data_api::door_object(lua, &l.host, id)
            });
        }
        // GetNPCBySpawnID(id): EntityList::GetNPCBySpawnID matches the NPC's spawn GROUP id, and 0 finds none
        m.add_method("GetNPCBySpawnID", |lua, l, spawn_id: u32| {
            let found = npc_list(&l.host).into_iter().find(|r| {
                spawn_id != 0
                    && l.host
                        .mob_info(r.id)
                        .is_some_and(|i| i.spawn_group_id == spawn_id)
            });
            mk(lua, &l.host, found.unwrap_or_else(null))
        });
        // GetObjectList / GetSpawnList: iterable lists; GetObjectByID (entity id), GetObjectByDBID
        m.add_method("GetObjectList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.object_ids().into_iter().enumerate() {
                entries.set(i + 1, crate::object_api::object(lua, &l.host, id)?)?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        m.add_method("GetSpawnList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.spawn_ids().into_iter().enumerate() {
                entries.set(
                    i + 1,
                    lua.create_userdata(Spawn {
                        host: l.host.clone(),
                        id,
                    })?,
                )?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        m.add_method("GetObjectByID", |lua, l, id: u32| {
            crate::object_api::object(lua, &l.host, id)
        });
        m.add_method("GetObjectByDBID", |lua, l, db_id: u32| {
            let id = l
                .host
                .object_ids()
                .into_iter()
                .find(|&i| l.host.object_info(i).is_some_and(|o| o.db_id == db_id))
                .unwrap_or(0);
            crate::object_api::object(lua, &l.host, id)
        });
        m.add_method("GetSpawnByID", |lua, l, id: u32| {
            lua.create_userdata(Spawn {
                host: l.host.clone(),
                id,
            })
        });
        // GetGroupByClient(client): that client's group (an empty one when it has none)
        m.add_method("GetGroupByClient", |lua, l, c: Option<AnyUserData>| {
            let i = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .and_then(|r| l.host.mob(r.id))
                .filter(|i| i.group_id != 0);
            lua.create_userdata(Group {
                host: l.host.clone(),
                id: i.as_ref().map_or(0, |i| i.group_id),
                members: i.map_or(vec![], |i| i.group_members.clone()),
            })
        });
        // GetCorpseByOwner(client): the player corpse of that character
        m.add_method("GetCorpseByOwner", |lua, l, c: Option<AnyUserData>| {
            let cid = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .and_then(|r| l.host.mob(r.id))
                .map_or(0, |i| i.character_id);
            let r = l.host.entities(EntKind::Corpse).into_iter().find(|r| {
                cid != 0
                    && l.host
                        .mob(r.id)
                        .is_some_and(|i| i.player_corpse && i.character_id == cid)
            });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        // GetGroupByID(id): the group of a client in the zone that is in it (an empty group otherwise)
        m.add_method("GetGroupByID", |lua, l, id: u32| {
            let found = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .filter_map(|r| l.host.mob(r.id))
                .find(|i| id != 0 && i.group_id == id);
            lua.create_userdata(Group {
                host: l.host.clone(),
                id: found.as_ref().map_or(0, |i| i.group_id),
                members: found.map_or(vec![], |i| i.group_members.clone()),
            })
        });
        m.add_method("GetClientByCharID", |lua, l, cid: u32| {
            let r = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| l.host.mob(r.id).is_some_and(|i| i.character_id == cid));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetClientByID", |lua, l, id: u32| {
            let r = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| r.id == id);
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetClientByName", |lua, l, name: String| {
            let r = l.host.entities(EntKind::Client).into_iter().find(|r| {
                l.host
                    .mob(r.id)
                    .is_some_and(|i| i.name.eq_ignore_ascii_case(&name))
            });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetNPCList", |lua, l, ()| l.list(lua, npc_list(&l.host)));
        m.add_method("GetClientList", |lua, l, ()| {
            l.list(lua, l.host.entities(EntKind::Client))
        });
        // GetCorpseList / GetMobList (mob_list: NPCs and clients, by entity id here)
        m.add_method("GetCorpseList", |lua, l, ()| {
            l.list(lua, l.host.entities(EntKind::Corpse))
        });
        m.add_method("GetMobList", |lua, l, ()| {
            let mut v = l.host.entities(EntKind::Npc);
            v.extend(l.host.entities(EntKind::Client));
            v.sort_by_key(|r| r.id);
            l.list(lua, v)
        });
        // GetCorpseByID(id): corpse_list only
        m.add_method("GetCorpseByID", |lua, l, id: u32| {
            let r = l
                .host
                .entities(EntKind::Corpse)
                .into_iter()
                .find(|r| id != 0 && r.id == id);
            mk(lua, &l.host, r.unwrap_or(null()))
        });
    }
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

/// `eq.seconds("1h30m")` style strings: the number of seconds.
fn seconds(s: &str) -> u64 {
    let mut total = 0u64;
    let mut n = 0u64;
    for c in s.chars() {
        match c {
            '0'..='9' => {
                n = n
                    .saturating_mul(10)
                    .saturating_add(u64::from(c as u8 - b'0'))
            }
            'd' => (total, n) = (total.saturating_add(n.saturating_mul(86400)), 0),
            'h' => (total, n) = (total.saturating_add(n.saturating_mul(3600)), 0),
            'm' => (total, n) = (total.saturating_add(n.saturating_mul(60)), 0),
            's' => (total, n) = (total.saturating_add(n), 0),
            _ => {}
        }
    }
    total.saturating_add(n)
}

/// The `eq.*` functions of lua_general.cpp this slice binds.
pub(crate) fn install_eq(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    crate::instance_api::install(lua, eq, me.clone())?;
    crate::expedition_api::install(lua, eq, me.clone())?;
    crate::data_api::install(lua, eq, me.clone())?;
    crate::database_api::install(lua, me.clone())?;
    // lua_register_random: EQ::Random's Int [low, high], Real [low, high), Roll (Int(0, 99) < required),
    // RollReal (Real(0, 1) <= required), Roll0 ([0, max - 1], 0 for max <= 1); drawn from Lua's seeded
    // math.random like ChooseRandom, not the zone's generator
    lua.load(
        r#"
        Random = {}
        function Random.Int(l, h) if l > h then l, h = h, l end return math.random(l, h) end
        function Random.Real(l, h) if l > h then l, h = h, l end return l + math.random() * (h - l) end
        function Random.Roll(r) return Random.Int(0, 99) < r end
        function Random.RollReal(r) return math.random() <= r end
        function Random.Roll0(m) if m - 1 > 0 then return Random.Int(0, m - 1) end return 0 end
        "#,
    )
    .exec()?;
    // lua_register_rulei / ruler / ruleb / rules: Get(enum index); an unknown index reads as 0 / false / ""
    for (table, kind) in [
        ("RuleI", 'I'),
        ("RuleR", 'R'),
        ("RuleB", 'B'),
        ("RuleS", 'S'),
    ] {
        let t = lua.create_table()?;
        let me = me.clone();
        t.set(
            "Get",
            lua.create_function(move |lua, i: i64| {
                let v = me
                    .upgrade()
                    .and_then(|inn| inn.host.rule_at(kind, i))
                    .unwrap_or_default();
                Ok(match kind {
                    'I' => mlua::Value::Integer(v.parse().unwrap_or(0)),
                    'R' => mlua::Value::Number(v.parse().unwrap_or(0.0)),
                    'B' => mlua::Value::Boolean(v == "true"),
                    _ => mlua::Value::String(lua.create_string(&v)?),
                })
            })?,
        )?;
        lua.globals().set(table, t)?;
    }
    crate::cz_api::install(lua, eq, me.clone())?;
    crate::eq_misc::install(lua, eq, me.clone())?;
    crate::eq_spell_api::install(lua, eq, me.clone())?;
    crate::mob_misc_api::install(lua, eq)?;
    crate::task_api::install(lua, eq, me.clone())?;
    crate::name_lookup_api::install(lua, eq, me.clone())?;
    crate::recipe_api::install(lua, eq, me.clone())?;
    crate::eq_lookup_api::install(lua, eq, me.clone())?;
    crate::bot_api::install(lua, eq, me.clone())?;
    crate::mail_api::install(lua, eq, me.clone())?;
    crate::create_npc_api::install(lua, eq, me.clone())?;
    crate::eq_lookup_api::install_popup(lua, eq, me.clone())?;
    crate::eq_world_api::install(lua, eq, me.clone())?;
    crate::lockout_api::install(lua, eq, me.clone())?;
    crate::exp_mod_api::install(lua, eq, me.clone())?;
    crate::recipe_api::install_initiator(lua, eq, me.clone())?;
    let inner = move || -> mlua::Result<Rc<Inner>> {
        me.upgrade()
            .ok_or_else(|| mlua::Error::runtime("quest engine is gone"))
    };
    macro_rules! def {
        ($name:literal, |$lua:ident, $inn:ident, $args:ident : $ty:ty| $body:expr) => {{
            let i = inner.clone();
            eq.set(
                $name,
                lua.create_function(move |$lua, $args: $ty| {
                    let $inn = i()?;
                    $body
                })?,
            )?;
        }};
    }
    // spawn2(npc_type, grid, guard, x, y, z, h) / unique_spawn(...) (QuestManager::spawn2 /
    // unique_spawn): `guard` is unused upstream too (the guard point is the spawn position); the
    // grid is walked when non-zero (spawn2) / positive (unique_spawn). The NPC is made after the
    // event returns under the entity id the host reserves now, so the script gets that NPC back;
    // unique_spawn hands back the NPC of the type that is already there.
    for (name, unique) in [("spawn2", false), ("unique_spawn", true)] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |lua, a: Variadic<Value>| {
                let inn = i()?;
                let n = |k: usize| a.get(k).map_or(0.0, num);
                // QuestManager::spawn2 / unique_spawn: a script of an NPC resumed from a zone
                // state restore spawns nothing (and gets no NPC back)
                let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
                if let Some(o) = owner.filter(|o| o.kind == EntKind::Npc)
                    && inn
                        .host
                        .mob_info(o.id)
                        .is_some_and(|m| m.resumed_from_suspend)
                {
                    return mk(lua, &inn.host, null());
                }
                let npc_type = n(0) as u32;
                let grid = n(1) as i32;
                let slot = inn.host.spawn_slot(npc_type, unique);
                if let Some(crate::host::SpawnSlot::Existing(id)) = slot {
                    return mk(lua, &inn.host, EntRef::npc(id));
                }
                let id = match slot {
                    Some(crate::host::SpawnSlot::Reserved(id)) => Some(id),
                    _ => None,
                };
                if let Some(id) = id {
                    inn.st.borrow_mut().reserved.push((id, npc_type));
                }
                inn.host.act(HostAction::Spawn {
                    npc_type,
                    pos: [n(3) as f32, n(4) as f32, n(5) as f32, n(6) as f32],
                    unique,
                    grid: if unique && grid < 0 { 0 } else { grid },
                    id,
                });
                mk(lua, &inn.host, id.map_or_else(null, EntRef::npc))
            })?,
        )?;
    }
    def!("set_anim", |_l, inn, a: (u32, i32)| {
        inn.host.act(HostAction::SetAnim {
            npc_type: a.0,
            anim: a.1,
        });
        Ok(())
    });
    // set_proximity(min_x, max_x, min_y, max_y[, min_z, max_z[, enable_say]])
    def!("set_proximity", |_l, inn, a: Variadic<Value>| {
        let n = |k: usize, d: f64| a.get(k).map_or(d, num);
        let say = matches!(a.get(6), Some(Value::Boolean(true)));
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::SetProximity {
                npc: o.id,
                min: [n(0, 0.0) as f32, n(2, 0.0) as f32, n(4, -999999.0) as f32],
                max: [n(1, 0.0) as f32, n(3, 0.0) as f32, n(5, 999999.0) as f32],
                say,
            });
        }
        Ok(())
    });
    // add_area(id, type, min_x, max_x, min_y, max_y, min_z, max_z), remove_area(id), clear_areas()
    def!("add_area", |_l, inn, a: Variadic<Value>| {
        let n = |k: usize| a.get(k).map_or(0.0, num);
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::AddArea {
                id: n(0) as i32,
                kind: n(1) as i32,
                bounds: [
                    n(2) as f32,
                    n(3) as f32,
                    n(4) as f32,
                    n(5) as f32,
                    n(6) as f32,
                    n(7) as f32,
                ],
            },
        });
        Ok(())
    });
    def!("remove_area", |_l, inn, id: i32| {
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::RemoveArea(id),
        });
        Ok(())
    });
    def!("clear_areas", |_l, inn, _a: ()| {
        inn.host.act(HostAction::Act {
            id: 0,
            op: crate::ActOp::ClearAreas,
        });
        Ok(())
    });
    def!("clear_proximity", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::ClearProximity { npc: o.id });
        }
        Ok(())
    });
    for (name, enable) in [
        ("enable_proximity_say", true),
        ("disable_proximity_say", false),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, _a: ()| {
                i()?.host.act(HostAction::ProximitySay { enable });
                Ok(())
            })?,
        )?;
    }
    def!("modify_npc_stat", |_l, inn, a: (String, String)| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::ModifyNpcStat {
                id: o.id,
                stat: a.0,
                value: a.1,
            });
        }
        Ok(())
    });
    def!("depop", |_l, inn, a: Variadic<Value>| {
        // depop([npc_type_id]): the running NPC when no id is given
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        if id == 0 {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::Depop {
                    id: o.id,
                    start_timer: false,
                });
            }
        } else {
            inn.host.act(HostAction::DepopType {
                npc_type: id,
                start_timer: false,
                all: false,
            });
        }
        Ok(())
    });
    def!("depop_with_timer", |_l, inn, a: Variadic<Value>| {
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        if id == 0 {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::Depop {
                    id: o.id,
                    start_timer: true,
                });
            }
        } else {
            inn.host.act(HostAction::DepopType {
                npc_type: id,
                start_timer: true,
                all: false,
            });
        }
        Ok(())
    });
    // depop_zone(start_spawn_timer) / repop_zone([is_forced])
    def!("depop_zone", |_l, inn, start: Option<bool>| {
        inn.host.act(HostAction::DepopZone {
            start_timer: start.unwrap_or(false),
        });
        Ok(())
    });
    def!("repop_zone", |_l, inn, forced: Option<bool>| {
        inn.host.act(HostAction::RepopZone {
            forced: forced.unwrap_or(false),
        });
        Ok(())
    });
    // zone_marquee(type, message[, duration]) / (type, priority, fade_in, fade_out, duration, message)
    def!("zone_marquee", |_l, inn, a: Variadic<Value>| {
        let n = |i: usize| a.get(i).map_or(0, |v| num(v) as u32);
        let s = |i: usize| match a.get(i) {
            Some(Value::String(s)) => s.to_string_lossy(),
            Some(v) => num(v).to_string(),
            None => String::new(),
        };
        let (priority, fade_in, fade_out, duration, text) = if a.len() >= 6 {
            (n(1), n(2), n(3), n(4), s(5))
        } else {
            (510, 0, 3000, if a.len() >= 3 { n(2) } else { 3000 }, s(1))
        };
        for c in inn.host.entities(EntKind::Client) {
            inn.host.act(HostAction::Marquee {
                client: c.id,
                typ: n(0),
                priority,
                fade_in,
                fade_out,
                duration,
                text: text.clone(),
            });
        }
        Ok(())
    });
    // get_item_name(item_id)
    def!("get_item_name", |_l, inn, id: u32| {
        Ok(inn
            .host
            .data_call(DataCall::ItemName { item_id: id })
            .unwrap_or_else(|| "INVALID ITEM ID IN GETITEMNAME".into()))
    });
    def!("depop_all", |_l, inn, a: Variadic<Value>| {
        let id = a.first().map(num).unwrap_or(0.0) as u32;
        inn.host.act(HostAction::DepopType {
            npc_type: id,
            start_timer: false,
            all: true,
        });
        Ok(())
    });
    // signal(npc_type, signal[, wait]): QuestManager::signalwith (a wait of 0 or less is 0)
    def!("signal", |_l, inn, a: (u32, i32, Option<i32>)| {
        inn.host.act(HostAction::SignalNpcType {
            npc_type: a.0,
            signal: a.1,
            wait_ms: a.2.unwrap_or(0).max(0) as u32,
        });
        Ok(())
    });
    // ChooseRandom(...): one of the arguments at random (Lua's math.random, seeded at startup;
    // the clock alone gave every call in the same millisecond the same pick)
    def!("ChooseRandom", |l, _inn, a: Variadic<Value>| {
        if a.is_empty() {
            return Ok(Value::Nil);
        }
        let random: mlua::Function = l.globals().get::<mlua::Table>("math")?.get("random")?;
        let k: usize = random.call(a.len())?;
        Ok(a[k.clamp(1, a.len()) - 1].clone())
    });
    // popup(title, text[, popup_id[, buttons[, duration]]]): QuestManager::popup, to the initiator
    // only (nothing without one)
    def!("popup", |_l,
                   inn,
                   a: (
        String,
        String,
        Option<u32>,
        Option<u32>,
        Option<u32>
    )| {
        let (title, text, popup_id, buttons, duration) = a;
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
            inn.host.act(HostAction::PopupToClient {
                client: o.id,
                title,
                text,
                popup_id: popup_id.unwrap_or(0),
                buttons: buttons.unwrap_or(0),
                duration: duration.unwrap_or(0),
            });
        }
        Ok(())
    });
    // is_task_active(task) / is_task_activity_active(task, activity): the initiator's tasks
    // (QuestManager::istaskactive / istaskactivityactive; false without a client initiator)
    // merchant_set_item(npc_type_id, item_id[, quantity])
    def!(
        "merchant_set_item",
        |_l, inn, a: (u32, u32, Option<u32>)| {
            inn.host.act(HostAction::MerchantSetItem {
                npc_type_id: a.0,
                item_id: a.1,
                quantity: a.2.unwrap_or(0),
            });
            Ok(())
        }
    );
    // merchant_count_item(npc_type_id, item_id)
    def!("merchant_count_item", |_l, inn, a: (u32, u32)| {
        Ok(inn
            .host
            .mob_get(0, "MerchantCountItem", [f64::from(a.0), f64::from(a.1)])
            .map_or(0, |v| v as i64))
    });
    // get_level(type): QuestManager::getlevel of the client initiator (0 without one)
    def!("get_level", |_l, inn, kind: i64| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob_get(o.id, "QuestGetLevel", [kind as f64, 0.0]))
            .map_or(0, |v| v as i64))
    });
    // fly_mode(mode): QuestManager::FlyMode on the initiator, else the owner
    def!("fly_mode", |_l, inn, mode: i32| {
        let r = inn
            .st
            .borrow()
            .running
            .last()
            .map(|r| (r.initiator, r.owner));
        let who = r
            .and_then(|(i, o)| i.or(o))
            .filter(|m| m.kind != EntKind::Null);
        if let Some(m) = who {
            inn.host.act(HostAction::MobOp {
                id: m.id,
                op: MobOp::FlyMode(mode as i8),
            });
        }
        Ok(())
    });
    def!("is_task_active", |_l, inn, task: i64| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob(o.id))
            .is_some_and(|i| i.tasks_active.iter().any(|&t| i64::from(t) == task)))
    });
    def!("is_task_activity_active", |_l, inn, a: (i64, i64)| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.filter(|o| o.kind == EntKind::Client)
            .and_then(|o| inn.host.mob(o.id))
            .is_some_and(|i| {
                i.task_activities_active
                    .iter()
                    .any(|&(t, x)| i64::from(t) == a.0 && i64::from(x) == a.1)
            }))
    });
    // self_cast(spell): the initiator casts the spell on itself (QuestManager::selfcast)
    def!("self_cast", |_l, inn, spell: u32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind != EntKind::Null)
            && inn.host.is_valid_spell(spell)
        {
            inn.host.act(HostAction::SpellFinished {
                caster: o.id,
                target: o.id,
                spell,
                resist_adjust: 0,
                is_proc: false,
                slot: 22,
                mana_used: 0,
            });
        }
        Ok(())
    });
    // cast_spell(spell, target): QuestManager::castspell, the owner finishes the spell on an existing mob
    def!("cast_spell", |_l, inn, a: (u32, u32)| {
        let (spell, target) = a;
        let o = inn.st.borrow().running.last().and_then(|r| r.owner);
        if let Some(o) = o.filter(|o| o.kind != EntKind::Null)
            && inn.host.is_valid_spell(spell)
            && inn.host.mob(target).is_some()
        {
            inn.host.act(HostAction::SpellFinished {
                caster: o.id,
                target,
                spell,
                resist_adjust: 0,
                is_proc: false,
                slot: 22,
                mana_used: 0,
            });
        }
        Ok(())
    });
    // get_initiator(): the client that started the running script (QuestManager::GetInitiator)
    // handin(required): QuestManager::handin on the running NPC and its initiator
    def!("handin", |lua, inn, required: Value| {
        let (owner, initiator) = inn
            .st
            .borrow()
            .running
            .last()
            .map_or((None, None), |r| (r.owner, r.initiator));
        crate::handin::eq_handin(lua, &inn.host, owner, initiator, required)
    });
    // get_player_corpse_count / get_player_buried_corpse_count(char_id): 0 for char id 0
    for (name, buried) in [
        ("get_player_corpse_count", false),
        ("get_player_buried_corpse_count", true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, char_id: u32| {
                let inn = i()?;
                if char_id == 0 {
                    return Ok(0i64);
                }
                Ok(inn
                    .host
                    .data_call(DataCall::CorpseCount { char_id, buried })
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0))
            })?,
        )?;
    }
    // bury_player_corpse(char_id): QuestManager::buryplayercorpse, true when a corpse was buried
    def!("bury_player_corpse", |_l, inn, char_id: u32| {
        if char_id == 0 {
            return Ok(false);
        }
        let corpse_id = inn
            .host
            .data_call(DataCall::BuryFirstCorpse { char_id })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        if corpse_id == 0 {
            return Ok(false);
        }
        inn.host
            .act(HostAction::DepopBuriedCorpse { char_id, corpse_id });
        Ok(true)
    });
    // summon_buried_player_corpse(char_id, x, y, z, h): returns nothing (the Lua wrapper drops
    // QuestManager's result)
    def!("summon_buried_player_corpse", |_l,
                                         inn,
                                         a: (
        u32,
        f32,
        f32,
        f32,
        f32
    )| {
        if a.0 != 0 {
            inn.host.act(HostAction::SummonBuriedCorpse {
                char_id: a.0,
                pos: [a.1, a.2, a.3, a.4],
            });
        }
        Ok(())
    });
    // add_ldon_points(theme, points) / add_ldon_win / add_ldon_loss / remove_ldon_win /
    // remove_ldon_loss (theme): QuestManager's, on the initiator only
    def!("add_ldon_points", |_l, inn, a: (u32, i32)| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
            inn.host.act(HostAction::LdonPoints {
                client: o.id,
                theme: a.0,
                points: a.1,
            });
        }
        Ok(())
    });
    for (name, win, remove) in [
        ("add_ldon_win", true, false),
        ("add_ldon_loss", false, false),
        ("remove_ldon_win", true, true),
        ("remove_ldon_loss", false, true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, t: u32| {
                let inn = i()?;
                let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
                if let Some(o) = o.filter(|o| o.kind == EntKind::Client) {
                    inn.host.act(HostAction::LdonWinLoss {
                        client: o.id,
                        theme: t,
                        win,
                        remove,
                    });
                }
                Ok(())
            })?,
        )?;
    }
    def!("get_initiator", |lua, inn, _a: ()| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        mk(lua, &inn.host, o.unwrap_or_else(null))
    });
    // check_title(set) / enable_title(set): the initiator's title sets (QuestManager::checktitle)
    // eq.is_door_open(door_id): Perl's quest::isdooropen (the C++ Lua leaves it out), the door's state as the
    // running event found it; false for a door the zone does not have
    def!("is_door_open", |_l, inn, door_id: u32| {
        Ok(inn.host.door_info(door_id).is_some_and(|d| d.open))
    });
    def!("check_title", |_l, inn, set: i32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        Ok(o.and_then(|o| inn.host.mob(o.id)).is_some_and(|i| {
            inn.host
                .data_call(DataCall::TitleCheck {
                    char_id: i.character_id,
                    title_set: set,
                })
                .as_deref()
                == Some("1")
        }))
    });
    def!("check_name_filter", |_l, inn, name: String| {
        Ok(inn.host.data_call(DataCall::NameFilter { name }).as_deref() == Some("1"))
    });
    // safe_move(): QuestManager::safemove, the initiator goes to the zone's safe point;
    // track_npc(entity_id): QuestManager::TrackNPC, the initiator's tracking target
    let initiator_set = |inn: &Inner, key: &'static str, v: u32| -> mlua::Result<()> {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key,
                    args: [f64::from(v), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(())
    };
    def!("safe_move", |_l, inn, _a: ()| initiator_set(
        &inn,
        "GoToSafeCoords",
        0
    ));
    def!("track_npc", |_l, inn, id: u32| initiator_set(
        &inn,
        "SetTrackingID",
        id
    ));
    // remove_title(set): QuestManager::removetitle, Client::RemoveTitle of the initiator
    def!("remove_title", |_l, inn, set: i32| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key: "RemoveTitle",
                    args: [f64::from(set), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(())
    });
    def!("enable_title", |_l, inn, set: i32| {
        let o = inn.st.borrow().running.last().and_then(|r| r.initiator);
        if let Some(i) = o.and_then(|o| inn.host.mob(o.id)) {
            inn.host.data_call(DataCall::TitleEnable {
                char_id: i.character_id,
                title_set: set,
            });
        }
        Ok(())
    });
    // get_owner(): the mob the running script belongs to (QuestManager::GetOwner)
    // get_class_name(class[, level]) = GetClassIDName
    def!("get_class_name", |_l, inn, a: (u8, Option<u8>)| {
        Ok(inn.host.class_name_level(a.0, a.1.unwrap_or(0)))
    });
    // item_link(item_id | ItemInst[, charges, aug1..aug5]): the chat link of the item
    // shortcut: charges and augments are not put into the link
    def!("item_link", |_l, inn, a: Variadic<Value>| {
        let id = match a.first() {
            Some(Value::Integer(i)) => *i as u32,
            Some(Value::Number(n)) => *n as u32,
            Some(Value::UserData(u)) => u
                .borrow::<ItemInst>()
                .ok()
                .and_then(|i| i.info.as_ref().map(|i| i.id))
                .unwrap_or(0),
            _ => 0,
        };
        // QuestManager::varlink: an item id that does not resolve gives this text, not ""
        let link = inn.host.item_link(id);
        Ok(if link.is_empty() {
            "INVALID ITEM ID IN VARLINK".to_string()
        } else {
            link
        })
    });
    def!("get_owner", |lua, inn, _a: ()| {
        let o = inn.st.borrow().running.last().and_then(|r| r.owner);
        mk(lua, &inn.host, o.unwrap_or_else(null))
    });
    def!("get_entity_list", |lua, inn, _a: ()| {
        lua.create_userdata(EntityList {
            host: inn.host.clone(),
            inner: Some(inn.me.clone()),
        })
    });
    // say_link(text[, silent[, link_name]]) = Saylink::Create(text, silent, link_name), and
    // silent_say_link(text[, link_name]) = Saylink::Silent: an empty link name is the text. The link
    // itself comes from the zone (the `saylink` row and the client's link body); with no zone to
    // ask the script gets the link name alone.
    def!(
        "say_link",
        |_l, inn, a: (String, Option<bool>, Option<String>)| {
            Ok(say_link(&inn, a.0, a.1.unwrap_or(false), a.2))
        }
    );
    def!(
        "silent_say_link",
        |_l, inn, a: (String, Option<String>)| Ok(say_link(&inn, a.0, true, a.1))
    );
    // quest globals (questmgr.cpp setglobal / delglobal, lua_general.cpp get_qglobals): the
    // `quest_globals` table through the host. The ids come from the running quest: its owner's npc
    // type, the initiating client's character (or minus the npc type when no client started it)
    // and this zone; the options bits widen them to "all" (0).
    def!("set_global", |_l, inn, a: (String, Value, i32, String)| {
        let (name, value, options, duration) = a;
        let (mut npc_id, mut char_id, mut zone_id) = qg_ids(&inn);
        // options outside 0-7: upstream prints an error and keeps the defaults
        if (0..=7).contains(&options) {
            if options & 1 != 0 {
                npc_id = 0;
            }
            if options & 2 != 0 {
                char_id = 0;
            }
            if options & 4 != 0 {
                zone_id = 0;
            }
        }
        inn.host.data_call(DataCall::GlobalSet {
            name,
            value: lua_text(&value),
            npc_id,
            char_id,
            zone_id,
            duration,
        });
        Ok(())
    });
    def!("delete_global", |_l, inn, name: String| {
        let (npc_id, char_id, zone_id) = qg_ids(&inn);
        inn.host.data_call(DataCall::GlobalDelete {
            name,
            npc_id,
            char_id,
            zone_id,
        });
        Ok(())
    });
    // get_qglobals([npc][, client]): every unexpired global visible to that npc type / character /
    // this zone; a name set at several levels takes the zone's, then the character's, then the npc's
    def!("get_qglobals", |lua, inn, a: Variadic<Value>| {
        let (mut npc_id, mut char_id) = (0u32, 0i32);
        for v in a.iter() {
            let Value::UserData(u) = v else { continue };
            let Ok(e) = u.borrow::<Ent>() else { continue };
            let info = inn.host.mob(e.r.id);
            match e.r.kind {
                EntKind::Npc => npc_id = info.map_or(0, |i| i.npc_type_id),
                EntKind::Client => char_id = info.map_or(0, |i| i.character_id as i32),
                _ => {}
            }
        }
        let zone_id = inn.host.zone_ids().0;
        let t = lua.create_table()?;
        let rows = inn
            .host
            .data_call(DataCall::GlobalsAll {
                npc_id,
                char_id,
                zone_id,
            })
            .unwrap_or_default();
        let mut parts = rows.split('\0');
        while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            t.set(k, v)?;
        }
        Ok(t)
    });
    // eq.start(grid) / eq.stop(): the NPC the running quest belongs to walks its grid / stops
    def!("start", |_l, inn, grid: i32| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::AssignWaypoints(grid),
            });
        }
        Ok(())
    });
    def!("stop", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::StopWandering,
            });
        }
        Ok(())
    });
    // eq.wear_change(slot, texture[, hero_forge_model[, elite_material]]): QuestManager::wearchange, the
    // owner's Mob::WearChange and, for an NPC, NPC::NPCSlotTexture (the weapon model of slot 7 / 8)
    def!(
        "wear_change",
        |_l, inn, a: (f64, f64, Option<f64>, Option<f64>)| {
            if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                inn.host.act(HostAction::MobOp {
                    id: o.id,
                    op: MobOp::Set {
                        key: "wear_change",
                        args: [a.0, a.1, a.2.unwrap_or(0.0), a.3.unwrap_or(0.0)],
                    },
                });
            }
            Ok(())
        }
    );
    // eq.follow(entity_id[, distance]) / eq.stop_follow(): the NPC the running quest belongs to
    def!("follow", |_l, inn, a: (u32, Option<i32>)| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Follow {
                    target: a.0,
                    distance: a.1.unwrap_or(10),
                },
            });
        }
        Ok(())
    });
    def!("stop_follow", |_l, inn, _a: ()| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::StopFollow,
            });
        }
        Ok(())
    });
    // enable_spawn2(id) / disable_spawn2(id)
    def!("enable_spawn2", |_l, inn, id: u32| {
        inn.host.act(HostAction::Spawn2Enabled {
            spawn2_id: id,
            enabled: true,
        });
        Ok(())
    });
    def!("disable_spawn2", |_l, inn, id: u32| {
        inn.host.act(HostAction::Spawn2Enabled {
            spawn2_id: id,
            enabled: false,
        });
        Ok(())
    });
    // update_task_activity(task_id, activity_id, count): `lua_update_task_activity(task, activity, count)` ->
    // QuestManager::updatetaskactivity on the quest initiator. The four argument form
    // (character_id, task_id, activity_id, count) is not upstream's; it is kept for callers that name the character.
    def!("update_task_activity", |_l, inn, a: mlua::Variadic<i64>| {
        let (client, task_id, activity_id, count) = if a.len() >= 4 {
            let target = inn
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| {
                    inn.host
                        .mob(r.id)
                        .is_some_and(|i| i64::from(i.character_id) == a[0])
                })
                .map(|r| r.id);
            (target, a[1], a[2], a[3])
        } else if a.len() == 3 {
            let initiator = inn
                .st
                .borrow()
                .running
                .last()
                .and_then(|r| r.initiator)
                .filter(|o| o.kind == EntKind::Client)
                .map(|o| o.id);
            (initiator, a[0], a[1], a[2])
        } else {
            (None, 0, 0, 0)
        };
        if let Some(client) = client {
            inn.host.act(HostAction::TaskActivity {
                client,
                task_id: task_id as u32,
                activity_id: activity_id as u32,
                count: count as i32,
            });
        }
        Ok(())
    });
    def!("set_time", |_l, inn, a: (i64, i64, Option<bool>)| {
        inn.host.act(HostAction::SetTime {
            hour: a.0 as u8,
            minute: a.1 as u8,
            update_world: a.2.unwrap_or(true),
        });
        Ok(())
    });
    def!("update_spawn_timer", |_l, inn, a: (u32, u32)| {
        inn.host.act(HostAction::UpdateSpawnTimer {
            spawn2_id: a.0,
            ms: a.1,
        });
        Ok(())
    });
    // get_spawn_condition(zone, instance, condition): 0 when it does not exist
    def!("get_spawn_condition", |_l, inn, a: (String, u32, u16)| {
        Ok(inn
            .host
            .data_call(DataCall::SpawnConditionGet {
                zone: a.0,
                instance: a.1,
                condition: a.2,
            })
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(0))
    });
    // toggle_spawn_event(event_id, enable[, strict[, reset_base]])
    def!("toggle_spawn_event", |_l,
                                inn,
                                a: (
        u32,
        bool,
        Option<bool>,
        Option<bool>
    )| {
        inn.host.act(HostAction::ToggleSpawnEvent {
            event_id: a.0,
            enabled: a.1,
            strict: a.2.unwrap_or(false),
            reset_base: a.3.unwrap_or(false),
        });
        Ok(())
    });
    def!("discord_send", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::DiscordSend {
            webhook: a.0,
            message: a.1,
        });
        Ok(())
    });
    def!("spawn_from_spawn2", |_l, inn, a: u32| {
        inn.host.act(HostAction::SpawnFromSpawn2 { spawn2_id: a });
        Ok(())
    });
    def!("spawn_condition", |_l, inn, a: (String, u32, u16, i16)| {
        inn.host.act(HostAction::SpawnCondition {
            zone: a.0,
            instance: a.1,
            condition: a.2,
            value: a.3,
        });
        Ok(())
    });
    def!("do_anim", |_l,
                     inn,
                     a: (
        i32,
        Option<i32>,
        Option<bool>,
        Option<i32>
    )| {
        // QuestManager::doanim: the animation of the mob the running quest belongs to
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
            inn.host.act(HostAction::DoAnim {
                id: o.id,
                anim: a.0,
                speed: a.1.unwrap_or(0),
            });
        }
        Ok(())
    });
    def!("create_ground_object", |_l,
                                  inn,
                                  a: (
        u32,
        f32,
        f32,
        f32,
        f32,
        Option<u32>
    )| {
        inn.host.act(HostAction::CreateGroundObject {
            item: a.0,
            pos: [a.1, a.2, a.3, a.4],
            decay_ms: a.5.unwrap_or(300_000),
        });
        // the entity id is not known until the zone has made the object
        Ok(0u32)
    });
    // create_ground_object_from_model(model, x, y, z, heading[, type[, decay_time]]) -> the entity id
    def!("create_ground_object_from_model", |_l,
                                             inn,
                                             a: (
        String,
        f32,
        f32,
        f32,
        f32,
        Option<u8>,
        Option<u32>
    )| {
        let id = inn.host.reserve_entity_id();
        if id != 0 {
            inn.host.act(HostAction::CreateModelObject {
                entity_id: id,
                model: a.0,
                pos: [a.1, a.2, a.3, a.4],
                kind: u32::from(a.5.unwrap_or(0)),
                decay_ms: a.6.unwrap_or(0),
            });
        }
        Ok(id)
    });
    // create_door(model, x, y, z, heading[, open_type[, size]]) -> the entity id (type 58, size 100 by default)
    def!("create_door", |_l,
                         inn,
                         a: (
        String,
        f32,
        f32,
        f32,
        f32,
        Option<u8>,
        Option<u16>
    )| {
        let id = inn.host.reserve_entity_id();
        if id != 0 {
            inn.host.act(HostAction::CreateDoor {
                entity_id: id,
                model: a.0,
                pos: [a.1, a.2, a.3, a.4],
                open_type: i16::from(a.5.unwrap_or(58)),
                size: a.6.unwrap_or(100),
            });
        }
        Ok(id)
    });
    def!("zone_emote", |_l, inn, a: (u32, String)| {
        inn.host.act(HostAction::ZoneEmote {
            color: a.0,
            msg: a.1,
        });
        Ok(())
    });
    def!("world_emote", |_l, inn, a: (u32, String)| {
        inn.host.act(HostAction::ZoneEmote {
            color: a.0,
            msg: a.1,
        });
        Ok(())
    });
    for (name, inc) in [
        ("set_next_hp_event", false),
        ("set_next_inc_hp_event", true),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, percent: i32| {
                let inn = i()?;
                if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner) {
                    inn.host.act(HostAction::SetNextHpEvent {
                        npc: o.id,
                        percent,
                        inc,
                    });
                }
                Ok(())
            })?,
        )?;
    }
    // is_npc_spawned({type ids}): is any NPC of those types in the zone
    def!("is_npc_spawned", |_l, inn, a: mlua::Table| {
        let ids: Vec<u32> = a.sequence_values::<u32>().filter_map(Result::ok).collect();
        Ok(inn
            .st
            .borrow()
            .reserved
            .iter()
            .any(|(_, t)| ids.contains(t))
            || npc_list(&inn.host)
                .into_iter()
                .any(|r| ids.contains(&inn.host.npc_type_id(r.id))))
    });
    def!("get_zone_short_name", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_short_name()));
    def!("get_zone_id", |_l, inn, _a: ()| Ok(inn.host.zone_ids().0));
    def!("get_zone_id_by_name", |_l, inn, a: String| Ok(inn
        .host
        .zone_id_by_name(&a)));
    // ZoneLongName(zone_id, true): "UNKNOWN" for a zone id the store does not have
    def!("get_zone_short_name_by_id", |_l, inn, a: u32| Ok(inn
        .host
        .zone_short_name_by_id(a)
        .unwrap_or_else(|| "UNKNOWN".to_string())));
    def!("get_zone_long_name_by_name", |_l, inn, a: String| {
        let id = inn.host.zone_id_by_name(&a);
        Ok(inn
            .host
            .zone_long_name_by_id(id)
            .unwrap_or_else(|| "UNKNOWN".to_string()))
    });
    def!("get_zone_weather", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_weather()));
    def!("get_spell_name", |_l, inn, a: u32| {
        Ok(inn
            .host
            .spell_name(a)
            .unwrap_or_else(|| "INVALID SPELL ID IN GETSPELLNAME".to_string()))
    });
    def!("is_beneficial_spell", |_l, inn, a: u32| Ok(inn
        .host
        .spell_is_beneficial(a)));
    def!("get_race_name", |_l, inn, a: u16| Ok(inn.host.race_name(a)));
    def!("clock", |_l, _inn, _a: ()| {
        // seconds since the epoch with milliseconds (gettimeofday)
        Ok(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64 / 1000.0))
    });
    def!("get_zone_long_name_by_id", |_l, inn, a: u32| Ok(inn
        .host
        .zone_long_name_by_id(a)
        .unwrap_or_else(|| "UNKNOWN".to_string())));
    // get_zone_safe_x/y/z/heading(zone_id[, version])
    for (name, field) in [
        ("get_zone_safe_x", 0usize),
        ("get_zone_safe_y", 1),
        ("get_zone_safe_z", 2),
        ("get_zone_safe_heading", 3),
    ] {
        let i = inner.clone();
        eq.set(
            name,
            lua.create_function(move |_, (zone_id, version): (u32, Option<i32>)| {
                Ok(i()?.host.zone_safe_coords(zone_id, version.unwrap_or(0))[field])
            })?,
        )?;
    }
    def!("get_zone_instance_id", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_ids()
        .1));
    def!("get_zone_long_name", |_l, inn, _a: ()| Ok(inn
        .host
        .zone_ids()
        .2));
    def!("get_zone_instance_version", |_l, inn, _a: ()| Ok(inn
        .host
        .instance_version()));
    // train_discs(max_level[, min_level = 1]): QuestManager::traindiscs, Client::LearnDisciplines of the
    // initiator; the count of disciplines learned
    def!("train_discs", |_l, inn, a: (u32, Option<u32>)| {
        let (max, min) = (f64::from(a.0), f64::from(a.1.unwrap_or(1)));
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.initiator)
            .filter(|o| o.kind == EntKind::Client)
        else {
            return Ok(0);
        };
        let n = inn
            .host
            .mob_get(o.id, "LearnDisciplinesCount", [min, max])
            .unwrap_or(0.0) as u32;
        inn.host.act(HostAction::MobOp {
            id: o.id,
            op: MobOp::Set {
                key: "LearnDisciplines",
                args: [min, max, 0.0, 0.0],
            },
        });
        Ok(n)
    });
    // active_speak_task() / active_speak_activity(task_id): QuestManager::activespeaktask / activespeakactivity,
    // the initiator's task (0: none) or activity (-1: none) to speak with the running NPC
    let speak = |inn: &Inner, key: &'static str, task: i32| -> mlua::Result<i32> {
        let none = if key == "ActiveSpeakTask" { 0 } else { -1 };
        let (owner, init) = inn
            .st
            .borrow()
            .running
            .last()
            .map_or((None, None), |r| (r.owner, r.initiator));
        let (Some(o), Some(c)) = (
            owner.filter(|o| o.kind == EntKind::Npc),
            init.filter(|c| c.kind == EntKind::Client),
        ) else {
            return Ok(0);
        };
        if inn.host.rule("TaskSystem:EnableTaskSystem").as_deref() != Some("true") {
            return Ok(0);
        }
        Ok(inn
            .host
            .mob_get(c.id, key, [f64::from(o.id), f64::from(task)])
            .map_or(none, |v| v as i32))
    };
    def!("active_speak_task", |_l, inn, _a: ()| speak(
        &inn,
        "ActiveSpeakTask",
        0
    ));
    def!("active_speak_activity", |_l, inn, task: i32| speak(
        &inn,
        "ActiveSpeakActivity",
        task
    ));
    // rename(name): QuestManager::rename, Client::ChangeFirstName of the initiator
    def!("rename", |_l, inn, name: String| {
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.initiator)
            && o.kind == EntKind::Client
        {
            inn.host.act(HostAction::Rename { client: o.id, name });
        }
        Ok(())
    });
    // send_channel_message([from[, to]], channel, guild_id, language, language_skill, message):
    // QuestManager::SendChannelMessage; send_player_handin_event(): QuestManager::SendPlayerHandinEvent, which
    // does nothing
    def!("send_channel_message", |_l, inn, a: Variadic<Value>| {
        let mut a: Vec<Value> = a.into_iter().collect();
        let mut from = 0;
        let mut to = None;
        if let Some(Value::UserData(u)) = a.first() {
            from = crate::entity_ref(u)
                .filter(|r| r.kind == EntKind::Client)
                .map_or(0, |r| r.id);
            a.remove(0);
            if let Some(Value::String(t)) = a.first()
                && a.len() > 5
            {
                to = Some(t.to_str()?.to_string());
                a.remove(0);
            }
        }
        let num = |v: Option<&Value>| match v {
            Some(Value::Integer(i)) => *i,
            Some(Value::Number(n)) => *n as i64,
            _ => 0,
        };
        let Some(Value::String(m)) = a.get(4) else {
            return Ok(());
        };
        inn.host.act(HostAction::SendChannelMessage {
            from,
            to,
            channel: num(a.first()) as u8,
            guild_id: num(a.get(1)) as u32,
            language: num(a.get(2)) as u8,
            language_skill: num(a.get(3)) as u8,
            message: m.to_str()?.to_string(),
        });
        Ok(())
    });
    def!("send_player_handin_event", |_l, _inn, _a: ()| Ok(()));
    // get_quest_item() / get_quest_spell(): QuestManager::GetQuestItem / GetQuestSpell, the item (spell) of the
    // running item (spell) event; a null one otherwise
    def!("get_quest_item", |_l, inn, _a: ()| {
        let item = inn.st.borrow().running.last().and_then(|r| r.item.clone());
        Ok(item.map_or_else(ItemInst::default, |(info, exp)| {
            let mut i = ItemInst::new(info);
            i.exp = exp;
            i
        }))
    });
    def!("get_quest_spell", |_l, inn, _a: ()| {
        let spell = inn.st.borrow().running.last().and_then(|r| r.spell);
        Ok(match spell {
            Some(id) => crate::bindings::Spell {
                id,
                valid: inn.host.is_valid_spell(id),
            },
            None => crate::bindings::Spell {
                id: 0,
                valid: false,
            },
        })
    });
    // collect_items(item_id, remove): QuestManager::collectitems, the count of the item in the initiator's
    // general and bag slots (a stack counts its charges); with remove, those items are deleted
    def!("collect_items", |_l, inn, a: (u32, bool)| {
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.initiator)
            .filter(|o| o.kind == EntKind::Client)
        else {
            return Ok(0);
        };
        let n = inn
            .host
            .mob_get(o.id, "CollectItemsCount", [f64::from(a.0), 0.0])
            .unwrap_or(0.0) as i32;
        if a.1 && n > 0 {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::Set {
                    key: "CollectItemsRemove",
                    args: [f64::from(a.0), 0.0, 0.0, 0.0],
                },
            });
        }
        Ok(n)
    });
    // summon_all_player_corpses(char_id, x, y, z, h): QuestManager::summonallplayercorpses
    def!("summon_all_player_corpses", |_l,
                                       inn,
                                       a: (
        u32,
        f32,
        f32,
        f32,
        f32
    )| {
        if a.0 != 0 {
            inn.host.act(HostAction::SummonAllCorpses {
                char_id: a.0,
                pos: [a.1, a.2, a.3, a.4],
            });
        }
        Ok(())
    });
    // update_zone_header(type, value): QuestManager::UpdateZoneHeader
    def!("update_zone_header", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::UpdateZoneHeader {
            key: a.0,
            value: a.1,
        });
        Ok(())
    });
    // voice_tell(to, macro, race, gender): QuestManager::voicetell, the owner's voice macro to a client
    def!("voice_tell", |_l, inn, a: (String, u32, u32, u32)| {
        if let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.owner)
            .filter(|o| o.kind != EntKind::Null)
        {
            inn.host.act(HostAction::VoiceTell {
                owner: o.id,
                to: a.0,
                macro_num: a.1,
                voice: a.2.wrapping_mul(2).wrapping_add(a.3),
            });
        }
        Ok(())
    });
    // set_content_flag(name, enabled): WorldContentService::SetContentFlag
    def!("set_content_flag", |_l, inn, a: (String, bool)| {
        inn.host.act(HostAction::SetContentFlag {
            name: a.0,
            enabled: a.1,
        });
        Ok(())
    });
    // set_rule(name, value): RuleManager::SetRule (this zone only, not saved)
    def!("set_rule", |_l, inn, a: (String, String)| {
        inn.host.act(HostAction::SetRule {
            name: a.0,
            value: a.1,
        });
        Ok(())
    });
    def!("get_rule", |_l, inn, a: String| Ok(inn
        .host
        .rule(&a)
        .unwrap_or_default()));
    def!("debug", |_l, inn, a: (String, Option<i32>)| {
        // lua_debug (lua_general.cpp:1602-1611): the QuestDebug category, not an error
        inn.host.log_debug(a.1.unwrap_or(1), &a.0);
        Ok(())
    });
    def!("seconds", |_l, _inn, a: Value| {
        Ok(match &a {
            Value::String(s) => seconds(s.to_str()?.as_ref()),
            v => num(v) as u64,
        })
    });
    def!("commify", |_l, _inn, a: String| {
        let (neg, d) = match a.strip_prefix('-') {
            Some(r) => (true, r.to_string()),
            None => (false, a.clone()),
        };
        let mut out = String::new();
        for (i, c) in d.chars().enumerate() {
            if i > 0 && (d.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        Ok(if neg { format!("-{out}") } else { out })
    });
    def!("split", |lua, _inn, a: (String, String)| {
        let t = lua.create_table()?;
        for (i, p) in a.0.split(a.1.as_str()).enumerate() {
            t.set(i + 1, p)?;
        }
        Ok(t)
    });
    def!("stop_all_timers", |_l, inn, _a: Variadic<Value>| {
        // the owner is copied out first: a borrow held by the `if let` would panic the borrow_mut
        let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
        if let Some(o) = owner {
            inn.st
                .borrow_mut()
                .timers
                .retain(|t| !matches!(&t.owner, crate::TimerOwner::Mob(m) if m.id == o.id));
        }
        Ok(())
    });
    // get_encounter(): the running encounter's name ("" outside one)
    def!("get_encounter", |_l, inn, _a: ()| Ok(
        inn.running_encounter()
    ));
    // get_timers(mob) / get_paused_timers(mob): the names of that mob's quest timers
    def!("get_timers", |l, inn, a: Option<AnyUserData>| {
        let o = a.and_then(|u| u.borrow::<Ent>().ok().map(|e| crate::TimerOwner::Mob(e.r)));
        l.create_sequence_from(o.map(|o| inn.timer_names(&o, false)).unwrap_or_default())
    });
    def!("get_paused_timers", |l, inn, a: Option<AnyUserData>| {
        let o = a.and_then(|u| u.borrow::<Ent>().ok().map(|e| crate::TimerOwner::Mob(e.r)));
        l.create_sequence_from(o.map(|o| inn.timer_names(&o, true)).unwrap_or_default())
    });
    // get_remaining_time(name) / get_timer_duration(name): the running owner's timer, in ms (0 for none)
    def!("get_remaining_time", |_l, inn, a: String| {
        let t = inn
            .running_owner()
            .and_then(|o| inn.timer_of(&a, crate::TimerOwner::Mob(o)));
        Ok(t.map_or(0, |(left, _)| left))
    });
    def!("get_timer_duration", |_l, inn, a: String| {
        let t = inn
            .running_owner()
            .and_then(|o| inn.timer_of(&a, crate::TimerOwner::Mob(o)));
        Ok(t.map_or(0, |(_, interval)| interval))
    });
    // get_item_stat(item_id, identifier): GetItemStatValue
    def!("get_item_stat", |_l, inn, a: (u32, String)| {
        Ok(crate::mob_api::item_stat(&*inn.host, a.0, &a.1))
    });
    // get_spell_resurrection_sickness_check(spell1, spell2): GetSpellResurrectionSicknessCheck
    def!(
        "get_spell_resurrection_sickness_check",
        |_l, inn, a: (u32, u32)| {
            let block = inn
                .host
                .rule("Spells:ResurrectionEffectBlock")
                .and_then(|r| r.parse::<i32>().ok())
                .unwrap_or(2);
            if !inn.host.is_valid_spell(a.0) || !inn.host.is_valid_spell(a.1) {
                return Ok(block);
            }
            Ok(match block {
                1 => -1,
                2 => 2,
                _ => 0,
            })
        }
    );
    def!("has_timer", |_l, inn, a: String| {
        let owner = inn.st.borrow().running.last().and_then(|r| r.owner);
        Ok(inn.st.borrow().timers.iter().any(|t| {
            t.name == a
                && matches!((&t.owner, owner), (crate::TimerOwner::Mob(m), Some(o)) if m.id == o.id)
        }))
    });
    // attack(client_name): QuestManager::attack, the running NPC takes that player (any case) on its hate list
    // when IsAttackAllowed says so, else it says "I am unable to attack NAME." with the name as given
    def!("attack", |_l, inn, a: String| {
        let Some(o) = inn
            .st
            .borrow()
            .running
            .last()
            .and_then(|r| r.owner)
            .filter(|o| o.kind == EntKind::Npc)
        else {
            return Ok(());
        };
        let target = inn.host.entities(EntKind::Client).into_iter().find(|r| {
            inn.host
                .mob(r.id)
                .is_some_and(|i| i.name.eq_ignore_ascii_case(&a))
        });
        let allowed = target.is_some_and(|t| {
            inn.host
                .mob_get(o.id, "IsAttackAllowed", [f64::from(t.id), 0.0])
                .is_some_and(|v| v != 0.0)
        });
        match target {
            Some(t) if allowed => inn.host.act(HostAction::Attack {
                npc: o.id,
                target: t.id,
            }),
            _ => inn
                .host
                .mob_say(o.id, &format!("I am unable to attack {a}."), None),
        }
        Ok(())
    });
    def!("move_to", |_l,
                     inn,
                     a: (
        f32,
        f32,
        f32,
        Option<f32>,
        Option<bool>
    )| {
        // QuestManager::moveto: the owner NPC walks there (NPC::MoveTo)
        if let Some(o) = inn.st.borrow().running.last().and_then(|r| r.owner)
            && o.kind == EntKind::Npc
        {
            inn.host.act(HostAction::MobOp {
                id: o.id,
                op: MobOp::MoveTo {
                    pos: [a.0, a.1, a.2, a.3.unwrap_or(0.0)],
                    save_guard: a.4.unwrap_or(false),
                },
            });
        }
        Ok(())
    });
    Ok(())
}

/// `EQ::SayLinkEngine::GenerateQuestSaylink` through the zone (`Saylink::Create` / `Silent`).
fn say_link(inn: &crate::Inner, phrase: String, silent: bool, link_name: Option<String>) -> String {
    let link_name = link_name
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| phrase.clone());
    inn.host
        .data_call(DataCall::Saylink {
            phrase,
            silent,
            link_name: link_name.clone(),
        })
        .unwrap_or(link_name)
}

/// QuestManager::setglobal / delglobal ids: (owner's npc type, initiator's character or minus the
/// npc type, this zone)
fn qg_ids(inn: &crate::Inner) -> (u32, i32, u32) {
    let (owner, initiator) = inn
        .st
        .borrow()
        .running
        .last()
        .map_or((None, None), |r| (r.owner, r.initiator));
    let npc_id = owner
        .and_then(|o| inn.host.mob(o.id))
        .map_or(0, |i| i.npc_type_id);
    let char_id = match initiator.filter(|i| i.kind == EntKind::Client) {
        Some(i) => inn.host.mob(i.id).map_or(0, |m| m.character_id as i32),
        None => -(npc_id as i32),
    };
    (npc_id, char_id, inn.host.zone_ids().0)
}

/// A Lua value as the `const char *` luabind hands the C++ function
fn lua_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `IsValidSpell`, without the spell table: not 0, not 0xFFFFFFFF, below 65536
fn valid_spell(id: u32) -> bool {
    id != 0 && id < 0x1_0000
}
