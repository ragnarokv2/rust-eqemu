//! common/item_instance.cpp: `EQ::ItemInstance`, an item plus what is particular to one copy of it
//! (charges, attunement, colour, augments or bag contents, custom data, ornamentation, evolving
//! state).
//!
//! The C++ owns its contents through raw pointers; here an instance owns its contents by value, so a
//! clone is a deep copy as `ItemInstance::Clone` is. Item data is shared (`Arc`): the C++ copies it
//! per instance and changes it only for a scaling item (`scale_item` swaps in a scaled copy).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use crate::inventory_profile::{InventoryProfile, invaug, invbag, invslot};
use crate::item_data::{ItemData, ItemDataExt, item};

/// The item serial numbers (`next_item_serial_number` and the `guids` set of item_instance.cpp).
/// The C++ keeps them in globals; here the zone owns one (`Server::serials`).
#[derive(Debug, Clone)]
pub struct Serials {
    next: i32,
    guids: HashSet<u64>,
}

impl Default for Serials {
    /// `next_item_serial_number = 1` at program start
    fn default() -> Self {
        Serials {
            next: 1,
            guids: HashSet::new(),
        }
    }
}

impl Serials {
    /// GetNextItemInstSerialNumber
    pub fn next_serial(&mut self) -> i32 {
        if self.next == i32::MAX {
            self.next = 1;
        } else {
            self.next += 1;
        }
        while self.guids.contains(&(self.next as i64 as u64)) {
            self.next = self.next.wrapping_add(1);
        }
        self.next
    }
    /// ItemInstance::AddGUIDToMap
    pub fn add_guid(&mut self, guid: u64) {
        self.guids.insert(guid);
    }
    /// ItemInstance::ClearGUIDMap
    pub fn clear_guids(&mut self) {
        self.guids.clear();
    }
}

/// `CharacterEvolvingItemsRepository::CharacterEvolvingItems` as an instance carries it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EvolvingDetails {
    pub id: u64,
    pub character_id: u32,
    pub item_id: u32,
    pub activated: bool,
    pub equipped: bool,
    pub current_amount: u64,
    pub progression: f64,
    pub final_item_id: u32,
}

#[derive(Clone)]
pub struct ItemInstance {
    /// m_item
    pub item: Arc<ItemData>,
    /// m_use_type == ItemInstWorldContainer
    pub world_container: bool,
    pub charges: i16,
    pub price: u32,
    pub color: u32,
    pub merchant_slot: u32,
    pub current_slot: i16,
    pub attuned: bool,
    pub merchant_count: i32,
    pub serial_number: i32,
    pub exp: u32,
    pub scaling: bool,
    /// the item as in the database while `item` is the scaled copy (m_item beside m_scaledItem)
    pub unscaled: Option<Arc<ItemData>>,
    pub ornament_icon: u32,
    pub ornament_idfile: u32,
    pub new_id_file: u32,
    pub ornament_hero_model: u32,
    pub recast_timestamp: u32,
    pub task_delivered_count: i32,
    pub evolving: EvolvingDetails,
    /// the "evolve" item timer (`SetTimer("evolve", EvolvingItems:DelayUponEquipping)`)
    pub evolve_timer: Option<crate::timer::Timer>,
    /// m_contents (bag contents, or augments of a common item)
    pub contents: BTreeMap<u8, ItemInstance>,
    pub custom_data: BTreeMap<String, String>,
    /// m_timers: the script timers of the instance (`ItemInst:SetTimer`), each repeating
    pub timers: BTreeMap<String, crate::timer::Timer>,
}

impl std::fmt::Debug for ItemInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "{}x{} #{} {:?}",
            self.id(),
            self.charges,
            self.serial_number,
            self.contents
        )
    }
}

/// `EQ::ItemInstance::IsOrnamentationAugment`: an ornamentation augment type (20, 21), an IDFile other than
/// the plain augment models IT63 / IT64, or a hero's forge model
fn is_ornamentation_augment(a: &ItemInstance) -> bool {
    let file = crate::pod::cstr(&a.item.IDFile);
    (20..=21).contains(&{ a.item.AugType })
        || (file != b"IT63" && file != b"IT64")
        || a.item.HerosForgeModel != 0
}

/// `Strings::ToUnsignedInt`: the leading digits, 0 without any
fn leading_uint(b: &[u8]) -> u32 {
    let n = b.iter().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&b[..n])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

impl ItemInstance {
    /// ItemInstance(const ItemData* item, int16 charges)
    pub fn new(item: Arc<ItemData>, charges: i16, serials: &mut Serials) -> ItemInstance {
        let color = if item.is_class_common() {
            item.Color
        } else {
            0
        };
        let evolve_timer = (item.EvolvingItem != 0)
            .then(|| crate::timer::Timer::new(crate::evolving_items::delay_upon_equipping()));
        ItemInstance {
            item,
            world_container: false,
            charges,
            price: 0,
            color,
            merchant_slot: 0,
            current_slot: 0,
            attuned: false,
            merchant_count: 1,
            serial_number: serials.next_serial(),
            exp: 0,
            scaling: false,
            unscaled: None,
            ornament_icon: 0,
            ornament_idfile: 0,
            new_id_file: 0,
            ornament_hero_model: 0,
            recast_timestamp: 0,
            task_delivered_count: 0,
            evolving: EvolvingDetails::default(),
            evolve_timer,
            contents: BTreeMap::new(),
            custom_data: BTreeMap::new(),
            timers: BTreeMap::new(),
        }
    }

    /// SharedDatabase::CreateBaseItem
    pub fn create_base(item: Arc<ItemData>, mut charges: i16, serials: &mut Serials) -> Self {
        if charges == 0 && item.MaxCharges == -1 {
            charges = 1;
        }
        if charges <= 0 && item.Stackable != 0 {
            charges = 1;
        }
        let mut inst = ItemInstance::new(item, charges, serials);
        if inst.item.CharmFileID != 0 {
            // Initialize: scaling items start scaled by an experience of 0 (all stats 0)
            inst.scaling = true;
            inst.scale_item();
        }
        inst
    }

    pub fn id(&self) -> u32 {
        self.item.ID
    }

    /// `ItemInstance::GetUnscaledItem`: m_item
    pub fn unscaled_item(&self) -> &Arc<ItemData> {
        self.unscaled.as_ref().unwrap_or(&self.item)
    }

    /// `ItemInstance::ScaleItem`: `item` becomes a copy of the database item with its stats scaled
    /// by `exp / 10000` (10000 is full stats) and no charm file, so the client does not scale it
    /// again; `unscaled` keeps the original for the next scaling.
    pub fn scale_item(&mut self) {
        let base = self.unscaled_item().clone();
        let mult = self.exp as f32 / 10000.0;
        let mut s = *base;
        macro_rules! sc {
            ($($f:ident),*) => { $( s.$f = (base.$f as f32 * mult) as _; )* };
        }
        sc!(
            AStr,
            ASta,
            AAgi,
            ADex,
            AInt,
            AWis,
            ACha,
            MR,
            PR,
            DR,
            CR,
            FR,
            HP,
            Mana,
            AC,
            BardValue,
            ElemDmgAmt,
            Damage,
            CombatEffects,
            Shielding,
            StunResist,
            StrikeThrough,
            ExtraDmgAmt,
            SpellShield,
            Avoidance,
            Accuracy,
            FactionAmt1,
            FactionAmt2,
            FactionAmt3,
            FactionAmt4,
            Endur,
            DotShielding,
            Attack,
            Regen,
            ManaRegen,
            EnduranceRegen,
            Haste,
            DamageShield,
            Purity,
            BackstabDmg,
            DSMitigation,
            HeroicStr,
            HeroicInt,
            HeroicWis,
            HeroicAgi,
            HeroicDex,
            HeroicSta,
            HeroicCha,
            HeroicMR,
            HeroicFR,
            HeroicCR,
            HeroicDR,
            HeroicPR,
            HeroicSVCorrup,
            HealAmt,
            SpellDmg,
            Clairvoyance
        );
        s.CharmFileID = 0;
        self.unscaled = Some(base);
        self.item = Arc::new(s);
    }
    pub fn is_class_common(&self) -> bool {
        self.item.is_class_common()
    }
    /// IsClassBag (IsType(ItemClassBag) is also true for a world container)
    pub fn is_class_bag(&self) -> bool {
        self.item.is_class_bag()
    }
    pub fn is_stackable(&self) -> bool {
        self.item.Stackable != 0
    }
    pub fn is_charged(&self) -> bool {
        self.item.MaxCharges > 1
    }
    pub fn is_evolving(&self) -> bool {
        self.item.EvolvingItem != 0
    }
    /// IsExpendable
    pub fn is_expendable(&self) -> bool {
        self.item.Click.Type == item::ITEM_EFFECT_EXPENDABLE
            || self.item.ItemType == item::ITEM_TYPE_POTION
    }

    /// IsEquipable(race, class)
    pub fn is_equipable_by(&self, race: u16, class: u16, class_mask: u32) -> bool {
        self.item.Slots != 0 && self.item.is_equipable_mask(race, class, class_mask)
    }

    /// IsEquipable(slot_id)
    pub fn is_equipable_slot(&self, slot_id: i16) -> bool {
        if self.item.Slots == 0
            || !(invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&slot_id)
        {
            return false;
        }
        crate::item_data::hooks().equip_slots(self) & (1u32 << slot_id) != 0
    }

    /// IsAugmentable
    pub fn is_augmentable(&self) -> bool {
        self.item.AugSlotType.iter().any(|&t| t != 0)
    }

    /// AvailableWearSlot
    pub fn available_wear_slot(&self, aug_wear_slots: u32) -> bool {
        if !self.is_class_common() {
            return false;
        }
        let slots = self.item.Slots;
        (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END)
            .any(|i| slots & (1 << i) != 0 && aug_wear_slots & (1 << i) != 0)
    }

    /// AvailableAugmentSlot (INVALID_INDEX when none)
    pub fn available_augment_slot(&self, augment_type: i32, allow_invisible: bool) -> i8 {
        if !self.is_class_common() {
            return -1;
        }
        (invaug::SOCKET_BEGIN..=invaug::SOCKET_END)
            .find(|&s| self.is_augment_slot_available(augment_type, s as u8, allow_invisible))
            .map_or(-1, |s| s as i8)
    }

    /// IsAugmentSlotAvailable (`allow_invisible` = Items:AugmentItemAllowInvisibleAugments)
    pub fn is_augment_slot_available(
        &self,
        augment_type: i32,
        slot: u8,
        allow_invisible: bool,
    ) -> bool {
        if !self.is_class_common() || self.contents.contains_key(&slot) {
            return false;
        }
        let i = slot as usize;
        if i >= invaug::SOCKET_COUNT as usize {
            return false;
        }
        let t = self.item.AugSlotType[i];
        (augment_type == -1 || (t != 0 && (1i32 << ((t as i32 - 1) & 31)) & augment_type != 0))
            && (allow_invisible || self.item.AugSlotVisible[i] != 0)
    }

    /// GetItem(index)
    pub fn get(&self, index: u8) -> Option<&ItemInstance> {
        self.contents.get(&index)
    }
    pub fn get_mut(&mut self, index: u8) -> Option<&mut ItemInstance> {
        self.contents.get_mut(&index)
    }
    /// GetItemID(slot)
    pub fn item_id_at(&self, slot: u8) -> u32 {
        self.get(slot).map_or(0, |i| i.id())
    }
    /// PutItem(index, inst): replaces what is there.
    pub fn put(&mut self, index: u8, inst: ItemInstance) {
        self.contents.insert(index, inst);
    }
    /// PopItem / DeleteItem
    pub fn pop(&mut self, index: u8) -> Option<ItemInstance> {
        self.contents.remove(&index)
    }
    /// Clear
    pub fn clear(&mut self) {
        self.contents.clear();
    }

    /// ClearByFlags, with the C++ fall-through from byFlagSet into byFlagNotSet kept: asking to
    /// delete no-drop items deletes every item (both cases run).
    pub fn clear_by_flags(&mut self, is_nodrop: ByFlag, is_norent: ByFlag) {
        self.contents.retain(|_, inst| {
            let (nd, nr) = (inst.item.NoDrop, inst.item.NoRent);
            let gone = |f: ByFlag, v: u8| match f {
                ByFlag::Set => true, // case byFlagSet falls into byFlagNotSet
                ByFlag::NotSet => v != 0,
                ByFlag::Ignore => false,
            };
            !(gone(is_nodrop, nd) || gone(is_norent, nr))
        });
    }

    /// FirstOpenSlot (0xFF = INVALID_INDEX as uint8)
    pub fn first_open_slot(&self) -> u8 {
        let slots = self.item.BagSlots;
        (invbag::SLOT_BEGIN as u8..slots)
            .find(|i| !self.contents.contains_key(i))
            .unwrap_or(0xFF)
    }

    /// GetTotalItemCount
    pub fn total_item_count(&self) -> u8 {
        if !self.is_class_bag() {
            return 1;
        }
        1 + (0..self.item.BagSlots)
            .filter(|i| self.contents.contains_key(i))
            .count() as u8
    }

    /// IsNoneEmptyContainer
    pub fn is_none_empty_container(&self) -> bool {
        self.is_class_bag() && (0..self.item.BagSlots).any(|i| self.contents.contains_key(&i))
    }

    /// GetAugment
    pub fn augment(&self, index: u8) -> Option<&ItemInstance> {
        if self.is_class_common() {
            self.get(index)
        } else {
            None
        }
    }
    /// GetAugmentItemID
    pub fn augment_item_id(&self, index: u8) -> u32 {
        if self.is_class_common() {
            self.item_id_at(index)
        } else {
            0
        }
    }
    /// PutAugment(slot, inst)
    pub fn put_augment(&mut self, slot: u8, aug: ItemInstance) {
        if self.is_class_common() {
            self.put(slot, aug);
        }
    }
    /// RemoveAugment
    pub fn remove_augment(&mut self, index: u8) -> Option<ItemInstance> {
        if self.is_class_common() {
            self.pop(index)
        } else {
            None
        }
    }
    /// IsAugmented
    pub fn is_augmented(&self) -> bool {
        self.is_class_common()
            && (invaug::SOCKET_BEGIN..=invaug::SOCKET_END)
                .any(|s| self.augment_item_id(s as u8) != 0)
    }
    /// GetAugmentIDs (always 6 entries)
    pub fn augment_ids(&self) -> [u32; 6] {
        std::array::from_fn(|i| {
            self.augment(i as u8)
                .map_or(0, |_| self.augment_item_id(i as u8))
        })
    }
    /// ContainsAugmentByID
    pub fn contains_augment_by_id(&self, item_id: u32) -> bool {
        item_id != 0 && self.augment_ids().contains(&item_id) && self.is_class_common()
    }
    /// GetAugmentEvolveUniqueID
    pub fn augment_evolve_unique_id(&self, index: u8) -> u64 {
        if !self.is_class_common() {
            return 0;
        }
        self.get(index).map_or(0, |a| a.evolving.id)
    }

    /// IsWeapon
    pub fn is_weapon(&self) -> bool {
        if !self.is_class_common() {
            return false;
        }
        let (dmg, delay) = (self.item.Damage, self.item.Delay);
        if self.item.ItemType == item::ITEM_TYPE_ARROW && dmg != 0 {
            true
        } else {
            dmg != 0 && delay != 0
        }
    }

    /// IsAmmo
    pub fn is_ammo(&self) -> bool {
        matches!(
            self.item.ItemType,
            item::ITEM_TYPE_ARROW | item::ITEM_TYPE_LARGE_THROWING | item::ITEM_TYPE_SMALL_THROWING
        )
    }

    /// GetCustomDataString: `key^value^` per entry, joined by `^`.
    pub fn custom_data_string(&self) -> String {
        let mut r = String::new();
        for (k, v) in &self.custom_data {
            if !r.is_empty() {
                r.push('^');
            }
            r.push_str(k);
            r.push('^');
            r.push_str(v);
            if !r.is_empty() {
                r.push('^');
            }
        }
        r
    }

    /// SetCustomDataString: pairs of a `^`-split (Strings::Split keeps empty parts).
    pub fn set_custom_data_string(&mut self, s: &str) {
        let parts: Vec<&str> = s.split('^').collect();
        for i in 0..parts.len() / 2 {
            self.custom_data
                .insert(parts[i * 2].to_string(), parts[i * 2 + 1].to_string());
        }
    }

    /// IsSlotAllowed
    pub fn is_slot_allowed(&self, slot_id: i16) -> bool {
        InventoryProfile::supports_containers(slot_id)
            || self.item.Slots & 1u32.wrapping_shl(slot_id as u32) != 0 // x86 masks the shift
            || slot_id > invslot::EQUIPMENT_END
    }

    /// IsDroppable (`fv_rule` = World:FVNoDropFlag)
    pub fn is_droppable(&self, recurse: bool, fv_rule: i32) -> bool {
        if self.attuned {
            return false;
        }
        if fv_rule == 1 && self.item.FVNoDrop == 0 {
            return true;
        }
        if self.item.NoDrop == 0 {
            return false;
        }
        !recurse
            || self
                .contents
                .values()
                .all(|c| c.is_droppable(recurse, fv_rule))
    }

    /// What a `trader` or parcel row, or an item made anew from its id, has no place for: custom data and
    /// an ornamentation that no augment gives. Such an item is not sold or sent (the C++ loses both).
    pub fn has_unrecorded(&self) -> bool {
        !self.custom_data.is_empty()
            // a load gives every item its own hero's forge model (shareddb.cpp:713), which a new one gets again
            || ((self.ornament_icon | self.ornament_idfile != 0
                || ![0, self.item.HerosForgeModel as u32].contains(&self.ornament_hero_model))
                && self.ornamentation_augment().is_none())
            || self.contents.values().any(|c| c.has_unrecorded())
    }

    /// `EQ::ItemInstance::GetOrnamentationAugment`: the first augment that is an ornamentation
    pub fn ornamentation_augment(&self) -> Option<&ItemInstance> {
        if !self.is_class_common() {
            return None;
        }
        (invaug::SOCKET_BEGIN as u8..=invaug::SOCKET_END as u8)
            .filter_map(|i| self.augment(i))
            .find(|a| is_ornamentation_augment(a))
    }

    /// `EQ::ItemInstance::UpdateOrnamentationInfo`: the icon, hero's forge model and weapon model of the
    /// ornamentation augment, else none
    pub fn update_ornamentation_info(&mut self) -> bool {
        if !self.is_class_common() {
            return false;
        }
        let found = self.ornamentation_augment().map(|a| {
            let file = crate::pod::cstr(&a.item.IDFile);
            let idfile = if file.len() > 2 {
                leading_uint(&file[2..])
            } else {
                0
            };
            (a.item.Icon, a.item.HerosForgeModel, idfile)
        });
        let (icon, hero, idfile) = found.unwrap_or((0, 0, 0));
        self.ornament_icon = icon;
        self.ornament_hero_model = hero;
        self.ornament_idfile = idfile;
        found.is_some()
    }

    /// GetOrnamentHeroModel(material_slot)
    pub fn ornament_hero_model(&self, material_slot: i32) -> u32 {
        match self.ornament_hero_model {
            0 => 0,
            m if m >= 1000 => m,
            m => m.wrapping_mul(100).wrapping_add(material_slot as u32),
        }
    }

    /// SetEvolveEquipped: equipping (re)starts the evolve timer, unequipping disables it
    pub fn set_evolve_equipped(&mut self, v: bool) {
        if !self.is_evolving() {
            return;
        }
        self.evolving.equipped = v;
        let delay = crate::evolving_items::delay_upon_equipping();
        match (&mut self.evolve_timer, v) {
            (None, true) => self.evolve_timer = Some(crate::timer::Timer::new(delay)),
            (Some(t), true) => t.set_timer(delay),
            (Some(t), false) => t.disable(),
            (None, false) => {}
        }
    }

    /// The RoF2 serialiser's view of this instance (eq-rof2 reads what SerializeItem reads).
    pub fn to_rof2(&self) -> eq_rof2::ItemInstance {
        // `SerializeItem` writes `inst->GetUnscaledItem()` (rof2.cpp:6443, the unscaled row): the client scales a charm file item
        // itself, from the charm file and `scaled_value`; the scaled copy the server keeps in `item` (all stats 0 at creation, no
        // charm file) is for its own math
        let mut r = eq_rof2::ItemInstance::new(**self.unscaled_item());
        r.serial_number = self.serial_number;
        r.charges = self.charges;
        r.price = self.price;
        r.merchant_slot = self.merchant_slot;
        r.merchant_count = self.merchant_count;
        r.attuned = self.attuned;
        r.scaling = self.scaling;
        r.exp = self.exp;
        r.ornament_icon = self.ornament_icon;
        r.ornament_idfile = self.ornament_idfile;
        r.ornament_hero_model = self.ornament_hero_model;
        r.recast_timestamp = self.recast_timestamp;
        r.evolve_unique_id = self.evolving.id;
        r.evolve_final_item_id = self.evolving.final_item_id;
        r.evolve_current_amount = self.evolving.current_amount;
        r.evolve_required_amount = crate::evolving_items::required_amount(self.id());
        if r.evolve_required_amount == 0 && self.evolving.progression > 0.0 {
            // an item the evolving-items cache does not know: recover it from the stored progression
            r.evolve_required_amount = (self.evolving.current_amount as f64 * 100.0
                / self.evolving.progression)
                .round() as i64;
        }
        r.evolve_activated = self.evolving.activated;
        r.contents = self
            .contents
            .iter()
            .map(|(k, v)| (*k, v.to_rof2()))
            .collect();
        r
    }
}

/// byFlagSetting
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByFlag {
    Ignore,
    Set,
    NotSet,
}

#[cfg(test)]
pub(crate) fn test_item(id: u32, f: impl FnOnce(&mut ItemData)) -> Arc<ItemData> {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    f(&mut d);
    Arc::new(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An item with a charm file goes to the client unscaled, with its charm file id and `scaled_value`, as `SerializeItem` writes
    /// `GetUnscaledItem()`; the server's own copy is the scaled one (stats 0, no charm file). Before, the client was sent the zeroed copy.
    #[test]
    fn a_charm_file_item_is_sent_unscaled() {
        let item = test_item(95790, |d| {
            d.CharmFileID = 8558;
            d.AC = 15;
            d.HP = 100;
            d.Mana = 100;
        });
        let mut serials = Serials::default();
        let mut inst = ItemInstance::create_base(item, 1, &mut serials);
        assert_eq!(
            (inst.item.AC, inst.item.HP, inst.item.CharmFileID),
            (0, 0, 0),
            "the server's scaled copy"
        );
        inst.exp = 5000;
        inst.scale_item();
        let hp = { inst.item.HP };
        assert_eq!(hp, 50, "scaled by the experience");
        let wire = inst.to_rof2();
        assert_eq!(
            (
                wire.item.AC,
                wire.item.HP,
                wire.item.Mana,
                wire.item.CharmFileID
            ),
            (15, 100, 100, 8558),
            "the client gets the item as the database has it"
        );
        assert!(wire.scaling);
        assert_eq!(wire.exp, 5000);
        // the header's scaled_value is exp / 100
        let mut w = eq_rof2::buf::W::grow();
        eq_rof2::item::serialize_item(&mut w, &wire, 23, 0, eq_rof2::item::ITEM_PACKET_MERCHANT)
            .unwrap();
        let out = w.into_vec();
        let at = core::mem::offset_of!(
            eq_rof2::structs::rof2::ItemSerializationHeader,
            scaled_value
        );
        assert_eq!(
            u32::from_le_bytes(out[at..at + 4].try_into().unwrap()),
            50,
            "scaled_value"
        );
    }

    #[test]
    fn serials_skip_known_guids_and_wrap() {
        let mut s = Serials::default();
        assert_eq!(s.next_serial(), 2);
        s.add_guid(3);
        s.add_guid(4);
        assert_eq!(s.next_serial(), 5);
        s.next = i32::MAX;
        assert_eq!(s.next_serial(), 1);
    }

    /// `GetOrnamentationAugment` / `UpdateOrnamentationInfo`: a plain augment (IT63) is not an ornament; an
    /// ornamentation type, another model or a hero's forge model is, and gives the item its look.
    #[test]
    fn an_ornamentation_augment_gives_the_item_its_look() {
        let mut s = Serials::default();
        let file = |d: &mut ItemData, f: &[u8]| {
            for (i, b) in f.iter().enumerate() {
                d.IDFile[i] = *b as i8;
            }
        };
        let mut sword = ItemInstance::create_base(test_item(1, |_| {}), 1, &mut s);
        let plain = ItemInstance::create_base(test_item(2, |d| file(d, b"IT63")), 1, &mut s);
        sword.put_augment(0, plain);
        assert!(sword.ornamentation_augment().is_none());
        assert!(!sword.update_ornamentation_info());
        let orn = ItemInstance::create_base(
            test_item(3, |d| {
                file(d, b"IT10651");
                d.Icon = 777;
                d.HerosForgeModel = 12;
            }),
            1,
            &mut s,
        );
        sword.put_augment(1, orn);
        assert_eq!(sword.ornamentation_augment().map(|a| a.item.ID), Some(3));
        assert!(sword.update_ornamentation_info());
        assert_eq!(
            (
                sword.ornament_icon,
                sword.ornament_hero_model,
                sword.ornament_idfile
            ),
            (777, 12, 10651)
        );
        sword.remove_augment(1);
        assert!(!sword.update_ornamentation_info());
        assert_eq!((sword.ornament_icon, sword.ornament_idfile), (0, 0));
        let typed = ItemInstance::create_base(
            test_item(4, |d| {
                file(d, b"IT63");
                d.AugType = 20;
            }),
            1,
            &mut s,
        );
        sword.put_augment(2, typed);
        assert_eq!(sword.ornamentation_augment().map(|a| a.item.ID), Some(4));
    }

    #[test]
    fn create_base_item_charges() {
        let mut s = Serials::default();
        let st = test_item(1, |d| d.Stackable = 1);
        assert_eq!(ItemInstance::create_base(st.clone(), 0, &mut s).charges, 1);
        assert_eq!(ItemInstance::create_base(st, -5, &mut s).charges, 1);
        let unl = test_item(2, |d| d.MaxCharges = -1);
        assert_eq!(ItemInstance::create_base(unl.clone(), 0, &mut s).charges, 1);
        assert_eq!(ItemInstance::create_base(unl, -1, &mut s).charges, -1);
    }

    #[test]
    fn custom_data_round_trip_like_cpp() {
        let mut s = Serials::default();
        let mut i = ItemInstance::new(test_item(1, |_| {}), 0, &mut s);
        i.set_custom_data_string("b^2^a^1^odd");
        assert_eq!(i.custom_data_string(), "a^1^^b^2^");
        i.set_custom_data_string("a^1^^b^2^");
        // "a","1","","b","2","" -> a=1, ""=b, 2=""
        assert_eq!(i.custom_data.get(""), Some(&"b".to_string()));
    }

    #[test]
    fn clear_by_flags_falls_through() {
        let mut s = Serials::default();
        let mut bag = ItemInstance::new(test_item(1, |d| d.ItemClass = 1), 0, &mut s);
        bag.put(
            0,
            ItemInstance::new(test_item(2, |d| d.NoDrop = 1), 0, &mut s),
        );
        bag.put(
            1,
            ItemInstance::new(test_item(3, |d| d.NoDrop = 0), 0, &mut s),
        );
        let mut b2 = bag.clone();
        b2.clear_by_flags(ByFlag::Set, ByFlag::Ignore);
        assert!(b2.contents.is_empty());
        bag.clear_by_flags(ByFlag::NotSet, ByFlag::Ignore);
        assert_eq!(bag.contents.keys().copied().collect::<Vec<_>>(), vec![1]);
    }
}
