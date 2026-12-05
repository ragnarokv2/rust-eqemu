//! The `Lua_Spell` getters over `SpellData`. `index` is the effect, class or component slot of the
//! getters that take one (out of range: 0, as the C++ arrays would be read for a valid index only).
//!
//! `DamageShieldType` reads 0 (shortcut: the `damageshieldtypes` table is not loaded, so every spell has the
//! C++ default; load it when a script needs the real type), as `eq.get_spell_stat` does.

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
        "AEDuration" => Int(i64::from(s.extra.ints.ae_duration)),
        "Activated" => Int(i64::from(s.extra.ints.activated)),
        "AllowRest" => Bool(s.extra.ints.allow_rest != 0),
        "BonusHate" => Int(i64::from(s.extra.ints.bonus_hate)),
        "CanMGB" => Bool(s.can_mgb),
        "CastRestriction" => Int(i64::from(s.cast_restriction)),
        "CastingAnim" => Int(i64::from(s.extra.ints.casting_anim)),
        "Deities" => Int(i64::from(s.extra.deities.get(index).copied().unwrap_or(0))),
        "DescNum" => Int(i64::from(s.extra.ints.desc_num)),
        "EffectDescNum" => Int(i64::from(s.extra.ints.effect_desc_num)),
        "EndurTimerIndex" => Int(i64::from(s.extra.ints.endur_timer_index)),
        "EnvironmentType" => Int(i64::from(s.extra.ints.environment_type)),
        "InCombat" => Bool(s.extra.ints.in_combat != 0),
        "OutOfCombat" => Bool(s.extra.ints.out_of_combat != 0),
        "MaxDist" => Float(f64::from(s.extra.ints.max_dist)),
        "MaxDistMod" => Float(f64::from(s.extra.ints.max_dist_mod)),
        "MinDist" => Float(f64::from(s.extra.ints.min_dist)),
        "MinDistMod" => Float(f64::from(s.extra.ints.min_dist_mod)),
        "MaxTargets" => Int(i64::from(s.extra.ints.max_targets)),
        "NimbusEffect" => Int(i64::from(s.extra.ints.nimbus_effect)),
        "OtherCasts" => Str(s.extra.other_casts.clone()),
        "YouCast" => Str(s.extra.you_cast.clone()),
        "CastOnYou" => Str(s.extra.cast_on_you.clone()),
        "CastOnOther" => Str(s.extra.cast_on_other.clone()),
        "SpellFades" => Str(s.extra.spell_fades.clone()),
        "Player1" => Str(s.extra.player_1.clone()),
        "PVPResistCalc" => Int(i64::from(s.extra.ints.pvp_resist_calc)),
        "PVPResistCap" => Int(i64::from(s.extra.ints.pvp_resist_cap)),
        "PushBack" => Float(f64::from(s.push_back)),
        "PushUp" => Float(f64::from(s.push_up)),
        "RecourseLink" => Int(i64::from(s.extra.ints.recourse_link)),
        "TimeOfDay" => Int(i64::from(s.extra.ints.time_of_day)),
        "ViralTargets" => Int(i64::from(s.extra.ints.viral_targets)),
        "ViralTimer" => Int(i64::from(s.extra.ints.viral_timer)),
        "ZoneType" => Int(i64::from(s.extra.ints.zone_type)),
        "SpellCategory" => Int(i64::from(s.spell_class)),
        // the rest of eq.get_spell_stat's columns (GetSpellStatValue); no Lua_Spell method of their own
        "DotStackingExempt" => Int(i64::from(s.dot_exempt)),
        "NoPartialResist" => Int(i64::from(f.no_partial_resist)),
        "NPCNoLOS" => Int(i64::from(s.npc_no_los)),
        "Feedbackable" => Int(i64::from(s.feedbackable)),
        "Reflectable" => Int(i64::from(s.reflectable)),
        "IsDisciplineBuff" => Int(i64::from(s.extra.ints.is_discipline)),
        "NumHitsType" => Int(i64::from(s.numhits_type)),
        "NotFocusable" => Int(i64::from(s.not_focusable)),
        "Suspendable" => Int(i64::from(s.suspendable)),
        "ViralRange" => Int(i64::from(s.extra.ints.viral_range)),
        "NoResist" | "PowerfulFlag" => Int(i64::from(f.no_resist)),
        "DamageShieldType" => Int(0),
        "NoHealDamageItemMod" => Int(i64::from(s.no_heal_damage_item_mod)),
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
        s.formula.no_resist = 1;
        assert_eq!(spell_field(&s, "PowerfulFlag", 0), Some(ItemVal::Int(1)));
        assert_eq!(
            spell_field(&s, "DamageShieldType", 0),
            Some(ItemVal::Int(0))
        );
        assert_eq!(spell_field(&s, "CastTime", 0), Some(ItemVal::Int(3000)));
        assert_eq!(spell_field(&s, "Bogus", 0), None);
        // the columns kept in the boxed extra
        let row = SpellsNew {
            AEDuration: 2500,
            deities3: 201,
            you_cast: "You cast".into(),
            maxtargets: 6,
            min_dist: 2.5,
            nimbuseffect: 77,
            ..Default::default()
        };
        let s = SpellData::from_row(row, 4001);
        assert_eq!(spell_field(&s, "AEDuration", 0), Some(ItemVal::Int(2500)));
        assert_eq!(spell_field(&s, "Deities", 3), Some(ItemVal::Int(201)));
        assert_eq!(spell_field(&s, "Deities", 99), Some(ItemVal::Int(0)));
        assert_eq!(
            spell_field(&s, "YouCast", 0),
            Some(ItemVal::Str("You cast".into()))
        );
        assert_eq!(spell_field(&s, "MaxTargets", 0), Some(ItemVal::Int(6)));
        assert_eq!(spell_field(&s, "MinDist", 0), Some(ItemVal::Float(2.5)));
        assert_eq!(spell_field(&s, "NimbusEffect", 0), Some(ItemVal::Int(77)));
    }
}
