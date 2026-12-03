//! The instance reads of `Lua_ItemInst` that come from `ItemInfo::ext` (color, attuned, custom data, the
//! evolving details) and from the item's columns (the type checks). Not bound: the calls that change an
//! instance (`SetCharges`, `SetColor`, `SetAttuned`, `SetCustomData`, `SetPrice`, the evolve setters): a
//! script's item is a copy of what the zone holds, and the zone does not take it back.

use std::rc::Rc;

use mlua::UserDataMethods;

use crate::api::ItemInst;
use crate::host::{ItemExt, ItemVal, QuestHost};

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
    m.add_method("IsEquipable", |lua, i, (race, class): (u16, u16)| {
        Ok(i.info.is_some() && col(lua, i, &format!("IsEquipable:{race}:{class}")) != 0)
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
