//! The spell helpers of lua_general.cpp's `eq` table that read a spell (`eq.is_stun_spell(id)`,
//! `eq.get_spell_target_type(id)` ...): the host answers them through `spell_field` (the zone's
//! `quest_spell_preds.rs` has the spdat.cpp bodies). The three `*_effect` checks that take an effect id
//! and `eq.get_spell` live here.

use crate::Inner;
use crate::bindings::Spell;
use crate::host::ItemVal;
use mlua::{Lua, Value};
use std::rc::Weak;

/// (name, answer when the spell does not exist): `IsDetrimentalSpell` is `!IsBeneficialSpell`, the
/// level and effect index getters answer a sentinel
const SPELL_FNS: &[(&str, i64)] = &[
    ("is_valid_spell", 0),
    ("is_effect_in_spell", 0),
    ("is_blank_spell_effect", 0),
    ("is_ae_duration_spell", 0),
    ("is_pure_nuke_spell", 0),
    ("is_ae_nuke_spell", 0),
    ("is_pbae_nuke_spell", 0),
    ("is_ae_rain_nuke_spell", 0),
    ("is_partial_resistable_spell", 0),
    ("is_detrimental_spell", 1),
    ("is_resistable_spell", 1),
    ("is_group_spell", 0),
    ("is_tgb_compatible_spell", 0),
    ("is_bard_song", 0),
    ("is_pulsing_bard_song", 0),
    ("is_discipline_buff", 0),
    ("is_discipline", 0),
    ("is_combat_skill", 0),
    ("is_resurrection_effects", 0),
    ("is_rune_spell", 0),
    ("is_magic_rune_spell", 0),
    ("is_mana_tap_spell", 0),
    ("is_alliance_spell", 0),
    ("is_death_save_spell", 0),
    ("is_partial_death_save_spell", 0),
    ("is_full_death_save_spell", 0),
    ("is_shadow_step_spell", 0),
    ("is_succor_spell", 0),
    ("is_teleport_spell", 0),
    ("is_translocate_spell", 0),
    ("is_gate_spell", 0),
    ("is_illusion_spell", 0),
    ("is_ldon_object_spell", 0),
    ("is_heal_over_time_spell", 0),
    ("is_complete_heal_spell", 0),
    ("is_complete_heal_duration_spell", 0),
    ("is_fast_heal_spell", 0),
    ("is_very_fast_heal_spell", 0),
    ("is_regular_single_target_heal_spell", 0),
    ("is_regular_group_heal_spell", 0),
    ("is_group_complete_heal_spell", 0),
    ("is_group_heal_over_time_spell", 0),
    ("is_debuff_spell", 0),
    ("is_resist_debuff_spell", 0),
    ("is_self_conversion_spell", 0),
    ("is_buff_spell", 0),
    ("is_persist_death_spell", 0),
    ("is_suspendable_spell", 0),
    ("is_cast_on_fade_duration_spell", 0),
    ("is_distance_modifier_spell", 0),
    ("is_rest_allowed_spell", 0),
    ("is_no_detrimental_spell_aggro_spell", 0),
    ("is_stackable_dot", 0),
    ("is_short_duration_buff", 0),
    ("is_target_required_for_spell", 0),
    ("is_virus_spell", 0),
    ("is_cast_while_invisible_spell", 0),
    ("is_cast_restricted_spell", 0),
    ("is_cast_not_standing_spell", 0),
    ("is_instrument_modifier_applied_to_spell_effect", 0),
    ("is_stun_spell", 0),
    ("is_mesmerize_spell", 0),
    ("is_charm_spell", 0),
    ("is_health_spell", 0),
    ("is_percental_heal_spell", 0),
    ("is_blind_spell", 0),
    ("is_invisible_spell", 0),
    ("is_haste_spell", 0),
    ("is_invulnerability_spell", 0),
    ("is_summon_spell", 0),
    ("is_summon_item_spell", 0),
    ("is_summon_skeleton_spell", 0),
    ("is_summon_pc_spell", 0),
    ("is_pet_spell", 0),
    ("is_summon_pet_spell", 0),
    ("is_cure_spell", 0),
    ("is_improved_damage_spell", 0),
    ("is_improved_healing_spell", 0),
    ("is_increase_duration_spell", 0),
    ("is_increase_range_spell", 0),
    ("is_mana_cost_reduction_spell", 0),
    ("is_cast_time_reduction_spell", 0),
    ("is_targetable_ae_spell", 0),
    ("is_sacrifice_spell", 0),
    ("is_disease_counter_spell", 0),
    ("is_poison_counter_spell", 0),
    ("is_group_only_spell", 0),
    ("is_fear_spell", 0),
    ("is_harmony_spell", 0),
    ("is_lifetap_spell", 0),
    ("is_damage_spell", 0),
    ("is_spell_usable_in_this_zone_type", 0),
    ("get_spell_trigger_spell_id", 0),
    ("get_spell_minimum_level", 255),
    ("get_spell_level", 255),
    ("get_spell_resist_type", 0),
    ("get_spell_target_type", 0),
    ("get_spell_partial_melee_rune_reduction", 0),
    ("get_spell_partial_magic_rune_reduction", 0),
    ("get_spell_partial_melee_rune_amount", 0),
    ("get_spell_partial_magic_rune_amount", 0),
    ("get_spell_viral_minimum_spread_time", 0),
    ("get_spell_viral_maximum_spread_time", 0),
    ("get_spell_viral_spread_range", 0),
    ("get_spell_proc_limit_timer", 0),
    ("get_spell_effect_description_number", -1),
    ("get_spell_furious_bash", 0),
    ("get_spell_effect_index", -1),
    ("calculate_poison_counters", 0),
    ("calculate_disease_counters", 0),
    ("calculate_curse_counters", 0),
    ("calculate_corruption_counters", 0),
    ("calculate_counters", 0),
    ("get_spell_nimbus_effect", 0),
];

/// `eq.get_zone_<name>(zone_id[, version])`
const ZONE_FNS: &[&str] = &[
    "get_zone_bypass_expansion_check",
    "get_zone_can_bind",
    "get_zone_can_combat",
    "get_zone_can_levitate",
    "get_zone_cast_outdoor",
    "get_zone_content_flags",
    "get_zone_content_flags_disabled",
    "get_zone_expansion",
    "get_zone_experience_multiplier",
    "get_zone_fast_regen_endurance",
    "get_zone_fast_regen_hp",
    "get_zone_fast_regen_mana",
    "get_zone_flag_needed",
    "get_zone_fog_density",
    "get_zone_graveyard_id",
    "get_zone_gravity",
    "get_zone_hotzone",
    "get_zone_idle_when_empty",
    "get_zone_instance_type",
    "get_zone_lava_damage",
    "get_zone_maximum_clip",
    "get_zone_maximum_expansion",
    "get_zone_maximum_level",
    "get_zone_maximum_players",
    "get_zone_minimum_clip",
    "get_zone_minimum_expansion",
    "get_zone_minimum_lava_damage",
    "get_zone_minimum_level",
    "get_zone_minimum_status",
    "get_zone_note",
    "get_zone_npc_maximum_aggro_distance",
    "get_zone_peqzone",
    "get_zone_rule_set",
    "get_zone_seconds_before_idle",
    "get_zone_shutdown_delay",
    "get_zone_sky",
    "get_zone_sky_lock",
    "get_zone_suspend_buffs",
    "get_zone_time_type",
    "get_zone_time_zone",
    "get_zone_type",
    "get_zone_underworld",
    "get_zone_underworld_teleport_index",
    "get_zone_walk_speed",
    "get_zone_ztype",
];
/// `eq.get_zone_<name>(zone_id[, slot[, version]])`: the fog and weather getters have a slot
const ZONE_SLOT_FNS: &[&str] = &[
    "get_zone_fog_blue",
    "get_zone_fog_green",
    "get_zone_fog_red",
    "get_zone_fog_minimum_clip",
    "get_zone_fog_maximum_clip",
    "get_zone_rain_chance",
    "get_zone_rain_duration",
    "get_zone_snow_chance",
    "get_zone_snow_duration",
];

/// `IsEffectIgnoredInStacking`: the effects the stacking check skips
const IGNORED_IN_STACKING: &[i64] = &[
    13, 35, 36, 57, 65, 66, 79, 116, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135,
    136, 137, 138, 139, 140, 141, 142, 143, 144, 148, 149, 167, 220, 235, 254, 286, 287, 296, 297,
    302, 303, 310, 311, 335, 340, 348, 369, 374, 382, 385, 391, 392, 393, 394, 395, 396, 411, 412,
    413, 415, 418, 420, 421, 422, 423, 424, 425, 483, 484, 485, 486, 512, 476, 39, 501, 500, 495,
    493, 492, 490, 491, 479, 480, 511,
];
/// `IsFocusLimit`
const FOCUS_LIMITS: &[i64] = &[
    134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 311, 348, 385, 391, 403, 404, 411, 412,
    414, 415, 422, 423, 460, 479, 480, 485, 486, 490, 491, 492, 493, 495, 511,
];
/// `IsBardOnlyStackEffect` (SE_BardAEDot)
const BARD_ONLY_STACK: &[i64] = &[334];

/// `Deity::GetName`
pub(crate) fn deity_name(deity: u32) -> &'static str {
    match deity {
        140 | 396 => "Agnostic",
        201 => "Bertoxxulous",
        202 => "Brell Serilis",
        203 => "Cazic-Thule",
        204 => "Erollisi Marr",
        205 => "Bristlebane",
        206 => "Innoruuk",
        207 => "Karana",
        208 => "Mithaniel Marr",
        209 => "Prexus",
        210 => "Quellious",
        211 => "Rallos Zek",
        212 => "Rodcet Nife",
        213 => "Solusek Ro",
        214 => "The Tribunal",
        215 => "Tunare",
        216 => "Veeshan",
        _ => "UNKNOWN DEITY",
    }
}

/// `GetSpellStatValue` (spdat.cpp): (identifier, the spell field it reads, the slot count of an array field
/// (0 for a plain one)). An unknown identifier, an invalid spell or a slot out of range read as 0.
const SPELL_STATS: &[(&str, &str, usize)] = &[
    ("classes", "Classes", 16),
    ("deities", "Deities", 16),
    ("base", "Base", 12),
    ("base2", "Base2", 12),
    ("max", "Max", 12),
    ("formula", "Formula", 12),
    ("effectid", "EffectID", 12),
    ("components", "Components", 4),
    ("component_counts", "ComponentCounts", 4),
    ("noexpendreagent", "NoexpendReagent", 4),
    ("range", "Range", 0),
    ("aoe_range", "AoeRange", 0),
    ("push_back", "PushBack", 0),
    ("push_up", "PushUp", 0),
    ("cast_time", "CastTime", 0),
    ("recovery_time", "RecoveryTime", 0),
    ("recast_time", "RecastTime", 0),
    ("buff_duration_formula", "BuffdurationFormula", 0),
    ("buff_duration", "BuffDuration", 0),
    ("aeduration", "AEDuration", 0),
    ("mana", "Mana", 0),
    ("goodeffect", "GoodEffect", 0),
    ("activated", "Activated", 0),
    ("resisttype", "ResistType", 0),
    ("targettype", "TargetType", 0),
    ("basediff", "BaseDiff", 0),
    ("skill", "Skill", 0),
    ("zonetype", "ZoneType", 0),
    ("environmenttype", "EnvironmentType", 0),
    ("timeofday", "TimeOfDay", 0),
    ("castinganim", "CastingAnim", 0),
    ("spellaffectindex", "SpellAffectIndex", 0),
    ("disallow_sit", "DisallowSit", 0),
    ("uninterruptable", "Uninterruptable", 0),
    ("resistdiff", "ResistDiff", 0),
    ("dot_stacking_exempt", "DotStackingExempt", 0),
    ("recourselink", "RecourseLink", 0),
    ("no_partial_resist", "NoPartialResist", 0),
    ("short_buff_box", "ShortBuffBox", 0),
    ("descnum", "DescNum", 0),
    ("effectdescnum", "EffectDescNum", 0),
    ("npc_no_los", "NPCNoLOS", 0),
    ("feedbackable", "Feedbackable", 0),
    ("reflectable", "Reflectable", 0),
    ("bonushate", "BonusHate", 0),
    ("endurcost", "EndurCost", 0),
    ("endurtimerindex", "EndurTimerIndex", 0),
    ("isdisciplinebuff", "IsDisciplineBuff", 0),
    ("hateadded", "HateAdded", 0),
    ("endurupkeep", "EndurUpkeep", 0),
    ("numhitstype", "NumHitsType", 0),
    ("numhits", "NumHits", 0),
    ("pvpresistbase", "PVPResistBase", 0),
    ("pvpresistcalc", "PVPResistCalc", 0),
    ("pvpresistcap", "PVPResistCap", 0),
    ("spell_category", "SpellCategory", 0),
    ("can_mgb", "CanMGB", 0),
    ("dispel_flag", "DispelFlag", 0),
    ("minresist", "MinResist", 0),
    ("maxresist", "MaxResist", 0),
    ("viral_targets", "ViralTargets", 0),
    ("viral_timer", "ViralTimer", 0),
    ("nimbuseffect", "NimbusEffect", 0),
    ("directional_start", "DirectionalStart", 0),
    ("directional_end", "DirectionalEnd", 0),
    ("not_focusable", "NotFocusable", 0),
    ("suspendable", "Suspendable", 0),
    ("viral_range", "ViralRange", 0),
    ("spellgroup", "SpellGroup", 0),
    ("rank", "Rank", 0),
    ("no_resist", "NoResist", 0),
    ("castrestriction", "CastRestriction", 0),
    ("allowrest", "AllowRest", 0),
    ("incombat", "InCombat", 0),
    ("outofcombat", "OutOfCombat", 0),
    ("aemaxtargets", "AEMaxTargets", 0),
    ("no_heal_damage_item_mod", "NoHealDamageItemMod", 0),
    ("persistdeath", "PersistDeath", 0),
    ("min_dist", "MinDist", 0),
    ("min_dist_mod", "MinDistMod", 0),
    ("max_dist", "MaxDist", 0),
    ("min_range", "MinRange", 0),
    ("damageshieldtype", "DamageShieldType", 0),
];

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
    let m = me.clone();
    eq.set(
        "get_spell_stat",
        lua.create_function(move |_, (id, stat, slot): (u32, String, Option<i64>)| {
            // slot is 1-based; 0 and none mean the first
            let slot = (slot.unwrap_or(0).clamp(0, 255) as usize).saturating_sub(1);
            let stat = stat.to_lowercase();
            let Some(&(_, field, n)) = SPELL_STATS.iter().find(|r| r.0 == stat) else {
                return Ok(0);
            };
            if field.is_empty() || (n > 0 && slot >= n) {
                return Ok(0);
            }
            let host = m.upgrade().map(|i| std::rc::Rc::clone(&i.host));
            Ok(match host.and_then(|h| h.spell_field(id, field, slot)) {
                Some(ItemVal::Int(v)) => v as i32,
                Some(ItemVal::Float(v)) => v as i32,
                Some(ItemVal::Bool(b)) => i32::from(b),
                _ => 0,
            })
        })?,
    )?;
    for &(name, missing) in SPELL_FNS {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |lua, (id, a): (u32, Option<i64>)| {
                let host = m.upgrade().map(|i| std::rc::Rc::clone(&i.host));
                // is_spell_usable_in_this_zone_type(spell[, zone_type]): usize::MAX = the zone's own
                let arg = match a {
                    Some(v) => v.max(0) as usize,
                    None if name == "is_spell_usable_in_this_zone_type" => usize::MAX,
                    None => 0,
                };
                let v = host.and_then(|h| h.spell_field(id, name, arg));
                Ok(match v {
                    Some(ItemVal::Int(n)) => Value::Integer(n),
                    Some(ItemVal::Float(n)) => Value::Number(n),
                    Some(ItemVal::Bool(b)) => Value::Boolean(b),
                    Some(ItemVal::Str(s)) => Value::String(lua.create_string(&s)?),
                    None if name.starts_with("is_") => Value::Boolean(missing != 0),
                    None => Value::Integer(missing),
                })
            })?,
        )?;
    }
    for (name, slotted) in ZONE_FNS
        .iter()
        .map(|n| (*n, false))
        .chain(ZONE_SLOT_FNS.iter().map(|n| (*n, true)))
    {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(
                move |lua, (zone_id, a, b): (u32, Option<i64>, Option<i64>)| {
                    let (slot, version) = if slotted {
                        (a.unwrap_or(0), b.unwrap_or(0))
                    } else {
                        (0, a.unwrap_or(0))
                    };
                    let host = m.upgrade().map(|i| std::rc::Rc::clone(&i.host));
                    let key = name.trim_start_matches("get_zone_");
                    let v = host.and_then(|h| {
                        h.zone_row_field(zone_id, version as i32, slot.clamp(0, 255) as u8, key)
                    });
                    Ok(match v {
                        Some(ItemVal::Int(n)) => Value::Integer(n),
                        Some(ItemVal::Float(n)) => Value::Number(n),
                        Some(ItemVal::Bool(b)) => Value::Boolean(b),
                        Some(ItemVal::Str(s)) => Value::String(lua.create_string(&s)?),
                        None => Value::Integer(0),
                    })
                },
            )?,
        )?;
    }
    for (name, list) in [
        ("is_effect_ignored_in_stacking", IGNORED_IN_STACKING),
        ("is_focus_limit", FOCUS_LIMITS),
        ("is_bard_only_stack_effect", BARD_ONLY_STACK),
    ] {
        eq.set(
            name,
            lua.create_function(move |_, effect: i64| Ok(list.contains(&effect)))?,
        )?;
    }
    // the constant tables of lua_general.cpp: bitmasks and names that need no zone state
    eq.set(
        "get_class_bitmask",
        // GetPlayerClassBit: classes 1 - 16 are 1 << (class - 1), anything else 0
        lua.create_function(|_, class: u32| {
            Ok(if (1..=16).contains(&class) {
                1u32 << (class - 1)
            } else {
                0
            })
        })?,
    )?;
    eq.set(
        "get_race_bitmask",
        // GetPlayerRaceBit: the twelve classic races, Iksar, Vah Shir, Froglok (330) and Drakkin
        lua.create_function(|_, race: u32| {
            Ok(match race {
                1..=12 => 1u32 << (race - 1),
                128 => 4096,
                130 => 8192,
                330 => 16384,
                522 => 32768,
                _ => 0,
            })
        })?,
    )?;
    eq.set(
        "get_deity_bitmask",
        // Deity::GetBitmask: agnostic 140 / 396 is 1, gods 201 - 216 are 2 << (id - 201); unknown: Bitmask::All
        lua.create_function(|_, deity: u32| {
            Ok(match deity {
                140 | 396 => 1u32,
                201..=216 => 2u32 << (deity - 201),
                _ => u32::MAX,
            })
        })?,
    )?;
    eq.set(
        "get_deity_name",
        lua.create_function(|_, deity: u32| Ok(deity_name(deity)))?,
    )?;
    eq.set(
        "get_gender_name",
        lua.create_function(|_, g: u32| {
            Ok(match g {
                0 => "Male",
                1 => "Female",
                2 => "Neuter",
                _ => "Unknown",
            })
        })?,
    )?;
    eq.set(
        "get_consider_level_name",
        lua.create_function(|_, level: u8| {
            Ok([
                "Ally",
                "Warmly",
                "Kindly",
                "Amiably",
                "Indifferently",
                "Apprehensively",
                "Dubiously",
                "Threateningly",
                "Scowls",
            ]
            .get(usize::from(level).wrapping_sub(1))
            .copied()
            .unwrap_or(""))
        })?,
    )?;
    eq.set(
        "get_environmental_damage_name",
        lua.create_function(|_, kind: u8| {
            Ok(match kind {
                250 => "Lava",
                251 => "Drowning",
                252 => "Falling",
                253 => "Trap",
                _ => "",
            })
        })?,
    )?;
    // get_spell(spell_id): the Lua_Spell of the spell (null when the spell is not in the table)
    let m = me.clone();
    eq.set(
        "get_spell",
        lua.create_function(move |_, id: u32| {
            let valid = m.upgrade().is_some_and(|i| i.host.spell_name(id).is_some());
            Ok(Spell { id, valid })
        })?,
    )?;
    Ok(())
}
