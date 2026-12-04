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

/// `IsEffectIgnoredInStacking`: the effects the stacking check skips
const IGNORED_IN_STACKING: &[i64] = &[
    13, 35, 36, 57, 65, 66, 79, 116, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135,
    136, 137, 138, 139, 140, 141, 142, 143, 144, 148, 149, 167, 220, 235, 254, 286, 287, 296, 297,
    302, 303, 310, 311, 335, 340, 348, 369, 374, 382, 385, 391, 392, 393, 394, 395, 396, 411, 412,
    413, 415, 418, 420, 421, 422, 423, 424, 425, 483, 484, 485, 486, 512, 476, 39, 501, 500, 495,
    493, 492, 490, 491, 479, 480, 511,
];
/// `IsFocusLimit`
const FOCUS_LIMITS: &[i64] = &[460, 485, 486, 495, 493, 492, 490, 491, 479, 480, 511, 415];
/// `IsBardOnlyStackEffect` (SE_BardAEDot)
const BARD_ONLY_STACK: &[i64] = &[334];

pub(crate) fn install(lua: &Lua, eq: &mlua::Table, me: Weak<Inner>) -> mlua::Result<()> {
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
