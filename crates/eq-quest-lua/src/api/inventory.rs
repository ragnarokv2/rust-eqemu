//! `Lua_Inventory`.

use super::*;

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
        type Parts = (u32, i32, [u32; 6], bool, Option<Box<ItemExt>>);
        let inst_of =
            |inst: &AnyUserData| -> Option<Parts> { inst.borrow::<ItemInst>().ok()?.parts() };
        m.add_method("PutItem", move |_, i, (slot, inst): (i32, AnyUserData)| {
            let Some((item_id, charges, augments, attuned, data)) =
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
                data,
            });
            Ok(answer)
        });
        m.add_method("PushCursor", move |_, i, inst: AnyUserData| {
            let Some((item_id, charges, augments, attuned, data)) =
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
                data,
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
