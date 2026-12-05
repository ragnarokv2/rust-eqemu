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

    /// `CheckLoreConflict` + `Client::DuplicateLoreMessage`: false (and the message) when the client has the lore
    /// item already; false for a target that is not a client.
    pub(crate) fn lore_free(&mut self, target: u16, item: &crate::item_data::ItemData) -> bool {
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return false;
        };
        if check_lore_conflict(&c.items.inv, item) {
            c.message_string_args(chat_color::WHITE, PICK_LORE, &[item.name().as_bytes()]);
            return false;
        }
        true
    }

    /// Client::SummonBaggedItems(bag_item_id, items): the bag with the items in its open slots in
    /// order, onto the cursor; an item the client has the lore of (or a missing one) is left out.
    pub(crate) async fn summon_bagged_items(
        &mut self,
        id: u16,
        bag_id: u32,
        items: &[eq_quest_lua::BagItem],
    ) {
        if items.is_empty() {
            return;
        }
        let mut ids = vec![bag_id];
        for it in items {
            ids.push(it.item_id);
            ids.extend(it.augments.iter().copied().filter(|&a| a != 0));
        }
        self.load_items(ids).await;
        let Some(bag_item) = self.get_item(bag_id) else {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat_color::RED,
                    &format!("Unable to summon bag ({bag_id}) - item not found."),
                );
            }
            return;
        };
        if !self.lore_free(id, &bag_item) {
            return;
        }
        let mut bag = ItemInstance::create_base(bag_item, 1, &mut self.items.serials);
        if !bag.is_class_bag() {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat_color::RED,
                    &format!("Failed to summon bag item {bag_id}"),
                );
            }
            return;
        }
        for it in items {
            let slot = bag.first_open_slot();
            if slot == 0xFF {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(
                        chat_color::RED,
                        "Attempting to summon item in to bag, but there is no room in the summoned bag!",
                    );
                }
                break;
            }
            let Some(item) = self.get_item(it.item_id) else {
                continue;
            };
            if !self.lore_free(id, &item) {
                continue;
            }
            let attuneable = item.Attuneable != 0;
            let mut inst = ItemInstance::create_base(item, it.charges, &mut self.items.serials);
            for (k, &a) in it.augments.iter().enumerate() {
                if let Some(aug) = (a != 0).then(|| self.get_item(a)).flatten() {
                    let aug = ItemInstance::create_base(aug, 0, &mut self.items.serials);
                    inst.put_augment(k as u8, aug);
                }
            }
            inst.attuned = it.attuned && attuneable;
            bag.put(slot, inst);
        }
        self.push_item_on_cursor(id, bag.clone(), false).await;
        self.send_item_packet(
            id,
            crate::inventory_profile::invslot::slotCursor,
            &bag,
            crate::inventory::packet_type::LIMBO,
        );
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

#[cfg(test)]
mod bagged_tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_data::{DbItems, ItemData, item};
    use eq_quest_lua::BagItem;

    fn item_row(id: u32, f: impl FnOnce(&mut ItemData)) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.MaxCharges = 1;
        f(&mut d);
        d
    }

    fn bag_item(id: u32) -> BagItem {
        BagItem {
            item_id: id,
            charges: 1,
            augments: [0; 6],
            attuned: false,
        }
    }

    /// `Client:SummonBaggedItems`: the bag holds the items in its open slots in order; a lore item the
    /// client has, an unknown item and what does not fit are left out; the bag goes to the cursor.
    #[tokio::test]
    async fn summon_bagged_items_fills_the_bag_in_order() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut src = DbItems::default();
        src.insert(item_row(100, |d| {
            d.ItemClass = item::ITEM_CLASS_BAG;
            d.BagSlots = 2;
            d.BagSize = 4;
        }));
        src.insert(item_row(201, |_| {}));
        src.insert(item_row(202, |d| {
            d.LoreFlag = 1;
            d.LoreGroup = -1;
        }));
        src.insert(item_row(203, |_| {}));
        src.insert(item_row(204, |_| {}));
        s.items.source = Box::new(src);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        // the client has the lore item already
        let lore = s.get_item(202).unwrap();
        let inst = crate::item_instance::ItemInstance::create_base(lore, 1, &mut s.items.serials);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(23, inst);
        let items = [
            bag_item(201),
            bag_item(202),
            bag_item(9999),
            bag_item(203),
            bag_item(204),
        ];
        Server::summon_bagged_items(&mut s, id, 100, &items).await;
        let c = &s.entity.clients[&id];
        let bag = c.items.inv.cursor_item().expect("the bag is on the cursor");
        assert_eq!(bag.id(), 100);
        assert_eq!(bag.item_id_at(0), 201);
        assert_eq!(bag.item_id_at(1), 203);
        assert_eq!(
            bag.total_item_count(),
            3,
            "the bag and two items: 204 did not fit"
        );
    }
}
