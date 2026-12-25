//! `Lua_ItemInst`.

use super::*;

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
    /// What an action needs to make this instance again: id, charges, augments, attuned and the rest.
    #[allow(clippy::type_complexity)]
    pub(crate) fn parts(&self) -> Option<(u32, i32, [u32; 6], bool, Option<Box<ItemExt>>)> {
        let info = self.info.as_ref()?;
        Some((
            info.id,
            info.charges,
            std::array::from_fn(|n| self.augments.get(n).cloned().flatten().map_or(0, |a| a.id)),
            info.ext.as_ref().is_some_and(|x| x.attuned),
            info.ext.clone(),
        ))
    }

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
