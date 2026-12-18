//! The `eq.is_*_spell` / `eq.get_spell_*` helpers of lua_general.cpp over `SpellData`: the predicates
//! and getters of common/spdat.cpp (`IsAEDurationSpell` ... `GetSpellNimbusEffect`). `a` is the second
//! Lua argument (an effect id, an effect slot, a class id or a proc type), 0 when the call has none.
//!
//! Kept as in the C++: IsHasteSpell answers for a base value under 100 (a slow), IsStunSpell is
//! `(valid && Stun) || SpinTarget`, the heal checks look at the trigger spell of a spell that has no
//! HP effect itself.

use std::sync::Arc;

use eq_quest_lua::ItemVal;

use crate::spell_data::SpellData;

/// What the predicates need besides the spell: other spells (trigger spells), the zone type, rules.
pub(crate) struct Ctx<'a> {
    pub get: &'a dyn Fn(u16) -> Option<Arc<SpellData>>,
    pub zone_type: i32,
    /// Character:ResurrectionSicknessSpellID, Character:OldResurrectionSicknessSpellID
    pub resurrection_ids: [i32; 2],
    pub max_level: i32,
}

mod se {
    pub const CURRENT_HP: i32 = 0;
    pub const ATTACK_SPEED: i32 = 11;
    pub const CURRENT_MANA: i32 = 15;
    pub const ADD_FACTION: i32 = 19;
    pub const STUN: i32 = 21;
    pub const CHARM: i32 = 22;
    pub const MEZ: i32 = 31;
    pub const SUMMON_ITEM: i32 = 32;
    pub const SUMMON_PET: i32 = 33;
    pub const RUNE: i32 = 55;
    pub const ILLUSION: i32 = 58;
    pub const SPIN_TARGET: i32 = 64;
    pub const NEC_PET: i32 = 71;
    pub const ABSORB_MAGIC_ATT: i32 = 78;
    pub const SUMMON_PC: i32 = 82;
    pub const TELEPORT: i32 = 83;
    pub const SUMMON_BST_PET: i32 = 106;
    pub const FAMILIAR: i32 = 108;
    pub const HEAL_OVER_TIME: i32 = 100;
    pub const COMPLETE_HEAL: i32 = 101;
    pub const TRANSLOCATE: i32 = 104;
    pub const GATE: i32 = 26;
    pub const DIVINE_AURA: i32 = 40;
    pub const SHADOW_STEP: i32 = 42;
    pub const SUCCOR: i32 = 88;
    pub const DEATH_SAVE: i32 = 150;
    pub const APPRAISE_LDON_CHEST: i32 = 164;
    pub const DISARM_LDON_TRAP: i32 = 165;
    pub const UNLOCK_LDON_CHEST: i32 = 166;
    pub const PERCENTAL_HEAL: i32 = 147;
    pub const ATTACK_SPEED4: i32 = 371;
    pub const ROOT: i32 = 99;
    pub const CANCEL_MAGIC: i32 = 27;
    pub const MOVEMENT_SPEED: i32 = 3;
    pub const INSTANT_HATE: i32 = 92;
    pub const TOSS_UP: i32 = 84;
    pub const BLIND: i32 = 20;
    pub const INVISIBILITY: i32 = 12;
    pub const INVISIBILITY2: i32 = 314;
    pub const INVIS_VS_UNDEAD: i32 = 28;
    pub const INVIS_VS_UNDEAD2: i32 = 315;
    pub const INVIS_VS_ANIMALS: i32 = 29;
    pub const IMPROVED_INVIS_ANIMALS: i32 = 316;
    pub const SACRIFICE: i32 = 95;
    pub const TEMPORARY_PETS: i32 = 152;
    pub const RESIST_FIRE: i32 = 46;
    pub const RESIST_COLD: i32 = 47;
    pub const RESIST_POISON: i32 = 48;
    pub const RESIST_DISEASE: i32 = 49;
    pub const RESIST_MAGIC: i32 = 50;
    pub const RESIST_ALL: i32 = 111;
    pub const RESIST_CORRUPTION: i32 = 370;
    pub const DISEASE_COUNTER: i32 = 35;
    pub const POISON_COUNTER: i32 = 36;
    pub const CURSE_COUNTER: i32 = 116;
    pub const CORRUPTION_COUNTER: i32 = 369;
    pub const IMPROVED_DAMAGE: i32 = 124;
    pub const IMPROVED_HEAL: i32 = 125;
    pub const INCREASE_SPELL_HASTE: i32 = 127;
    pub const INCREASE_SPELL_DURATION: i32 = 128;
    pub const INCREASE_RANGE: i32 = 129;
    pub const REDUCE_MANA_COST: i32 = 132;
    pub const MITIGATE_SPELL_DAMAGE: i32 = 161;
    pub const MITIGATE_MELEE_DAMAGE: i32 = 162;
    pub const WEAPON_PROC: i32 = 85;
    pub const ADD_MELEE_PROC: i32 = 419;
    pub const RANGED_PROC: i32 = 201;
    pub const DEFENSIVE_PROC: i32 = 323;
    pub const SPELL_HATE_MOD: i32 = 130;
    pub const LIMIT_EFFECT: i32 = 137;
    pub const GRAVITY_EFFECT: i32 = 424;
    pub const TRIGGER_ON_CAST: i32 = 339;
    pub const SPELL_TRIGGER: i32 = 340;
    pub const APPLY_EFFECT: i32 = 374;
    pub const TRIGGER_SPELL_NON_ITEM: i32 = 475;
    pub const PROC_TIMER_MODIFIER: i32 = 512;
}

const ST_AE_CLIENT_V1: i32 = 2;
const ST_AE_CASTER: i32 = 4;
const ST_TARGET: i32 = 5;
const ST_SELF: i32 = 6;
const ST_AE_TARGET: i32 = 8;
const ST_TAP: i32 = 13;
const ST_TARGET_AE_TAP: i32 = 20;
const ST_UNDEAD_AE: i32 = 24;
const ST_SUMMONED_AE: i32 = 25;
const ST_AE_TARGET_HATE_LIST: i32 = 32;
const ST_AE_BARD: i32 = 40;
const ST_GROUP: i32 = 41;
const ST_GROUP_TELEPORT: i32 = 3;
const ST_BEAM: i32 = 44;
const ST_RING: i32 = 45;
const ST_TARGET_AE_NO_PLAYERS_PETS: i32 = 50;
const SPELL_COMPLETE_HEAL: u16 = 13;
const SPELL_MINOR_HEALING: u16 = 200;
const MAX_FAST_HEAL_CASTING_TIME: u32 = 2000;
const MAX_VERY_FAST_HEAL_CASTING_TIME: u32 = 1000;

/// `SPELL_*` ids IsCastRestrictedSpell lists
const CAST_RESTRICTED: [u16; 60] = [
    2859, 841, 300, 2314, 3716, 911, 3014, 982, 905, 2079, 1218, 819, 780, 781, 782, 783, 784, 785,
    1200, 1201, 1202, 1203, 1204, 1205, 1343, 1923, 1924, 3355, 6503, 6817, 6818, 6819, 6820, 6821,
    6822, 6823, 6824, 39851, 778, 810, 811, 813, 814, 815, 816, 817, 818, 1209, 1211, 1212, 1213,
    1214, 1215, 1216, 1217, 1219, 3921, 39852, 39853, 39854,
];

fn valid(s: &SpellData) -> bool {
    s.id >= 2
}
fn has(s: &SpellData, e: i32) -> bool {
    valid(s) && s.formula.effect_id.contains(&e)
}
fn t(s: &SpellData) -> i32 {
    s.formula.target_type
}
pub(crate) fn is_group(s: &SpellData) -> bool {
    valid(s) && matches!(t(s), ST_AE_BARD | ST_GROUP | ST_GROUP_TELEPORT)
}
pub(crate) fn is_blank(s: &SpellData, i: usize) -> bool {
    let (e, f) = (s.formula.effect_id[i], &s.formula);
    valid(s)
        && (e == 254
            || (e == 10 && f.base_value[i] == 0 && f.formula[i] == 100)
            || e == 148
            || e == 149)
}
fn is_damage(s: &SpellData) -> bool {
    valid(s)
        && !(t(s) == ST_TAP || t(s) == ST_TARGET_AE_TAP || s.id == 2115)
        && (0..12).any(|i| {
            s.formula.base_value[i] < 0 && matches!(s.formula.effect_id[i], 79 | se::CURRENT_HP)
        })
}
fn is_pure_nuke(s: &SpellData) -> bool {
    valid(s)
        && (0..12).filter(|&i| !is_blank(s, i)).count() == 1
        && has(s, se::CURRENT_HP)
        && s.formula.buff_duration == 0
        && is_damage(s)
}
pub(crate) fn target_required(s: &SpellData) -> bool {
    valid(s)
        && !matches!(
            t(s),
            ST_AE_CLIENT_V1 | ST_SELF | ST_AE_CASTER | ST_RING | ST_BEAM
        )
}
fn is_bard_song(s: &SpellData) -> bool {
    valid(s) && s.formula.classes[7] < 255 && s.extra.ints.is_discipline == 0
}
pub(crate) fn is_discipline_spell(s: &SpellData) -> bool {
    is_discipline(s)
}
fn is_discipline(s: &SpellData) -> bool {
    valid(s)
        && s.formula.mana == 0
        && (s.formula.endurance_cost != 0 || s.formula.endurance_upkeep != 0)
}
fn is_stun(s: &SpellData) -> bool {
    has(s, se::STUN) || has(s, se::SPIN_TARGET)
}
fn is_slow(s: &SpellData) -> bool {
    valid(s)
        && (0..12).any(|i| {
            let e = s.formula.effect_id[i];
            e == se::ATTACK_SPEED4 || (e == se::ATTACK_SPEED && s.formula.base_value[i] < 100)
        })
}
fn is_fear(s: &SpellData) -> bool {
    has(s, 23)
}
fn is_harmony(s: &SpellData) -> bool {
    has(s, 30) || has(s, 86) || has(s, 18)
}
fn trigger(c: &Ctx, s: &SpellData, effect: i32) -> u16 {
    if !valid(s) {
        return 0;
    }
    for i in 0..12 {
        if matches!(
            s.formula.effect_id[i],
            se::TRIGGER_ON_CAST | se::SPELL_TRIGGER | se::APPLY_EFFECT | se::TRIGGER_SPELL_NON_ITEM
        ) {
            let id = s.limit_value[i] as u16;
            if let Some(ts) = (c.get)(id)
                && has(&ts, effect)
            {
                return id;
            }
        }
    }
    0
}
fn is_percental_heal(s: &SpellData) -> bool {
    has(s, se::PERCENTAL_HEAL)
}
fn is_complete_heal_any(c: &Ctx, s: &SpellData) -> bool {
    s.id == SPELL_COMPLETE_HEAL
        || has(s, se::COMPLETE_HEAL)
        || is_percental_heal(s)
        || trigger(c, s, se::COMPLETE_HEAL) != 0
}
fn is_hot_any(c: &Ctx, s: &SpellData) -> bool {
    has(s, se::HEAL_OVER_TIME) || trigger(c, s, se::HEAL_OVER_TIME) != 0
}
fn is_complete_heal(c: &Ctx, s: &SpellData) -> bool {
    is_complete_heal_any(c, s) && !is_group(s)
}
fn is_hot(c: &Ctx, s: &SpellData) -> bool {
    is_hot_any(c, s) && !is_group(s)
}
/// The spell the heal checks look at: the spell itself when it has a CurrentHP effect, else its trigger
/// spell (the C++ reassigns `spell_id`; the CurrentHPOnce retry runs with spell id 0 and never hits).
fn heal_spell(c: &Ctx, s: &SpellData) -> Option<Arc<SpellData>> {
    if has(s, se::CURRENT_HP) {
        return (c.get)(s.id);
    }
    (c.get)(trigger(c, s, se::CURRENT_HP)).filter(|h| valid(h))
}
fn has_heal_effect(h: &SpellData) -> bool {
    (0..12).any(|i| h.formula.base_value[i] > 0 && matches!(h.formula.effect_id[i], 79 | 0))
}
fn has_instant_heal_effect(h: &SpellData) -> bool {
    (0..12).any(|i| {
        h.formula.base_value[i] > 0
            && h.formula.buff_duration == 0
            && matches!(h.formula.effect_id[i], 79 | 0)
    })
}
fn heal_speed(c: &Ctx, s: &SpellData, very_fast: bool) -> bool {
    let Some(h) = heal_spell(c, s) else {
        return false;
    };
    let ct = h.formula.cast_time;
    let in_band = if very_fast {
        ct <= MAX_VERY_FAST_HEAL_CASTING_TIME
    } else {
        ct > MAX_VERY_FAST_HEAL_CASTING_TIME && ct <= MAX_FAST_HEAL_CASTING_TIME
    };
    h.id != SPELL_MINOR_HEALING
        && in_band
        && h.formula.good_effect != 0
        && !is_group(&h)
        && has_heal_effect(&h)
}
fn is_beneficial(s: &SpellData) -> bool {
    valid(s) && s.is_beneficial()
}
fn is_buff(s: &SpellData) -> bool {
    valid(s) && (s.formula.buff_duration != 0 || s.formula.buff_duration_formula != 0)
}
fn is_summon_pet(s: &SpellData) -> bool {
    has(s, se::SUMMON_PET)
        || has(s, se::SUMMON_BST_PET)
        || has(s, se::FAMILIAR)
        || has(s, se::NEC_PET)
}
fn counters(s: &SpellData, effect: i32) -> i64 {
    if !valid(s) {
        return 0;
    }
    (0..12)
        .filter(|&i| s.formula.effect_id[i] == effect && s.formula.base_value[i] > 0)
        .map(|i| i64::from(s.formula.base_value[i]))
        .sum()
}
fn first_value(s: &SpellData, effect: i32, max: bool) -> i64 {
    (0..12)
        .find(|&i| s.formula.effect_id[i] == effect)
        .map_or(0, |i| {
            i64::from(if max {
                s.formula.max_value[i]
            } else {
                s.formula.base_value[i]
            })
        })
}

/// `name` is the Lua name without the `eq.` prefix. None: not one of these (or no such spell).
pub(crate) fn spell_pred(s: &SpellData, c: &Ctx, name: &str, a: usize) -> Option<ItemVal> {
    use ItemVal::{Bool, Int};
    let b = |v: bool| Some(Bool(v));
    let n = |v: i64| Some(Int(v));
    let ints = &s.extra.ints;
    let tt = t(s);
    let a_i = a as i32;
    match name {
        "is_valid_spell" => b(valid(s)),
        "is_effect_in_spell" => b(has(s, a_i)),
        "is_blank_spell_effect" => b(a < 12 && is_blank(s, a)),
        "is_ae_duration_spell" => b(valid(s)
            && ints.ae_duration >= 2500
            && matches!(tt, ST_AE_TARGET | ST_UNDEAD_AE | ST_AE_CASTER | ST_RING)),
        "is_pure_nuke_spell" => b(is_pure_nuke(s)),
        "is_ae_nuke_spell" => b(is_pure_nuke(s) && s.aoe_range > 0.0),
        "is_pbae_nuke_spell" => b(is_pure_nuke(s) && !target_required(s)),
        "is_ae_rain_nuke_spell" => {
            b(is_pure_nuke(s) && s.aoe_range > 0.0 && ints.ae_duration > 1000)
        }
        "is_partial_resistable_spell" => b(valid(s)
            && !s.formula.no_partial_resist
            && (0..12).find(|&i| !is_blank(s, i)).is_some_and(|i| {
                s.formula.base_value[i] < 0 && matches!(s.formula.effect_id[i], 79 | 0)
            })),
        "is_detrimental_spell" | "is_resistable_spell" => b(!is_beneficial(s)),
        "is_group_spell" => b(is_group(s)),
        "is_tgb_compatible_spell" => b(is_beneficial(s)
            && s.formula.buff_duration != 0
            && !is_bard_song(s)
            && !has(s, se::ILLUSION)),
        "is_bard_song" => b(is_bard_song(s)),
        "is_pulsing_bard_song" => b(valid(s)
            && !(s.formula.buff_duration == 0xFFFF
                || s.formula.recast_time > 0
                || s.formula.mana > 0
                || has(s, se::TEMPORARY_PETS)
                || has(s, se::FAMILIAR))),
        "is_discipline_buff" => b(valid(s) && ints.is_discipline != 0 && tt == ST_SELF),
        "is_discipline" | "is_combat_skill" => b(is_discipline(s)),
        "is_resurrection_effects" => b(valid(s) && c.resurrection_ids.contains(&i32::from(s.id))),
        "is_rune_spell" => b(has(s, se::RUNE)),
        "is_magic_rune_spell" => b(has(s, se::ABSORB_MAGIC_ATT)),
        "is_mana_tap_spell" => b(has(s, se::CURRENT_MANA) && tt == ST_TAP),
        "is_alliance_spell" => b(has(s, se::ADD_FACTION)),
        "is_death_save_spell" => b(has(s, se::DEATH_SAVE)),
        "is_partial_death_save_spell" | "is_full_death_save_spell" => {
            let want = if name == "is_partial_death_save_spell" {
                1
            } else {
                2
            };
            b(valid(s)
                && (0..12).any(|i| {
                    s.formula.effect_id[i] == se::DEATH_SAVE && s.formula.base_value[i] == want
                }))
        }
        "is_shadow_step_spell" => b(has(s, se::SHADOW_STEP)),
        "is_succor_spell" => b(has(s, se::SUCCOR)),
        "is_teleport_spell" => b(has(s, se::TELEPORT)),
        "is_translocate_spell" => b(has(s, se::TRANSLOCATE)),
        "is_gate_spell" => b(has(s, se::GATE)),
        "is_illusion_spell" => b(has(s, se::ILLUSION) && tt == ST_SELF),
        "is_ldon_object_spell" => b(has(s, se::APPRAISE_LDON_CHEST)
            || has(s, se::DISARM_LDON_TRAP)
            || has(s, se::UNLOCK_LDON_CHEST)),
        "is_heal_over_time_spell" => b(is_hot(c, s)),
        "is_complete_heal_spell" => b(is_complete_heal(c, s)),
        "is_complete_heal_duration_spell" => b(has(s, se::COMPLETE_HEAL)),
        "is_fast_heal_spell" => b(heal_speed(c, s, false)),
        "is_very_fast_heal_spell" => b(heal_speed(c, s, true)),
        "is_regular_single_target_heal_spell" => b(heal_spell(c, s).is_some_and(|h| {
            h.id == SPELL_MINOR_HEALING
                || (h.formula.cast_time > MAX_FAST_HEAL_CASTING_TIME
                    && t(&h) == ST_TARGET
                    && !is_complete_heal(c, &h)
                    && !is_hot(c, &h)
                    && !is_group(&h)
                    && has_instant_heal_effect(&h))
        })),
        "is_regular_group_heal_spell" => b(heal_spell(c, s).is_some_and(|h| {
            is_group(&h)
                && !is_complete_heal(c, &h)
                && !is_hot(c, &h)
                && has_instant_heal_effect(&h)
        })),
        "is_group_complete_heal_spell" => b(valid(s) && is_complete_heal_any(c, s) && is_group(s)),
        "is_group_heal_over_time_spell" => b(valid(s) && is_hot_any(c, s) && is_group(s)),
        "is_debuff_spell" => b(valid(s)
            && !(is_beneficial(s)
                || has(s, se::CURRENT_HP)
                || is_stun(s)
                || has(s, se::MEZ)
                || has(s, se::CHARM)
                || is_slow(s)
                || has(s, se::ROOT)
                || has(s, se::CANCEL_MAGIC)
                || has(s, se::MOVEMENT_SPEED)
                || is_fear(s)
                || has(s, se::INSTANT_HATE)
                || has(s, se::TOSS_UP))),
        "is_resist_debuff_spell" => b(valid(s)
            && !is_beneficial(s)
            && [
                se::RESIST_FIRE,
                se::RESIST_COLD,
                se::RESIST_POISON,
                se::RESIST_DISEASE,
                se::RESIST_MAGIC,
                se::RESIST_ALL,
                se::RESIST_CORRUPTION,
            ]
            .iter()
            .any(|&e| has(s, e))),
        "is_self_conversion_spell" => b(valid(s) && tt == ST_SELF && {
            let idx = |e: i32| (0..12).find(|&i| s.formula.effect_id[i] == e);
            match (idx(se::CURRENT_MANA), idx(se::CURRENT_HP)) {
                (Some(m), Some(h)) => s.formula.base_value[m] > 0 && s.formula.base_value[h] < 0,
                _ => false,
            }
        }),
        "is_buff_spell" => b(is_buff(s)),
        "is_persist_death_spell" => b(valid(s) && s.persist_death),
        "is_suspendable_spell" => b(valid(s) && s.suspendable),
        // no IsValidSpell check upstream
        "is_cast_on_fade_duration_spell" => b(s
            .formula
            .effect_id
            .iter()
            .any(|&e| matches!(e, 289 | 373 | 377))),
        "is_distance_modifier_spell" => b(valid(s)
            && ints.max_dist > ints.min_dist
            && (ints.max_dist_mod != 0.0 || ints.min_dist_mod != 0.0)),
        "is_rest_allowed_spell" => b(valid(s) && ints.allow_rest != 0),
        "is_no_detrimental_spell_aggro_spell" => b(valid(s) && s.no_detrimental_spell_aggro),
        "is_stackable_dot" => b(valid(s)
            && !(s.dot_exempt
                || s.formula.good_effect != 0
                || s.formula.buff_duration_formula == 0)
            && (has(s, se::CURRENT_HP) || has(s, se::GRAVITY_EFFECT))),
        "is_short_duration_buff" => b(valid(s) && s.short_buff),
        "is_target_required_for_spell" => b(target_required(s)),
        "is_virus_spell" => b(valid(s)
            && ints.viral_targets != 0
            && ints.viral_timer != 0
            && ints.viral_range != 0),
        "is_cast_while_invisible_spell" => b(valid(s) && (s.cast_not_standing || s.sneak)),
        "is_cast_restricted_spell" => b(valid(s) && CAST_RESTRICTED.contains(&s.id)),
        "is_cast_not_standing_spell" => b(valid(s) && s.cast_not_standing),
        "is_instrument_modifier_applied_to_spell_effect" => b(valid(s)
            && match a_i {
                se::CURRENT_MANA | 189 => s.formula.buff_duration == 0,
                11 | 98 | 119 | 18 | 30 | 86 | 19 | 417 | 351 | 310 | 21 | 31 | 63 | 27 | 329
                | 180 | 158 | 161 | 162 | 179 | 260 | 261 | 270 | 152 | 361 | 12 | 314 | 28
                | 315 | 29 | 316 | 13 | 57 | 14 | 89 | 298 | 160 => false,
                _ => true,
            }),
        "is_stun_spell" => b(is_stun(s)),
        "is_mesmerize_spell" => b(has(s, se::MEZ)),
        "is_charm_spell" => b(has(s, se::CHARM)),
        "is_health_spell" => b(has(s, se::CURRENT_HP)),
        "is_percental_heal_spell" => b(is_percental_heal(s)),
        "is_blind_spell" => b(has(s, se::BLIND)),
        "is_invisible_spell" => b([
            se::INVISIBILITY,
            se::INVISIBILITY2,
            se::INVIS_VS_UNDEAD,
            se::INVIS_VS_UNDEAD2,
            se::INVIS_VS_ANIMALS,
            se::IMPROVED_INVIS_ANIMALS,
        ]
        .iter()
        .any(|&e| has(s, e))),
        "is_haste_spell" => b(valid(s)
            && (0..12)
                .find(|&i| s.formula.effect_id[i] == se::ATTACK_SPEED)
                .is_some_and(|i| s.formula.base_value[i] < 100)),
        "is_invulnerability_spell" => b(has(s, se::DIVINE_AURA)),
        "is_summon_spell" => b(valid(s)
            && (0..12).any(|i| {
                matches!(
                    s.formula.effect_id[i],
                    se::SUMMON_PET | se::SUMMON_ITEM | se::SUMMON_PC
                )
            })),
        "is_summon_item_spell" => b(has(s, se::SUMMON_ITEM)),
        "is_summon_skeleton_spell" => b(has(s, se::NEC_PET)),
        "is_summon_pc_spell" => b(has(s, se::SUMMON_PC)),
        "is_pet_spell" => b(is_summon_pet(s)),
        "is_summon_pet_spell" => b(is_summon_pet(s)),
        "is_cure_spell" => b(valid(s)
            && [
                se::DISEASE_COUNTER,
                se::POISON_COUNTER,
                se::CURSE_COUNTER,
                se::CORRUPTION_COUNTER,
            ]
            .iter()
            .any(|&e| s.formula.effect_id.contains(&e))
            && is_beneficial(s)),
        "is_improved_damage_spell" => b(has(s, se::IMPROVED_DAMAGE)),
        "is_improved_healing_spell" => b(has(s, se::IMPROVED_HEAL)),
        "is_increase_duration_spell" => b(has(s, se::INCREASE_SPELL_DURATION)),
        "is_increase_range_spell" => b(has(s, se::INCREASE_RANGE)),
        "is_mana_cost_reduction_spell" => b(has(s, se::REDUCE_MANA_COST)),
        "is_cast_time_reduction_spell" => b(has(s, se::INCREASE_SPELL_HASTE)),
        "is_targetable_ae_spell" => b(valid(s)
            && matches!(
                tt,
                ST_AE_TARGET
                    | ST_TARGET_AE_TAP
                    | ST_AE_TARGET_HATE_LIST
                    | ST_TARGET_AE_NO_PLAYERS_PETS
                    | ST_UNDEAD_AE
                    | ST_SUMMONED_AE
            )),
        "is_sacrifice_spell" => b(has(s, se::SACRIFICE)),
        "is_disease_counter_spell" => b(has(s, se::DISEASE_COUNTER)),
        "is_poison_counter_spell" => b(has(s, se::POISON_COUNTER)),
        "is_group_only_spell" => b(valid(s) && s.formula.good_effect == 2),
        "is_fear_spell" => b(is_fear(s)),
        "is_harmony_spell" => b(is_harmony(s)),
        "is_lifetap_spell" => {
            b(valid(s) && (tt == ST_TAP || tt == ST_TARGET_AE_TAP || s.id == 2115))
        }
        "is_damage_spell" => b(is_damage(s)),
        "is_spell_usable_in_this_zone_type" => b(valid(s)
            && (ints.zone_type == -1
                || ints.zone_type == (if a == usize::MAX { c.zone_type } else { a_i }))),
        "get_spell_trigger_spell_id" => n(i64::from(trigger(c, s, a_i))),
        "get_spell_minimum_level" => n(if valid(s) {
            i64::from(*s.formula.classes.iter().take(16).min().unwrap_or(&255))
        } else {
            255
        }),
        "get_spell_level" => {
            let l = if valid(s) && (1..=16).contains(&a) {
                i64::from(s.formula.classes[a - 1])
            } else {
                255
            };
            n(if l > i64::from(c.max_level) { 255 } else { l })
        }
        "get_spell_resist_type" => n(i64::from(s.formula.resist_type)),
        "get_spell_target_type" => n(i64::from(tt)),
        "get_spell_partial_melee_rune_reduction" => {
            n(first_value(s, se::MITIGATE_MELEE_DAMAGE, false))
        }
        "get_spell_partial_magic_rune_reduction" => {
            n(first_value(s, se::MITIGATE_SPELL_DAMAGE, false))
        }
        "get_spell_partial_melee_rune_amount" => n(first_value(s, se::MITIGATE_MELEE_DAMAGE, true)),
        "get_spell_partial_magic_rune_amount" => n(first_value(s, se::MITIGATE_SPELL_DAMAGE, true)),
        "get_spell_viral_minimum_spread_time" => n(if valid(s) {
            i64::from(ints.viral_targets)
        } else {
            0
        }),
        "get_spell_viral_maximum_spread_time" => n(if valid(s) {
            i64::from(ints.viral_timer)
        } else {
            0
        }),
        "get_spell_viral_spread_range" => n(if valid(s) {
            i64::from(ints.viral_range)
        } else {
            0
        }),
        "get_spell_proc_limit_timer" => {
            // proc_type of ProcType (spdat.h): 1 = melee, 2 = ranged, 3 = defensive; any other kind finds no proc effect
            let mut next = false;
            let mut out = 0;
            if valid(s) {
                for i in 0..12 {
                    let e = s.formula.effect_id[i];
                    next |= match a {
                        1 => e == se::WEAPON_PROC || e == se::ADD_MELEE_PROC,
                        2 => e == se::RANGED_PROC,
                        3 => e == se::DEFENSIVE_PROC,
                        _ => false,
                    };
                    if next && e == se::PROC_TIMER_MODIFIER {
                        out = i64::from(s.limit_value[i]);
                        break;
                    }
                }
            }
            n(out)
        }
        "get_spell_effect_description_number" => n(if valid(s) {
            i64::from(ints.effect_desc_num)
        } else {
            -1
        }),
        "get_spell_furious_bash" => {
            let mut m = 0;
            let mut limit = false;
            for i in 0..12 {
                if s.formula.effect_id[i] == se::SPELL_HATE_MOD {
                    m = i64::from(s.formula.base_value[i]);
                } else if s.formula.effect_id[i] == se::LIMIT_EFFECT
                    && s.formula.base_value[i] == 999
                {
                    limit = true;
                }
            }
            n(if valid(s) && limit { m } else { 0 })
        }
        "get_spell_effect_index" => n(if valid(s) {
            (0..12)
                .find(|&i| s.formula.effect_id[i] == a_i)
                .map_or(-1, |i| i as i64)
        } else {
            -1
        }),
        "calculate_poison_counters" => n(counters(s, se::POISON_COUNTER)),
        "calculate_disease_counters" => n(counters(s, se::DISEASE_COUNTER)),
        "calculate_curse_counters" => n(counters(s, se::CURSE_COUNTER)),
        "calculate_corruption_counters" => n(counters(s, se::CORRUPTION_COUNTER)),
        "calculate_counters" => n([
            se::POISON_COUNTER,
            se::DISEASE_COUNTER,
            se::CURSE_COUNTER,
            se::CORRUPTION_COUNTER,
        ]
        .iter()
        .map(|&e| counters(s, e))
        .find(|&v| v != 0)
        .unwrap_or(0)),
        "get_spell_nimbus_effect" => n(if valid(s) {
            i64::from(ints.nimbus_effect)
        } else {
            0
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn spell(id: u16, f: impl FnOnce(&mut SpellData)) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        f(&mut s);
        s
    }
    fn ctx<'a>(get: &'a dyn Fn(u16) -> Option<Arc<SpellData>>) -> Ctx<'a> {
        Ctx {
            get,
            zone_type: 1,
            resurrection_ids: [756, 757],
            max_level: 70,
        }
    }
    fn is(s: &SpellData, c: &Ctx, name: &str, a: usize) -> bool {
        matches!(spell_pred(s, c, name, a), Some(ItemVal::Bool(true)))
    }

    #[test]
    fn nukes_stuns_and_cures() {
        let none = |_: u16| None;
        let c = ctx(&none);
        let nuke = spell(100, |s| {
            s.formula.effect_id = [254; 12];
            s.formula.effect_id[0] = 0;
            s.formula.base_value[0] = -100;
            s.formula.buff_duration = 0;
            s.formula.good_effect = 0;
            s.aoe_range = 20.0;
        });
        assert!(is(&nuke, &c, "is_pure_nuke_spell", 0));
        assert!(is(&nuke, &c, "is_ae_nuke_spell", 0));
        assert!(!is(&nuke, &c, "is_ae_rain_nuke_spell", 0));
        assert!(is(&nuke, &c, "is_damage_spell", 0));
        assert!(is(&nuke, &c, "is_detrimental_spell", 0));
        assert!(!is(&nuke, &c, "is_stun_spell", 0));
        let stun = spell(101, |s| s.formula.effect_id[0] = 21);
        assert!(is(&stun, &c, "is_stun_spell", 0));
        assert!(is(&stun, &c, "is_effect_in_spell", 21));
        assert!(!is(&stun, &c, "is_effect_in_spell", 22));
        // spell ids under 2 are not valid
        let low = spell(1, |s| s.formula.effect_id[0] = 21);
        assert!(!is(&low, &c, "is_stun_spell", 0));
    }

    #[test]
    fn heals_follow_the_trigger_spell() {
        let heal = Arc::new(spell(300, |s| {
            s.formula.effect_id[0] = 0;
            s.formula.base_value[0] = 500;
            s.formula.good_effect = 1;
            s.formula.cast_time = 1500;
        }));
        let h2 = heal.clone();
        let get = move |id: u16| (id == 300).then(|| h2.clone());
        let c = ctx(&get);
        assert!(is(&heal, &c, "is_fast_heal_spell", 0));
        assert!(!is(&heal, &c, "is_very_fast_heal_spell", 0));
        let trig = spell(301, |s| {
            s.formula.effect_id[0] = 340;
            s.limit_value[0] = 300;
        });
        assert!(is(&trig, &c, "is_fast_heal_spell", 0));
        assert_eq!(
            spell_pred(&trig, &c, "get_spell_trigger_spell_id", 0),
            Some(ItemVal::Int(300))
        );
        assert_eq!(
            spell_pred(&trig, &c, "get_spell_trigger_spell_id", 21),
            Some(ItemVal::Int(0))
        );
    }

    #[test]
    fn getters() {
        let none = |_: u16| None;
        let c = ctx(&none);
        let s = spell(500, |s| {
            s.formula.effect_id[2] = 162;
            s.formula.base_value[2] = 40;
            s.formula.max_value[2] = 300;
            s.formula.classes[3] = 20;
            s.formula.target_type = 6;
        });
        assert_eq!(
            spell_pred(&s, &c, "get_spell_partial_melee_rune_reduction", 0),
            Some(ItemVal::Int(40))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_partial_melee_rune_amount", 0),
            Some(ItemVal::Int(300))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_level", 4),
            Some(ItemVal::Int(20))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_level", 99),
            Some(ItemVal::Int(255))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_effect_index", 162),
            Some(ItemVal::Int(2))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_effect_index", 5),
            Some(ItemVal::Int(-1))
        );
        assert_eq!(
            spell_pred(&s, &c, "get_spell_target_type", 0),
            Some(ItemVal::Int(6))
        );
        assert!(spell_pred(&s, &c, "bogus", 0).is_none());
    }
}
