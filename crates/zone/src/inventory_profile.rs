//! common/inventory_profile.cpp: `EQ::InventoryProfile`, the character's items by slot (worn,
//! general, bank, shared bank, trade, tribute and the cursor queue), with the slot arithmetic,
//! free-slot searches and swap rules, and the RoF2 inventory lookup of common/eq_limits.cpp
//! (`inventory::DynamicLookup` for MobVersion::RoF2).
//!
//! The C++ hands raw pointers around (`_PutItem` overwrites a map entry and leaves the old pointer
//! to the caller); here every slot owns its item, and the moves take items out and put them back.
//! Where the C++ would leave two slots pointing at one item (a bag swapped into one of its own
//! slots), the Rust refuses the move; see PORTING_STATUS.md.

use std::collections::{BTreeMap, VecDeque};

use crate::item_data::{ItemData, ItemDataExt, deity_bitmask, hooks, item};
use crate::item_instance::{ItemInstance, Serials};

pub const INVALID_INDEX: i16 = -1;

/// EQ::invslot (RoF2)
pub mod invslot {
    pub const SLOT_INVALID: i16 = -1;
    pub const SLOT_BEGIN: i16 = 0;
    pub const slotCharm: i16 = 0;
    pub const slotHead: i16 = 2;
    pub const slotArms: i16 = 7;
    pub const slotWrist1: i16 = 9;
    pub const slotRange: i16 = 11;
    pub const slotHands: i16 = 12;
    pub const slotPrimary: i16 = 13;
    pub const slotSecondary: i16 = 14;
    pub const slotChest: i16 = 17;
    pub const slotLegs: i16 = 18;
    pub const slotFeet: i16 = 19;
    pub const slotPowerSource: i16 = 21;
    pub const slotAmmo: i16 = 22;
    pub const slotGeneral8: i16 = 30;
    pub const slotGeneral10: i16 = 32;
    pub const slotCursor: i16 = 33;
    pub const EQUIPMENT_BEGIN: i16 = 0;
    pub const EQUIPMENT_END: i16 = 22;
    pub const GENERAL_BEGIN: i16 = 23;
    pub const GENERAL_END: i16 = 32;
    pub const GENERAL_COUNT: i16 = 10;
    pub const POSSESSIONS_BEGIN: i16 = 0;
    pub const POSSESSIONS_END: i16 = 33;
    pub const BANK_BEGIN: i16 = 2000;
    pub const BANK_END: i16 = 2023;
    pub const SHARED_BANK_BEGIN: i16 = 2500;
    pub const SHARED_BANK_END: i16 = 2501;
    pub const TRADE_BEGIN: i16 = 3000;
    pub const TRADE_END: i16 = 3007;
    pub const WORLD_BEGIN: i16 = 4000;
    pub const WORLD_END: i16 = 4009;
    pub const TRIBUTE_BEGIN: i16 = 400;
    pub const TRIBUTE_END: i16 = 404;
    pub const GUILD_TRIBUTE_BEGIN: i16 = 450;
    pub const GUILD_TRIBUTE_END: i16 = 451;
    pub const SLOT_TRADESKILL_EXPERIMENT_COMBINE: i16 = 1000;
    pub const SLOT_AUGMENT_GENERIC_RETURN: i16 = 1001;
}

/// EQ::invbag (emu_constants.h on RoF2's 200-slot bags)
pub mod invbag {
    use super::invslot;
    pub const SLOT_INVALID: i16 = -1;
    pub const SLOT_BEGIN: i16 = 0;
    pub const SLOT_COUNT: i16 = 200;
    pub const SLOT_END: i16 = SLOT_COUNT - 1;
    pub const GENERAL_BAGS_BEGIN: i16 = invslot::WORLD_END + 1;
    pub const GENERAL_BAGS_END: i16 = GENERAL_BAGS_BEGIN + invslot::GENERAL_COUNT * SLOT_COUNT - 1;
    pub const CURSOR_BAG_BEGIN: i16 = GENERAL_BAGS_END + 1;
    pub const CURSOR_BAG_END: i16 = CURSOR_BAG_BEGIN + SLOT_COUNT - 1;
    pub const BANK_BAGS_BEGIN: i16 = CURSOR_BAG_END + 1;
    pub const BANK_BAGS_END: i16 = BANK_BAGS_BEGIN + 24 * SLOT_COUNT - 1;
    pub const SHARED_BANK_BAGS_BEGIN: i16 = BANK_BAGS_END + 1;
    pub const SHARED_BANK_BAGS_END: i16 = SHARED_BANK_BAGS_BEGIN + 2 * SLOT_COUNT - 1;
    pub const TRADE_BAGS_BEGIN: i16 = SHARED_BANK_BAGS_END + 1;
    pub const TRADE_BAGS_END: i16 = TRADE_BAGS_BEGIN + 8 * SLOT_COUNT - 1;
    /// Not a slot of the client or of upstream: `inventory` rows of a cursor queue too long for the cursor bag
    /// slots. SaveCursor stops at CURSOR_BAG_END and the rest is lost; the port keeps it (data-loss guard).
    pub const CURSOR_OVERFLOW_BEGIN: i16 = TRADE_BAGS_END + 1;
    pub const CURSOR_OVERFLOW_END: i16 = i16::MAX;
}

/// EQ::invaug
pub mod invaug {
    pub const SOCKET_BEGIN: i16 = 0;
    pub const SOCKET_END: i16 = 5;
    pub const SOCKET_COUNT: i16 = 6;
}

/// invWhere* (where HasItem looks)
pub const INV_WHERE_WORN: u8 = 0x01;
pub const INV_WHERE_PERSONAL: u8 = 0x02;
pub const INV_WHERE_BANK: u8 = 0x04;
pub const INV_WHERE_SHARED_BANK: u8 = 0x08;
pub const INV_WHERE_TRADING: u8 = 0x10;
pub const INV_WHERE_CURSOR: u8 = 0x20;

fn within(v: i16, lo: i16, hi: i16) -> bool {
    (lo..=hi).contains(&v)
}

/// The fields of `inventory::LookupEntry` InventoryProfile reads, for RoF2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lookup {
    pub bank: i16,
    pub possessions: u64,
}

const ROF2_EQUIPMENT: u64 = 0x0000_0000_007F_FFFF;
const ROF2_GENERAL: u64 = 0x0000_0001_FF80_0000;
const CURSOR_BITMASK: u64 = 0x0000_0002_0000_0000;
const TITANIUM_EQUIPMENT: u64 = 0x0000_0000_005F_FFFF;
const TITANIUM_GENERAL: u64 = 0x0000_0000_7F80_0000;
const BIT_POR: u32 = 0x400;
const BIT_TBS: u32 = 0x1000;
const BIT_HOT: u32 = 0x10000;
const MASK_ROF: u32 = 0x7FFFF; // RoF2::constants::EXPANSIONS_MASK

impl Lookup {
    /// inventory::DynamicLookup(MobVersion::RoF2, gm) after InitializeDynamicLookups, from
    /// World:ExpansionSettings and World:UseClientBasedExpansionSettings.
    pub fn rof2(expansion_settings: i32, client_based: bool, gm: bool) -> Lookup {
        let stat = Lookup {
            bank: 24,
            possessions: ROF2_EQUIPMENT | ROF2_GENERAL | CURSOR_BITMASK,
        };
        let settings = expansion_settings as u32;
        let check = BIT_POR | BIT_TBS | BIT_HOT;
        if client_based || check & settings == check || MASK_ROF & settings == MASK_ROF {
            return stat;
        }
        if gm {
            // demotive GM entry: the bank shrinks without PoR, everything else stays (RoF2 is
            // skipped entirely when PoR is set)
            if settings & BIT_POR != 0 {
                return stat;
            }
            return Lookup { bank: 16, ..stat };
        }
        let bank = if settings & BIT_POR != 0 { 24 } else { 16 };
        let eq = if settings & BIT_TBS != 0 {
            ROF2_EQUIPMENT
        } else {
            TITANIUM_EQUIPMENT
        };
        let general = if settings & BIT_HOT != 0 {
            ROF2_GENERAL
        } else {
            TITANIUM_GENERAL
        };
        Lookup {
            bank,
            possessions: eq | general | CURSOR_BITMASK,
        }
    }
}

/// InventoryProfile::SwapItemFailState
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i8)]
pub enum SwapFail {
    Invalid = -1,
    Pass = 0,
    NotAllowed,
    NullData,
    RaceClass,
    Deity,
    Level,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bucket {
    Worn,
    Inv,
    Bank,
    ShBank,
    Trade,
}

/// `EQ::InventoryProfile` for a RoF2 client.
#[derive(Debug, Clone)]
pub struct InventoryProfile {
    pub worn: BTreeMap<i16, ItemInstance>,
    pub inv: BTreeMap<i16, ItemInstance>,
    pub bank: BTreeMap<i16, ItemInstance>,
    pub shbank: BTreeMap<i16, ItemInstance>,
    pub trade: BTreeMap<i16, ItemInstance>,
    /// m_cursor (FIFO; the front is the visible cursor)
    pub cursor: VecDeque<ItemInstance>,
    gm: bool,
    expansion_settings: i32,
    client_based: bool,
    pub lookup: Lookup,
    /// World:FVNoDropFlag, read by IsDroppable
    pub fv_no_drop_rule: i32,
}

impl InventoryProfile {
    /// SetInventoryVersion(RoF2) + SetGMInventory(gm) with the server's expansion rules.
    /// (`EQ::InventoryProfile::SetInventoryVersion`)
    pub fn new(expansion_settings: i32, client_based: bool, gm: bool) -> Self {
        InventoryProfile {
            worn: BTreeMap::new(),
            inv: BTreeMap::new(),
            bank: BTreeMap::new(),
            shbank: BTreeMap::new(),
            trade: BTreeMap::new(),
            cursor: VecDeque::new(),
            gm,
            expansion_settings,
            client_based,
            lookup: Lookup::rof2(expansion_settings, client_based, gm),
            fv_no_drop_rule: 0,
        }
    }

    /// SetGMInventory
    pub fn set_gm_inventory(&mut self, gm: bool) {
        self.gm = gm;
        self.lookup = Lookup::rof2(self.expansion_settings, self.client_based, gm);
    }
    pub fn gm_inventory(&self) -> bool {
        self.gm
    }

    fn possession_ok(&self, slot: i16) -> bool {
        (1u64 << slot) & self.lookup.possessions != 0
    }

    /// The PossessionsBitmask / bank size checks the C++ repeats in PutItem, SwapItem,
    /// IsValidSlot, GetItemIDAt...: false when the slot is outside what the client has.
    pub fn slot_enabled(&self, slot: i16) -> bool {
        use invbag::*;
        use invslot::*;
        if within(slot, POSSESSIONS_BEGIN, POSSESSIONS_END) {
            self.possession_ok(slot)
        } else if within(slot, GENERAL_BAGS_BEGIN, GENERAL_BAGS_END) {
            self.possession_ok(GENERAL_BEGIN + (slot - GENERAL_BAGS_BEGIN) / SLOT_COUNT)
        } else if within(slot, BANK_BEGIN, BANK_END) {
            slot - BANK_BEGIN < self.lookup.bank
        } else if within(slot, BANK_BAGS_BEGIN, BANK_BAGS_END) {
            (slot - BANK_BAGS_BEGIN) / SLOT_COUNT < self.lookup.bank
        } else {
            true
        }
    }

    /// Whether `put_item` into `slot` keeps the item: a slot the client has, or a place in a bag that is there.
    pub(crate) fn accepts(&self, slot: i16) -> bool {
        self.slot_enabled(slot)
            && (slot == invslot::slotCursor
                || Self::bucket_of(slot).is_some()
                || self
                    .get(Self::calc_slot_id(slot))
                    .is_some_and(|b| b.is_class_bag()))
    }

    fn bucket_of(slot: i16) -> Option<Bucket> {
        use invslot::*;
        if within(slot, EQUIPMENT_BEGIN, EQUIPMENT_END)
            || within(slot, TRIBUTE_BEGIN, TRIBUTE_END)
            || within(slot, GUILD_TRIBUTE_BEGIN, GUILD_TRIBUTE_END)
        {
            Some(Bucket::Worn)
        } else if within(slot, GENERAL_BEGIN, GENERAL_END) {
            Some(Bucket::Inv)
        } else if within(slot, BANK_BEGIN, BANK_END) {
            Some(Bucket::Bank)
        } else if within(slot, SHARED_BANK_BEGIN, SHARED_BANK_END) {
            Some(Bucket::ShBank)
        } else if within(slot, TRADE_BEGIN, TRADE_END) {
            Some(Bucket::Trade)
        } else {
            None
        }
    }

    fn map(&self, b: Bucket) -> &BTreeMap<i16, ItemInstance> {
        match b {
            Bucket::Worn => &self.worn,
            Bucket::Inv => &self.inv,
            Bucket::Bank => &self.bank,
            Bucket::ShBank => &self.shbank,
            Bucket::Trade => &self.trade,
        }
    }
    fn map_mut(&mut self, b: Bucket) -> &mut BTreeMap<i16, ItemInstance> {
        match b {
            Bucket::Worn => &mut self.worn,
            Bucket::Inv => &mut self.inv,
            Bucket::Bank => &mut self.bank,
            Bucket::ShBank => &mut self.shbank,
            Bucket::Trade => &mut self.trade,
        }
    }

    /// A timer on any worn, carried or cursor item, or on one inside such an item.
    pub fn has_possession_timer(&self) -> bool {
        fn any(i: &ItemInstance) -> bool {
            !i.timers.is_empty() || i.contents.values().any(any)
        }
        let top = self.worn.values().chain(self.inv.values());
        top.chain(&self.cursor).any(any)
    }

    /// _GetItem(bucket, slot): the possessions/bank checks, then the map.
    fn get_top(&self, slot: i16) -> Option<&ItemInstance> {
        if slot == invslot::slotCursor {
            return self.cursor.front();
        }
        let b = Self::bucket_of(slot)?;
        if within(slot, invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END) {
            if !self.possession_ok(slot) {
                return None;
            }
        } else if within(slot, invslot::BANK_BEGIN, invslot::BANK_END)
            && slot - invslot::BANK_BEGIN >= self.lookup.bank
        {
            return None;
        }
        self.map(b).get(&slot)
    }

    fn get_top_mut(&mut self, slot: i16) -> Option<&mut ItemInstance> {
        self.get_top(slot)?;
        if slot == invslot::slotCursor {
            return self.cursor.front_mut();
        }
        let b = Self::bucket_of(slot)?;
        self.map_mut(b).get_mut(&slot)
    }

    fn is_bag_range(slot: i16) -> bool {
        use invbag::*;
        within(slot, GENERAL_BAGS_BEGIN, GENERAL_BAGS_END)
            || within(slot, CURSOR_BAG_BEGIN, CURSOR_BAG_END)
            || within(slot, BANK_BAGS_BEGIN, BANK_BAGS_END)
            || within(slot, SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END)
            || within(slot, TRADE_BAGS_BEGIN, TRADE_BAGS_END)
    }

    /// GetItem(slot_id)
    pub fn get(&self, slot: i16) -> Option<&ItemInstance> {
        if let Some(t) = self.get_top(slot) {
            return Some(t);
        }
        if slot == invslot::slotCursor
            || Self::bucket_of(slot).is_some()
            || !Self::is_bag_range(slot)
        {
            return None;
        }
        let bag = self.get_top(Self::calc_slot_id(slot))?;
        if !bag.is_class_bag() {
            return None;
        }
        bag.get(Self::calc_bag_idx(slot))
    }

    /// GetItem(slot_id) for changing the item in place.
    pub fn get_mut(&mut self, slot: i16) -> Option<&mut ItemInstance> {
        if self.get_top(slot).is_some() {
            return self.get_top_mut(slot);
        }
        if slot == invslot::slotCursor
            || Self::bucket_of(slot).is_some()
            || !Self::is_bag_range(slot)
        {
            return None;
        }
        let idx = Self::calc_bag_idx(slot);
        let bag = self.get_top_mut(Self::calc_slot_id(slot))?;
        if !bag.is_class_bag() {
            return None;
        }
        bag.get_mut(idx)
    }

    /// GetItem(slot_id, bagidx)
    pub fn get_in_bag(&self, slot: i16, bagidx: u8) -> Option<&ItemInstance> {
        self.get(Self::calc_slot_id2(slot, bagidx))
    }

    /// The items `get` finds in the general slots and then in the general bags, in slot order:
    /// what a walk over `GENERAL_BEGIN..=GENERAL_END` and `GENERAL_BAGS_BEGIN..=GENERAL_BAGS_END`
    /// yields, without asking for each of the 2,000 bag slots.
    pub fn general_items(&self) -> impl Iterator<Item = &ItemInstance> {
        let top = move || {
            (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                .filter_map(move |slot| self.get_top(slot))
        };
        top().chain(top().filter(|bag| bag.is_class_bag()).flat_map(|bag| {
            bag.contents
                .range(..invbag::SLOT_COUNT as u8)
                .map(|(_, inst)| inst)
        }))
    }

    pub fn cursor_empty(&self) -> bool {
        self.cursor.is_empty()
    }

    /// GetCursorItem
    pub fn cursor_item(&self) -> Option<&ItemInstance> {
        self.cursor.front()
    }

    /// PutItem(slot_id, inst): the slot checks, DeleteItem(slot_id), then _PutItem of the copy.
    pub fn put_item(&mut self, slot: i16, inst: ItemInstance) -> i16 {
        if !self.slot_enabled(slot) {
            return invslot::SLOT_INVALID;
        }
        self.delete_item(slot, 0);
        self.put_internal(slot, Some(inst), true)
    }

    /// PushCursor
    pub fn push_cursor(&mut self, inst: ItemInstance) -> i16 {
        self.cursor.push_back(inst);
        invslot::slotCursor
    }

    /// Takes the item out of `slot` (PopItem without the bag-parent fallback rules changed).
    fn take(&mut self, slot: i16) -> Option<ItemInstance> {
        self.pop_item(slot)
    }

    /// _PutItem(slot_id, inst). `cursor_replaces`: the C++ pops the cursor front before pushing
    /// (true for PutItem); false when the caller has already taken the front out. An item that
    /// fits nowhere is destroyed (MarkDirty), as in the C++.
    fn put_internal(
        &mut self,
        slot: i16,
        inst: Option<ItemInstance>,
        cursor_replaces: bool,
    ) -> i16 {
        use invslot::*;
        let Some(mut inst) = inst else {
            self.pop_item(slot);
            return slot;
        };
        inst.set_evolve_equipped(false);
        let mut result = INVALID_INDEX;
        let mut parent = INVALID_INDEX;
        if slot == slotCursor {
            if cursor_replaces {
                self.cursor.pop_front(); // no memory delete in the C++: the old front leaks
            }
            self.cursor.push_front(inst);
            return slot;
        } else if within(slot, EQUIPMENT_BEGIN, EQUIPMENT_END) {
            if self.possession_ok(slot) {
                if inst.is_evolving() {
                    inst.set_evolve_equipped(true);
                }
                self.worn.insert(slot, inst);
                return slot;
            }
        } else if within(slot, GENERAL_BEGIN, GENERAL_END) {
            if self.possession_ok(slot) {
                self.inv.insert(slot, inst);
                return slot;
            }
        } else if within(slot, TRIBUTE_BEGIN, TRIBUTE_END)
            || within(slot, GUILD_TRIBUTE_BEGIN, GUILD_TRIBUTE_END)
        {
            self.worn.insert(slot, inst);
            return slot;
        } else if within(slot, BANK_BEGIN, BANK_END) {
            if slot - BANK_BEGIN < self.lookup.bank {
                self.bank.insert(slot, inst);
                return slot;
            }
        } else if within(slot, SHARED_BANK_BEGIN, SHARED_BANK_END) {
            self.shbank.insert(slot, inst);
            return slot;
        } else if within(slot, TRADE_BEGIN, TRADE_END) {
            self.trade.insert(slot, inst);
            return slot;
        } else {
            parent = Self::calc_slot_id(slot);
            let idx = Self::calc_bag_idx(slot);
            if let Some(bag) = self.get_mut(parent).filter(|b| b.is_class_bag()) {
                bag.put(idx, inst);
                result = slot;
            }
        }
        if result == INVALID_INDEX {
            crate::log!(
                Error,
                "Invalid slot_id specified ({slot}) with parent slot id ({parent})"
            );
        }
        result
    }

    /// Returns an item to the slot it was just taken from, the rest of the cursor queue stays.
    pub(crate) fn put_back(&mut self, slot: i16, inst: ItemInstance) -> i16 {
        self.put_internal(slot, Some(inst), false)
    }

    /// PushItem (= _PutItem)
    pub fn push_item(&mut self, slot: i16, inst: ItemInstance) -> i16 {
        self.put_internal(slot, Some(inst), true)
    }

    /// SwapItem(source, destination, fail_state, race, class, deity, level)
    #[allow(clippy::too_many_arguments)] // mirrors InventoryProfile::SwapItem
    pub fn swap_item(
        &mut self,
        source: i16,
        dest: i16,
        race: u16,
        class: u8,
        class_mask: u32,
        deity: u32,
        level: u8,
    ) -> (bool, SwapFail) {
        if !self.slot_enabled(source) || !self.slot_enabled(dest) {
            return (false, SwapFail::NotAllowed);
        }
        for (a, b) in [(source, dest), (dest, source)] {
            let Some(inst) = self.get(a) else { continue };
            if !inst.is_slot_allowed(b) {
                return (false, SwapFail::NotAllowed);
            }
            // (SetEvolveEquipped(false) here is undone or redone by _PutItem below)
            if within(b, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END) {
                let it: &ItemData = &inst.item;
                if race != 0
                    && class != 0
                    && !hooks().is_equipable(it, race, class as u16, class_mask)
                {
                    return (false, SwapFail::RaceClass);
                }
                let d = it.Deity;
                if deity != 0 && d != 0 && deity_bitmask(deity) & d == 0 {
                    return (false, SwapFail::Deity);
                }
                if level != 0 && it.ReqLevel != 0 && level < it.ReqLevel {
                    return (false, SwapFail::Level);
                }
            }
        }
        if source == dest {
            // _PutItem(s, x) twice with the same pointer: nothing moves
            return (true, SwapFail::Pass);
        }
        // fixed: a container and one of its own slots would alias one item (C++ use-after-free
        // or the bag destroyed)
        if Self::is_bag_range(dest) && Self::calc_slot_id(dest) == source
            || Self::is_bag_range(source) && Self::calc_slot_id(source) == dest
        {
            return (false, SwapFail::NotAllowed);
        }
        // _PutItem(source, D) then _PutItem(dest, S); a null side is a PopItem, done by the take
        let s = self.take(source);
        let d = self.take(dest);
        if d.is_some() {
            self.put_internal(source, d, false);
        }
        if s.is_some() {
            self.put_internal(dest, s, false);
        }
        (true, SwapFail::Pass)
    }

    /// DeleteItem(slot_id, quantity): true when the item is gone.
    pub fn delete_item(&mut self, slot: i16, quantity: i16) -> bool {
        let Some(mut it) = self.pop_item(slot) else {
            return true;
        };
        if quantity > 0 {
            it.charges = it.charges.wrapping_sub(quantity);
            if it.charges <= 0
                && (it.is_stackable() || it.item.MaxCharges == 0 || it.is_expendable())
            {
                return true;
            }
            // fixed: the C++ _PutItem(slotCursor) pops the next queued cursor item (lost)
            self.put_internal(slot, Some(it), false);
            return false;
        }
        true
    }

    /// CheckNoDrop
    pub fn check_no_drop(&self, slot: i16, recurse: bool) -> bool {
        self.get(slot)
            .is_some_and(|i| !i.is_droppable(recurse, self.fv_no_drop_rule))
    }

    /// PopItem: the item leaves the profile and goes to the caller.
    pub fn pop_item(&mut self, slot: i16) -> Option<ItemInstance> {
        if slot == invslot::slotCursor {
            return self.cursor.pop_front();
        }
        if let Some(b) = Self::bucket_of(slot) {
            return self.map_mut(b).remove(&slot);
        }
        let idx = Self::calc_bag_idx(slot);
        let bag = self.get_mut(Self::calc_slot_id(slot))?;
        if !bag.is_class_bag() {
            return None;
        }
        bag.pop(idx)
    }

    /// HasSpaceForItem
    pub fn has_space_for_item(&self, try_item: &ItemData, mut quantity: i16) -> bool {
        use invslot::*;
        let stackable = try_item.Stackable != 0;
        let (try_id, try_stack) = (try_item.ID, try_item.StackSize);
        if stackable {
            for i in GENERAL_BEGIN..=GENERAL_END {
                if !self.possession_ok(i) {
                    continue;
                }
                let inv_item = self.get(i);
                if let Some(ii) = inv_item
                    && ii.id() == try_id
                    && ii.charges < ii.item.StackSize
                {
                    let left = ii.item.StackSize as i32 - ii.charges as i32;
                    if quantity as i32 <= left {
                        return true;
                    }
                    quantity = (quantity as i32 - left) as i16;
                }
                if let Some(ii) = inv_item
                    && ii.is_class_bag()
                {
                    let base = Self::calc_slot_id2(i, 0);
                    for bs in 0..ii.item.BagSlots {
                        if let Some(b) = self.get(base.wrapping_add(bs as i16))
                            && b.id() == try_id
                            && b.charges < b.item.StackSize
                        {
                            let left = b.item.StackSize as i32 - b.charges as i32;
                            if quantity as i32 <= left {
                                return true;
                            }
                            quantity = (quantity as i32 - left) as i16;
                        }
                    }
                }
            }
        }
        let take_one = |q: &mut i16| -> bool {
            if !stackable {
                if *q == 1 {
                    return true;
                }
                *q = q.wrapping_sub(1);
            } else {
                if *q <= try_stack {
                    return true;
                }
                *q = q.wrapping_sub(try_stack);
            }
            false
        };
        for i in GENERAL_BEGIN..=GENERAL_END {
            if !self.possession_ok(i) {
                continue;
            }
            match self.get(i) {
                None => {
                    if take_one(&mut quantity) {
                        return true;
                    }
                }
                Some(ii)
                    if ii.is_class_bag() && Self::can_item_fit_in_container(try_item, &ii.item) =>
                {
                    let base = Self::calc_slot_id2(i, 0);
                    for bs in 0..ii.item.BagSlots {
                        if self.get(base.wrapping_add(bs as i16)).is_none()
                            && take_one(&mut quantity)
                        {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn buckets_where(&self, wh: u8) -> Vec<&BTreeMap<i16, ItemInstance>> {
        let mut v = vec![];
        for (bit, b) in [
            (INV_WHERE_WORN, &self.worn),
            (INV_WHERE_PERSONAL, &self.inv),
            (INV_WHERE_BANK, &self.bank),
            (INV_WHERE_SHARED_BANK, &self.shbank),
            (INV_WHERE_TRADING, &self.trade),
        ] {
            if wh & bit != 0 {
                v.push(b);
            }
        }
        v
    }

    fn key_skipped(&self, k: i16) -> bool {
        if within(k, invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END) {
            !self.possession_ok(k)
        } else {
            within(k, invslot::BANK_BEGIN, invslot::BANK_END)
                && k - invslot::BANK_BEGIN >= self.lookup.bank
        }
    }

    /// The shared walk of _HasItem / _HasItemByUse / _HasEvolvingItem over the buckets, then the
    /// visible cursor. `hit(inst)` says whether the item counts; `aug(inst)` whether an augment of
    /// it matches (then SLOT_AUGMENT_GENERIC_RETURN when quantity <= 1).
    fn has_generic(
        &self,
        quantity: u8,
        wh: u8,
        hit: &dyn Fn(&ItemInstance) -> bool,
        aug: &dyn Fn(&ItemInstance) -> bool,
    ) -> i16 {
        let count = |i: &ItemInstance| if i.charges <= 0 { 1 } else { i.charges as u32 };
        let walk = |items: &mut dyn Iterator<Item = (i16, &ItemInstance)>, cursor: bool| -> i16 {
            let mut found: u32 = 0;
            for (k, inst) in items {
                if !cursor && self.key_skipped(k) {
                    continue;
                }
                if hit(inst) {
                    found += count(inst);
                    if found >= quantity as u32 {
                        return k;
                    }
                }
                if aug(inst) && quantity <= 1 {
                    return invslot::SLOT_AUGMENT_GENERIC_RETURN;
                }
                if inst.is_class_bag() {
                    for (bi, b) in &inst.contents {
                        if hit(b) {
                            found += count(b);
                            if found >= quantity as u32 {
                                return Self::calc_slot_id2(k, *bi);
                            }
                        }
                        if aug(b) && quantity <= 1 {
                            return invslot::SLOT_AUGMENT_GENERIC_RETURN;
                        }
                    }
                    // kept: "only the visible cursor" is checked, but the C++ `continue`s past
                    // non-bags, so the walk goes on down the queue until the first bag
                    if cursor {
                        break;
                    }
                }
            }
            INVALID_INDEX
        };
        for b in self.buckets_where(wh) {
            let r = walk(&mut b.iter().map(|(k, v)| (*k, v)), false);
            if r != INVALID_INDEX {
                return r;
            }
        }
        if wh & INV_WHERE_CURSOR != 0 {
            let r = walk(
                &mut self.cursor.iter().map(|v| (invslot::slotCursor, v)),
                true,
            );
            if r != INVALID_INDEX {
                return r;
            }
        }
        INVALID_INDEX
    }

    /// HasItem(item_id, quantity, where)
    pub fn has_item(&self, item_id: u32, quantity: u8, wh: u8) -> i16 {
        self.has_generic(quantity, wh, &|i| i.id() == item_id, &|i| {
            (0..6).any(|s| i.augment_item_id(s) == item_id)
        })
    }

    /// `has_item` without the augments socketed in carried items: only copies that can be taken
    pub fn has_loose_item(&self, item_id: u32, quantity: u8, wh: u8) -> i16 {
        self.has_generic(quantity, wh, &|i| i.id() == item_id, &|_| false)
    }

    /// HasItemByUse(use, quantity, where)
    pub fn has_item_by_use(&self, use_: u8, quantity: u8, wh: u8) -> i16 {
        self.has_generic(
            quantity,
            wh,
            &|i| i.is_class_common() && i.item.ItemType == use_,
            &|_| false,
        )
    }

    /// HasEvolvingItem(evolve_unique_id, quantity, where)
    pub fn has_evolving_item(&self, unique_id: u64, quantity: u8, wh: u8) -> i16 {
        self.has_generic(quantity, wh, &|i| i.evolving.id == unique_id, &|i| {
            (0..6).any(|s| i.augment_evolve_unique_id(s) == unique_id)
        })
    }

    /// HasItemByLoreGroup(loregroup, where)
    pub fn has_item_by_lore_group(&self, loregroup: u32, wh: u8) -> i16 {
        let lg = |i: &ItemInstance| i.item.LoreGroup as u32 == loregroup;
        let aug_lg = |i: &ItemInstance| (0..6).any(|s| i.augment(s).is_some_and(lg));
        let walk = |items: &mut dyn Iterator<Item = (i16, &ItemInstance)>, cursor: bool| -> i16 {
            for (k, inst) in items {
                if !cursor && self.key_skipped(k) {
                    continue;
                }
                if lg(inst) {
                    return k;
                }
                if aug_lg(inst) {
                    return invslot::SLOT_AUGMENT_GENERIC_RETURN;
                }
                if inst.is_class_bag() {
                    for (bi, b) in &inst.contents {
                        if b.is_class_common() && lg(b) {
                            return Self::calc_slot_id2(k, *bi);
                        }
                        if aug_lg(b) {
                            return invslot::SLOT_AUGMENT_GENERIC_RETURN;
                        }
                    }
                    if cursor {
                        break; // (as in has_generic: the first bag ends the queue walk)
                    }
                }
            }
            INVALID_INDEX
        };
        for b in self.buckets_where(wh) {
            let r = walk(&mut b.iter().map(|(k, v)| (*k, v)), false);
            if r != INVALID_INDEX {
                return r;
            }
        }
        if wh & INV_WHERE_CURSOR != 0 {
            let r = walk(
                &mut self.cursor.iter().map(|v| (invslot::slotCursor, v)),
                true,
            );
            if r != INVALID_INDEX {
                return r;
            }
        }
        INVALID_INDEX
    }

    /// HasItemEquippedByID
    pub fn has_item_equipped_by_id(&self, item_id: u32) -> bool {
        (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END)
            .any(|s| self.get(s).is_some_and(|i| i.id() == item_id))
    }

    /// FindFreeSlot(for_bag, try_cursor, min_size, is_arrow). `expansion_settings` is
    /// World:ExpansionSettings (General9/10 count only with HoT).
    pub fn find_free_slot(
        &self,
        for_bag: bool,
        try_cursor: bool,
        min_size: u8,
        _is_arrow: bool,
    ) -> i16 {
        use invslot::*;
        let e = self.expansion_settings;
        let last = if e == -1 || e as u32 & BIT_HOT != 0 {
            slotGeneral10
        } else {
            slotGeneral8
        };
        for i in GENERAL_BEGIN..=last {
            if self.possession_ok(i) && self.get(i).is_none() {
                return i;
            }
        }
        if !for_bag {
            for i in GENERAL_BEGIN..=last {
                if !self.possession_ok(i) {
                    continue;
                }
                let Some(inst) = self.get(i) else { continue };
                if inst.is_class_bag() && inst.item.BagSize >= min_size {
                    if inst.item.BagType == item::BAG_TYPE_QUIVER
                        && inst.item.ItemType != item::ITEM_TYPE_ARROW
                    {
                        continue;
                    }
                    let base = Self::calc_slot_id2(i, 0);
                    for j in 0..inst.item.BagSlots {
                        let s = base.wrapping_add(j as i16);
                        if self.get(s).is_none() {
                            return s;
                        }
                    }
                }
            }
        }
        if try_cursor {
            return slotCursor;
        }
        INVALID_INDEX
    }

    /// FindFreeSlotForTradeItem(inst, general_start, bag_start): for a stack, a part stack of the item first
    pub fn find_free_slot_for_trade_item(
        &self,
        inst: &ItemInstance,
        general_start: i16,
        bag_start: u8,
    ) -> i16 {
        self.trade_item_slot(inst, general_start, bag_start, true)
    }

    /// The same without the part stacks: never a slot that holds something (the cursor apart), for a caller that
    /// puts the item there whole.
    pub fn find_empty_slot_for_trade_item(
        &self,
        inst: &ItemInstance,
        general_start: i16,
        bag_start: u8,
    ) -> i16 {
        self.trade_item_slot(inst, general_start, bag_start, false)
    }

    fn trade_item_slot(
        &self,
        inst: &ItemInstance,
        general_start: i16,
        bag_start: u8,
        onto_stacks: bool,
    ) -> i16 {
        use invslot::*;
        if !within(general_start, GENERAL_BEGIN, GENERAL_END)
            || bag_start as i16 > invbag::SLOT_END
            || inst.id() == 0
        {
            return INVALID_INDEX;
        }
        let slots = || (general_start..=GENERAL_END).filter(|&s| self.possession_ok(s));
        if inst.is_class_bag() {
            for s in slots() {
                if !self.inv.contains_key(&s) {
                    return s;
                }
            }
            return slotCursor;
        }
        let bag_from = |s: i16| if s > general_start { 0 } else { bag_start };
        let in_bag = |main: &ItemInstance,
                      s: i16,
                      f: &dyn Fn(Option<&ItemInstance>) -> bool|
         -> Option<i16> {
            let n = main.item.BagSlots;
            (bag_from(s)..n)
                .take_while(|&b| b as i16 <= invbag::SLOT_END)
                .find(|&b| f(main.get(b)))
                .map(|b| Self::calc_slot_id2(s, b))
        };
        if onto_stacks && inst.is_stackable() {
            for s in slots() {
                if let Some(m) = self.inv.get(&s)
                    && m.id() == inst.id()
                    && m.charges < m.item.StackSize
                {
                    return s;
                }
            }
            for s in slots() {
                let Some(m) = self.inv.get(&s) else { continue };
                if m.is_class_bag()
                    && let Some(r) = in_bag(m, s, &|b| {
                        b.is_some_and(|b| b.id() == inst.id() && b.charges < b.item.StackSize)
                    })
                {
                    return r;
                }
            }
        }
        for (ty, bt) in [
            (item::ITEM_TYPE_ARROW, item::BAG_TYPE_QUIVER),
            (item::ITEM_TYPE_SMALL_THROWING, item::BAG_TYPE_BANDOLIER),
        ] {
            if inst.item.ItemType != ty {
                continue;
            }
            for s in slots() {
                let Some(m) = self.inv.get(&s) else { continue };
                if m.item.BagType != bt || !m.is_class_bag() {
                    continue;
                }
                if let Some(r) = in_bag(m, s, &|b| b.is_none()) {
                    return r;
                }
            }
        }
        for s in slots() {
            if !self.inv.contains_key(&s) {
                return s;
            }
        }
        for s in slots() {
            let Some(m) = self.inv.get(&s) else { continue };
            if m.is_class_bag() {
                if m.item.BagSize < inst.item.Size
                    || m.item.BagType == item::BAG_TYPE_BANDOLIER
                    || m.item.BagType == item::BAG_TYPE_QUIVER
                {
                    continue;
                }
                if let Some(r) = in_bag(m, s, &|b| b.is_none()) {
                    return r;
                }
            }
        }
        slotCursor
    }

    /// FindFirstFreeSlotThatFitsItem
    pub fn find_first_free_slot_that_fits_item(&self, item_data: &ItemData) -> i16 {
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            if !self.possession_ok(i) {
                continue;
            }
            let Some(ii) = self.get(i) else { return i };
            if ii.is_class_bag() && Self::can_item_fit_in_container(item_data, &ii.item) {
                let base = Self::calc_slot_id2(i, 0);
                for b in 0..ii.item.BagSlots {
                    let s = base.wrapping_add(b as i16);
                    if self.get(s).is_none() {
                        return s;
                    }
                }
            }
        }
        INVALID_INDEX
    }

    /// FindFirstFreeSlotThatFitsItemWithStacking (no possessions check, as the C++)
    pub fn find_first_free_slot_that_fits_item_with_stacking(&self, inst: &ItemInstance) -> i16 {
        let d = &inst.item;
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            let Some(ii) = self.get(i) else { return i };
            if d.is_class_bag() && inst.is_none_empty_container() {
                continue;
            }
            if ii.id() == d.ID
                && d.Stackable != 0
                && inst.charges as i32 + ii.charges as i32 <= d.StackSize as i32
            {
                return i;
            }
            if ii.is_class_bag() && Self::can_item_fit_in_container(d, &ii.item) {
                let base = Self::calc_slot_id2(i, 0);
                for b in 0..ii.item.BagSlots {
                    let s = base.wrapping_add(b as i16);
                    match self.get(s) {
                        None => return s,
                        Some(bi) => {
                            if d.Stackable != 0
                                && bi.id() == d.ID
                                && inst.charges as i32 + bi.charges as i32 <= d.StackSize as i32
                            {
                                return s;
                            }
                        }
                    }
                }
            }
        }
        INVALID_INDEX
    }

    /// CalcSlotId(slot_id): the parent bag's slot.
    pub fn calc_slot_id(slot: i16) -> i16 {
        use invbag::*;
        use invslot::*;
        if within(slot, GENERAL_BAGS_BEGIN, GENERAL_BAGS_END) {
            GENERAL_BEGIN + (slot - GENERAL_BAGS_BEGIN) / SLOT_COUNT
        } else if within(slot, CURSOR_BAG_BEGIN, CURSOR_BAG_END) {
            slotCursor
        } else if within(slot, BANK_BAGS_BEGIN, BANK_BAGS_END) {
            BANK_BEGIN + (slot - BANK_BAGS_BEGIN) / SLOT_COUNT
        } else if within(slot, SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END) {
            SHARED_BANK_BEGIN + (slot - SHARED_BANK_BAGS_BEGIN) / SLOT_COUNT
        } else if within(slot, TRADE_BAGS_BEGIN, TRADE_BAGS_END) {
            TRADE_BEGIN + (slot - TRADE_BAGS_BEGIN) / SLOT_COUNT
        } else {
            INVALID_INDEX
        }
    }

    /// CalcSlotId(bagslot_id, bagidx): the slot of an item inside a bag (int16 arithmetic wraps
    /// as in the C++ for a large bagidx).
    pub fn calc_slot_id2(bagslot: i16, bagidx: u8) -> i16 {
        use invbag::*;
        use invslot::*;
        if !Self::supports_containers(bagslot) {
            return INVALID_INDEX;
        }
        let i = bagidx as i16;
        if bagslot == slotCursor {
            CURSOR_BAG_BEGIN.wrapping_add(i)
        } else if within(bagslot, GENERAL_BEGIN, GENERAL_END) {
            GENERAL_BAGS_BEGIN + (bagslot - GENERAL_BEGIN) * SLOT_COUNT + i
        } else if within(bagslot, BANK_BEGIN, BANK_END) {
            (BANK_BAGS_BEGIN + (bagslot - BANK_BEGIN) * SLOT_COUNT).wrapping_add(i)
        } else if within(bagslot, SHARED_BANK_BEGIN, SHARED_BANK_END) {
            (SHARED_BANK_BAGS_BEGIN + (bagslot - SHARED_BANK_BEGIN) * SLOT_COUNT).wrapping_add(i)
        } else {
            (TRADE_BAGS_BEGIN + (bagslot - TRADE_BEGIN) * SLOT_COUNT).wrapping_add(i)
        }
    }

    /// Whether an item put into `slot` stays there: a bag slot needs its bag, with that many slots.
    pub fn has_room_at(&self, slot: i16) -> bool {
        let parent = Self::calc_slot_id(slot);
        parent == INVALID_INDEX
            || self
                .get(parent)
                .is_some_and(|b| b.is_class_bag() && Self::calc_bag_idx(slot) < b.item.BagSlots)
    }

    /// CalcBagIdx(slot_id)
    pub fn calc_bag_idx(slot: i16) -> u8 {
        use invbag::*;
        use invslot::*;
        let r = if within(slot, GENERAL_BAGS_BEGIN, GENERAL_BAGS_END) {
            (slot - GENERAL_BAGS_BEGIN) % SLOT_COUNT
        } else if within(slot, CURSOR_BAG_BEGIN, CURSOR_BAG_END) {
            slot - CURSOR_BAG_BEGIN
        } else if within(slot, BANK_BAGS_BEGIN, BANK_BAGS_END) {
            (slot - BANK_BAGS_BEGIN) % SLOT_COUNT
        } else if within(slot, SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END) {
            (slot - SHARED_BANK_BAGS_BEGIN) % SLOT_COUNT
        } else if within(slot, TRADE_BAGS_BEGIN, TRADE_BAGS_END) {
            (slot - TRADE_BAGS_BEGIN) % SLOT_COUNT
        } else if within(slot, WORLD_BEGIN, WORLD_END) {
            slot - WORLD_BEGIN
        } else {
            0
        };
        r as u8
    }

    /// CalcSlotFromMaterial
    pub fn calc_slot_from_material(material: u8) -> i16 {
        use invslot::*;
        match material {
            0 => slotHead,
            1 => slotChest,
            2 => slotArms,
            3 => slotWrist1,
            4 => slotHands,
            5 => slotLegs,
            6 => slotFeet,
            7 => slotPrimary,
            8 => slotSecondary,
            _ => INVALID_INDEX,
        }
    }

    /// CalcMaterialFromSlot (textures::materialInvalid = 255)
    pub fn calc_material_from_slot(slot: i16) -> u8 {
        use invslot::*;
        match slot {
            slotHead => 0,
            slotChest => 1,
            slotArms => 2,
            slotWrist1 => 3,
            slotHands => 4,
            slotLegs => 5,
            slotFeet => 6,
            slotPrimary => 7,
            slotSecondary => 8,
            _ => 255,
        }
    }

    /// CanItemFitInContainer
    pub fn can_item_fit_in_container(try_item: &ItemData, container: &ItemData) -> bool {
        if try_item.Size > container.BagSize {
            return false;
        }
        if container.BagType == item::BAG_TYPE_QUIVER && try_item.ItemType != item::ITEM_TYPE_ARROW
        {
            return false;
        }
        if container.BagType == item::BAG_TYPE_BANDOLIER
            && try_item.ItemType != item::ITEM_TYPE_SMALL_THROWING
        {
            return false;
        }
        true
    }

    /// SupportsContainers
    pub fn supports_containers(slot: i16) -> bool {
        use invslot::*;
        slot == slotCursor
            || within(slot, GENERAL_BEGIN, GENERAL_END)
            || within(slot, BANK_BEGIN, BANK_END)
            || within(slot, SHARED_BANK_BEGIN, SHARED_BANK_END)
            || within(slot, TRADE_BEGIN, TRADE_END)
    }

    /// FindBrightestLightType: the brightest worn light (not ammo), or the last lit common
    /// item of types 9..13 in the general slots when that is brighter.
    pub fn find_brightest_light_type(&self) -> u8 {
        let mut brightest = 0u8;
        for (k, i) in &self.worn {
            if !within(*k, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END)
                || *k == invslot::slotAmmo
            {
                continue;
            }
            let l = i.item.Light as u8;
            if light_level_greater(l, brightest) {
                brightest = l;
            }
        }
        let mut general = 0u8;
        for (k, i) in &self.inv {
            if !within(*k, invslot::GENERAL_BEGIN, invslot::GENERAL_END) || !i.is_class_common() {
                continue;
            }
            let l = i.item.Light;
            if !(9..=13).contains(&l) {
                continue;
            }
            if light_type_to_level(l as u8) != 0 {
                general = l as u8;
            }
        }
        if light_level_greater(general, brightest) {
            brightest = general;
        }
        brightest
    }

    /// GetAugmentIDsBySlotID
    pub fn augment_ids_by_slot(&self, slot: i16) -> Vec<u32> {
        self.get(slot).map_or(vec![], |i| i.augment_ids().to_vec())
    }

    /// Every instance with the slot the C++ saves it under: the maps in key order, then the
    /// cursor queue (front first, each one at slotCursor).
    pub fn top_items(&self) -> impl Iterator<Item = (i16, &ItemInstance)> {
        self.worn
            .iter()
            .chain(&self.inv)
            .chain(&self.bank)
            .chain(&self.shbank)
            .chain(&self.trade)
            .map(|(k, v)| (*k, v))
            .chain(self.cursor.iter().map(|v| (invslot::slotCursor, v)))
    }

    /// Creates an instance the way the item and augment loads do (CreateBaseItem).
    pub fn create(
        item: std::sync::Arc<ItemData>,
        charges: i16,
        serials: &mut Serials,
    ) -> ItemInstance {
        ItemInstance::create_base(item, charges, serials)
    }
}

/// lightsource::TypeToLevel (the level of each light type, LightTypeNone..LightTypeUnknown2)
const LIGHT_LEVELS: [u8; 16] = [0, 1, 2, 3, 6, 7, 8, 9, 10, 3, 7, 9, 4, 5, 4, 5];

pub fn light_type_to_level(t: u8) -> u8 {
    LIGHT_LEVELS.get(t as usize).copied().unwrap_or(0)
}

/// lightsource::IsLevelGreater
pub fn light_level_greater(left: u8, right: u8) -> bool {
    light_type_to_level(left) > light_type_to_level(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_instance::test_item;

    #[test]
    fn slot_ranges_match_emu_constants() {
        // emu_constants.h on RoF2 (and eq-rof2's consts)
        use eq_rof2::consts::eq::invbag as b;
        assert_eq!(invbag::GENERAL_BAGS_BEGIN, b::GENERAL_BAGS_BEGIN);
        assert_eq!(invbag::CURSOR_BAG_BEGIN, b::CURSOR_BAG_BEGIN);
        assert_eq!(invbag::CURSOR_BAG_END, b::CURSOR_BAG_END);
        assert_eq!(invbag::BANK_BAGS_BEGIN, b::BANK_BAGS_BEGIN);
        assert_eq!(invbag::BANK_BAGS_END, b::BANK_BAGS_END);
        assert_eq!(invbag::SHARED_BANK_BAGS_BEGIN, b::SHARED_BANK_BAGS_BEGIN);
        assert_eq!(invbag::SHARED_BANK_BAGS_END, b::SHARED_BANK_BAGS_END);
        assert_eq!(invbag::TRADE_BAGS_BEGIN, b::TRADE_BAGS_BEGIN);
        assert_eq!(invbag::TRADE_BAGS_END, b::TRADE_BAGS_END);
        assert_eq!(InventoryProfile::calc_slot_id(4010), 23);
        assert_eq!(InventoryProfile::calc_slot_id(6009), 32);
        assert_eq!(InventoryProfile::calc_slot_id2(24, 3), 4213);
        assert_eq!(InventoryProfile::calc_bag_idx(4213), 3);
        assert_eq!(InventoryProfile::calc_slot_id2(22, 0), -1);
    }

    #[test]
    fn a_timer_is_found_wherever_the_item_timer_check_looks() {
        let mut inv = InventoryProfile::new(-1, false, false);
        let mut serials = crate::item_instance::Serials::default();
        let mut item = |id| ItemInstance::new(test_item(id, |_| {}), 1, &mut serials);
        let timer = |i: &mut ItemInstance| {
            i.timers.insert("t".into(), crate::timer::Timer::new(1));
        };
        let mut inner = item(1);
        let mut bag = item(2);
        inv.inv.insert(23, bag.clone());
        inv.worn.insert(13, item(3));
        assert!(!inv.has_possession_timer());
        timer(&mut inner);
        bag.contents.insert(0, inner.clone());
        // in a bag, as an augment of a worn item, in a bag on the cursor, on an item itself
        inv.inv.insert(23, bag.clone());
        assert!(inv.has_possession_timer());
        inv.inv.clear();
        inv.worn.get_mut(&13).unwrap().contents.insert(0, inner);
        assert!(inv.has_possession_timer());
        inv.worn.clear();
        inv.cursor.push_back(bag);
        assert!(inv.has_possession_timer());
        inv.cursor.clear();
        let mut plain = item(4);
        timer(&mut plain);
        inv.inv.insert(24, plain);
        assert!(inv.has_possession_timer());
    }

    #[test]
    fn lookup_follows_expansion_rules() {
        let full = Lookup::rof2(-1, false, false);
        assert_eq!((full.bank, full.possessions), (24, 0x3_FFFF_FFFF));
        assert_eq!(Lookup::rof2(0, true, false), full);
        let none = Lookup::rof2(0, false, false);
        assert_eq!(none.bank, 16);
        assert_eq!(none.possessions, 0x5F_FFFF | 0x7F80_0000 | 0x2_0000_0000);
        assert_eq!(Lookup::rof2(0, false, true), Lookup { bank: 16, ..full });
        assert_eq!(Lookup::rof2(0x400, false, true), full);
    }

    /// `general_items` against the slot walk it replaces: bags, a plain item with stray
    /// contents, a slot the client's expansion does not have, and an index past a bag's range.
    #[test]
    fn general_items_is_the_walk_over_the_general_and_bag_slots() {
        let mut s = Serials::default();
        let bag = test_item(1, |d| {
            d.ItemClass = 1;
            d.BagSlots = 10;
            d.BagSize = 4;
        });
        let plain = |id: u32| ItemInstance::new(test_item(id, |_| {}), 1, &mut Serials::default());
        let walk = |p: &InventoryProfile| -> Vec<u32> {
            (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END)
                .filter_map(|slot| p.get(slot))
                .map(|i| i.item.ID)
                .collect()
        };
        let ids =
            |p: &InventoryProfile| -> Vec<u32> { p.general_items().map(|i| i.item.ID).collect() };
        for expansion in [-1, 0] {
            let mut p = InventoryProfile::new(expansion, expansion != 0, false);
            assert_eq!(ids(&p), walk(&p));
            // straight into the map: the slots 31 and 32 are off without the expansion
            for slot in [23, 25, 26, 31, 32] {
                let mut inst = if slot == 25 {
                    plain(900)
                } else {
                    ItemInstance::new(bag.clone(), 0, &mut s)
                };
                for idx in [0u8, 3, 9, 199, 200, 255] {
                    inst.contents
                        .insert(idx, plain(u32::from(slot as u16) * 1000 + u32::from(idx)));
                }
                p.inv.insert(slot, inst);
            }
            p.inv.insert(24, plain(901));
            let got = ids(&p);
            assert_eq!(got, walk(&p), "expansion {expansion}");
            // the plain item's contents and the index 200 and up are not slots
            assert!(got.contains(&900) && !got.contains(&25_000));
            assert!(got.contains(&23_199) && !got.contains(&23_200));
            assert_eq!(got.contains(&32_000), expansion != 0);
        }
    }

    #[test]
    fn swap_into_own_bag_is_refused() {
        let mut s = Serials::default();
        let mut p = InventoryProfile::new(-1, true, false);
        let bag = test_item(1, |d| {
            d.ItemClass = 1;
            d.BagSlots = 10;
            d.BagSize = 4;
        });
        p.put_item(23, ItemInstance::new(bag, 0, &mut s));
        assert_eq!(
            p.swap_item(23, 4010, 0, 0, 0, 0, 0),
            (false, SwapFail::NotAllowed)
        );
        assert!(p.get(23).is_some());
    }

    #[test]
    fn a_class_mask_equips_an_item_of_any_of_its_classes() {
        let mut s = Serials::default();
        let mut p = InventoryProfile::new(-1, true, false);
        let sword = test_item(2, |d| {
            d.Races = 0xFFFF;
            d.Classes = 1 << 2; // paladin
            d.Slots = 1 << 13; // primary
        });
        p.put_item(23, ItemInstance::new(sword, 0, &mut s));
        // a warrior is refused, a paladin/monk/warrior mask is not, a monk/warrior one is
        assert_eq!(
            p.swap_item(23, 13, 1, 1, 0, 0, 0),
            (false, SwapFail::RaceClass)
        );
        assert_eq!(
            p.swap_item(23, 13, 1, 1, (1 << 3) | (1 << 7) | (1 << 1), 0, 0),
            (true, SwapFail::Pass)
        );
        let mut p2 = InventoryProfile::new(-1, true, false);
        p2.put_item(
            23,
            ItemInstance::new(
                test_item(3, |d| {
                    d.Races = 0xFFFF;
                    d.Classes = 1 << 2;
                    d.Slots = 1 << 13;
                }),
                0,
                &mut s,
            ),
        );
        assert_eq!(
            p2.swap_item(23, 13, 1, 1, (1 << 7) | (1 << 1), 0, 0),
            (false, SwapFail::RaceClass)
        );
    }

    #[test]
    fn partial_cursor_delete_keeps_the_queue() {
        let mut s = Serials::default();
        let mut p = InventoryProfile::new(-1, true, false);
        let st = test_item(5, |d| {
            d.Stackable = 1;
            d.StackSize = 20;
        });
        p.push_cursor(ItemInstance::new(st.clone(), 10, &mut s));
        p.push_cursor(ItemInstance::new(st, 3, &mut s));
        assert!(!p.delete_item(33, 2));
        assert_eq!(
            p.cursor.iter().map(|i| i.charges).collect::<Vec<_>>(),
            vec![8, 3]
        );
    }
}
