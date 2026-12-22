//! Bandoliers, the potion belt and poison: client_packet.cpp `Handle_OP_Bandolier`, `Handle_OP_PotionBelt`,
//! `Handle_OP_ApplyPoison`; inventory.cpp `CreateBandolier`, `RemoveBandolier`, `SetBandolier`,
//! `MoveItemToInventory` - upstream 1d9cb5c.
//!
//! shortcut: the poison proc is only remembered (`Client::poison_proc`), the proc code of this port
//! (`procs.rs`, on the spell effects branch) tries it when it lands.

use eq_db_repos::tables::{
    character_bandolier::CharacterBandolier, character_potionbelt::CharacterPotionbelt,
};
use eq_rof2::ops::*;

use crate::inventory::{Save, chat_color, packet_type};
use crate::inventory_profile::{
    INV_WHERE_PERSONAL, INV_WHERE_WORN, INVALID_INDEX, InventoryProfile, invbag, invslot,
};
use crate::item_instance::ItemInstance;
use crate::zonedb::{BANDOLIER_ITEM_COUNT, BANDOLIERS_SIZE};
use crate::{Server, log};

/// `bandolierCreate`, `bandolierRemove`, `bandolierSet`
const BANDOLIER_CREATE: u32 = 0;
const BANDOLIER_REMOVE: u32 = 1;
const BANDOLIER_SET: u32 = 2;
/// EQ::item::ItemTypePoison, Class::Rogue, SkillApplyPoison
const ITEM_TYPE_POISON: u8 = 42;
const CLASS_ROGUE: u8 = 9;
const SKILL_APPLY_POISON: usize = 6;
/// `POISON_TOO_HIGH` and `Chat::LightBlue`
const POISON_TOO_HIGH: u32 = 382;
const LIGHT_BLUE: u32 = 4;
/// `POISON_PROC`: the base spell id a poison proc carries
pub const POISON_PROC: u16 = 0xFFFE;

/// `BandolierSlotToWeaponSlot`: primary, secondary, range, ammo
fn weapon_slot(bandolier_slot: usize) -> i16 {
    match bandolier_slot {
        0 => invslot::slotPrimary,
        1 => invslot::slotSecondary,
        2 => invslot::slotRange,
        _ => invslot::slotAmmo,
    }
}

/// A poison put on the weapon: the proc spell and its chance in percent
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoisonProc {
    pub spell: u16,
    pub chance: i32,
}

impl Server {
    /// `Handle_OP_Bandolier`: BandolierCreate_Struct {Action, Number, Name[32], ..} (40 bytes), the three
    /// actions share the size.
    pub(crate) async fn handle_bandolier(&mut self, id: u16, d: &[u8]) {
        if d.len() != 40 {
            log!(
                Debug,
                "Size mismatch in OP_Bandolier expected [40] got [{}]",
                d.len()
            );
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let number = usize::from(d[4]);
        if number >= BANDOLIERS_SIZE {
            return;
        }
        match action {
            BANDOLIER_CREATE => {
                let name = &d[5..37];
                let n = name.iter().position(|&b| b == 0).unwrap_or(32);
                self.create_bandolier(id, number, &name[..n]).await;
            }
            BANDOLIER_REMOVE => self.remove_bandolier(id, number).await,
            BANDOLIER_SET => {
                // the throttle: one change per BandolierSwapDelay
                let delay = self.rules.i("Character:BandolierSwapDelay").max(0) as u32;
                let throttled = self.cl(id).is_some_and(|c| {
                    c.bandolier_throttle.enabled() && !c.bandolier_throttle.check()
                });
                if delay > 0 && throttled {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::WHITE,
                            &format!(
                                "You may only modify your bandolier once every {} seconds.",
                                delay / 1000
                            ),
                        );
                    }
                    self.send_zone_in_inventory(id).await;
                    return;
                }
                self.set_bandolier(id, number).await;
            }
            other => log!(Debug, "Unknown Bandolier action [{other}]"),
        }
    }

    async fn delete_bandolier_rows(&self, cid: u32, number: usize) {
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterBandolier>()
                    .delete_where(
                        &mut conn,
                        &format!("id = {cid} AND bandolier_id = {number}"),
                    )
                    .await,
                "DeleteCharacterBandolier",
            );
        }
    }

    /// `Client::CreateBandolier`: the set takes what is in the weapon slots now.
    async fn create_bandolier(&mut self, id: u16, number: usize, name: &[u8]) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        crate::pod::strcpy(&mut c.pp.bandoliers[number].Name, name);
        let mut rows = vec![];
        for slot in 0..BANDOLIER_ITEM_COUNT {
            let item = c
                .items
                .inv
                .get(weapon_slot(slot))
                .map(|i| (i.item.ID, i.item.Icon, i.item.Name));
            let it = &mut c.pp.bandoliers[number].Items[slot];
            match item {
                Some((item_id, icon, item_name)) => {
                    it.ID = item_id;
                    it.Icon = icon;
                    it.Name = item_name;
                    rows.push(CharacterBandolier {
                        id: cid,
                        bandolier_id: number as u8,
                        bandolier_slot: slot as u8,
                        item_id,
                        icon,
                        bandolier_name: String::from_utf8_lossy(name).to_string(),
                    });
                }
                None => {
                    it.ID = 0;
                    it.Icon = 0;
                    it.Name[0] = 0;
                }
            }
        }
        self.delete_bandolier_rows(cid, number).await;
        if !rows.is_empty()
            && let Ok(mut conn) = self.db.conn().await
        {
            crate::db::ok(
                self.db
                    .repo::<CharacterBandolier>()
                    .insert_many(&mut conn, &rows)
                    .await,
                "SaveCharacterBandolier",
            );
        }
    }

    /// `Client::RemoveBandolier`
    async fn remove_bandolier(&mut self, id: u16, number: usize) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        c.pp.bandoliers[number].Name = [0; 32];
        for it in c.pp.bandoliers[number].Items.iter_mut() {
            it.ID = 0;
            it.Icon = 0;
        }
        self.delete_bandolier_rows(cid, number).await;
    }

    /// `Client::MoveItemToInventory`: where the client puts a returned item: stacks first (main slots, then
    /// their bags), then the first free slot (bags are looked into when they come up), then the cursor.
    ///
    /// `update_client` is the C++'s `UpdateClient`: the item packet of every slot that took something
    /// (`ItemPacketTrade`), and of the cursor push; the bandolier passes false, closing a world container true.
    pub(crate) async fn move_item_to_inventory(
        &mut self,
        id: u16,
        mut item: ItemInstance,
        update_client: bool,
    ) -> bool {
        if !self.entity.clients.contains_key(&id) {
            return false;
        }
        let item_id = item.item.ID;
        if item.is_stackable() {
            let stack = i32::from(item.item.StackSize);
            for i in invslot::GENERAL_BEGIN..=invslot::slotCursor {
                let Some(c) = self.entity.clients.get(&id) else {
                    return false;
                };
                if !c.items.inv.slot_enabled(i) {
                    continue;
                }
                let bag_slots = c
                    .items
                    .inv
                    .get(i)
                    .map_or(0, |b| if b.is_class_bag() { b.item.BagSlots } else { 0 });
                let mut candidates = vec![i];
                if bag_slots > 0 {
                    let base = InventoryProfile::calc_slot_id2(i, invbag::SLOT_BEGIN as u8);
                    candidates.extend((0..i16::from(bag_slots)).map(|n| base + n));
                }
                for slot in candidates {
                    let Some(c) = self.entity.clients.get_mut(&id) else {
                        return false;
                    };
                    let Some(held) = c.items.inv.get_mut(slot) else {
                        continue;
                    };
                    if held.item.ID != item_id || i32::from(held.charges) >= stack {
                        continue;
                    }
                    let room = stack - i32::from(held.charges);
                    let moved = i32::from(item.charges).min(room);
                    held.charges += moved as i16;
                    item.charges -= moved as i16;
                    let held = held.clone();
                    if update_client {
                        self.send_item_packet(id, slot, &held, packet_type::TRADE);
                    }
                    self.inv_save(id, Save::Slot(slot)).await;
                    if item.charges <= 0 {
                        return true;
                    }
                }
            }
        }
        // the first free slot, looking into a bag that comes up on the way
        for i in invslot::GENERAL_BEGIN..=invslot::slotCursor {
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return false;
            };
            if !c.items.inv.slot_enabled(i) {
                continue;
            }
            match c.items.inv.get(i) {
                None => {
                    let sent = update_client.then(|| item.clone());
                    c.items.inv.put_item(i, item);
                    if let Some(sent) = sent {
                        self.send_item_packet(id, i, &sent, packet_type::TRADE);
                    }
                    self.inv_save(id, Save::Slot(i)).await;
                    return true;
                }
                Some(bag)
                    if bag.is_class_bag()
                        // Fixed vs C++: a slot of a bag saves no contents, a filled bag would come back empty
                        && !(item.is_class_bag() && !item.contents.is_empty())
                        && InventoryProfile::can_item_fit_in_container(&item.item, &bag.item) =>
                {
                    let base = InventoryProfile::calc_slot_id2(i, invbag::SLOT_BEGIN as u8);
                    let size = i16::from(bag.item.BagSlots);
                    for n in 0..size {
                        if c.items.inv.get(base + n).is_none() {
                            let sent = update_client.then(|| item.clone());
                            c.items.inv.put_item(base + n, item);
                            if let Some(sent) = sent {
                                self.send_item_packet(id, base + n, &sent, packet_type::TRADE);
                            }
                            self.inv_save(id, Save::Slot(base + n)).await;
                            return true;
                        }
                    }
                }
                Some(_) => {}
            }
        }
        // no space: the cursor
        self.push_item_on_cursor(id, item, update_client).await
    }

    /// `Client::SetBandolier`: the set's weapons come out of the inventory (one charge of ammo), what is in
    /// the weapon slots goes back, then the weapons go in.
    async fn set_bandolier(&mut self, id: u16, number: usize) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let wanted: Vec<u32> = c.pp.bandoliers[number].Items.iter().map(|i| i.ID).collect();
        let mut held: Vec<Option<ItemInstance>> = vec![None, None, None, None];
        for bs in 0..BANDOLIER_ITEM_COUNT {
            if wanted[bs] == 0 {
                continue;
            }
            let ws = weapon_slot(bs);
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            let mut slot = c
                .items
                .inv
                .has_item(wanted[bs], 1, INV_WHERE_WORN | INV_WHERE_PERSONAL);
            if slot == INVALID_INDEX
                && let Some(cur) = c.items.inv.get(invslot::slotCursor)
            {
                if cur.item.ID == wanted[bs] {
                    slot = invslot::slotCursor;
                } else if cur.item.ItemClass == 1 {
                    for s in invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END {
                        if c.items
                            .inv
                            .get(s)
                            .is_some_and(|i| i.item.ID == wanted[bs] && i.charges >= 1)
                        {
                            slot = s;
                            break;
                        }
                    }
                }
            }
            if slot != INVALID_INDEX {
                let Some(mut inst) = c.items.inv.pop_item(slot) else {
                    continue;
                };
                // ammo and range items give one charge, as the client does
                if (bs == 3 || bs == 2) && inst.is_stackable() && inst.charges > 1 {
                    let mut rest = inst.clone();
                    rest.charges -= 1;
                    c.items.inv.put_item(slot, rest);
                    inst.charges = 1;
                    self.inv_save(id, Save::Slot(slot)).await;
                } else {
                    self.inv_save(id, Save::Clear(slot)).await;
                }
                held[bs] = Some(inst);
            } else {
                // the character does not have it: what is in the weapon slot goes back
                let Some(old) = c.items.inv.pop_item(ws) else {
                    continue;
                };
                if self.move_item_to_inventory(id, old, false).await {
                    self.inv_save(id, Save::Clear(ws)).await;
                }
            }
        }
        for bs in 0..BANDOLIER_ITEM_COUNT {
            let ws = weapon_slot(bs);
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            if wanted[bs] != 0 {
                if let Some(item) = held[bs].take() {
                    let old = c.items.inv.pop_item(ws);
                    c.items.inv.put_item(ws, item);
                    self.inv_save(id, Save::Slot(ws)).await;
                    if let Some(old) = old {
                        self.move_item_to_inventory(id, old, false).await;
                    }
                }
            } else if let Some(old) = c.items.inv.pop_item(ws)
                && self.move_item_to_inventory(id, old, false).await
            {
                self.inv_save(id, Save::Clear(ws)).await;
            }
        }
        let delay = self.rules.i("Character:BandolierSwapDelay").max(0) as u32;
        if delay > 0
            && let Some(c) = self.cl(id)
        {
            c.bandolier_throttle.start(delay);
        }
        let (data, rules) = (&self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.calc_bonuses(data, rules);
        }
    }

    /// `Handle_OP_PotionBelt`: MovePotionToBelt_Struct {Action, SlotNumber, ItemID}: 0 puts a potion in the
    /// slot, anything else empties it. (The C++ leaves the saved row of an emptied slot; here it goes.)
    pub(crate) async fn handle_potion_belt(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            return;
        }
        let word = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
        let (action, slot, item_id) = (word(0), word(1) as usize, word(2));
        if slot > 3 {
            return;
        }
        let base = if action == 0 {
            match self.get_item(item_id) {
                Some(b) => Some((b.ID, b.Icon, b.Name)),
                None => return,
            }
        } else {
            None
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        let it = &mut c.pp.potionbelt.Items[slot];
        let row = match base {
            Some((item, icon, name)) => {
                it.ID = item;
                it.Icon = icon;
                it.Name = name;
                Some(CharacterPotionbelt {
                    id: cid,
                    potion_id: slot as u8,
                    item_id: item,
                    icon,
                })
            }
            None => {
                it.ID = 0;
                it.Icon = 0;
                it.Name[0] = 0;
                None
            }
        };
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let repo = self.db.repo::<CharacterPotionbelt>();
        crate::db::ok(
            repo.delete_where(&mut conn, &format!("id = {cid} AND potion_id = {slot}"))
                .await,
            "DeleteCharacterPotionBelt",
        );
        if let Some(row) = row {
            crate::db::ok(
                repo.insert_many(&mut conn, &[row]).await,
                "SaveCharacterPotionBelt",
            );
        }
    }

    /// `Handle_OP_ApplyPoison`: ApplyPoison_Struct {inventorySlot, success}. A rogue puts the poison of a
    /// slot on the weapon: too high a level refuses (the poison is still used up), else the skill rolls.
    pub(crate) async fn handle_apply_poison(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_ApplyPoison, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        let slot = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let mut success = 0u32;
        let poison = i16::try_from(slot)
            .ok()
            .and_then(|s| {
                self.entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.items.inv.get(s))
                    .map(|i| (s, i.item.clone()))
            })
            .filter(|(_, it)| it.ItemType == ITEM_TYPE_POISON);
        let is_rogue = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.has_class(CLASS_ROGUE));
        if let Some((slot16, item)) = poison.filter(|_| is_rogue) {
            // live always checks for a skill-up, even when the poison is too high
            self.check_increase_skill(id, SKILL_APPLY_POISON, None, 10);
            let level = self.entity.clients.get(&id).map_or(0, |c| c.level);
            if item.Proc.Level2 > level {
                if let Some(c) = self.cl(id) {
                    c.message_string(LIGHT_BLUE, POISON_TOO_HIGH);
                }
            } else {
                let roll = self
                    .zone
                    .as_mut()
                    .map_or(1.0, |z| z.spawns.random.real(0.0, 1.0));
                let skill = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| c.pp.skills[SKILL_APPLY_POISON]);
                // `.75 + poison_skill / 1000` is integer division in the C++: always .75
                let _ = skill;
                if roll < 0.75 {
                    success = 1;
                    let dex = self.entity.clients.get(&id).map_or(0, |c| c.pp.DEX as i32);
                    if let Some(c) = self.cl(id) {
                        c.poison_proc = Some(PoisonProc {
                            spell: item.Proc.Effect as u16,
                            chance: dex / 100 + 103,
                        });
                    }
                }
            }
            // live always deletes the item, success or failure
            self.delete_item_in_inventory(id, slot16, 1, true, true)
                .await;
        }
        // ApplyPoison_Struct {inventorySlot, success}
        let mut reply = vec![0u8; 8];
        reply[0..4].copy_from_slice(&slot.to_le_bytes());
        reply[4..8].copy_from_slice(&success.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_ApplyPoison, reply);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::Client;
    use crate::item_data::{DbItems, ItemData};

    fn item(id: u32, stack: bool) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Icon = id + 1000;
        d.Name[..3].copy_from_slice(&[b'I' as i8, b't' as i8, b'm' as i8]);
        if stack {
            d.Stackable = 1;
            d.StackSize = 20;
        }
        d
    }

    fn world(class: u8) -> (Server, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 5;
        c.class_ = class;
        c.level = 30;
        c.items.loaded = true;
        let id = s.entity.add_client(c);
        let mut src = DbItems::default();
        for i in [7001u32, 7002] {
            src.insert(item(i, false));
        }
        src.insert(item(7003, true));
        let mut poison = item(7010, false);
        poison.ItemType = ITEM_TYPE_POISON;
        poison.Proc.Effect = 555;
        src.insert(poison);
        let mut strong = item(7011, false);
        strong.ItemType = ITEM_TYPE_POISON;
        strong.Proc.Level2 = 60;
        src.insert(strong);
        s.items.source = Box::new(src);
        (s, id)
    }

    fn give(s: &mut Server, id: u16, slot: i16, item: u32, charges: i16) {
        let inst =
            ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    fn at(s: &mut Server, id: u16, slot: i16) -> Option<(u32, i16)> {
        s.cl(id)
            .unwrap()
            .items
            .inv
            .get(slot)
            .map(|i| (i.item.ID, i.charges))
    }

    fn create(number: u8, name: &str) -> Vec<u8> {
        let mut d = vec![0u8; 40];
        d[4] = number;
        d[5..5 + name.len()].copy_from_slice(name.as_bytes());
        d
    }

    fn action(a: u32, number: u8) -> Vec<u8> {
        let mut d = vec![0u8; 40];
        d[0..4].copy_from_slice(&a.to_le_bytes());
        d[4] = number;
        d
    }

    /// A set takes what is in the weapon slots and its name; removing clears it; a number past the sets is
    /// ignored.
    #[tokio::test]
    async fn a_bandolier_set_is_created_and_removed() {
        let (mut s, id) = world(1);
        give(&mut s, id, invslot::slotPrimary, 7001, 1);
        give(&mut s, id, invslot::slotAmmo, 7003, 7);
        s.handle_bandolier(id, &create(2, "Main")).await;
        let b = s.cl(id).unwrap().pp.bandoliers[2];
        assert_eq!((b.Items[0].ID, b.Items[0].Icon), (7001, 8001));
        assert_eq!((b.Items[1].ID, b.Items[3].ID), (0, 7003));
        assert_eq!(b.Name[0] as u8, b'M');
        s.handle_bandolier(id, &action(BANDOLIER_REMOVE, 2)).await;
        let b = s.cl(id).unwrap().pp.bandoliers[2];
        assert_eq!((b.Items[0].ID, b.Items[3].ID, b.Name[0]), (0, 0, 0));
        // a set number that is none, a short packet
        s.handle_bandolier(id, &create(200, "Bad")).await;
        s.handle_bandolier(id, &[0u8; 8]).await;
    }

    /// Activating a set swaps the weapons in (one ammo charge to the range slot) and the old ones go back to
    /// the first free slot; the swap delay holds the next change.
    #[tokio::test]
    async fn activating_a_set_swaps_the_weapons_and_the_throttle_holds_the_next() {
        let (mut s, id) = world(1);
        s.rules.set("Character:BandolierSwapDelay", "5000");
        give(&mut s, id, invslot::slotPrimary, 7001, 1);
        give(&mut s, id, 23, 7002, 1);
        give(&mut s, id, 24, 7003, 5);
        {
            let b = &mut s.cl(id).unwrap().pp.bandoliers[1];
            b.Items[0].ID = 7002;
            b.Items[2].ID = 7003;
        }
        s.handle_bandolier(id, &action(BANDOLIER_SET, 1)).await;
        assert_eq!(at(&mut s, id, invslot::slotPrimary), Some((7002, 1)));
        assert_eq!(
            at(&mut s, id, invslot::slotRange),
            Some((7003, 1)),
            "one charge"
        );
        assert_eq!(at(&mut s, id, 24), Some((7003, 4)), "the rest stays");
        assert_eq!(
            at(&mut s, id, 23),
            Some((7001, 1)),
            "the old weapon is back in the bags"
        );
        // a second change at once is held
        s.handle_bandolier(id, &action(BANDOLIER_SET, 1)).await;
        let told = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("once every"));
        assert!(told);
        // a set item the character does not have: what is in the slot goes back
        crate::timer::set_for_test(10_000 + 6_000);
        s.cl(id).unwrap().pp.bandoliers[1].Items[0].ID = 9999;
        s.handle_bandolier(id, &action(BANDOLIER_SET, 1)).await;
        assert_eq!(at(&mut s, id, invslot::slotPrimary), None);
    }

    /// The potion belt takes a known item in a slot 0-3, empties it on any other action, and ignores the
    /// rest.
    #[tokio::test]
    async fn the_potion_belt_takes_and_empties_slots() {
        let (mut s, id) = world(1);
        let pb = |a: u32, slot: u32, item: u32| {
            [a, slot, item]
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        s.handle_potion_belt(id, &pb(0, 1, 7001)).await;
        let it = s.cl(id).unwrap().pp.potionbelt.Items[1];
        assert_eq!((it.ID, it.Icon), (7001, 8001));
        // an unknown item, a slot past the belt
        s.handle_potion_belt(id, &pb(0, 2, 424242)).await;
        s.handle_potion_belt(id, &pb(0, 4, 7001)).await;
        s.handle_potion_belt(id, &pb(0, 99, 7001)).await;
        assert_eq!({ s.cl(id).unwrap().pp.potionbelt.Items[2].ID }, 0);
        s.handle_potion_belt(id, &pb(1, 1, 0)).await;
        assert_eq!({ s.cl(id).unwrap().pp.potionbelt.Items[1].ID }, 0);
    }

    fn poison(slot: u32) -> Vec<u8> {
        [slot, 0].iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn reply(s: &mut Server, id: u16) -> Option<(u32, u32)> {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .rev()
            .find(|(o, _)| *o == OP_ApplyPoison)
            .map(|(_, b)| {
                (
                    u32::from_le_bytes(b[0..4].try_into().unwrap()),
                    u32::from_le_bytes(b[4..8].try_into().unwrap()),
                )
            })
    }

    /// Only a rogue applies poison, a poison above the level is refused and still used up, and a good roll
    /// remembers the proc.
    #[tokio::test]
    async fn poison_is_for_rogues_and_always_used_up() {
        // a warrior: nothing happens, nothing is used
        let (mut s, id) = world(1);
        give(&mut s, id, 23, 7010, 1);
        s.handle_apply_poison(id, &poison(23)).await;
        assert_eq!(at(&mut s, id, 23), Some((7010, 1)));
        assert_eq!(reply(&mut s, id), Some((23, 0)));
        // a rogue and a poison that is too high
        let (mut s, id) = world(9);
        give(&mut s, id, 23, 7011, 1);
        s.handle_apply_poison(id, &poison(23)).await;
        assert_eq!(at(&mut s, id, 23), None, "used up");
        assert_eq!(reply(&mut s, id), Some((23, 0)));
        assert!(s.cl(id).unwrap().poison_proc.is_none());
        // a usable poison: every try uses one, sooner or later a proc is kept (three in four)
        let mut applied = false;
        for _ in 0..40 {
            give(&mut s, id, 23, 7010, 1);
            s.handle_apply_poison(id, &poison(23)).await;
            assert_eq!(at(&mut s, id, 23), None);
            if reply(&mut s, id) == Some((23, 1)) {
                applied = true;
                break;
            }
        }
        assert!(applied);
        assert_eq!(s.cl(id).unwrap().poison_proc.map(|p| p.spell), Some(555));
        // not a poison, a slot with nothing, a short packet
        give(&mut s, id, 24, 7001, 1);
        s.handle_apply_poison(id, &poison(24)).await;
        assert_eq!(at(&mut s, id, 24), Some((7001, 1)));
        s.handle_apply_poison(id, &poison(25)).await;
        s.handle_apply_poison(id, &[0u8; 4]).await;
        let _ = Arc::new(0);
    }
}
