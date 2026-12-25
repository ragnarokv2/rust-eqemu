//! Augments and crystals: client_packet.cpp `Handle_OP_AugmentInfo`, `Handle_OP_AugmentItem` (the RoF2
//! client: insert, swap, safe removal with a distiller, destroy), `Handle_OP_CrystalCreate`,
//! `Handle_OP_CrystalReclaim`, client.cpp `Add/RemoveEbonCrystals`, `Add/RemoveRadiantCrystals`,
//! `SendCrystalCounts` - upstream 1d9cb5c.
//!
//! The item is changed on a copy and the copy takes the place of the original only when every check has
//! passed, so a refused action leaves the inventory as it was. A stackable augment goes in as one piece (the
//! C++ copies its whole stack into the socket). The augment quest events are raised below; an ornamentation augment
//! sets the item's ornament icon, hero's forge model and weapon model, and a worn item sends its wear change. Not
//! ported: the older tradeskill object augmentation of the pre-RoF clients.

use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::{chat_color, packet_type};
use crate::inventory_profile::{invbag, invslot};

/// `AugmentActions`
const AUG_INSERT: i32 = 0;
const AUG_REMOVE: i32 = 1;
const AUG_SWAP: i32 = 2;
const AUG_DESTROY: i32 = 3;
/// `EQ::item::ItemTypeAugmentationDistiller` and `ItemTypePerfectedAugmentationDistiller`
const ITEM_TYPE_DISTILLER: u8 = 56;
const ITEM_TYPE_PERFECTED_DISTILLER: u8 = 64;
/// `CrystalReclaimTypes`
const CRYSTAL_RADIANT: u32 = 4;
const CRYSTAL_EBON: u32 = 5;
/// `YOU_RECEIVE`
const YOU_RECEIVE: u32 = 5941;

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn i32_at(d: &[u8], at: usize) -> i32 {
    u32_at(d, at) as i32
}

impl Server {
    /// `Handle_OP_AugmentInfo`: AugmentInfo_Struct {itemid, window, augment_info[64]}: the answer carries the
    /// item's name
    pub(crate) fn handle_augment_info(&mut self, id: u16, d: &[u8]) {
        if d.len() != 72 {
            return;
        }
        let Some(item) = self.get_item(u32_at(d, 0)) else {
            return;
        };
        let mut reply = d.to_vec();
        reply[0..4].copy_from_slice(&0u32.to_le_bytes());
        reply[8..72].fill(0);
        let name = crate::pod::cstr(&item.Name);
        let n = name.len().min(63);
        reply[8..8 + n].copy_from_slice(&name[..n]);
        if let Some(c) = self.cl(id) {
            c.queue(OP_AugmentInfo, reply);
        }
    }

    /// A visible item augmented while equipped: the wear change, in case its ornamentation changed
    fn aug_wear_change(&mut self, id: u16, item_slot: i16) {
        let material =
            crate::inventory_profile::InventoryProfile::calc_material_from_slot(item_slot);
        // client_packet.cpp:3348: `material != EQ::textures::materialInvalid` compares a uint8 (255 for a slot that
        // shows nothing) with an int8 (-1): always true, so a general slot sends a wear change of slot 255 too (the
        // look of slot 255 is nothing; the cache of seen looks sends it once)
        self.send_wear_change(id, usize::from(material));
    }

    fn aug_error(&mut self, id: u16, msg: &str) {
        if let Some(c) = self.cl(id) {
            c.message(chat_color::RED, msg);
        }
    }

    /// `Handle_OP_AugmentItem`: AugmentItem_Struct {container_index, container_slot, augment_index,
    /// augment_slot, dest_inst_id, augment_action} (24 bytes)
    pub(crate) async fn handle_augment_item(&mut self, id: u16, d: &[u8]) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        // every slot one action takes from and fills: one transaction
        self.hold_pay(cid);
        self.augment_item(id, d).await;
        self.commit_pay(cid).await;
    }

    async fn augment_item(&mut self, id: u16, d: &[u8]) {
        if d.len() != 24 {
            crate::log!(
                Error,
                "Invalid size for AugmentItem_Struct: Expected: [24], Got: [{}]",
                d.len()
            );
            return;
        }
        let (item_slot, solvent_slot) = (i32_at(d, 4), i32_at(d, 12));
        let (aug_index, action) = (u32_at(d, 8), i32_at(d, 20));
        let in_range = |s: i32| {
            (i32::from(invslot::EQUIPMENT_BEGIN)..=i32::from(invslot::GENERAL_END)).contains(&s)
                || (i32::from(invbag::GENERAL_BAGS_BEGIN)..=i32::from(invbag::GENERAL_BAGS_END))
                    .contains(&s)
        };
        if !in_range(item_slot) {
            self.aug_error(
                id,
                "The server does not allow augmentation actions from this slot.",
            );
            // client_packet.cpp:3170-3174: the cursor item and the item of that slot are sent again
            let cursor = self
                .cl(id)
                .and_then(|c| c.items.inv.get(invslot::slotCursor).cloned());
            if let Some(i) = cursor {
                self.send_item_packet(id, invslot::slotCursor, &i, packet_type::CHAR_INVENTORY);
            }
            if let Ok(slot) = i16::try_from(item_slot) {
                let item = self.cl(id).and_then(|c| c.items.inv.get(slot).cloned());
                if let Some(i) = item {
                    self.send_item_packet(id, slot, &i, packet_type::CHAR_INVENTORY);
                }
            }
            return;
        }
        let item_slot = item_slot as i16;
        // the C++ keeps the slot in a uint16, so -1 is not the invalid index there: it finds no item
        let solvent_slot = Some(solvent_slot as u16 as i16);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let inv = &c.items.inv;
        let Some(tobe_auged) = inv.get(item_slot) else {
            self.aug_error(id, "Error: Invalid item passed for augmenting.");
            return;
        };
        let solvent = solvent_slot.and_then(|s| inv.get(s));
        if aug_index > 5 {
            self.aug_error(id, "Error: Invalid Aug Index.");
            return;
        }
        let aug_index = aug_index as u8;
        let solvent_type = solvent.map(|s| s.item.ItemType);
        let solvent_id = solvent.map(|s| s.item.ID);
        let solvent_stackable = solvent.is_some_and(|s| s.is_stackable());
        let old_aug_info = tobe_auged
            .augment(aug_index)
            .map(|a| (a.item.AugDistiller, a.item.ID));
        // a safe removal needs the right distiller
        if action == AUG_REMOVE || action == AUG_SWAP {
            match (solvent_type, old_aug_info) {
                (None, None) => {
                    self.aug_error(
                        id,
                        "Error: Missing an augmentation distiller for safely removing this augment.",
                    );
                    return;
                }
                (None, Some((distiller, _))) if distiller != 0 => {
                    self.aug_error(
                        id,
                        "Error: Missing an augmentation distiller for safely removing this augment.",
                    );
                    return;
                }
                (None, Some(_)) => {}
                (Some(ITEM_TYPE_DISTILLER), None) => {
                    self.aug_error(
                        id,
                        &format!(
                            "Error: No augment found in slot {aug_index} for safely removing."
                        ),
                    );
                    return;
                }
                (Some(ITEM_TYPE_DISTILLER), Some((distiller, _))) => {
                    if solvent_id != Some(distiller) {
                        self.aug_error(
                            id,
                            "Error: Wrong augmentation distiller for safely removing this augment.",
                        );
                        return;
                    }
                }
                (Some(ITEM_TYPE_PERFECTED_DISTILLER), _) => {}
                (Some(_), _) => {
                    self.aug_error(
                        id,
                        "Error: Invalid augmentation distiller for safely removing this augment.",
                    );
                    return;
                }
            }
        }
        let allow_invisible = self.rules.b("Items:AugmentItemAllowInvisibleAugments");
        let allow_multiple = self.rules.b("Inventory:AllowMultipleOfSameAugment");
        let mut result = tobe_auged.clone();
        let orig = tobe_auged.clone();
        match action {
            AUG_INSERT | AUG_SWAP => {
                let Some(new_aug) = inv.get(invslot::slotCursor) else {
                    self.aug_error(id, "Error: No augment found on cursor for inserting.");
                    return;
                };
                if !allow_multiple && tobe_auged.contains_augment_by_id(new_aug.item.ID) {
                    self.aug_error(
                        id,
                        "Error: Cannot put multiple of the same augment in an item.",
                    );
                    return;
                }
                if !(tobe_auged.is_augment_slot_available(
                    new_aug.item.AugType as i32,
                    aug_index,
                    allow_invisible,
                ) && tobe_auged.available_wear_slot(new_aug.item.Slots))
                {
                    self.aug_error(id, "Error: No available slot for augment in that item.");
                    return;
                }
                let mut aug = new_aug.clone();
                if aug.item.Attuneable != 0 {
                    aug.attuned = true;
                }
                // one piece of a stack goes into the socket, the rest stays on the cursor
                if aug.is_stackable() {
                    aug.charges = 1;
                }
                let new_aug_stackable = new_aug.is_stackable();
                let old_aug = result.remove_augment(aug_index);
                if let Some(o) = &old_aug {
                    self.quest_augment_remove(
                        id,
                        &result,
                        o,
                        u32::from(aug_index),
                        item_slot.into(),
                        false,
                        true,
                    );
                }
                result.put_augment(aug_index, aug);
                result.update_ornamentation_info();
                let Some(socketed) = result.augment(aug_index).cloned() else {
                    self.aug_error(
                        id,
                        &format!(
                            "Error: Could not properly insert augmentation into augment slot {aug_index}. Aborting."
                        ),
                    );
                    return;
                };
                self.quest_augment_insert(
                    id,
                    &result,
                    &socketed,
                    u32::from(aug_index),
                    item_slot.into(),
                );
                // out with the old item, the augment and the solvent, then in with the new
                self.delete_item_in_inventory(id, item_slot, 0, true, true)
                    .await;
                self.delete_item_in_inventory(
                    id,
                    invslot::slotCursor,
                    i16::from(new_aug_stackable),
                    true,
                    true,
                )
                .await;
                if let Some(s) = solvent_slot.filter(|_| solvent_type.is_some()) {
                    self.delete_item_in_inventory(id, s, i16::from(solvent_stackable), true, true)
                        .await;
                }
                if let Some(old) = old_aug
                    && !self
                        .put_item_in_inventory(id, invslot::slotCursor, old, true)
                        .await
                    && let Some(c) = self.cl(id)
                {
                    c.message(
                        chat_color::YELLOW,
                        "Error: Failed to retrieve old augment after augmentation swap!",
                    );
                }
                if self
                    .put_item_in_inventory(id, item_slot, result, true)
                    .await
                {
                    self.recalc_client_bonuses(id);
                    self.aug_wear_change(id, item_slot);
                } else {
                    self.aug_error(
                        id,
                        "Error: No available slot for end result. Please free up the augment slot.",
                    );
                }
            }
            AUG_REMOVE => {
                let Some(old) = result.remove_augment(aug_index) else {
                    self.aug_error(
                        id,
                        &format!(
                            "Error: Could not find augmentation to remove at index {aug_index}. Aborting."
                        ),
                    );
                    return;
                };
                result.update_ornamentation_info();
                // the events run before the C++ takes the augment out: the item still holds it
                self.quest_augment_remove(
                    id,
                    &orig,
                    &old,
                    u32::from(aug_index),
                    item_slot.into(),
                    false,
                    true,
                );
                if let Some(s) = solvent_slot.filter(|_| solvent_type.is_some()) {
                    self.delete_item_in_inventory(id, s, i16::from(solvent_stackable), true, true)
                        .await;
                }
                self.delete_item_in_inventory(id, item_slot, 0, true, true)
                    .await;
                if !self
                    .put_item_in_inventory(id, item_slot, result, true)
                    .await
                    && let Some(c) = self.cl(id)
                {
                    c.message(
                        chat_color::YELLOW,
                        "Error: Failed to return item after de-augmentation!",
                    );
                }
                self.recalc_client_bonuses(id);
                self.aug_wear_change(id, item_slot);
                // the augment goes on the cursor
                if !self
                    .put_item_in_inventory(id, invslot::slotCursor, old, true)
                    .await
                    && let Some(c) = self.cl(id)
                {
                    c.message(
                        chat_color::YELLOW,
                        "Error: Failed to return augment after removal from item!",
                    );
                }
            }
            AUG_DESTROY => {
                // no solvent is needed to destroy an augment in the RoF2 client
                if result.augment(aug_index).is_none() {
                    self.aug_error(
                        id,
                        &format!(
                            "Error: Could not find augmentation to remove at index {aug_index}. Aborting."
                        ),
                    );
                    return;
                }
                if let Some(old) = result.remove_augment(aug_index) {
                    result.update_ornamentation_info();
                    self.quest_augment_remove(
                        id,
                        &orig,
                        &old,
                        u32::from(aug_index),
                        item_slot.into(),
                        true,
                        true,
                    );
                }
                self.delete_item_in_inventory(id, item_slot, 0, true, true)
                    .await;
                if !self
                    .put_item_in_inventory(id, item_slot, result, true)
                    .await
                    && let Some(c) = self.cl(id)
                {
                    c.message(
                        chat_color::YELLOW,
                        "Error: Failed to return item after destroying augment!",
                    );
                }
                self.recalc_client_bonuses(id);
                self.aug_wear_change(id, item_slot);
            }
            other => crate::log!(
                Inventory,
                "Unrecognized augmentation action - cslot: [{item_slot}] aslot: [{solvent_slot:?}] aidx: [{aug_index}] act: [{other}]"
            ),
        }
    }

    fn recalc_client_bonuses(&mut self, id: u16) {
        let (data, rules) = (&self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.calc_bonuses(data, rules);
        }
    }

    /// `SendCrystalCounts`: CrystalCountUpdate_Struct {radiant, ebon, career radiant, career ebon}
    pub(crate) fn send_crystal_counts(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![];
        for v in [
            c.pp.currentRadCrystals,
            c.pp.currentEbonCrystals,
            c.pp.careerRadCrystals,
            c.pp.careerEbonCrystals,
        ] {
            p.extend(v.to_le_bytes());
        }
        c.queue(OP_CrystalCountUpdate, p);
    }

    pub(crate) async fn save_client_currency(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let (cid, loaded, items) = (c.character_id, c.currency_loaded, c.items.loaded);
        let pp = c.saved_pp();
        // inside `hold_pay` the coin row goes out with the items it pays for
        if items && self.items.holds_for(cid) {
            self.hold_coin(id);
        } else if loaded {
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }

    /// `Client::AddEbonCrystals` / `Client::AddRadiantCrystals`: the counts, saved, sent, and "You receive ..."
    pub(crate) async fn add_crystals(&mut self, id: u16, ebon: u32, radiant: u32, reclaim: bool) {
        let (ebon_item, rad_item) = (
            self.rules.i("Zone:EbonCrystalItemID") as u32,
            self.rules.i("Zone:RadiantCrystalItemID") as u32,
        );
        for (amount, item, is_ebon) in [(ebon, ebon_item, true), (radiant, rad_item, false)] {
            self.add_crystal_kind(id, amount, item, is_ebon, reclaim)
                .await;
        }
    }

    /// `Client::AddEbonCrystals` or `AddRadiantCrystals` (the item is the crystal's)
    pub(crate) async fn add_crystal_kind(
        &mut self,
        id: u16,
        amount: u32,
        item: u32,
        is_ebon: bool,
        reclaim: bool,
    ) {
        {
            let Some(c) = self.cl(id) else { return };
            if is_ebon {
                c.pp.currentEbonCrystals = c.pp.currentEbonCrystals.saturating_add(amount);
                c.pp.careerEbonCrystals = c.pp.careerEbonCrystals.saturating_add(amount);
            } else {
                c.pp.currentRadCrystals = c.pp.currentRadCrystals.saturating_add(amount);
                c.pp.careerRadCrystals = c.pp.careerRadCrystals.saturating_add(amount);
            }
            self.save_client_currency(id).await;
            self.send_crystal_counts(id);
            let name = self
                .get_item(item)
                .map(|i| String::from_utf8_lossy(&crate::pod::cstr(&i.Name)).to_string())
                .unwrap_or_default();
            if let Some(c) = self.cl(id) {
                c.message_string_args(
                    chat_color::YELLOW,
                    YOU_RECEIVE,
                    &[format!("{amount} {name}").as_bytes()],
                );
            }
            // EVENT_CRYSTAL_GAIN: "ebon radiant is_reclaim"
            let data = if is_ebon {
                format!("{amount} 0 {}", u8::from(reclaim))
            } else {
                format!("0 {amount} {}", u8::from(reclaim))
            };
            self.quest_event_player(crate::quest::Event::CrystalGain, id, &data);
        }
    }

    /// `Client::RemoveEbonCrystals` / `RemoveRadiantCrystals`
    pub(crate) async fn remove_crystals(
        &mut self,
        id: u16,
        amount: u32,
        ebon: bool,
        reclaim: bool,
    ) {
        let Some(c) = self.cl(id) else { return };
        if ebon {
            c.pp.currentEbonCrystals = c.pp.currentEbonCrystals.saturating_sub(amount);
        } else {
            c.pp.currentRadCrystals = c.pp.currentRadCrystals.saturating_sub(amount);
        }
        self.save_client_currency(id).await;
        self.send_crystal_counts(id);
        // EVENT_CRYSTAL_LOSS: "ebon radiant is_reclaim"
        let data = if ebon {
            format!("{amount} 0 {}", u8::from(reclaim))
        } else {
            format!("0 {amount} {}", u8::from(reclaim))
        };
        self.quest_event_player(crate::quest::Event::CrystalLoss, id, &data);
    }

    /// `Handle_OP_CrystalCreate`: CrystalReclaim_Struct {type, amount}: crystals from the count become the
    /// item (never more than the count, never more than one stack)
    pub(crate) async fn handle_crystal_create(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let (kind, quantity) = (u32_at(d, 0), u32_at(d, 4));
        let (radiant, ebon) = (kind == CRYSTAL_RADIANT, kind == CRYSTAL_EBON);
        if (!radiant && !ebon) || quantity < 1 {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let current = if radiant {
            c.pp.currentRadCrystals
        } else {
            c.pp.currentEbonCrystals
        };
        if current == 0 {
            return;
        }
        let mut amount = quantity.min(current);
        let item_id = if radiant {
            self.rules.i("Zone:RadiantCrystalItemID")
        } else {
            self.rules.i("Zone:EbonCrystalItemID")
        } as u32;
        self.load_items(vec![item_id]).await;
        // ItemStackSizeConstraint: 1 to 1000
        let max = self
            .get_item(item_id)
            .filter(|i| i.Stackable != 0)
            .map_or(1, |i| i.StackSize as u32)
            .clamp(1, 1000);
        amount = amount.min(max);
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        // the item and the crystals it costs: one transaction
        self.hold_pay(cid);
        if !self
            .summon_item(
                id,
                item_id,
                amount as i16,
                [0; 6],
                false,
                invslot::slotCursor as u16,
                (0, 0, 0),
            )
            .await
        {
            return self.commit_pay(cid).await;
        }
        self.remove_crystals(id, amount, ebon, true).await;
        self.commit_pay(cid).await;
    }

    /// `Handle_OP_CrystalReclaim`: every crystal item on the character goes back to the counts
    pub(crate) async fn handle_crystal_reclaim(&mut self, id: u16) {
        let (ebon_item, rad_item) = (
            self.rules.i("Zone:EbonCrystalItemID") as u32,
            self.rules.i("Zone:RadiantCrystalItemID") as u32,
        );
        let wh = crate::inventory_profile::INV_WHERE_WORN
            | crate::inventory_profile::INV_WHERE_PERSONAL
            | crate::inventory_profile::INV_WHERE_CURSOR;
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        // the items and the counts they turn into: one transaction
        self.hold_pay(cid);
        let ebon = self.nuke_item(id, ebon_item, wh).await;
        let radiant = self.nuke_item(id, rad_item, wh).await;
        if ebon + radiant > 0 {
            self.add_crystals(id, ebon, radiant, true).await;
        }
        self.commit_pay(cid).await;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;

    pub(crate) const SWORD: u32 = 7001;
    pub(crate) const AUG: u32 = 7002;
    const DIST: u32 = 7003;
    const WRONG_DIST: u32 = 7004;
    const PERFECT: u32 = 7005;
    const EBON: u32 = 7100;
    const RAD: u32 = 7101;

    fn data(id: u32) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d
    }

    fn sword() -> ItemData {
        let mut d = data(SWORD);
        d.Slots = 1 << 13;
        d.AugSlotType[0] = 1;
        d.AugSlotVisible[0] = 1;
        d
    }

    fn aug() -> ItemData {
        let mut d = data(AUG);
        d.AugType = 1;
        d.Slots = 1 << 13;
        d.AugDistiller = DIST;
        d
    }

    pub(crate) fn world() -> (Server, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Zone:EbonCrystalItemID", "7100");
        s.rules.set("Zone:RadiantCrystalItemID", "7101");
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.client_state = ClientState::Connected;
        c.items.loaded = true;
        let id = s.entity.add_client(c);
        let mut src = DbItems::default();
        src.insert(sword());
        src.insert(aug());
        for (item, ty) in [(DIST, 56u8), (WRONG_DIST, 56), (PERFECT, 64)] {
            let mut d = data(item);
            d.ItemType = ty;
            src.insert(d);
        }
        for item in [EBON, RAD] {
            let mut d = data(item);
            d.Stackable = 1;
            d.StackSize = 100;
            src.insert(d);
        }
        s.items.source = Box::new(src);
        (s, id)
    }

    pub(crate) fn put(s: &mut Server, id: u16, slot: i16, item: u32, charges: i16) {
        let inst =
            ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    /// how many of an item the character holds, in slots and inside the items held
    fn total(s: &mut Server, id: u16, item: u32) -> i64 {
        let c = s.cl(id).unwrap();
        let mut n = 0i64;
        for slot in (invslot::EQUIPMENT_BEGIN..=invslot::slotCursor)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::CURSOR_BAG_END)
        {
            if let Some(i) = c.items.inv.get(slot) {
                if i.item.ID == item {
                    n += if i.is_stackable() {
                        i64::from(i.charges)
                    } else {
                        1
                    };
                }
                n += i.augment_ids().iter().filter(|a| **a == item).count() as i64;
            }
        }
        n + c
            .items
            .inv
            .cursor
            .iter()
            .skip(1)
            .filter(|i| i.item.ID == item)
            .count() as i64
    }

    pub(crate) fn act(item_slot: u32, aug_index: u32, solvent: i32, action: u32) -> Vec<u8> {
        let mut b = vec![];
        for v in [0u32, item_slot, aug_index, solvent as u32, 0, action] {
            b.extend(v.to_le_bytes());
        }
        b
    }

    fn in_sword(s: &mut Server, id: u16, slot: i16) -> Option<u32> {
        s.cl(id)
            .unwrap()
            .items
            .inv
            .get(slot)
            .and_then(|i| i.augment(0).map(|a| a.item.ID))
    }

    /// An insert moves the augment from the cursor into the item: one augment exists before and after.
    #[tokio::test]
    async fn inserting_an_augment_moves_it_and_duplicates_nothing() {
        let (mut s, id) = world();
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        assert_eq!(in_sword(&mut s, id, 23), Some(AUG));
        assert_eq!(total(&mut s, id, AUG), 1);
        // a second augment for the taken socket: nothing changes
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        assert_eq!(
            total(&mut s, id, AUG),
            2,
            "one in the item, one still on the cursor"
        );
        // a bad slot, a bad index, a wrong size
        s.handle_augment_item(id, &act(500, 0, -1, 0)).await;
        s.handle_augment_item(id, &act(23, 9, -1, 0)).await;
        s.handle_augment_item(id, &[0u8; 8]).await;
        assert_eq!(total(&mut s, id, AUG), 2);
        assert_eq!(total(&mut s, id, SWORD), 1);
    }

    /// client_packet.cpp:3164-3176: a slot the server does not allow (the bank) is told so and the cursor item is
    /// sent again (as `ItemPacketCharInventory`, 0x69); and client_packet.cpp:3348 compares a uint8 with an int8, so
    /// an insert in a general slot sends the wear change of slot 255 (once: the look cache) as well.
    #[tokio::test]
    async fn an_augment_refuses_the_bank_with_the_cursor_again_and_wears_slot_255() {
        use eq_rof2::ops::{OP_ItemPacket, OP_WearChange};
        let (mut s, id) = world();
        s.cl(id).unwrap().race = 1;
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.cl(id).unwrap().outbox.clear();
        s.handle_augment_item(id, &act(2000, 0, -1, 0)).await;
        let items: Vec<Vec<u8>> = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_ItemPacket)
            .map(|(_, b)| b.clone())
            .collect();
        assert_eq!(
            items.len(),
            1,
            "the cursor item, and nothing of the empty bank slot"
        );
        assert_eq!(items[0][..4], 0x69i32.to_le_bytes());
        assert_eq!(total(&mut s, id, AUG), 1, "still on the cursor");
        s.cl(id).unwrap().outbox.clear();
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        let wear = |s: &mut Server| -> Vec<u8> {
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_WearChange)
                .map(|(_, b)| *b.last().unwrap())
                .collect()
        };
        assert_eq!(wear(&mut s), [255]);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 3)).await;
        assert_eq!(wear(&mut s), [255], "the same look is not sent twice");
    }

    /// A stack of augments puts in one piece and leaves the rest.
    #[tokio::test]
    async fn a_stack_of_augments_inserts_one() {
        let (mut s, id) = world();
        let mut src = DbItems::default();
        src.insert(sword());
        let mut a = aug();
        a.Stackable = 1;
        a.StackSize = 20;
        src.insert(a);
        s.items.source = Box::new(src);
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 5);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        assert_eq!(total(&mut s, id, AUG), 5, "one in the socket, four left");
    }

    /// Safe removal needs the augment's own distiller, or a perfected one; the wrong one or none refuses
    /// and keeps everything; the right one is used up and the augment lands on the cursor.
    #[tokio::test]
    async fn removal_needs_the_right_distiller_and_keeps_every_item() {
        let (mut s, id) = world();
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        put(&mut s, id, 24, WRONG_DIST, 1);
        put(&mut s, id, 25, DIST, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 1)).await;
        s.handle_augment_item(id, &act(23, 0, 24, 1)).await;
        assert_eq!(in_sword(&mut s, id, 23), Some(AUG));
        assert_eq!(total(&mut s, id, WRONG_DIST), 1);
        // an empty socket
        s.handle_augment_item(id, &act(23, 1, 25, 1)).await;
        assert_eq!(total(&mut s, id, DIST), 1);
        // the right one
        s.handle_augment_item(id, &act(23, 0, 25, 1)).await;
        assert_eq!(in_sword(&mut s, id, 23), None);
        assert_eq!(total(&mut s, id, DIST), 0, "used up");
        assert_eq!(total(&mut s, id, AUG), 1, "on the cursor, once");
        assert_eq!(total(&mut s, id, SWORD), 1);
        // a perfected distiller takes any augment out
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        put(&mut s, id, 26, PERFECT, 1);
        s.handle_augment_item(id, &act(23, 0, 26, 1)).await;
        assert_eq!(in_sword(&mut s, id, 23), None);
        assert_eq!(total(&mut s, id, AUG), 1);
    }

    /// Destroy removes the augment for good and nothing else.
    #[tokio::test]
    async fn destroying_an_augment_keeps_the_item() {
        let (mut s, id) = world();
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        s.handle_augment_item(id, &act(23, 0, -1, 3)).await;
        assert_eq!(total(&mut s, id, AUG), 0);
        assert_eq!(total(&mut s, id, SWORD), 1);
        s.handle_augment_item(id, &act(23, 0, -1, 3)).await;
        assert_eq!(total(&mut s, id, SWORD), 1);
    }

    /// An augment info answer carries the name; an unknown item or a wrong size answers nothing.
    #[test]
    fn augment_info_names_the_item() {
        let (mut s, id) = world();
        let mut d = vec![0u8; 72];
        d[0..4].copy_from_slice(&AUG.to_le_bytes());
        s.handle_augment_info(id, &d);
        d[0..4].copy_from_slice(&1u32.to_le_bytes());
        s.handle_augment_info(id, &d);
        s.handle_augment_info(id, &d[..9]);
        assert_eq!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_AugmentInfo)
                .count(),
            1
        );
    }

    pub(crate) fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// Crystals made never exceed the count or one stack; the count falls by what was made; reclaim puts
    /// every crystal back so count plus items stays the same.
    #[tokio::test]
    async fn crystals_are_made_and_reclaimed_without_gain_or_loss() {
        let (mut s, id) = world();
        s.cl(id).unwrap().pp.currentEbonCrystals = 250;
        s.handle_crystal_create(id, &le(&[CRYSTAL_EBON, 1_000_000]))
            .await;
        let (count, held) = (
            { s.cl(id).unwrap().pp.currentEbonCrystals },
            total(&mut s, id, EBON),
        );
        assert_eq!(held, 100, "one stack at most");
        assert_eq!(i64::from(count) + held, 250);
        s.handle_crystal_create(id, &le(&[CRYSTAL_RADIANT, 5]))
            .await;
        s.handle_crystal_create(id, &le(&[9, 5])).await;
        s.handle_crystal_create(id, &le(&[CRYSTAL_EBON, 0])).await;
        s.handle_crystal_create(id, &le(&[CRYSTAL_EBON])).await;
        assert_eq!(total(&mut s, id, RAD), 0);
        assert_eq!(total(&mut s, id, EBON), 100);
        s.handle_crystal_reclaim(id).await;
        assert_eq!(total(&mut s, id, EBON), 0);
        assert_eq!({ s.cl(id).unwrap().pp.currentEbonCrystals }, 250);
    }

    /// The world-container sealer (`Object::HandleAugmentation`, what `#augmentitem` runs): the augmentable item and
    /// the augment in the container come out as one augmented item on the cursor, and the container is empty.
    #[tokio::test]
    async fn the_sealer_augments_the_item_and_clears_the_container() {
        let (mut s, id) = world();
        let mk = |s: &mut Server, item: u32| {
            ItemInstance::create_base(s.get_item(item).unwrap(), 1, &mut s.items.serials)
        };
        let mut bag_data = data(7050);
        bag_data.ItemClass = 1;
        let mut bag =
            ItemInstance::create_base(std::sync::Arc::new(bag_data), 1, &mut s.items.serials);
        let (sword, aug) = (mk(&mut s, SWORD), mk(&mut s, AUG));
        bag.contents.insert(0, aug);
        let mut o = crate::doors::Object::blank(eq_rof2::pod::zeroed(), 0);
        o.item = Some(bag);
        let oid = s.add_object(o, false);
        s.tradeskills.objects.insert(
            id,
            crate::tradeskills::WorldContainer {
                id: 5,
                c_type: 0,
                entity: oid,
            },
        );
        // one item in the sealer: the second slot is empty
        s.cmd_augmentitem(id).await;
        assert!(s.cl(id).unwrap().items.inv.cursor.is_empty());
        s.world_inst_mut(id).unwrap().contents.insert(1, sword);
        s.cmd_augmentitem(id).await;
        let cur = s.cl(id).unwrap().items.inv.cursor.front().cloned().unwrap();
        assert_eq!({ cur.item.ID }, SWORD);
        assert_eq!(cur.augment(0).map(|a| a.item.ID), Some(AUG));
        assert!(s.world_inst(id).unwrap().contents.is_empty());
    }

    /// The augment events of the RoF2 path: an insert raises EVENT_AUGMENT_ITEM (on the item),
    /// EVENT_AUGMENT_INSERT (on the augment) and the player's _CLIENT event; a safe removal and a destroy
    /// raise EVENT_UNAUGMENT_ITEM, EVENT_AUGMENT_REMOVE (`destroyed` set for the destroy) and the player's
    /// _CLIENT event, all before the augment leaves the item.
    #[tokio::test]
    async fn the_augment_events_reach_their_scripts() {
        let (mut s, id) = world();
        let dir = crate::quest_events_raised::scripts(
            &mut s,
            &[
                (
                    "global/items/7001.lua",
                    "function event_augment_item(e) e.owner:SetEntityVariable('aug_item', e.self:GetID() .. ':' .. e.aug:GetID() .. ':' .. e.slot_id) end\n\
                     function event_unaugment_item(e) e.owner:SetEntityVariable('unaug_item', e.self:GetID() .. ':' .. e.aug:GetID() .. ':' .. e.slot_id) end\n",
                ),
                (
                    "global/items/7002.lua",
                    "function event_augment_insert(e) e.owner:SetEntityVariable('insert', e.self:GetID() .. ':' .. e.item:GetID() .. ':' .. e.slot_id) end\n\
                     function event_augment_remove(e) e.owner:SetEntityVariable('remove', e.item:GetID() .. ':' .. e.slot_id .. ':' .. tostring(e.destroyed)) end\n",
                ),
                (
                    "global/player.lua",
                    "function event_augment_insert_client(e) e.self:SetEntityVariable('c_insert', e.item_id .. ':' .. e.item_slot .. ':' .. e.augment_id .. ':' .. e.augment_slot .. ':' .. e.item:GetID() .. ':' .. e.augment:GetID()) end\n\
                     function event_augment_remove_client(e) e.self:SetEntityVariable('c_remove', e.item_id .. ':' .. e.item_slot .. ':' .. e.augment_id .. ':' .. e.augment_slot .. ':' .. tostring(e.destroyed) .. ':' .. e.augment:GetID()) end\n",
                ),
            ],
        );
        let v = |s: &Server, k: &str| crate::quest_events_raised::var(s, id, k);
        put(&mut s, id, 23, SWORD, 1);
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        s.quest_flush().await;
        assert_eq!(v(&s, "aug_item").as_deref(), Some("7001:7002:0"));
        assert_eq!(v(&s, "insert").as_deref(), Some("7002:7001:0"));
        assert_eq!(
            v(&s, "c_insert").as_deref(),
            Some("7001:23:7002:0:7001:7002")
        );
        // a destroy: the augment is still in the item for the scripts
        s.handle_augment_item(id, &act(23, 0, -1, 3)).await;
        s.quest_flush().await;
        assert_eq!(v(&s, "unaug_item").as_deref(), Some("7001:7002:0"));
        assert_eq!(v(&s, "remove").as_deref(), Some("7001:0:true"));
        assert_eq!(
            v(&s, "c_remove").as_deref(),
            Some("7001:23:7002:0:true:7002")
        );
        // a safe removal with the augment's distiller
        put(&mut s, id, invslot::slotCursor, AUG, 1);
        s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
        put(&mut s, id, 25, DIST, 1);
        s.handle_augment_item(id, &act(23, 0, 25, 1)).await;
        s.quest_flush().await;
        assert_eq!(v(&s, "remove").as_deref(), Some("7001:0:false"));
        assert_eq!(
            v(&s, "c_remove").as_deref(),
            Some("7001:23:7002:0:false:7002")
        );
        assert_eq!(in_sword(&mut s, id, 23), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
