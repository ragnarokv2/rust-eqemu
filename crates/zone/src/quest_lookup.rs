//! Server-side pieces of the small `eq.*` lookups (eq-quest-lua `eq_lookup_api.rs`).

use crate::Server;
use crate::item_data::ItemDataExt;

impl Server {
    /// `mob_get` keys `Inv:*` of `Lua_Inventory`'s read calls (`args` as the call packs them); None: no such client
    pub(crate) fn quest_inv_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        use crate::inventory_profile::InventoryProfile as P;
        let inv = &self.entity.clients.get(&id)?.items.inv;
        let a = args[0] as i64;
        Some(match key {
            // InventoryProfile::PutItem's answer: the slot, SLOT_INVALID for one this client has not got
            "PutSlot" => {
                if inv.slot_enabled(a as i16) {
                    a as f64
                } else {
                    f64::from(crate::inventory_profile::invslot::SLOT_INVALID)
                }
            }
            // InventoryProfile::SwapItem on a copy: whether it would swap (no race, class, deity or level checks)
            "SwapItem" => f64::from(u8::from(
                inv.clone()
                    .swap_item(a as i16, args[1] as i64 as i16, 0, 0, 0, 0, 0)
                    .0,
            )),
            "CheckNoDrop" => f64::from(u8::from(inv.check_no_drop(a as i16, false))),
            "SupportsContainers" => f64::from(u8::from(P::supports_containers(a as i16))),
            // args: (for_bag | try_cursor << 1 | is_arrow << 2, min_size)
            "FindFreeSlot" => f64::from(inv.find_free_slot(
                a & 1 != 0,
                a & 2 != 0,
                args[1] as i64 as u8,
                a & 4 != 0,
            )),
            // args: (use, quantity << 8 | where)
            "HasItemByUse" => {
                let b = args[1] as i64;
                f64::from(inv.has_item_by_use(a as u8, (b >> 8) as u8, b as u8))
            }
            "HasSpaceForItem" => {
                let item = self.get_item(a as u32)?;
                f64::from(u8::from(
                    inv.has_space_for_item(&item, args[1] as i64 as i16),
                ))
            }
            "CanItemFitInContainer" => {
                let (item, bag) = (self.get_item(a as u32)?, self.get_item(args[1] as u32)?);
                f64::from(u8::from(P::can_item_fit_in_container(&item, &bag)))
            }
            _ => return None,
        })
    }

    /// `IsDisciplineTome(item)`: a "Tome of ..." / "Skill: ..." spell scroll, not for the int casters, whose
    /// spell is a discipline only the non-int classes can learn
    pub(crate) fn is_disc_tome(&self, item_id: u32) -> bool {
        self.get_item(item_id)
            .is_some_and(|item| self.is_disc_tome_item(&item))
    }

    /// `IsDisciplineTome` of an item
    pub(crate) fn is_disc_tome_item(&self, item: &crate::item_data::ItemData) -> bool {
        // ItemTypeSpell
        if !item.is_class_common() || item.ItemType != 20 {
            return false;
        }
        let name = item.name();
        if !name.starts_with("Tome of ") && !name.starts_with("Skill: ") {
            return false;
        }
        // Necromancer 11, Wizard 12, Magician 13, Enchanter 14
        let class_bit: u32 = (11..=14).fold(0, |b, c| b | 1 << (c - 1));
        if item.Classes & class_bit != 0 {
            return false;
        }
        let Some(spell) = u16::try_from(item.Scroll.Effect)
            .ok()
            .filter(|&s| self.spells.is_valid(u32::from(s)))
            .and_then(|s| self.spells.get(s))
        else {
            return false;
        };
        crate::quest_spell_preds::is_discipline_spell(spell)
            // C++: false only when all four int caster classes can learn the spell
            && (11..=14).any(|c| spell.formula.classes[c - 1] == 255)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::Server;
    use crate::item_data::{Fut, ItemData, ItemSource};
    use eq_db_repos::tables::spells_new::SpellsNew;

    struct One(Arc<ItemData>);
    impl ItemSource for One {
        fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
            (id == self.0.ID).then(|| self.0.clone())
        }
        fn load<'a>(
            &'a mut self,
            _: &'a crate::db::Db,
            _: &'a crate::rules::Rules,
            _: Vec<u32>,
        ) -> Fut<'a> {
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn the_inventory_read_calls_use_the_clients_profile() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let get = |s: &Server, k: &str, a: f64, b: f64| s.quest_inv_get(id, k, [a, b]);
        // the first general slot is free, the cursor is not asked for
        assert_eq!(get(&s, "FindFreeSlot", 0.0, 0.0), Some(23.0));
        assert_eq!(get(&s, "SupportsContainers", 23.0, 0.0), Some(1.0));
        assert_eq!(
            get(&s, "SupportsContainers", 0.0, 0.0),
            Some(0.0),
            "an ear slot holds no bag"
        );
        assert_eq!(
            get(&s, "CheckNoDrop", 23.0, 0.0),
            Some(0.0),
            "nothing there"
        );
        assert_eq!(get(&s, "HasItemByUse", 5.0, 255.0), Some(-1.0));
        assert_eq!(
            s.quest_inv_get(999, "FindFreeSlot", [0.0; 2]),
            None,
            "no such client"
        );
        // a small item fits a big bag, not the other way round
        let mut small: ItemData = eq_rof2::pod::zeroed();
        (small.ID, small.Size, small.BagSize) = (7, 1, 0);
        let mut big: ItemData = eq_rof2::pod::zeroed();
        (big.ID, big.Size, big.BagSize) = (8, 4, 3);
        struct Two(Arc<ItemData>, Arc<ItemData>);
        impl ItemSource for Two {
            fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
                [&self.0, &self.1].into_iter().find(|i| i.ID == id).cloned()
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                _: Vec<u32>,
            ) -> Fut<'a> {
                Box::pin(async { Ok(()) })
            }
        }
        s.items.source = Box::new(Two(Arc::new(small), Arc::new(big)));
        assert_eq!(get(&s, "CanItemFitInContainer", 7.0, 8.0), Some(1.0));
        assert_eq!(get(&s, "CanItemFitInContainer", 8.0, 7.0), Some(0.0));
        assert_eq!(get(&s, "HasSpaceForItem", 7.0, 1.0), Some(1.0));
        assert_eq!(get(&s, "HasSpaceForItem", 99.0, 1.0), None, "no such item");
    }

    #[test]
    fn a_disc_tome_is_a_named_scroll_of_a_discipline_for_the_other_classes() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 500);
        sp.formula.mana = 0;
        sp.formula.endurance_cost = 10;
        sp.formula.classes = [255; 16];
        sp.formula.classes[0] = 10;
        s.spells.insert_for_test(sp);
        let tome = |name: &str, classes: u32| {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = 7;
            d.ItemType = 20;
            d.Classes = classes;
            d.Scroll.Effect = 500;
            for (i, b) in name.bytes().enumerate() {
                d.Name[i] = b as i8;
            }
            Arc::new(d)
        };
        let mut check = |name: &str, classes: u32| {
            s.items.source = Box::new(One(tome(name, classes)));
            s.is_disc_tome(7)
        };
        assert!(check("Tome of Test", 1));
        assert!(check("Skill: Test", 1));
        assert!(!check("Scroll of Test", 1), "not a tome by name");
        assert!(
            !check("Tome of Test", 1 << 10),
            "a class bit of the int casters"
        );
        assert!(!s.is_disc_tome(8), "no such item");
    }
}
