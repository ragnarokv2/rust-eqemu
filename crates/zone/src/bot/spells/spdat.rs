//! The spell predicates the bot spell AI uses beyond `quest_spell_preds.rs` (common/spdat.cpp), and
//! `Bot::IsValidSpellTypeBySpellID` (bot.cpp:11666).

// The bot spell AI is ported in steps; what a later step calls is dead until then.
#![allow(dead_code)]

use eq_quest_lua::ItemVal;

use super::types as t;
use crate::quest_spell_preds::{Ctx, spell_pred};
use crate::spell_data::SpellData;

mod se {
    pub const CURRENT_HP: i32 = 0;
    pub const MOVEMENT_SPEED: i32 = 3;
    pub const ATTACK_SPEED: i32 = 11;
    pub const SEE_INVIS: i32 = 13;
    pub const WATER_BREATHING: i32 = 14;
    pub const BIND_AFFINITY: i32 = 25;
    pub const CANCEL_MAGIC: i32 = 27;
    pub const DESTROY: i32 = 41;
    pub const RESIST_FIRE: i32 = 46;
    pub const RESIST_COLD: i32 = 47;
    pub const RESIST_POISON: i32 = 48;
    pub const RESIST_DISEASE: i32 = 49;
    pub const RESIST_MAGIC: i32 = 50;
    pub const RUNE: i32 = 55;
    pub const LEVITATE: i32 = 57;
    pub const DAMAGE_SHIELD: i32 = 59;
    pub const IDENTIFY: i32 = 61;
    pub const WIPE_HATE_LIST: i32 = 63;
    pub const FEIGN_DEATH: i32 = 74;
    pub const ABSORB_MAGIC_ATT: i32 = 78;
    pub const CURRENT_HP_ONCE: i32 = 79;
    pub const REVIVE: i32 = 81;
    pub const TELEPORT: i32 = 83;
    pub const SUCCOR: i32 = 88;
    pub const MODEL_SIZE: i32 = 89;
    pub const SUMMON_CORPSE: i32 = 91;
    pub const INSTANT_HATE: i32 = 92;
    pub const ROOT: i32 = 99;
    pub const TRANSLOCATE: i32 = 104;
    pub const RESIST_ALL: i32 = 111;
    pub const DEATH_SAVE: i32 = 150;
    pub const TEMPORARY_PETS: i32 = 152;
    pub const HATE: i32 = 192;
    pub const DISPEL_BENEFICIAL: i32 = 209;
    pub const CHANGE_HEIGHT: i32 = 298;
    pub const REDUCE_HATE: i32 = 321;
    pub const GATE_TO_HOME_CITY: i32 = 322;
    pub const RESIST_CORRUPTION: i32 = 370;
    pub const ATTACK_SPEED4: i32 = 371;
}

const ST_PET: i32 = 14;
const ST_SUMMONED_PET: i32 = 38;
/// `SPELL_NATURES_RECOVERY`
const SPELL_NATURES_RECOVERY: u16 = 2520;
const SPELL_MINOR_HEALING: u16 = 200;
const MAX_FAST_HEAL_CASTING_TIME: u32 = 2000;

/// A predicate of `quest_spell_preds::spell_pred` by its Lua name.
fn pred(s: &SpellData, c: &Ctx, name: &str) -> bool {
    matches!(spell_pred(s, c, name, 0), Some(ItemVal::Bool(true)))
}

fn has(s: &SpellData, e: i32) -> bool {
    s.formula.effect_id.contains(&e)
}

fn index(s: &SpellData, e: i32) -> Option<usize> {
    s.formula.effect_id.iter().position(|&x| x == e)
}

fn base_of(s: &SpellData, e: i32) -> Option<i32> {
    index(s, e).map(|i| s.formula.base_value[i])
}

fn valid(s: &SpellData, c: &Ctx) -> bool {
    pred(s, c, "is_valid_spell")
}

/// `IsBlankSpellEffect` slots are skipped by the resistance and damage shield predicates.
fn non_blank_effects<'a>(s: &'a SpellData, c: &'a Ctx) -> impl Iterator<Item = i32> + 'a {
    (0..12)
        .filter(move |&i| {
            !matches!(
                spell_pred(s, c, "is_blank_spell_effect", i),
                Some(ItemVal::Bool(true))
            )
        })
        .map(|i| s.formula.effect_id[i])
}

fn is_resist_effect(e: i32) -> bool {
    matches!(
        e,
        se::RESIST_FIRE
            | se::RESIST_COLD
            | se::RESIST_POISON
            | se::RESIST_DISEASE
            | se::RESIST_MAGIC
            | se::RESIST_CORRUPTION
            | se::RESIST_ALL
    )
}

/// `IsEscapeSpell` (spdat.cpp)
pub(crate) fn is_escape(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && (pred(s, c, "is_invulnerability_spell")
            || has(s, se::FEIGN_DEATH)
            || has(s, se::DEATH_SAVE)
            || has(s, se::DESTROY)
            || base_of(s, se::WIPE_HATE_LIST).is_some_and(|b| b > 0))
}

/// `IsHateReduxSpell`
pub(crate) fn is_hate_redux(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && [se::INSTANT_HATE, se::HATE, se::REDUCE_HATE]
            .iter()
            .any(|&e| base_of(s, e).is_some_and(|b| b < 0))
}

/// `IsHateSpell`
pub(crate) fn is_hate(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && [se::HATE, se::INSTANT_HATE]
            .iter()
            .any(|&e| base_of(s, e).is_some_and(|b| b > 0))
}

/// `IsResistanceBuffSpell`: any resist effect
pub(crate) fn is_resistance_buff(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && non_blank_effects(s, c).any(is_resist_effect)
}

/// `IsResistanceOnlySpell`: only resist effects (true for a spell of blank effects)
pub(crate) fn is_resistance_only(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && non_blank_effects(s, c).all(is_resist_effect)
}

/// `IsDamageShieldOnlySpell`
pub(crate) fn is_damage_shield_only(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && non_blank_effects(s, c).all(|e| e == se::DAMAGE_SHIELD)
}

/// `IsDamageShieldAndResistSpell`
pub(crate) fn is_damage_shield_and_resist(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && non_blank_effects(s, c).all(|e| e == se::DAMAGE_SHIELD || is_resist_effect(e))
}

/// `IsDispelSpell`
pub(crate) fn is_dispel(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && (has(s, se::CANCEL_MAGIC) || has(s, se::DISPEL_BENEFICIAL))
}

/// `IsSlowSpell`
pub(crate) fn is_slow(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && (0..12).any(|i| {
            let e = s.formula.effect_id[i];
            e == se::ATTACK_SPEED4 || (e == se::ATTACK_SPEED && s.formula.base_value[i] < 100)
        })
}

/// `IsAERainSpell`
pub(crate) fn is_ae_rain(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && s.aoe_range > 0.0 && s.extra.ints.ae_duration > 1000
}

/// `IsDamageOverTimeSpell`
pub(crate) fn is_damage_over_time(s: &SpellData, c: &Ctx) -> bool {
    if !valid(s, c) || pred(s, c, "is_lifetap_spell") {
        return false;
    }
    if s.formula.good_effect != 0 || s.formula.buff_duration_formula == 0 {
        return false;
    }
    (0..12).any(|i| {
        s.formula.base_value[i] < 0
            && s.formula.effect_id[i] == se::CURRENT_HP
            && s.formula.buff_duration > 1
    })
}

/// `IsAESpell`: an area target type with an AE range
pub(crate) fn is_ae(s: &SpellData, c: &Ctx) -> bool {
    if !valid(s, c) {
        return false;
    }
    // ST_TargetOptional, GroupTeleport, Target, Self, Animal, Undead, Summoned, Tap, Pet, Corpse, Plant, Giant,
    // Dragon, LDoNChest_Cursed, Muramite, SummonedPet, GroupNoPets, Group, GroupClientAndPet, TargetsTarget, PetMaster
    if matches!(
        s.formula.target_type,
        1 | 3
            | 5
            | 6
            | 9
            | 10
            | 11
            | 13
            | 14
            | 15
            | 16
            | 17
            | 18
            | 34
            | 35
            | 38
            | 39
            | 41
            | 43
            | 46
            | 47
    ) {
        return false;
    }
    s.aoe_range > 0.0
}

/// `IsPBAESpell`
pub(crate) fn is_pbae(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c) && s.aoe_range > 0.0 && !pred(s, c, "is_target_required_for_spell")
}

/// `IsAnyAESpell`
pub(crate) fn is_any_ae(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && (pred(s, c, "is_targetable_ae_spell")
            || is_ae(s, c)
            || is_pbae(s, c)
            || pred(s, c, "is_ae_duration_spell")
            || pred(s, c, "is_ae_rain_nuke_spell")
            || is_ae_rain(s, c)
            || pred(s, c, "is_pbae_nuke_spell"))
}

/// `IsAnyBuffSpell`
pub(crate) fn is_any_buff(s: &SpellData, c: &Ctx) -> bool {
    valid(s, c)
        && (s.id == SPELL_NATURES_RECOVERY
            || (pred(s, c, "is_buff_spell")
                && s.is_beneficial()
                && !pred(s, c, "is_bard_song")
                && !is_escape(s, c)
                && !pred(s, c, "is_summon_pet_spell")
                && !has(s, se::TEMPORARY_PETS)))
}

/// `IsAnyNukeOrStunSpell`
pub(crate) fn is_any_nuke_or_stun(s: &SpellData, c: &Ctx) -> bool {
    if !valid(s, c) || pred(s, c, "is_self_conversion_spell") || is_escape(s, c) {
        return false;
    }
    pred(s, c, "is_pbae_nuke_spell")
        || pred(s, c, "is_ae_rain_nuke_spell")
        || pred(s, c, "is_pure_nuke_spell")
        || pred(s, c, "is_stun_spell")
        || (pred(s, c, "is_damage_spell") && !is_damage_over_time(s, c))
}

/// `IsRegularPetHealSpell`: the C++ looks at the spell itself or its trigger spell; with `spell_id` reassigned to 0
/// when there is neither, the second look (CurrentHPOnce) is on spell 0 and never finds a spell (kept).
pub(crate) fn is_regular_pet_heal(s: &SpellData, c: &Ctx) -> bool {
    let h = if has(s, se::CURRENT_HP) {
        Some(s.clone())
    } else {
        trigger_spell(s, c, se::CURRENT_HP)
    };
    let Some(h) = h else { return false };
    if h.id == SPELL_MINOR_HEALING {
        return true;
    }
    if h.formula.cast_time > MAX_FAST_HEAL_CASTING_TIME
        && matches!(h.formula.target_type, ST_PET | ST_SUMMONED_PET)
        && !pred(&h, c, "is_complete_heal_spell")
        && !pred(&h, c, "is_heal_over_time_spell")
        && !pred(&h, c, "is_group_spell")
    {
        return (0..12).any(|i| {
            h.formula.base_value[i] > 0
                && h.formula.buff_duration == 0
                && matches!(h.formula.effect_id[i], se::CURRENT_HP | se::CURRENT_HP_ONCE)
        });
    }
    false
}

/// `GetSpellTriggerSpellID(spell, effect)`: the spell a SpellTrigger-like effect of `effect` names (base value of the
/// first effect slot that has a trigger), None for none.
pub(crate) fn trigger_spell(s: &SpellData, c: &Ctx, effect: i32) -> Option<SpellData> {
    // the trigger effects: SE_TriggerOnCast / SE_SpellTrigger / ... carry the spell id in base_value; the
    // predicate module's own lookup does the matching for the heal checks
    let id = match spell_pred(
        s,
        c,
        "get_spell_trigger_spell_id",
        usize::try_from(effect).unwrap_or(0),
    ) {
        Some(ItemVal::Int(v)) if v > 0 => v as u16,
        _ => return None,
    };
    (c.get)(id).map(|a| (*a).clone())
}

/// `IsAnyHealSpell`
pub(crate) fn is_any_heal(s: &SpellData, c: &Ctx) -> bool {
    if !valid(s, c) || s.id == SPELL_NATURES_RECOVERY {
        return false;
    }
    pred(s, c, "is_heal_over_time_spell")
        || pred(s, c, "is_group_heal_over_time_spell")
        || pred(s, c, "is_fast_heal_spell")
        || pred(s, c, "is_very_fast_heal_spell")
        || pred(s, c, "is_regular_single_target_heal_spell")
        || pred(s, c, "is_regular_group_heal_spell")
        || pred(s, c, "is_complete_heal_spell")
        || pred(s, c, "is_group_complete_heal_spell")
        || is_regular_pet_heal(s, c)
}

/// `Bot::IsValidSpellTypeBySpellID` (bot.cpp:11666): may a spell of this kind be cast as `spell_type`.
pub(crate) fn is_valid_spell_type_by_spell_id(spell_type: u16, s: &SpellData, c: &Ctx) -> bool {
    if t::is_ae(spell_type) && !is_any_ae(s, c) {
        return false;
    }
    if t::is_group(spell_type) && !pred(s, c, "is_group_spell") {
        return false;
    }
    let beneficial = s.is_beneficial();
    if t::is_detrimental(spell_type) && beneficial {
        return false;
    }
    if t::is_beneficial(spell_type) && !beneficial {
        return false;
    }
    let p = |name: &str| pred(s, c, name);
    let in_spell = |e: i32| has(s, e);
    match spell_type {
        t::NUKE => is_any_nuke_or_stun(s, c) && !p("is_stun_spell"),
        t::REGULAR_HEAL | t::PET_REGULAR_HEALS => {
            is_any_heal(s, c)
                && !p("is_very_fast_heal_spell")
                && !p("is_fast_heal_spell")
                && !p("is_complete_heal_spell")
                && !p("is_heal_over_time_spell")
                && !p("is_buff_spell")
        }
        t::ROOT | t::AE_ROOT => !beneficial && in_spell(se::ROOT),
        t::BUFF | t::PRE_COMBAT_BUFF | t::PET_BUFFS => {
            if p("is_buff_spell")
                && beneficial
                && !p("is_bard_song")
                && !is_resistance_only(s, c)
                && !is_damage_shield_only(s, c)
                && !is_damage_shield_and_resist(s, c)
            {
                !(spell_type != t::PET_BUFFS
                    && matches!(s.formula.target_type, ST_PET | ST_SUMMONED_PET))
            } else {
                false
            }
        }
        t::ESCAPE => is_escape(s, c),
        t::PET => p("is_summon_pet_spell") || in_spell(se::TEMPORARY_PETS),
        t::LIFETAP | t::AE_LIFETAP => !beneficial && p("is_lifetap_spell"),
        t::SNARE | t::AE_SNARE => !beneficial && in_spell(se::MOVEMENT_SPEED),
        t::DOT | t::AE_DOT => !beneficial && (p("is_stackable_dot") || is_damage_over_time(s, c)),
        t::DISPEL | t::AE_DISPEL => is_dispel(s, c),
        t::IN_COMBAT_BUFF => {
            !p("is_bard_song")
                && ((p("is_self_conversion_spell") && s.formula.buff_duration < 1)
                    || (spell_type == t::IN_COMBAT_BUFF && is_any_buff(s, c)))
        }
        t::MEZ | t::AE_MEZ => p("is_mesmerize_spell"),
        t::CHARM => p("is_charm_spell"),
        t::SLOW | t::AE_SLOW => !beneficial && is_slow(s, c),
        t::DEBUFF | t::AE_DEBUFF => p("is_debuff_spell") && !is_hate_redux(s, c) && !is_hate(s, c),
        t::CURE | t::GROUP_CURES | t::PET_CURES => p("is_cure_spell"),
        t::RESURRECT => in_spell(se::REVIVE),
        t::HATE_REDUX => is_hate_redux(s, c),
        t::IN_COMBAT_BUFF_SONG | t::OUT_OF_COMBAT_BUFF_SONG | t::PRE_COMBAT_BUFF_SONG => {
            p("is_buff_spell") && beneficial && p("is_bard_song")
        }
        t::FEAR | t::AE_FEAR => p("is_fear_spell"),
        t::STUN | t::AE_STUN => !beneficial && p("is_stun_spell"),
        t::HATE_LINE | t::AE_HATE_LINE => !beneficial && is_hate(s, c),
        t::COMPLETE_HEAL | t::GROUP_COMPLETE_HEALS | t::PET_COMPLETE_HEALS => {
            p("is_complete_heal_spell") || p("is_group_complete_heal_spell")
        }
        t::FAST_HEALS | t::PET_FAST_HEALS => p("is_fast_heal_spell"),
        t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => p("is_very_fast_heal_spell"),
        t::GROUP_HEALS => p("is_regular_group_heal_spell"),
        t::HOT_HEALS | t::GROUP_HOT_HEALS | t::PET_HOT_HEALS => {
            p("is_heal_over_time_spell") || p("is_group_heal_over_time_spell")
        }
        t::AE_NUKES => {
            !beneficial && !is_ae_rain(s, c) && !p("is_pbae_nuke_spell") && !p("is_stun_spell")
        }
        t::AE_RAINS => p("is_ae_rain_nuke_spell") && !p("is_stun_spell"),
        t::PBAE_NUKE => p("is_pbae_nuke_spell") && !p("is_stun_spell"),
        t::RESIST_BUFFS | t::PET_RESIST_BUFFS => {
            is_resistance_buff(s, c) && !in_spell(se::DAMAGE_SHIELD)
        }
        t::DAMAGE_SHIELDS | t::PET_DAMAGE_SHIELDS => beneficial && in_spell(se::DAMAGE_SHIELD),
        t::TELEPORT => beneficial && (in_spell(se::TELEPORT) || in_spell(se::TRANSLOCATE)),
        t::LULL | t::AE_LULL => p("is_harmony_spell"),
        t::SUCCOR => beneficial && in_spell(se::SUCCOR),
        t::BIND_AFFINITY => in_spell(se::BIND_AFFINITY),
        t::IDENTIFY => in_spell(se::IDENTIFY),
        t::LEVITATE => beneficial && in_spell(se::LEVITATE),
        t::RUNE => beneficial && (in_spell(se::ABSORB_MAGIC_ATT) || in_spell(se::RUNE)),
        t::WATER_BREATHING => beneficial && in_spell(se::WATER_BREATHING),
        t::SIZE => beneficial && (in_spell(se::MODEL_SIZE) || in_spell(se::CHANGE_HEIGHT)),
        t::INVISIBILITY => beneficial && (in_spell(se::SEE_INVIS) || p("is_invisible_spell")),
        t::MOVEMENT_SPEED => beneficial && in_spell(se::MOVEMENT_SPEED),
        t::SEND_HOME => {
            beneficial
                && (in_spell(se::GATE_TO_HOME_CITY)
                    || (!s.teleport_zone.is_empty()
                        && (in_spell(se::TELEPORT) || in_spell(se::TRANSLOCATE))))
        }
        t::SUMMON_CORPSE => in_spell(se::SUMMON_CORPSE),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    fn spell(id: u16, f: impl FnOnce(&mut SpellData)) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        f(&mut s);
        s
    }

    fn with<R>(f: impl FnOnce(&Ctx) -> R) -> R {
        let none = |_: u16| -> Option<Arc<SpellData>> { None };
        let c = Ctx {
            get: &none,
            zone_type: 1,
            resurrection_ids: [756, 757],
            max_level: 70,
        };
        f(&c)
    }

    /// spdat.cpp IsHateReduxSpell / IsHateSpell / IsSlowSpell / IsEscapeSpell / IsDispelSpell: by the sign of the
    /// hate base value, the slow base value under 100, a FeignDeath or DeathSave effect, a CancelMagic effect.
    #[test]
    fn effect_predicates() {
        with(|c| {
            let redux = spell(500, |s| {
                s.formula.effect_id[0] = se::REDUCE_HATE;
                s.formula.base_value[0] = -50;
            });
            assert!(is_hate_redux(&redux, c) && !is_hate(&redux, c));
            let hate = spell(501, |s| {
                s.formula.effect_id[0] = se::INSTANT_HATE;
                s.formula.base_value[0] = 200;
            });
            assert!(is_hate(&hate, c) && !is_hate_redux(&hate, c));
            let slow = spell(502, |s| {
                s.formula.effect_id[0] = se::ATTACK_SPEED;
                s.formula.base_value[0] = 70;
            });
            assert!(is_slow(&slow, c));
            let haste = spell(503, |s| {
                s.formula.effect_id[0] = se::ATTACK_SPEED;
                s.formula.base_value[0] = 130;
            });
            assert!(!is_slow(&haste, c));
            let fd = spell(504, |s| s.formula.effect_id[0] = se::FEIGN_DEATH);
            assert!(is_escape(&fd, c) && !is_dispel(&fd, c));
            let dispel = spell(505, |s| s.formula.effect_id[0] = se::CANCEL_MAGIC);
            assert!(is_dispel(&dispel, c));
        });
    }

    /// spdat.cpp IsResistanceBuffSpell / IsResistanceOnlySpell / IsDamageShieldOnlySpell / IsDamageShieldAndResistSpell.
    #[test]
    fn resist_and_damage_shield_predicates() {
        with(|c| {
            let both = spell(510, |s| {
                s.formula.effect_id[0] = se::RESIST_FIRE;
                s.formula.effect_id[1] = se::DAMAGE_SHIELD;
            });
            assert!(is_resistance_buff(&both, c) && !is_resistance_only(&both, c));
            assert!(is_damage_shield_and_resist(&both, c) && !is_damage_shield_only(&both, c));
            let resist = spell(511, |s| s.formula.effect_id[0] = se::RESIST_ALL);
            assert!(is_resistance_only(&resist, c) && is_resistance_buff(&resist, c));
        });
    }

    /// bot.cpp:11666: a root is valid as Root (and AERoot when it is an area spell) but not as a Nuke; a detrimental
    /// type refuses a beneficial spell; Resurrect needs the Revive effect.
    #[test]
    fn spell_types_by_spell() {
        with(|c| {
            let root = spell(520, |s| {
                s.formula.effect_id[0] = se::ROOT;
                s.formula.good_effect = 0;
                s.formula.target_type = 5;
            });
            assert!(is_valid_spell_type_by_spell_id(t::ROOT, &root, c));
            assert!(
                !is_valid_spell_type_by_spell_id(t::AE_ROOT, &root, c),
                "not an area spell"
            );
            assert!(!is_valid_spell_type_by_spell_id(t::BUFF, &root, c));
            let revive = spell(521, |s| {
                s.formula.effect_id[0] = se::REVIVE;
                s.formula.good_effect = 1;
            });
            assert!(is_valid_spell_type_by_spell_id(t::RESURRECT, &revive, c));
            assert!(!is_valid_spell_type_by_spell_id(t::ROOT, &revive, c));
            // a type the switch does not list is valid for any spell that passes the general checks
            assert!(is_valid_spell_type_by_spell_id(
                t::DISC_AGGRESSIVE,
                &revive,
                c
            ));
        });
    }
}
