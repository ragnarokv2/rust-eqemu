//! Several `ItemHooks` as one (rules as in `chain_zone`).

use std::sync::Arc;

use eq_db_repos::tables::items::Items;
use rust_zone::inventory_profile::InventoryProfile;
use rust_zone::item_data::{ItemData, ItemDataExt, ItemHooks};
use rust_zone::item_instance::ItemInstance;

pub(crate) fn build(p: Vec<Arc<dyn ItemHooks>>) -> Chain {
    Chain(p)
}

pub(crate) struct Chain(Vec<Arc<dyn ItemHooks>>);

impl ItemHooks for Chain {
    /// chain
    fn on_item_loaded(&self, row: &Items, item: &mut ItemData) {
        for h in &self.0 {
            h.on_item_loaded(row, item);
        }
    }

    /// first: the first answer that differs from the stock test
    fn is_equipable(&self, item: &ItemData, race: u16, class: u16, class_mask: u32) -> bool {
        crate::first_not(
            item.is_equipable_mask(race, class, class_mask),
            self.0
                .iter()
                .map(|h| h.is_equipable(item, race, class, class_mask)),
        )
    }

    /// first: the first mask that differs from the item's
    fn equip_slots(&self, inst: &ItemInstance) -> u32 {
        crate::first_not(inst.item.Slots, self.0.iter().map(|h| h.equip_slots(inst)))
    }

    /// handled
    fn on_swap(
        &self,
        inv: &mut InventoryProfile,
        from: i16,
        to: i16,
        number_in_stack: u32,
    ) -> Option<bool> {
        self.0
            .iter()
            .find_map(|h| h.on_swap(inv, from, to, number_in_stack))
    }
}
