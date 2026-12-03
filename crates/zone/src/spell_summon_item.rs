//! SE_SummonItem (32) and SE_SummonItemIntoBag (109) of `Mob::SpellEffect`: the spell makes an item (and
//! puts more into it when it is a bag); `Mob::SummonedItem` goes to the cursor once all the effects ran.

use crate::Server;
use crate::inventory::{chat_color, check_lore_conflict};
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::spell_data::SpellData;

pub(crate) const SE_SUMMON_ITEM_INTO_BAG: i32 = 109;
/// PICK_LORE: "You cannot pick up a lore item you already possess."
const PICK_LORE: u32 = 379;

impl Server {
    /// The charges of a summoned item: a stackable one the formula value (up to its stack), a charged
    /// one its maximum, else one.
    fn summon_charges(
        &self,
        spell: &SpellData,
        i: usize,
        item: &crate::item_data::ItemData,
    ) -> i16 {
        let charges: i64 = if item.Stackable != 0 {
            i64::from(spell.formula.formula[i]).min(i64::from(item.StackSize))
        } else if item.MaxCharges != 0 {
            i64::from(item.MaxCharges)
        } else {
            1
        };
        charges.clamp(1, i64::from(i16::MAX)) as i16
    }

    /// `CheckLoreConflict` + `DuplicateLoreMessage`: false (and the message) when the client has the lore
    /// item already; false for a target that is not a client.
    fn lore_free(&mut self, target: u16, item: &crate::item_data::ItemData) -> bool {
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return false;
        };
        if check_lore_conflict(&c.items.inv, item) {
            c.message_string_args(chat_color::WHITE, PICK_LORE, &[item.name().as_bytes()]);
            return false;
        }
        true
    }

    pub(crate) async fn summon_item_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        summoned: &mut Option<ItemInstance>,
    ) {
        let item_id = spell.formula.base_value[i];
        let into_bag = spell.formula.effect_id[i] == SE_SUMMON_ITEM_INTO_BAG;
        self.load_items(vec![item_id as u32]).await;
        let Some(item) = self.get_item(item_id as u32) else {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message(
                    chat_color::RED,
                    &format!("Unable to summon item {item_id}. Item not found."),
                );
            }
            return;
        };
        let charges = self.summon_charges(spell, i, &item);
        if into_bag {
            let note = |s: &mut Self, text: &str| {
                if let Some(c) = s.entity.clients.get_mut(&caster) {
                    c.message(chat_color::RED, text);
                }
            };
            let slot = match summoned.as_ref() {
                Some(bag) if bag.is_class_bag() => bag.first_open_slot(),
                _ => {
                    note(self, "SE_SummonItemIntoBag but no bag has been summoned!");
                    return;
                }
            };
            if slot == 0xFF {
                note(self, "SE_SummonItemIntoBag but no room in summoned bag!");
                return;
            }
            if !self.lore_free(target, &item) {
                return;
            }
            let sub = ItemInstance::create_base(item, charges, &mut self.items.serials);
            if let Some(bag) = summoned.as_mut() {
                bag.put(slot, sub);
            }
            return;
        }
        if !self.lore_free(target, &item) {
            return;
        }
        let inst = ItemInstance::create_base(item, charges, &mut self.items.serials);
        // a second summoned item pushes the first one to the cursor
        if let Some(previous) = summoned.replace(inst) {
            self.push_item_on_cursor(target, previous, true).await;
        }
    }

    /// The end of `SpellEffect`: the summoned item lands on the cursor.
    pub(crate) async fn finish_summoned_item(
        &mut self,
        target: u16,
        summoned: Option<ItemInstance>,
    ) {
        if let Some(inst) = summoned
            && self.entity.clients.contains_key(&target)
        {
            self.push_item_on_cursor(target, inst, true).await;
        }
    }
}
