//! The `Lua_Spell` getters over `SpellData`. `index` is the effect, class or component slot of the
//! getters that take one (out of range: 0, as the C++ arrays would be read for a valid index only).
//!
//! Not bound (no matching column is kept in `SpellData`): `AEDuration`, `Activated`, `AllowRest`,
//! `CanMGB`, `CastOnOther`, `CastOnYou`, `CastRestriction`, `CastingAnim`, `DamageShieldType`,
//! `Deities`, `DescNum`, `EffectDescNum`, `EnvironmentType`, `EndurTimerIndex`, `InCombat`,
//! `MaxDist`, `MaxDistMod`, `MaxTargets`, `MinDist`, `MinDistMod`, `NimbusEffect`, `OtherCasts`,
//! `OutOfCombat`, `PVPResistCalc`, `PVPResistCap`, `Player1`, `PowerfulFlag`, `PushBack`,
//! `PushUp`, `RecourseLink`, `SpellFades`, `TimeOfDay`, `ViralTargets`, `ViralTimer`, `YouCast`,
//! `ZoneType`.

use eq_quest_lua::ItemVal;

use crate::spell_data::SpellData;

/// The names `spell_field` answers (the engine binds a method for each).
pub(crate) fn spell_field(s: &SpellData, name: &str, index: usize) -> Option<ItemVal> {
    use ItemVal::*;
    let f = &s.formula;
    let at = |a: &[i32]| Int(i64::from(a.get(index).copied().unwrap_or(0)));
    Some(match name {
        "ID" => Int(i64::from(s.id)),
        "Name" => Str(s.name.clone()),
        "Range" => Float(f64::from(s.range)),
        "AoeRange" => Float(f64::from(s.aoe_range)),
        "MinRange" => Float(f64::from(s.min_range)),
        "CastTime" => Int(i64::from(f.cast_time)),
        "RecoveryTime" => Int(i64::from(f.recovery_time)),
        "RecastTime" => Int(i64::from(f.recast_time)),
        "BuffdurationFormula" => Int(i64::from(f.buff_duration_formula)),
        "BuffDuration" => Int(i64::from(f.buff_duration)),
        "Mana" => Int(i64::from(f.mana)),
        "Base" => at(&f.base_value),
        "Base2" => at(&s.limit_value),
        "Max" => at(&f.max_value),
        "Formula" => Int(f.formula.get(index).map_or(0, |&v| i64::from(v))),
        "EffectID" => at(&f.effect_id),
        "Classes" => Int(f.classes.get(index).map_or(0, |&v| i64::from(v))),
        "Components" => at(&s.components),
        "ComponentCounts" => at(&s.component_counts),
        "NoexpendReagent" => at(&s.no_expend),
        "TargetType" => Int(i64::from(f.target_type)),
        "ResistType" => Int(i64::from(f.resist_type)),
        "Skill" => Int(i64::from(f.skill)),
        "NumHits" => Int(i64::from(s.numhits)),
        "GoodEffect" => Int(i64::from(f.good_effect)),
        "Uninterruptable" => Bool(s.uninterruptible),
        "PersistDeath" => Bool(s.persist_death),
        "DisallowSit" => Bool(s.disallow_sit),
        "DispelFlag" => Int(i64::from(s.dispel_flag)),
        "HateAdded" => Int(i64::from(s.hate_added)),
        "EndurCost" => Int(i64::from(f.endurance_cost)),
        "EndurUpkeep" => Int(i64::from(f.endurance_upkeep)),
        "ResistDiff" => Int(i64::from(f.resist_difficulty)),
        "BaseDiff" => Int(i64::from(s.difficulty)),
        "MaxResist" => Int(i64::from(f.max_resist)),
        "MinResist" => Int(i64::from(f.min_resist)),
        "PVPResistBase" => Int(i64::from(f.pvp_resist_base)),
        "PVPDuration" => Int(i64::from(f.pvp_duration)),
        "PVPDurationCap" => Int(i64::from(f.pvp_duration_cap)),
        "SpellGroup" => Int(i64::from(s.spell_group)),
        "Rank" => Int(i64::from(s.rank)),
        "SpellAffectIndex" => Int(i64::from(s.affect_index)),
        "AEMaxTargets" => Int(i64::from(s.ae_max_targets)),
        "TeleportZone" => Str(s.teleport_zone.clone()),
        "DirectionalStart" => Int(i64::from(s.cone_start)),
        "DirectionalEnd" => Int(i64::from(s.cone_stop)),
        "ShortBuffBox" => Bool(s.short_buff),
        "SpellCategory" => Int(i64::from(s.spell_class)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    #[test]
    fn the_getters_read_the_spell_data() {
        let mut s = SpellData::from_row(SpellsNew::default(), 4000);
        s.formula.base_value[2] = -50;
        s.formula.classes[1] = 20;
        s.formula.cast_time = 3000;
        s.name = "Smite".into();
        assert_eq!(spell_field(&s, "ID", 0), Some(ItemVal::Int(4000)));
        assert_eq!(
            spell_field(&s, "Name", 0),
            Some(ItemVal::Str("Smite".into()))
        );
        assert_eq!(spell_field(&s, "Base", 2), Some(ItemVal::Int(-50)));
        assert_eq!(spell_field(&s, "Base", 99), Some(ItemVal::Int(0)));
        assert_eq!(spell_field(&s, "Classes", 1), Some(ItemVal::Int(20)));
        assert_eq!(spell_field(&s, "CastTime", 0), Some(ItemVal::Int(3000)));
        assert_eq!(spell_field(&s, "Bogus", 0), None);
    }
}
