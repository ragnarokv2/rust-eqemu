//! `RoF2::SerializeItem` and the item instance it reads.
//!
//! Item packets carry `EQ::ItemInstance*` pointers, not bytes, so the byte-level encoder needs a
//! resolver from those pointer values to [`ItemInstance`]s (the fields of `EQ::ItemInstance`
//! that SerializeItem reads, plus the raw `EQ::ItemData`).

use crate::Result;
use crate::buf::{W, field_str};
use crate::consts::eq as ec;
use crate::pod::{self, chars, zeroed};
use crate::slots::{server_to_rof2_corpse_slot, server_to_rof2_slot};
use crate::structs::{emu::ItemData, rof2};
use std::collections::BTreeMap;

#[derive(Clone)]
pub struct ItemInstance {
    /// `m_item` (GetUnscaledItem)
    pub item: Box<ItemData>,
    pub serial_number: i32,
    pub charges: i16,
    pub price: u32,
    pub merchant_slot: u32,
    pub merchant_count: i32,
    pub attuned: bool,
    pub scaling: bool,
    pub exp: u32,
    pub ornament_icon: u32,
    pub ornament_idfile: u32,
    pub ornament_hero_model: u32,
    pub recast_timestamp: u32,
    pub evolve_unique_id: u64,
    pub evolve_final_item_id: u32,
    /// `GetEvolveCurrentAmount()`
    pub evolve_current_amount: u64,
    /// `required_amount` of this item id in `EvolvingItemsManager`'s cache (0 when the id is not
    /// cached). SerializeItem derives the progress from it, as `CalculateEvolveProgression()` does.
    pub evolve_required_amount: i64,
    pub evolve_activated: bool,
    /// `m_contents` (bag slot -> item)
    pub contents: BTreeMap<u8, ItemInstance>,
}

impl ItemInstance {
    pub fn new(item: ItemData) -> ItemInstance {
        ItemInstance {
            item: Box::new(item),
            serial_number: 0,
            charges: 0,
            price: 0,
            merchant_slot: 0,
            merchant_count: 0,
            attuned: false,
            scaling: false,
            exp: 0,
            ornament_icon: 0,
            ornament_idfile: 0,
            ornament_hero_model: 0,
            recast_timestamp: 0,
            evolve_unique_id: 0,
            evolve_final_item_id: 0,
            evolve_current_amount: 0,
            evolve_required_amount: 0,
            evolve_activated: false,
            contents: BTreeMap::new(),
        }
    }
    /// `EvolvingItemsManager::CalculateProgression(current_amount, item_id)`
    fn evolve_progression(&self) -> f64 {
        if self.evolve_required_amount > 0 {
            self.evolve_current_amount as f64 / self.evolve_required_amount as f64 * 100.0
        } else {
            0.0
        }
    }
    fn stackable(&self) -> bool {
        self.item.Stackable != 0
    }
    fn ornament_hero_model(&self, material_slot: i32) -> u32 {
        match self.ornament_hero_model {
            0 => 0,
            m if m >= 1000 => m,
            m => (m.wrapping_mul(100)).wrapping_add(material_slot as u32),
        }
    }
}

/// Maps the `EQ::ItemInstance*` values found in item packets to instances.
pub trait ItemResolver {
    fn resolve(&self, ptr: u64) -> Option<&ItemInstance>;
}

impl ItemResolver for std::collections::HashMap<u64, ItemInstance> {
    fn resolve(&self, ptr: u64) -> Option<&ItemInstance> {
        self.get(&ptr)
    }
}

/// `EQ::InventoryProfile::CalcMaterialFromSlot` (returns uint8; textures::materialInvalid = 255)
fn calc_material_from_slot(slot: i16) -> u8 {
    match slot {
        2 => 0,   // head
        17 => 1,  // chest
        7 => 2,   // arms
        9 => 3,   // wrist1
        12 => 4,  // hands
        18 => 5,  // legs
        19 => 6,  // feet
        13 => 7,  // primary
        14 => 8,  // secondary
        _ => 255, // materialInvalid
    }
}

pub const ITEM_PACKET_LOOT: i32 = ec::ItemPacketLoot;
pub const ITEM_PACKET_PARCEL: i32 = ec::ItemPacketParcel;
pub const ITEM_PACKET_INVALID: i32 = ec::ItemPacketInvalid;
pub const ITEM_PACKET_MERCHANT: i32 = ec::ItemPacketMerchant;

fn cstr(w: &mut W, a: &[i8]) -> Result<()> {
    w.bytes(field_str(chars(a)))?;
    w.u8(0)
}

/// `RoF2::SerializeItem(ob, inst, slot_id_in, depth, packet_type)`
pub fn serialize_item(
    w: &mut W,
    inst: &ItemInstance,
    slot_id_in: i16,
    depth: u8,
    packet_type: i32,
) -> Result<()> {
    let item = &*inst.item;
    let mut hdr: rof2::ItemSerializationHeader = zeroed();
    let serial = format!("{:016}", inst.serial_number);
    crate::buf::strncpy_from(
        crate::pod::chars_mut(&mut hdr.unknown000),
        serial.as_bytes(),
    );
    hdr.unknown000[16] = 0;

    hdr.stacksize = 1;
    if item.ID == ec::PARCEL_MONEY_ITEM_ID as u32 {
        hdr.stacksize = inst.price;
    } else if inst.stackable() {
        hdr.stacksize = inst.charges as i32 as u32;
    }
    let slot = if packet_type == ITEM_PACKET_LOOT {
        server_to_rof2_corpse_slot(slot_id_in as i32 as u32)
    } else {
        server_to_rof2_slot(slot_id_in as i32 as u32)
    };
    let ms = inst.merchant_slot != 0;
    hdr.slot_type = if ms {
        crate::consts::rof2::invtype::typeMerchant as u8
    } else {
        slot.Type as u8
    };
    hdr.main_slot = if ms {
        inst.merchant_slot as u16
    } else {
        slot.Slot as u16
    };
    hdr.sub_slot = if ms { 0xffff } else { slot.SubIndex as u16 };
    hdr.aug_slot = if ms { 0xffff } else { slot.AugIndex as u16 };
    hdr.price = inst.price;
    hdr.merchant_slot = if ms { inst.merchant_count as u32 } else { 1 };
    hdr.scaled_value = if inst.scaling { inst.exp / 100 } else { 0 };
    hdr.instance_id = if ms {
        inst.merchant_slot
    } else {
        inst.serial_number as u32
    };
    hdr.parcel_item_id = if packet_type == ITEM_PACKET_PARCEL {
        item.ID
    } else {
        0
    };
    if item.EvolvingItem != 0
        && packet_type != ITEM_PACKET_PARCEL
        && packet_type != ITEM_PACKET_MERCHANT
    {
        hdr.instance_id = inst.evolve_unique_id as u32;
        hdr.parcel_item_id = (inst.evolve_unique_id >> 32) as u32;
    }
    hdr.last_cast_time = inst.recast_timestamp;
    hdr.charges = if inst.stackable() {
        (item.MaxCharges != 0) as u32
    } else if inst.charges > 254 {
        0xFFFF_FFFF
    } else {
        inst.charges as i32 as u32
    };
    hdr.inst_nodrop = inst.attuned as u32;
    hdr.isEvolving = item.EvolvingItem;
    w.bytes(pod::bytes(&hdr))?;

    if item.EvolvingItem > 0 {
        let mut evo: rof2::EvolvingItem_Struct = zeroed();
        evo.final_item_id = inst.evolve_final_item_id;
        evo.evolve_level = item.EvolvingLevel as i32;
        evo.progress = inst.evolve_progression();
        evo.activated = inst.evolve_activated as u8;
        evo.evolve_max_level = item.EvolvingMax as i32;
        // unknown005[4] is uninitialised stack in the C++; we send zeros
        w.bytes(pod::bytes(&evo))?;
    }

    let mut hero_model = 0;
    if inst.ornament_idfile != 0 {
        hero_model = inst.ornament_hero_model(calc_material_from_slot(slot_id_in) as i32);
        let tmp = format!("IT{}", inst.ornament_idfile as i32);
        w.cstr(tmp.as_bytes())?;
        w.cstr(tmp.as_bytes())?;
    } else {
        w.bytes(&[0, 0])?;
    }

    let mut hdrf: rof2::ItemSerializationHeaderFinish = zeroed();
    hdrf.ornamentIcon = inst.ornament_icon;
    hdrf.unknowna1 = -1;
    hdrf.ornamentHeroModel = hero_model;
    hdrf.unknowna4 = -1;
    hdrf.ItemClass = item.ItemClass;
    w.bytes(pod::bytes(&hdrf))?;

    if !field_str(chars(&item.Name)).is_empty() {
        cstr(w, &item.Name)?;
    }
    cstr(w, &item.Lore)?;
    cstr(w, &item.IDFile)?;
    w.u8(0)?;

    let mut ibs: rof2::ItemBodyStruct = zeroed();
    ibs.id = item.ID;
    ibs.weight = item.Weight;
    ibs.norent = item.NoRent;
    ibs.nodrop = item.NoDrop;
    ibs.attune = item.Attuneable;
    ibs.size = item.Size;
    ibs.slots = item.Slots;
    ibs.price = item.Price;
    ibs.icon = item.Icon;
    ibs.unknown1 = 1;
    ibs.unknown2 = 1;
    ibs.BenefitFlag = item.BenefitFlag as u32;
    ibs.tradeskills = item.Tradeskills;
    (ibs.CR, ibs.DR, ibs.PR, ibs.MR, ibs.FR) = (item.CR, item.DR, item.PR, item.MR, item.FR);
    ibs.SVCorruption = item.SVCorruption as i8;
    (
        ibs.AStr, ibs.ASta, ibs.AAgi, ibs.ADex, ibs.ACha, ibs.AInt, ibs.AWis,
    ) = (
        item.AStr, item.ASta, item.AAgi, item.ADex, item.ACha, item.AInt, item.AWis,
    );
    ibs.HP = item.HP;
    ibs.Mana = item.Mana;
    ibs.Endur = item.Endur as u32;
    ibs.AC = item.AC;
    ibs.regen = item.Regen;
    ibs.mana_regen = item.ManaRegen;
    ibs.end_regen = item.EnduranceRegen;
    ibs.Classes = item.Classes;
    ibs.Races = item.Races;
    ibs.Deity = item.Deity;
    ibs.SkillModValue = item.SkillModValue;
    ibs.SkillModMax = item.SkillModMax;
    ibs.SkillModType = item.SkillModType as i8 as i32;
    ibs.SkillModExtra = 0;
    ibs.BaneDmgRace = item.BaneDmgRace;
    ibs.BaneDmgBody = item.BaneDmgBody;
    ibs.BaneDmgRaceAmt = item.BaneDmgRaceAmt;
    ibs.BaneDmgAmt = item.BaneDmgAmt;
    ibs.Magic = item.Magic;
    ibs.CastTime_ = item.CastTime_;
    ibs.ReqLevel = item.ReqLevel.min(100) as u32;
    ibs.RecLevel = item.RecLevel.min(100) as u32;
    ibs.RecSkill = item.RecSkill as u32;
    ibs.BardType = item.BardType;
    ibs.BardValue = item.BardValue;
    ibs.Light = item.Light as u8;
    ibs.Delay = item.Delay;
    ibs.ElemDmgType = item.ElemDmgType;
    ibs.ElemDmgAmt = item.ElemDmgAmt;
    ibs.Range = item.Range;
    ibs.Damage = item.Damage;
    ibs.Color = item.Color;
    ibs.Prestige = 0;
    ibs.ItemType = item.ItemType;
    ibs.Material = item.Material as u32;
    ibs.EliteMaterial = item.EliteMaterial;
    ibs.HerosForgeModel = item.HerosForgeModel;
    ibs.SellRate = item.SellRate;
    ibs.CombatEffects = item.CombatEffects as i32;
    ibs.Shielding = item.Shielding as i32;
    ibs.StunResist = item.StunResist as i32;
    ibs.StrikeThrough = item.StrikeThrough as i32;
    ibs.ExtraDmgSkill = item.ExtraDmgSkill;
    ibs.ExtraDmgAmt = item.ExtraDmgAmt;
    ibs.SpellShield = item.SpellShield as i32;
    ibs.Avoidance = item.Avoidance as i32;
    ibs.Accuracy = item.Accuracy as i32;
    ibs.CharmFileID = item.CharmFileID;
    ibs.FactionAmt1 = item.FactionAmt1;
    ibs.FactionMod1 = item.FactionMod1 as u32;
    ibs.FactionAmt2 = item.FactionAmt2;
    ibs.FactionMod2 = item.FactionMod2 as u32;
    ibs.FactionAmt3 = item.FactionAmt3;
    ibs.FactionMod3 = item.FactionMod3 as u32;
    ibs.FactionAmt4 = item.FactionAmt4;
    ibs.FactionMod4 = item.FactionMod4 as u32;
    for e in crate::extensions() {
        (e.item_fixup)(inst, &mut ibs);
    }
    w.bytes(pod::bytes(&ibs))?;
    cstr(w, &item.CharmFile)?;

    let mut isbs: rof2::ItemSecondaryBodyStruct = zeroed();
    isbs.augtype = item.AugType;
    isbs.augrestrict2 = -1;
    isbs.augrestrict = item.AugRestrict;
    for i in 0..6 {
        isbs.augslots[i].r#type = item.AugSlotType[i] as u32;
        isbs.augslots[i].visible = item.AugSlotVisible[i];
        isbs.augslots[i].unknown = item.AugSlotUnk2[i];
    }
    isbs.ldonpoint_type = item.PointType;
    isbs.ldontheme = item.LDoNTheme;
    isbs.ldonprice = item.LDoNPrice;
    isbs.ldonsellbackrate = item.LDoNSellBackRate;
    isbs.ldonsold = item.LDoNSold;
    isbs.bagtype = item.BagType;
    isbs.bagslots = item.BagSlots;
    isbs.bagsize = item.BagSize;
    isbs.wreduction = item.BagWR;
    isbs.book = item.Book;
    isbs.booktype = item.BookType as u8;
    w.bytes(pod::bytes(&isbs))?;
    cstr(w, &item.Filename)?;

    let mut itbs: rof2::ItemTertiaryBodyStruct = zeroed();
    itbs.loregroup = item.LoreGroup;
    itbs.artifact = item.ArtifactFlag;
    itbs.summonedflag = item.SummonedFlag;
    itbs.favor = item.Favor;
    itbs.fvnodrop = item.FVNoDrop;
    itbs.dotshield = item.DotShielding;
    itbs.atk = item.Attack;
    itbs.haste = item.Haste;
    itbs.damage_shield = item.DamageShield;
    itbs.guildfavor = item.GuildFavor;
    itbs.augdistil = item.AugDistiller;
    itbs.unknown3 = -1;
    itbs.no_pet = item.NoPet;
    itbs.potion_belt_enabled = item.PotionBelt;
    itbs.potion_belt_slots = item.PotionBeltSlots as u32;
    itbs.stacksize = if item.ID == ec::PARCEL_MONEY_ITEM_ID as u32 {
        0x7FFF_FFFF
    } else if inst.stackable() {
        item.StackSize as i32 as u32
    } else {
        0
    };
    itbs.no_transfer = item.NoTransfer;
    itbs.expendablearrow = item.ExpendableArrow;
    if item.ItemType == ec::item::ItemTypeFishingPole && item.SubType == 0 {
        itbs.expendablearrow = 1;
    }
    w.bytes(pod::bytes(&itbs))?;

    let mut ices: rof2::ClickEffectStruct = zeroed();
    ices.effect = item.Click.Effect;
    ices.level2 = item.Click.Level2;
    ices.r#type = item.Click.Type as u32;
    ices.level = item.Click.Level;
    ices.max_charges = item.MaxCharges as i32;
    ices.cast_time = item.CastTime as i32;
    ices.recast = item.RecastDelay;
    ices.recast_type = item.RecastType;
    w.bytes(pod::bytes(&ices))?;
    cstr(w, &item.ClickName)?;
    w.u32(0)?;

    let mut ipes: rof2::ProcEffectStruct = zeroed();
    ipes.effect = item.Proc.Effect;
    ipes.level2 = item.Proc.Level2;
    ipes.r#type = item.Proc.Type as u32;
    ipes.level = item.Proc.Level;
    ipes.procrate = item.ProcRate as u32;
    w.bytes(pod::bytes(&ipes))?;
    cstr(w, &item.ProcName)?;
    w.u32(0)?;

    for (e, name) in [
        (item.Worn, Some(&item.WornName[..])),
        (item.Focus, Some(&item.FocusName[..])),
        (item.Scroll, Some(&item.ScrollName[..])),
        (item.Bard, None),
    ] {
        let mut s: rof2::WornEffectStruct = zeroed();
        s.effect = e.Effect;
        s.level2 = e.Level2;
        s.r#type = e.Type as u32;
        s.level = e.Level;
        w.bytes(pod::bytes(&s))?;
        match name {
            Some(n) => cstr(w, n)?,
            None => w.u8(0)?, // BardName is never sent
        }
        w.u32(0)?;
    }

    let mut iq: rof2::ItemQuaternaryBodyStruct = zeroed();
    iq.scriptfileid = item.ScriptFileID;
    iq.quest_item = item.QuestItemFlag;
    iq.Purity = item.Purity;
    iq.BackstabDmg = item.BackstabDmg;
    iq.DSMitigation = item.DSMitigation;
    (
        iq.HeroicStr,
        iq.HeroicInt,
        iq.HeroicWis,
        iq.HeroicAgi,
        iq.HeroicDex,
        iq.HeroicSta,
        iq.HeroicCha,
    ) = (
        item.HeroicStr,
        item.HeroicInt,
        item.HeroicWis,
        item.HeroicAgi,
        item.HeroicDex,
        item.HeroicSta,
        item.HeroicCha,
    );
    (
        iq.HeroicMR,
        iq.HeroicFR,
        iq.HeroicCR,
        iq.HeroicDR,
        iq.HeroicPR,
        iq.HeroicSVCorrup,
    ) = (
        item.HeroicMR,
        item.HeroicFR,
        item.HeroicCR,
        item.HeroicDR,
        item.HeroicPR,
        item.HeroicSVCorrup,
    );
    iq.HealAmt = item.HealAmt;
    iq.SpellDmg = item.SpellDmg;
    iq.Clairvoyance = item.Clairvoyance as i32;
    iq.SubType = item.SubType;
    iq.Placeable = crate::extensions().iter().any(|e| (e.placeable)(item.ID)) as u8; // rof2.cpp sends 0
    iq.unknown28 = 0xFFFF_FFFF;
    iq.unknown29 = if packet_type == ITEM_PACKET_INVALID {
        0xFF
    } else {
        0
    };
    iq.unknown30 = 0xFFFF_FFFF;
    iq.unknown39 = (packet_type != ITEM_PACKET_INVALID) as u8;
    w.bytes(pod::bytes(&iq))?;

    let count_pos = w.pos;
    w.u32(0)?;
    use ec::{invbag as b, invslot as s};
    let sub_slot: i16 = if (s::GENERAL_BEGIN..=s::GENERAL_END).contains(&slot_id_in) {
        b::GENERAL_BAGS_BEGIN
            .wrapping_add((slot_id_in - s::GENERAL_BEGIN).wrapping_mul(b::SLOT_COUNT))
    } else if slot_id_in == s::slotCursor {
        b::CURSOR_BAG_BEGIN
    } else if (s::BANK_BEGIN..=s::BANK_END).contains(&slot_id_in) {
        b::BANK_BAGS_BEGIN.wrapping_add((slot_id_in - s::BANK_BEGIN).wrapping_mul(b::SLOT_COUNT))
    } else if (s::SHARED_BANK_BEGIN..=s::SHARED_BANK_END).contains(&slot_id_in) {
        b::SHARED_BANK_BAGS_BEGIN
            .wrapping_add((slot_id_in - s::SHARED_BANK_BEGIN).wrapping_mul(b::SLOT_COUNT))
    } else {
        slot_id_in
    };
    if sub_slot != b::SLOT_INVALID {
        let mut n = 0u32;
        for index in b::SLOT_BEGIN as u32..=b::SLOT_END as u32 {
            let Some(sub) = inst.contents.get(&(index as u8)) else {
                continue;
            };
            w.u32(index)?;
            serialize_item(w, sub, sub_slot, depth.wrapping_add(1), packet_type)?;
            n += 1;
        }
        if n != 0 {
            w.overwrite(count_pos, &n.to_le_bytes())?;
        }
    }
    Ok(())
}

/// Convenience: one item serialised into a fresh buffer.
pub fn serialize(inst: &ItemInstance, slot_id: i16, packet_type: i32) -> Result<Vec<u8>> {
    let mut w = W::grow();
    serialize_item(&mut w, inst, slot_id, 0, packet_type)?;
    Ok(w.into_vec())
}
