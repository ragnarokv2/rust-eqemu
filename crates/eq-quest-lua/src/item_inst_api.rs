//! The instance reads of `Lua_ItemInst` that come from `ItemInfo::ext` (color, attuned, custom data, the
//! evolving details) and from the item's columns (the type checks). Not bound: the calls that change an
//! instance (`SetCharges`, `SetColor`, `SetAttuned`, `SetCustomData`, `SetPrice`, the evolve setters) change
//! the script's copy and, for an instance that came from `Inventory:GetItem`, go back to that slot
//! (`HostAction::ItemSet`); an instance without an owner (a hand-in item, a clone) only changes the copy.

use std::rc::Rc;

use mlua::UserDataMethods;

use crate::api::ItemInst;
use crate::host::{HostAction, ItemExt, ItemInfo, ItemVal, QuestHost};

fn host(lua: &mlua::Lua) -> Option<Rc<dyn QuestHost>> {
    lua.app_data_ref::<Rc<dyn QuestHost>>()
        .map(|h| Rc::clone(&h))
}

fn ext(i: &ItemInst) -> ItemExt {
    i.info
        .as_ref()
        .and_then(|x| x.ext.as_deref().cloned())
        .unwrap_or_default()
}

/// An item column of the instance's item as a number (0 when unknown).
fn col(lua: &mlua::Lua, i: &ItemInst, name: &str) -> i64 {
    match (i.info.as_ref(), host(lua)) {
        (Some(x), Some(h)) => match h.item_field(x.id, name) {
            Some(ItemVal::Int(n)) => n,
            Some(ItemVal::Bool(b)) => i64::from(b),
            _ => 0,
        },
        _ => 0,
    }
}

pub(crate) fn add_methods<M: UserDataMethods<ItemInst>>(m: &mut M) {
    m.add_method("GetColor", |_, i, ()| Ok(ext(i).color));
    for name in ["IsAttuned", "IsInstNoDrop"] {
        m.add_method(name, |_, i, ()| Ok(ext(i).attuned));
    }
    // GetPrice: ItemInstance::GetPrice is the instance's own price (SetPrice), 0 until a script sets one
    m.add_method("GetPrice", |_, i, ()| Ok(ext(i).price));
    m.add_method("GetSerialNumber", |_, i, ()| Ok(ext(i).serial_number));
    m.add_method("GetTaskDeliveredCount", |_, i, ()| {
        Ok(ext(i).task_delivered_count)
    });
    m.add_method("GetCustomData", |_, i, key: String| {
        Ok(ext(i)
            .custom_data
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .unwrap_or_default())
    });
    // GetCustomDataString: "key^value^" for the first entry, then "^key^value^" for each next one
    m.add_method("GetCustomDataString", |_, i, ()| {
        let mut out = String::new();
        for (k, v) in ext(i).custom_data {
            if !out.is_empty() {
                out.push('^');
            }
            out.push_str(&k);
            out.push('^');
            out.push_str(&v);
            out.push('^');
        }
        Ok(out)
    });
    m.add_method("GetEvolveActivated", |_, i, ()| Ok(ext(i).evolve_activated));
    m.add_method("GetEvolveAmount", |_, i, ()| Ok(ext(i).evolve_amount));
    m.add_method("GetEvolveCharacterID", |_, i, ()| {
        Ok(ext(i).evolve_character_id)
    });
    m.add_method("GetEvolveEquipped", |_, i, ()| Ok(ext(i).evolve_equipped));
    m.add_method("GetEvolveFinalItemID", |_, i, ()| {
        Ok(ext(i).evolve_final_item_id)
    });
    m.add_method("GetEvolveItemID", |_, i, ()| Ok(ext(i).evolve_item_id));
    m.add_method("GetEvolveProgression", |_, i, ()| {
        Ok(f64::from_bits(ext(i).evolve_progression))
    });
    m.add_method("GetEvolveUniqueID", |_, i, ()| Ok(ext(i).evolve_unique_id));
    m.add_method("GetAugmentEvolveUniqueID", |_, i, slot: usize| {
        Ok(ext(i).augment_evolve_ids.get(slot).copied().unwrap_or(0))
    });
    m.add_method("GetTotalItemCount", |_, i, ()| {
        Ok(match (i.info.as_ref(), ext(i).total_item_count) {
            (None, _) => 0,
            (Some(_), 0) => 1,
            (Some(_), n) => n,
        })
    });
    m.add_method("GetEvolveLevel", |lua, i, ()| {
        Ok(col(lua, i, "EvolvingLevel"))
    });
    m.add_method("GetMaxEvolveLvl", |lua, i, ()| {
        Ok(col(lua, i, "EvolvingMax"))
    });
    m.add_method("GetEvolveLoreID", |lua, i, ()| {
        Ok(col(lua, i, "EvolvingID"))
    });
    m.add_method("IsEvolving", |lua, i, ()| {
        Ok(col(lua, i, "EvolvingItem") != 0)
    });
    m.add_method("GetItemScriptID", |lua, i, ()| {
        Ok(col(lua, i, "ScriptFileID"))
    });
    // IsAmmo: arrows and the two throwing types
    m.add_method("IsAmmo", |lua, i, ()| {
        Ok(i.info.is_some() && matches!(col(lua, i, "ItemType"), 7 | 19 | 27))
    });
    // IsWeapon: a common item with damage and delay (an arrow needs only the damage)
    m.add_method("IsWeapon", |lua, i, ()| {
        let (dmg, delay) = (col(lua, i, "Damage"), col(lua, i, "Delay"));
        Ok(i.info.is_some()
            && col(lua, i, "ItemClass") == 0
            && ((col(lua, i, "ItemType") == 27 && dmg != 0) || (dmg != 0 && delay != 0)))
    });
    // IsExpendable: an expendable click effect, or a potion
    m.add_method("IsExpendable", |lua, i, ()| {
        Ok(i.info.is_some() && (col(lua, i, "Click_Type") == 3 || col(lua, i, "ItemType") == 21))
    });
    m.add_method("IsAugmentable", |lua, i, ()| {
        Ok(i.info.is_some() && (0..6).any(|n| col(lua, i, &format!("AugSlotType:{n}")) != 0))
    });
    m.add_method("IsType", |lua, i, class: i64| {
        Ok(i.info.is_some() && col(lua, i, "ItemClass") == class)
    });
    // IsEquipable(race, class): the item has slots and the race and class may use it
    // IsEquipable(slot_id): the slot is an equipment slot the item's slot mask has (lua_iteminst.cpp:81)
    m.add_method("IsEquipable", |lua, i, (a, b): (i64, Option<u16>)| {
        Ok(i.info.is_some()
            && match b {
                Some(class) => col(lua, i, &format!("IsEquipable:{}:{class}", a as u16)) != 0,
                None => col(lua, i, &format!("IsEquipableSlot:{}", a as i16)) != 0,
            })
    });
    m.add_method("GetItemLink", |lua, i, ()| {
        Ok(match (i.info.as_ref(), host(lua)) {
            (Some(x), Some(h)) => h.item_link(x.id),
            _ => String::new(),
        })
    });
    m.add_method("Clone", |lua, i, ()| {
        lua.create_userdata(ItemInst {
            info: i.info.clone(),
            trade_slot: None,
            origin: None,
            augments: i.augments.clone(),
            exp: Rc::new(std::cell::Cell::new(i.exp.get())),
        })
    });
    // GetUnscaledItem(): the item's own data (a scaling item's scaled copy is not kept apart here)
    m.add_method("GetUnscaledItem", |lua, i, ()| {
        lua.create_userdata(crate::item_api::Item {
            id: i.info.as_ref().map_or(0, |x| x.id),
            host: host(lua),
        })
    });
}

/// The change of one instance setter: the copy changes at once and the slot it came from is told.
fn set(
    lua: &mlua::Lua,
    i: &mut ItemInst,
    key: &'static str,
    num: i64,
    text: String,
    f: impl FnOnce(&mut ItemInfo),
) {
    let Some(info) = i.info.as_mut() else { return };
    f(info);
    if let (Some((client, slot, bag)), Some(h)) = (i.origin, host(lua)) {
        h.act(HostAction::ItemSet {
            client,
            slot: i32::from(slot),
            bag: bag.map_or(-1, i32::from),
            key,
            num,
            text,
        });
    }
}

fn ext_mut(info: &mut ItemInfo) -> &mut ItemExt {
    info.ext.get_or_insert_with(Default::default)
}

/// `SetCustomData(id, value)`: the value as the C++ stream writes it. shortcut: a float prints with Rust's
/// shortest form, not `%g` with six digits.
fn custom_text(v: &mlua::Value) -> String {
    match v {
        mlua::Value::Integer(n) => n.to_string(),
        mlua::Value::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
        mlua::Value::Number(n) => format!("{}", *n as f32),
        mlua::Value::Boolean(b) => u8::from(*b).to_string(),
        mlua::Value::String(s) => s.to_string_lossy().to_string(),
        _ => String::new(),
    }
}

pub(crate) fn add_setters<M: UserDataMethods<ItemInst>>(m: &mut M) {
    m.add_method_mut("SetCharges", |lua, i, n: i32| {
        // `SetCharges(int16)`
        let c = n as i16;
        set(lua, i, "SetCharges", i64::from(c), String::new(), |x| {
            x.charges = i32::from(c);
        });
        Ok(())
    });
    m.add_method_mut("SetColor", |lua, i, c: u32| {
        set(lua, i, "SetColor", i64::from(c), String::new(), |x| {
            ext_mut(x).color = c;
        });
        Ok(())
    });
    // SetInstNoDrop is SetAttuned in the C++ binding
    for name in ["SetAttuned", "SetInstNoDrop"] {
        m.add_method_mut(name, |lua, i, f: bool| {
            set(lua, i, "SetAttuned", i64::from(f), String::new(), |x| {
                ext_mut(x).attuned = f;
            });
            Ok(())
        });
    }
    // ItemSay(text[, language]): the initiator's ChannelMessageSend(item name, say, language,
    // Language::MaxValue); nothing without a client initiator (the C++ dereferences it)
    m.add_method(
        "ItemSay",
        |lua, i, (text, language): (mlua::String, Option<u8>)| {
            let q = lua
                .app_data_ref::<std::rc::Weak<crate::Inner>>()
                .and_then(|w| w.upgrade());
            let who = q.and_then(|q| q.st.borrow().running.last().and_then(|r| r.initiator));
            if let (Some(who), Some(info), Some(h)) = (who, i.info.as_ref(), host(lua))
                && who.kind == crate::host::EntKind::Client
            {
                h.act(HostAction::ClientOp {
                    id: who.id,
                    op: crate::host::ClientOp::ItemSay {
                        item_name: info.name.clone(),
                        language: language.unwrap_or(0),
                        text: text.as_bytes().to_vec(),
                    },
                });
            }
            Ok(())
        },
    );
    // RemoveTaskDeliveredItems(): ItemInstance::RemoveTaskDeliveredItems, the count left after the task
    // deliveries (a stack keeps that many charges) and the delivered count goes to 0
    m.add_method_mut("RemoveTaskDeliveredItems", |lua, i, ()| {
        let Some(info) = i.info.as_ref() else {
            return Ok(0);
        };
        let stackable = info.stackable;
        let count = if stackable { info.charges } else { 1 } - ext(i).task_delivered_count;
        set(lua, i, "RemoveTaskDeliveredItems", 0, String::new(), |x| {
            if stackable {
                x.charges = i32::from(count as i16);
            }
            ext_mut(x).task_delivered_count = 0;
        });
        Ok(count)
    });
    // SetTimer(name, ms) / StopTimer(name) / ClearTimers(): ItemInstance's script timers; the item's
    // EVENT_TIMER names the timer that ran out (Client::ItemTimerCheck)
    m.add_method_mut("SetTimer", |lua, i, (name, ms): (String, u32)| {
        set(lua, i, "SetTimer", i64::from(ms), name, |_| {});
        Ok(())
    });
    m.add_method_mut("StopTimer", |lua, i, name: String| {
        set(lua, i, "StopTimer", 0, name, |_| {});
        Ok(())
    });
    m.add_method_mut("ClearTimers", |lua, i, ()| {
        set(lua, i, "ClearTimers", 0, String::new(), |_| {});
        Ok(())
    });
    m.add_method_mut("SetScaling", |lua, i, v: bool| {
        set(lua, i, "SetScaling", i64::from(v), String::new(), |_| {});
        Ok(())
    });
    m.add_method_mut("SetPrice", |lua, i, p: u32| {
        set(lua, i, "SetPrice", i64::from(p), String::new(), |x| {
            ext_mut(x).price = p;
        });
        Ok(())
    });
    m.add_method_mut("SetCustomData", |lua, i, (k, v): (String, mlua::Value)| {
        let text = custom_text(&v);
        let (kk, tt) = (k.clone(), text.clone());
        set(
            lua,
            i,
            "SetCustomData",
            0,
            format!("{k}^{text}"),
            move |x| {
                let e = ext_mut(x);
                e.custom_data.retain(|(a, _)| *a != kk);
                e.custom_data.push((kk, tt));
                e.custom_data.sort();
            },
        );
        Ok(())
    });
    m.add_method_mut("DeleteCustomData", |lua, i, k: String| {
        let kk = k.clone();
        set(lua, i, "DeleteCustomData", 0, k, move |x| {
            ext_mut(x).custom_data.retain(|(a, _)| *a != kk);
        });
        Ok(())
    });
    m.add_method_mut("SetEvolveAmount", |lua, i, n: u64| {
        set(lua, i, "SetEvolveAmount", n as i64, String::new(), |x| {
            ext_mut(x).evolve_amount = n;
        });
        Ok(())
    });
    m.add_method_mut("AddEvolveAmount", |lua, i, n: u64| {
        set(lua, i, "AddEvolveAmount", n as i64, String::new(), |x| {
            let e = ext_mut(x);
            e.evolve_amount = e.evolve_amount.wrapping_add(n);
        });
        Ok(())
    });
    m.add_method_mut("SetEvolveProgression", |lua, i, p: f32| {
        let bits = f64::from(p).to_bits();
        set(
            lua,
            i,
            "SetEvolveProgression",
            bits as i64,
            String::new(),
            |x| {
                ext_mut(x).evolve_progression = bits;
            },
        );
        Ok(())
    });
}
