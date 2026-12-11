//! Generated from upstream lua_item.cpp by the W4 audit: the `Lua_Item` getters over `ItemData`.
use crate::item_data::ItemData;
use eq_quest_lua::ItemVal;

fn cstr_latin1(b: &[i8]) -> String {
    let bytes: Vec<u8> = b
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    eq_db_repos::latin1_decode(&bytes)
}

/// `Lua_Item::<name>` of an item (None = not an upstream getter).
pub(crate) fn item_field(d: &ItemData, name: &str) -> Option<ItemVal> {
    use ItemVal::*;
    // `AugSlotType:3` and `IsEquipable:race:class`: the calls that carry an argument
    if let Some((base, arg)) = name.split_once(':') {
        let n = |s: &str| s.parse::<usize>().ok();
        return match base {
            "AugSlotType" => n(arg)
                .and_then(|i| { d.AugSlotType }.get(i).copied())
                .map(|v| Int(i64::from(v))),
            "AugSlotUnk2" => n(arg)
                .and_then(|i| { d.AugSlotUnk2 }.get(i).copied())
                .map(|v| Int(i64::from(v))),
            "AugSlotVisible" => n(arg)
                .and_then(|i| { d.AugSlotVisible }.get(i).copied())
                .map(|v| Int(i64::from(v))),
            "IsEquipable" => {
                let (r, c) = arg.split_once(':')?;
                Some(Bool(
                    { d.Slots } != 0
                        && crate::item_data::ItemDataExt::is_equipable(
                            d,
                            r.parse().ok()?,
                            c.parse().ok()?,
                        ),
                ))
            }
            // IsEquipable(slot_id): ItemInstance::is_equipable_slot with the stock slot mask
            "IsEquipableSlot" => {
                let slot: i16 = arg.parse().ok()?;
                Some(Bool(
                    { d.Slots } != 0
                        && (crate::inventory_profile::invslot::EQUIPMENT_BEGIN
                            ..=crate::inventory_profile::invslot::EQUIPMENT_END)
                            .contains(&slot)
                        && { d.Slots } & (1u32 << slot) != 0,
                ))
            }
            _ => None,
        };
    }
    Some(match name {
        "EvolvingItem" => Int(i64::from({ d.EvolvingItem })),
        "EvolvingID" => Int(i64::from({ d.EvolvingID })),
        "EvolvingLevel" => Int(i64::from({ d.EvolvingLevel })),
        "EvolvingMax" => Int(i64::from({ d.EvolvingMax })),
        "AAgi" => Int(i64::from({ d.AAgi })),
        "AC" => Int(i64::from({ d.AC })),
        "ACha" => Int(i64::from({ d.ACha })),
        "ADex" => Int(i64::from({ d.ADex })),
        "AInt" => Int(i64::from({ d.AInt })),
        "ASta" => Int(i64::from({ d.ASta })),
        "AStr" => Int(i64::from({ d.AStr })),
        "AWis" => Int(i64::from({ d.AWis })),
        "Accuracy" => Int(i64::from({ d.Accuracy })),
        "ArtifactFlag" => Bool({ d.ArtifactFlag } != 0),
        "Attack" => Int(i64::from({ d.Attack })),
        "Attuneable" => Bool({ d.Attuneable } != 0),
        "AugDistiller" => Int(i64::from({ d.AugDistiller })),
        "AugRestrict" => Int(i64::from({ d.AugRestrict })),
        "AugType" => Int(i64::from({ d.AugType })),
        "Avoidance" => Int(i64::from({ d.Avoidance })),
        "BackstabDmg" => Int(i64::from({ d.BackstabDmg })),
        "BagSize" => Int(i64::from({ d.BagSize })),
        "BagSlots" => Int(i64::from({ d.BagSlots })),
        "BagType" => Int(i64::from({ d.BagType })),
        "BagWR" => Int(i64::from({ d.BagWR })),
        "BaneDmgAmt" => Int(i64::from({ d.BaneDmgAmt })),
        "BaneDmgBody" => Int(i64::from({ d.BaneDmgBody })),
        "BaneDmgRace" => Int(i64::from({ d.BaneDmgRace })),
        "BaneDmgRaceAmt" => Int(i64::from({ d.BaneDmgRaceAmt })),
        "BardType" => Int(i64::from({ d.BardType })),
        "BardValue" => Int(i64::from({ d.BardValue })),
        "Bard_Effect" => Int(i64::from({ d.Bard.Effect })),
        "Bard_Level" => Int(i64::from({ d.Bard.Level })),
        "Bard_Level2" => Int(i64::from({ d.Bard.Level2 })),
        "Bard_Type" => Int(i64::from({ d.Bard.Type })),
        "BenefitFlag" => Bool({ d.BenefitFlag } != 0),
        "Book" => Int(i64::from({ d.Book })),
        "BookType" => Int(i64::from({ d.BookType })),
        "CR" => Int(i64::from({ d.CR })),
        "CastTime" => Int(i64::from({ d.CastTime })),
        "CastTime_" => Int(i64::from({ d.CastTime_ })),
        "CharmFile" => Str(cstr_latin1(&d.CharmFile)),
        "CharmFileID" => Int(i64::from({ d.CharmFileID })),
        "Clairvoyance" => Int(i64::from({ d.Clairvoyance })),
        "Classes" => Int(i64::from({ d.Classes })),
        "ClickName" => Str(cstr_latin1(&d.ClickName)),
        "Click_Effect" => Int(i64::from({ d.Click.Effect })),
        "Click_Level" => Int(i64::from({ d.Click.Level })),
        "Click_Level2" => Int(i64::from({ d.Click.Level2 })),
        "Click_Type" => Int(i64::from({ d.Click.Type })),
        "Color" => Int(i64::from({ d.Color })),
        "CombatEffects" => Int(i64::from({ d.CombatEffects })),
        "Comment" => Str(cstr_latin1(&d.Comment)),
        "DR" => Int(i64::from({ d.DR })),
        "DSMitigation" => Int(i64::from({ d.DSMitigation })),
        "Damage" => Int(i64::from({ d.Damage })),
        "DamageShield" => Int(i64::from({ d.DamageShield })),
        "Deity" => Int(i64::from({ d.Deity })),
        "Delay" => Int(i64::from({ d.Delay })),
        "DotShielding" => Int(i64::from({ d.DotShielding })),
        "ElemDmgAmt" => Int(i64::from({ d.ElemDmgAmt })),
        "ElemDmgType" => Int(i64::from({ d.ElemDmgType })),
        "EliteMaterial" => Int(i64::from({ d.EliteMaterial })),
        "Endur" => Int(i64::from({ d.Endur })),
        "EnduranceRegen" => Int(i64::from({ d.EnduranceRegen })),
        "ExpendableArrow" => Int(i64::from({ d.ExpendableArrow })),
        "ExtraDmgAmt" => Int(i64::from({ d.ExtraDmgAmt })),
        "ExtraDmgSkill" => Int(i64::from({ d.ExtraDmgSkill })),
        "FR" => Int(i64::from({ d.FR })),
        "FVNoDrop" => Int(i64::from({ d.FVNoDrop })),
        "FactionAmt1" => Int(i64::from({ d.FactionAmt1 })),
        "FactionAmt2" => Int(i64::from({ d.FactionAmt2 })),
        "FactionAmt3" => Int(i64::from({ d.FactionAmt3 })),
        "FactionAmt4" => Int(i64::from({ d.FactionAmt4 })),
        "FactionMod1" => Int(i64::from({ d.FactionMod1 })),
        "FactionMod2" => Int(i64::from({ d.FactionMod2 })),
        "FactionMod3" => Int(i64::from({ d.FactionMod3 })),
        "FactionMod4" => Int(i64::from({ d.FactionMod4 })),
        "Favor" => Int(i64::from({ d.Favor })),
        "Filename" => Str(cstr_latin1(&d.Filename)),
        "FocusName" => Str(cstr_latin1(&d.FocusName)),
        "Focus_Effect" => Int(i64::from({ d.Focus.Effect })),
        "Focus_Level" => Int(i64::from({ d.Focus.Level })),
        "Focus_Level2" => Int(i64::from({ d.Focus.Level2 })),
        "Focus_Type" => Int(i64::from({ d.Focus.Type })),
        // ItemData::Fulfilment: no item load sets it, so it reads 0
        "Fulfilment" => Int(0),
        "GuildFavor" => Int(i64::from({ d.GuildFavor })),
        "HP" => Int(i64::from({ d.HP })),
        "Haste" => Int(i64::from({ d.Haste })),
        "HealAmt" => Int(i64::from({ d.HealAmt })),
        "HeroicAgi" => Int(i64::from({ d.HeroicAgi })),
        "HeroicCR" => Int(i64::from({ d.HeroicCR })),
        "HeroicCha" => Int(i64::from({ d.HeroicCha })),
        "HeroicDR" => Int(i64::from({ d.HeroicDR })),
        "HeroicDex" => Int(i64::from({ d.HeroicDex })),
        "HeroicFR" => Int(i64::from({ d.HeroicFR })),
        "HeroicInt" => Int(i64::from({ d.HeroicInt })),
        "HeroicMR" => Int(i64::from({ d.HeroicMR })),
        "HeroicPR" => Int(i64::from({ d.HeroicPR })),
        "HeroicSVCorrup" => Int(i64::from({ d.HeroicSVCorrup })),
        "HeroicSta" => Int(i64::from({ d.HeroicSta })),
        "HeroicStr" => Int(i64::from({ d.HeroicStr })),
        "HeroicWis" => Int(i64::from({ d.HeroicWis })),
        "ID" => Int(i64::from({ d.ID })),
        "IDFile" => Str(cstr_latin1(&d.IDFile)),
        "Icon" => Int(i64::from({ d.Icon })),
        "ItemClass" => Int(i64::from({ d.ItemClass })),
        "ItemType" => Int(i64::from({ d.ItemType })),
        "LDoNPrice" => Int(i64::from({ d.LDoNPrice })),
        "LDoNSellBackRate" => Int(i64::from({ d.LDoNSellBackRate })),
        "LDoNSold" => Int(i64::from({ d.LDoNSold })),
        "LDoNTheme" => Int(i64::from({ d.LDoNTheme })),
        "Light" => Int(i64::from({ d.Light })),
        "Lore" => Str(cstr_latin1(&d.Lore)),
        "LoreFlag" => Bool({ d.LoreFlag } != 0),
        "LoreGroup" => Int(i64::from({ d.LoreGroup })),
        "MR" => Int(i64::from({ d.MR })),
        "Magic" => Bool({ d.Magic } != 0),
        "Mana" => Int(i64::from({ d.Mana })),
        "ManaRegen" => Int(i64::from({ d.ManaRegen })),
        "Material" => Int(i64::from({ d.Material })),
        "MaxCharges" => Int(i64::from({ d.MaxCharges })),
        "MinStatus" => Int(i64::from({ d.MinStatus })),
        "Name" => Str(cstr_latin1(&d.Name)),
        "NoDrop" => Int(i64::from({ d.NoDrop })),
        "NoPet" => Bool({ d.NoPet } != 0),
        "NoRent" => Int(i64::from({ d.NoRent })),
        "NoTransfer" => Bool({ d.NoTransfer } != 0),
        "PR" => Int(i64::from({ d.PR })),
        "PendingLoreFlag" => Bool({ d.PendingLoreFlag } != 0),
        "PointType" => Int(i64::from({ d.PointType })),
        "PotionBelt" => Bool({ d.PotionBelt } != 0),
        "PotionBeltSlots" => Int(i64::from({ d.PotionBeltSlots })),
        "Price" => Int(i64::from({ d.Price })),
        "ProcName" => Str(cstr_latin1(&d.ProcName)),
        "ProcRate" => Int(i64::from({ d.ProcRate })),
        "Proc_Effect" => Int(i64::from({ d.Proc.Effect })),
        "Proc_Level" => Int(i64::from({ d.Proc.Level })),
        "Proc_Level2" => Int(i64::from({ d.Proc.Level2 })),
        "Proc_Type" => Int(i64::from({ d.Proc.Type })),
        "Purity" => Int(i64::from({ d.Purity })),
        "QuestItemFlag" => Bool({ d.QuestItemFlag } != 0),
        "Races" => Int(i64::from({ d.Races })),
        "Range" => Int(i64::from({ d.Range })),
        "RecLevel" => Int(i64::from({ d.RecLevel })),
        "RecSkill" => Int(i64::from({ d.RecSkill })),
        "RecastDelay" => Int(i64::from({ d.RecastDelay })),
        "RecastType" => Int(i64::from({ d.RecastType })),
        "Regen" => Int(i64::from({ d.Regen })),
        "ReqLevel" => Int(i64::from({ d.ReqLevel })),
        "SVCorruption" => Int(i64::from({ d.SVCorruption })),
        "ScriptFileID" => Int(i64::from({ d.ScriptFileID })),
        "ScrollName" => Str(cstr_latin1(&d.ScrollName)),
        "Scroll_Effect" => Int(i64::from({ d.Scroll.Effect })),
        "Scroll_Level" => Int(i64::from({ d.Scroll.Level })),
        "Scroll_Level2" => Int(i64::from({ d.Scroll.Level2 })),
        "Scroll_Type" => Int(i64::from({ d.Scroll.Type })),
        "SellRate" => Float(f64::from({ d.SellRate })),
        "Shielding" => Int(i64::from({ d.Shielding })),
        "Size" => Int(i64::from({ d.Size })),
        "SkillModType" => Int(i64::from({ d.SkillModType })),
        "SkillModValue" => Int(i64::from({ d.SkillModValue })),
        "Slots" => Int(i64::from({ d.Slots })),
        "SpellDmg" => Int(i64::from({ d.SpellDmg })),
        "SpellShield" => Int(i64::from({ d.SpellShield })),
        "StackSize" => Int(i64::from({ d.StackSize })),
        "Stackable" => Bool({ d.Stackable } != 0),
        "StrikeThrough" => Int(i64::from({ d.StrikeThrough })),
        "StunResist" => Int(i64::from({ d.StunResist })),
        "SummonedFlag" => Bool({ d.SummonedFlag } != 0),
        "Tradeskills" => Bool({ d.Tradeskills } != 0),
        "Weight" => Int(i64::from({ d.Weight })),
        "WornName" => Str(cstr_latin1(&d.WornName)),
        "Worn_Effect" => Int(i64::from({ d.Worn.Effect })),
        "Worn_Level" => Int(i64::from({ d.Worn.Level })),
        "Worn_Level2" => Int(i64::from({ d.Worn.Level2 })),
        "Worn_Type" => Int(i64::from({ d.Worn.Type })),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_instance::test_item;

    #[test]
    fn the_calls_with_an_argument_and_the_evolving_columns() {
        let d = test_item(78, |d| {
            d.AugSlotType[1] = 7;
            d.AugSlotVisible[2] = 1;
            d.EvolvingMax = 9;
            d.Slots = 0x7f_ffff;
            d.Races = 0xffff;
            d.Classes = 0xffff;
        });
        assert_eq!(item_field(&d, "AugSlotType:1"), Some(ItemVal::Int(7)));
        assert_eq!(item_field(&d, "AugSlotType:6"), None);
        assert_eq!(item_field(&d, "AugSlotVisible:2"), Some(ItemVal::Int(1)));
        assert_eq!(item_field(&d, "EvolvingMax"), Some(ItemVal::Int(9)));
        assert_eq!(item_field(&d, "IsEquipable:1:1"), Some(ItemVal::Bool(true)));
        // IsEquipable(slot_id): slot 13 is in the mask, 14 is not, 22 is past the equipment slots
        let slotted = test_item(80, |d| d.Slots = 1 << 13);
        assert_eq!(
            item_field(&slotted, "IsEquipableSlot:13"),
            Some(ItemVal::Bool(true))
        );
        assert_eq!(
            item_field(&slotted, "IsEquipableSlot:14"),
            Some(ItemVal::Bool(false))
        );
        assert_eq!(
            item_field(&slotted, "IsEquipableSlot:-1"),
            Some(ItemVal::Bool(false))
        );
        let none = test_item(79, |d| d.Slots = 0);
        assert_eq!(
            item_field(&none, "IsEquipable:1:1"),
            Some(ItemVal::Bool(false))
        );
    }

    #[test]
    fn the_getters_read_the_item_data() {
        let d = test_item(77, |d| {
            d.AC = 12;
            d.Magic = 1;
            d.Click.Effect = 4000;
            d.Worn.Type = 3;
            d.Name[..4].copy_from_slice(&[b'R' as i8, b'i' as i8, b'n' as i8, b'g' as i8]);
        });
        assert_eq!(item_field(&d, "ID"), Some(ItemVal::Int(77)));
        assert_eq!(item_field(&d, "AC"), Some(ItemVal::Int(12)));
        assert_eq!(item_field(&d, "Magic"), Some(ItemVal::Bool(true)));
        assert_eq!(item_field(&d, "Name"), Some(ItemVal::Str("Ring".into())));
        assert_eq!(item_field(&d, "Click_Effect"), Some(ItemVal::Int(4000)));
        assert_eq!(item_field(&d, "Worn_Type"), Some(ItemVal::Int(3)));
        assert_eq!(item_field(&d, "Bogus"), None);
    }

    /// Item:Fulfilment reads 0 like the C++, whose item load never sets it. Before, the method was missing.
    #[test]
    fn fulfilment_is_zero() {
        let d = test_item(77, |_| {});
        assert_eq!(item_field(&d, "Fulfilment"), Some(ItemVal::Int(0)));
    }
}
