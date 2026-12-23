//! Spell formulas: effect values, buff durations, resists, mana cost, cast time and duration focus
//! (zone/spell_effects.cpp, zone/spells.cpp, zone/effects.cpp, zone/mob.cpp) and the spell predicates
//! of common/spdat.cpp they use.

use crate::Formulas;
use crate::input::input_struct;
use crate::mob::{Mob, class, special, sum3};
use crate::rng::EqRandom;

/// `EFFECT_COUNT`
pub const EFFECT_COUNT: usize = 12;
/// `MAX_RESISTABLE_EFFECTS`
pub const MAX_RESISTABLE_EFFECTS: usize = 12;

/// `focusType` values (zone/common.h) the ported formulas read; `Mob::focus` is indexed by these.
pub mod focus {
    pub const SPELL_HASTE: usize = 1;
    pub const SPELL_DURATION: usize = 2;
    pub const RANGE: usize = 3;
    pub const MANA_COST: usize = 5;
    pub const RESIST_RATE: usize = 11;
    pub const SPELL_DUR_BY_TIC: usize = 21;
    pub const FC_BASE_EFFECTS: usize = 30;
    pub const FC_RESIST_INCOMING: usize = 37;
    pub const FC_CAST_TIME_MOD2: usize = 40;
    pub const FC_CAST_TIME_AMT: usize = 41;
    /// `HIGHEST_FOCUS`
    pub const HIGHEST: usize = 44;
}

/// Spell effect ids (`SE_*`, common/spdat.h) the formulas compare against.
pub mod se {
    pub const CURRENT_HP: i32 = 0;
    pub const CURRENT_MANA: i32 = 15;
    pub const FEAR: i32 = 23;
    pub const CANCEL_MAGIC: i32 = 27;
    pub const CHANGE_FRENZY_RAD: i32 = 30;
    pub const LULL: i32 = 18;
    pub const ILLUSION: i32 = 58;
    pub const CURRENT_HP_ONCE: i32 = 79;
    pub const HARMONY: i32 = 86;
    pub const CHA: i32 = 10;
    pub const REDUCE_MANA_COST: i32 = 132;
    pub const STACKING_COMMAND_BLOCK: i32 = 148;
    pub const STACKING_COMMAND_OVERWRITE: i32 = 149;
    pub const CURRENT_ENDURANCE: i32 = 189;
    pub const DISPEL_BENEFICIAL: i32 = 209;
    pub const BLANK: i32 = 254;
    pub const COMPLETE_HEAL: i32 = 101;
    pub const BARD_AE_DOT: i32 = 334;
    pub const MANA_BURN: i32 = 350;
    pub const AC_V2: i32 = 416;
    pub const GRAVITY_EFFECT: i32 = 424;
    pub const IMPROVED_TAUNT: i32 = 444;
}

/// `RESIST_*` (common/spdat.h)
pub mod resist {
    pub const NONE: u8 = 0;
    pub const MAGIC: u8 = 1;
    pub const FIRE: u8 = 2;
    pub const COLD: u8 = 3;
    pub const POISON: u8 = 4;
    pub const DISEASE: u8 = 5;
    pub const CHROMATIC: u8 = 6;
    pub const PRISMATIC: u8 = 7;
    pub const PHYSICAL: u8 = 8;
    pub const CORRUPTION: u8 = 9;
}

const ST_UNDEAD: i32 = 10;
const ST_TAP: i32 = 13;
const ST_TARGET_AE_TAP: i32 = 20;
const SPELL_HARM_TOUCH: u16 = 88;
const SPELL_HARM_TOUCH2: u16 = 2821;
const SPELL_IMP_HARM_TOUCH: u16 = 2774;
const SPELL_ANCIENT_LIFEBANE: u16 = 2115;
const SPELL_MINOR_ILLUSION: u16 = 287;
const SPELL_ILLUSION_TREE: u16 = 601;
const SPELL_RESURRECTION_SICKNESS: [u32; 5] = [756, 5249, 37624, 757, 13087];
const DISCIPLINE_EXCEPTIONS: [u16; 7] = [5027, 5028, 5029, 5030, 5031, 5032, 8476];

input_struct! {
    /// The `SPDat_Spell_Struct` fields the formulas read (common/spdat.h, same types).
    pub struct Spell {
        /// The record exists and has a `player_1` tag (what IsValidSpell checks besides the id).
        "valid" valid: bool = false,
        /// `IsDetrimentalSpell(id)`: given, because IsBeneficialSpell is not ported.
        "detrimental" detrimental: bool = false,
        "formula" formula: [u32; EFFECT_COUNT] = [0; EFFECT_COUNT],
        "base_value" base_value: [i32; EFFECT_COUNT] = [0; EFFECT_COUNT],
        "max_value" max_value: [i32; EFFECT_COUNT] = [0; EFFECT_COUNT],
        "effect_id" effect_id: [i32; EFFECT_COUNT] = [0; EFFECT_COUNT],
        "buff_duration_formula" buff_duration_formula: u32 = 0,
        "buff_duration" buff_duration: u32 = 0,
        "skill" skill: i32 = 0,
        "no_resist" no_resist: i32 = 0,
        "pvp_resist_base" pvp_resist_base: i32 = 0,
        "resist_difficulty" resist_difficulty: i16 = 0,
        "target_type" target_type: i32 = 0,
        "max_resist" max_resist: i32 = 0,
        "min_resist" min_resist: i32 = 0,
        "pvp_duration" pvp_duration: i32 = 0,
        "pvp_duration_cap" pvp_duration_cap: i32 = 0,
        "resist_type" resist_type: i32 = 0,
        "no_partial_resist" no_partial_resist: bool = false,
        "mana" mana: i32 = 0,
        "cast_time" cast_time: u32 = 0,
        "recast_time" recast_time: u32 = 0,
        "recovery_time" recovery_time: u32 = 0,
        "good_effect" good_effect: i8 = 0,
        "endurance_cost" endurance_cost: i32 = 0,
        "endurance_upkeep" endurance_upkeep: i32 = 0,
        "classes" classes: [u8; 16] = [0; 16],
    }
}

pub(crate) fn is_valid_spell(id: u16, s: &Spell) -> bool {
    id >= 2 && s.valid
}
pub(crate) fn is_effect_in_spell<F: Formulas + ?Sized>(
    f: &F,
    id: u16,
    s: &Spell,
    effect: i32,
) -> bool {
    f.is_valid_spell(id, s) && s.effect_id.contains(&effect)
}
pub(crate) fn is_blank_spell_effect<F: Formulas + ?Sized>(
    f: &F,
    id: u16,
    s: &Spell,
    i: usize,
) -> bool {
    if !f.is_valid_spell(id, s) {
        return false;
    }
    let e = s.effect_id[i];
    e == se::BLANK
        || (e == se::CHA && s.base_value[i] == 0 && s.formula[i] == 100)
        || e == se::STACKING_COMMAND_BLOCK
        || e == se::STACKING_COMMAND_OVERWRITE
}
pub(crate) fn is_instrument_modifier_applied<F: Formulas + ?Sized>(
    f: &F,
    id: u16,
    s: &Spell,
    effect: i32,
) -> bool {
    if !f.is_valid_spell(id, s) {
        return false;
    }
    match effect {
        se::CURRENT_ENDURANCE | se::CURRENT_MANA => s.buff_duration == 0,
        // the effects bard modifiers never touch (haste/slow, lull, stun, mez, invis, ...)
        11 | 98 | 119 | 18 | 30 | 86 | 19 | 417 | 351 | 310 | 21 | 31 | 63 | 27 | 329 | 180
        | 158 | 161 | 162 | 179 | 260 | 261 | 270 | 152 | 361 | 12 | 314 | 28 | 315 | 29 | 316
        | 13 | 57 | 14 | 89 | 298 | 160 => false,
        _ => true,
    }
}
pub(crate) fn is_lifetap_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    f.is_valid_spell(id, s)
        && (s.target_type == ST_TAP
            || s.target_type == ST_TARGET_AE_TAP
            || id == SPELL_ANCIENT_LIFEBANE)
}
pub(crate) fn is_damage_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    if !f.is_valid_spell(id, s) || f.is_lifetap_spell(id, s) {
        return false;
    }
    (0..EFFECT_COUNT).any(|i| {
        s.base_value[i] < 0
            && (s.effect_id[i] == se::CURRENT_HP_ONCE || s.effect_id[i] == se::CURRENT_HP)
    })
}
pub(crate) fn is_partial_resistable_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    if !f.is_valid_spell(id, s) || s.no_partial_resist {
        return false;
    }
    match (0..EFFECT_COUNT).find(|&i| !f.is_blank_spell_effect(id, s, i)) {
        Some(i) => {
            s.base_value[i] < 0
                && (s.effect_id[i] == se::CURRENT_HP_ONCE || s.effect_id[i] == se::CURRENT_HP)
        }
        None => false,
    }
}
pub(crate) fn is_dispel_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    f.is_valid_spell(id, s)
        && (f.is_effect_in_spell(id, s, se::CANCEL_MAGIC)
            || f.is_effect_in_spell(id, s, se::DISPEL_BENEFICIAL))
}
pub(crate) fn is_fear_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    f.is_effect_in_spell(id, s, se::FEAR)
}
pub(crate) fn is_harmony_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    f.is_effect_in_spell(id, s, se::CHANGE_FRENZY_RAD)
        || f.is_effect_in_spell(id, s, se::HARMONY)
        || f.is_effect_in_spell(id, s, se::LULL)
}
pub(crate) fn is_harm_touch_spell(id: u16) -> bool {
    id == SPELL_HARM_TOUCH || id == SPELL_HARM_TOUCH2 || id == SPELL_IMP_HARM_TOUCH
}
pub(crate) fn is_resurrection_sickness_spell(id: u16) -> bool {
    SPELL_RESURRECTION_SICKNESS.contains(&(id as u32))
}
pub(crate) fn is_discipline<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    f.is_valid_spell(id, s) && s.mana == 0 && (s.endurance_cost != 0 || s.endurance_upkeep != 0)
}
pub(crate) fn is_pure_nuke_spell<F: Formulas + ?Sized>(f: &F, id: u16, s: &Spell) -> bool {
    if !f.is_valid_spell(id, s) {
        return false;
    }
    let effect_count = (0..EFFECT_COUNT)
        .filter(|&i| !f.is_blank_spell_effect(id, s, i))
        .count();
    effect_count == 1
        && f.is_effect_in_spell(id, s, se::CURRENT_HP)
        && s.buff_duration == 0
        && f.is_damage_spell(id, s)
}
pub(crate) fn is_bard_instrument_skill(skill: i32) -> bool {
    matches!(skill, 12 | 41 | 49 | 54 | 70)
}

pub(crate) fn calc_buff_duration_formula(level: i32, formula: i32, duration: i32) -> i32 {
    let temp = match formula {
        1 => {
            if level > 3 {
                level / 2
            } else {
                1
            }
        }
        2 => {
            if level > 3 {
                level / 2 + 5
            } else {
                6
            }
        }
        3 => 30 * level,
        4 => 50,
        5 => 2,
        6 => level / 2 + 2,
        7 => level,
        8 => level + 10,
        9 => 2 * level + 10,
        10 => 3 * level + 10,
        11 => 30 * (level + 3),
        12 => {
            if level > 7 {
                level / 4
            } else {
                1
            }
        }
        13 => 4 * level + 10,
        14 => 5 * (level + 2),
        15 => 10 * (level + 10),
        50 => return -1,
        51 => return -4,
        _ if formula < 200 => return 0,
        _ => formula,
    };
    if duration != 0 && duration < temp {
        duration
    } else {
        temp
    }
}

pub(crate) fn calc_buff_duration<F: Formulas + ?Sized>(
    f: &F,
    r: &F::R,
    spell_id: u16,
    s: &Spell,
    caster: &F::M,
    target: &F::M,
    caster_level_override: i32,
) -> i32 {
    let caster = caster.as_ref();
    let target = target.as_ref();
    let rules = r.as_ref();
    if !f.is_valid_spell(spell_id, s) {
        return 0;
    }
    let (formula, duration) = if s.detrimental && target.is_client && caster.is_client {
        (s.pvp_duration, s.pvp_duration_cap)
    } else {
        (s.buff_duration_formula as i32, s.buff_duration as i32)
    };
    let mut castlevel = caster.caster_level;
    if caster_level_override > 0 {
        castlevel = caster_level_override;
    }
    let mut res = f.calc_buff_duration_formula(castlevel, formula, duration);
    if (target.aabonuses.illusion_persistence != 0
        || target.spellbonuses.illusion_persistence != 0
        || target.itembonuses.illusion_persistence != 0
        || rules.spells_illusions_always_persist)
        && spell_id != SPELL_MINOR_ILLUSION
        && spell_id != SPELL_ILLUSION_TREE
        && f.is_effect_in_spell(spell_id, s, se::ILLUSION)
    {
        res = 10000;
    }
    res
}

/// `Mob::CalcSpellEffectValue_formula` result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectValue {
    pub value: i64,
    /// The C++ sets `degenerating_effects = true` (formulas 107, 108, 120, 122, 1001-1998).
    pub degenerating: bool,
}

/// `Mob::CalcSpellEffectValue` options
#[derive(Clone, Copy, Debug)]
pub struct EffectArgs<'a, M = Mob> {
    pub caster_level: i32,
    pub instrument_mod: u32,
    pub caster: Option<&'a M>,
    /// The entity resolved from the buff's caster ID, if supplied.
    pub buff_caster: Option<&'a M>,
    pub ticsremaining: i32,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn calc_spell_effect_value_formula<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    formula: u32,
    base_value: i64,
    max_value: i64,
    caster_level: i32,
    s: &Spell,
    ticsremaining: i32,
    rng: &mut dyn EqRandom,
) -> EffectValue {
    let mob = m.as_ref();
    let ubase = base_value.abs();
    let updownsign: i64 = if max_value < base_value && max_value != 0 {
        -1
    } else {
        1
    };
    let mut degenerating = false;
    let cl = caster_level;
    let buff_tics =
        || f.calc_buff_duration_formula(cl, s.buff_duration_formula as i32, s.buff_duration as i32);
    let ticdif = |remaining: i32| (buff_tics() - (remaining - 1).max(0)).max(0) as i64;
    let above = |lvl: i32, n: i64| {
        if cl > lvl {
            updownsign * n * (cl - lvl) as i64
        } else {
            0
        }
    };
    let mut result: i64 = match formula {
        60 | 70 => ubase / 100,
        0 | 100 => ubase,
        101 => updownsign * (ubase + (cl / 2) as i64),
        102 => updownsign * (ubase + cl as i64),
        103 => updownsign * (ubase + (cl * 2) as i64),
        104 => updownsign * (ubase + (cl * 3) as i64),
        105 => updownsign * (ubase + (cl * 4) as i64),
        107 => {
            degenerating = true;
            updownsign * (ubase - ticdif(ticsremaining))
        }
        108 => {
            degenerating = true;
            updownsign * (ubase - 2 * ticdif(ticsremaining))
        }
        109 => updownsign * (ubase + (cl / 4) as i64),
        110 => ubase + (cl / 6) as i64,
        111 => updownsign * (ubase + 6 * (cl - 16) as i64),
        112 => updownsign * (ubase + 8 * (cl - 24) as i64),
        113 => updownsign * (ubase + 10 * (cl - 34) as i64),
        114 => updownsign * (ubase + 15 * (cl - 44) as i64),
        115 => ubase + if cl > 15 { 7 * (cl - 15) as i64 } else { 0 },
        116 => ubase + if cl > 24 { 10 * (cl - 24) as i64 } else { 0 },
        117 => ubase + if cl > 34 { 13 * (cl - 34) as i64 } else { 0 },
        118 => ubase + if cl > 44 { 20 * (cl - 44) as i64 } else { 0 },
        119 => ubase + (cl / 8) as i64,
        120 => {
            degenerating = true;
            updownsign * (ubase - 5 * ticdif(ticsremaining))
        }
        121 => ubase + (cl / 3) as i64,
        122 => {
            degenerating = true;
            updownsign * (ubase - 12 * ticdif(ticsremaining))
        }
        123 => rng.int(ubase as i32, max_value.abs() as i32) as i64,
        124 => ubase + above(50, 1),
        125 => ubase + above(50, 2),
        126 => ubase + above(50, 3),
        127 => ubase + above(50, 4),
        128 => ubase + above(50, 5),
        129 => ubase + above(50, 10),
        130 => ubase + above(50, 15),
        131 => ubase + above(50, 20),
        132 => ubase + above(50, 25),
        137 => ubase - (ubase as f32 * (mob.hp_ratio / 100.0)) as i32 as i64,
        138 => {
            let maxhps = mob.max_hp / 2;
            if mob.current_hp <= maxhps {
                // fixed vs C++: GetMaxHP() < 2 divides by zero there (a crash); 0 here
                if maxhps == 0 {
                    0
                } else {
                    -(ubase * mob.current_hp / maxhps)
                }
            } else {
                -ubase
            }
        }
        139 => ubase + if cl > 30 { ((cl - 30) / 2) as i64 } else { 0 },
        140 => ubase + if cl > 30 { (cl - 30) as i64 } else { 0 },
        141 => {
            ubase
                + if cl > 30 {
                    ((3 * cl - 90) / 2) as i64
                } else {
                    0
                }
        }
        142 => ubase + if cl > 30 { (2 * cl - 60) as i64 } else { 0 },
        143 => ubase + (3 * cl / 4) as i64,
        144 => ubase + (cl * 10) as i64 + ((cl - 40) * 20) as i64,
        201 | 203 => max_value,
        f if f < 100 => ubase + (cl as u32).wrapping_mul(f) as i64,
        f if f > 1000 && f < 1999 => {
            degenerating = true;
            updownsign * (ubase - (f - 1000) as i64 * ticdif(ticsremaining))
        }
        f if (2000..=2650).contains(&f) => {
            ubase * (cl as u32).wrapping_mul(f - 2000).wrapping_add(1) as i64
        }
        _ => 0,
    };
    if max_value != 0 {
        if updownsign == 1 {
            if result > max_value {
                result = max_value;
            }
        } else if result < max_value {
            result = max_value;
        }
    }
    if base_value < 0 && result > 0 {
        result *= -1;
    }
    EffectValue {
        value: result,
        degenerating,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn calc_spell_effect_value<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    spell_id: u16,
    s: &Spell,
    effect_id: i32,
    a: EffectArgs<'_, F::M>,
    rng: &mut dyn EqRandom,
) -> i64 {
    if !f.is_valid_spell(spell_id, s) || effect_id < 0 || effect_id >= EFFECT_COUNT as i32 {
        return 0;
    }
    let e = effect_id as usize;
    if f.is_blank_spell_effect(spell_id, s, e) {
        return 0;
    }
    let formula = s.formula[e] as i32 as u32;
    // LuaMod::CalcSpellEffectValue_formula: a Lua mod may give the formula's value
    let nums = [
        ("formula", f64::from(formula)),
        ("base_value", f64::from(s.base_value[e])),
        ("max_value", f64::from(s.max_value[e])),
        ("caster_level", f64::from(a.caster_level)),
        ("spell_id", f64::from(spell_id)),
        ("ticsremaining", f64::from(a.ticsremaining)),
    ];
    let me = [("self", m.as_ref())];
    let hook = r
        .as_ref()
        .mods
        .ignore("CalcSpellEffectValue_formula", &me, &nums, None);
    let mut effect_value = match hook {
        Some(c) => c.ret.unwrap_or(0.0) as i64 as i32,
        None => {
            f.calc_spell_effect_value_formula(
                m,
                formula,
                s.base_value[e] as i64,
                s.max_value[e] as i64,
                a.caster_level,
                s,
                a.ticsremaining,
                rng,
            )
            .value as i32
        }
    };
    if f.is_bard_instrument_skill(s.skill)
        && f.is_instrument_modifier_applied(spell_id, s, s.effect_id[e])
    {
        effect_value = effect_value.wrapping_mul(a.instrument_mod as i32) / 10;
    }
    if let Some(c) = a.caster
        && c.as_ref().class != class::BARD
        && c.as_ref().base_effect_focus
    {
        let m = c.as_ref().focus[focus::FC_BASE_EFFECTS] as i32;
        effect_value = effect_value.wrapping_add(effect_value.wrapping_mul(m) / 100);
    } else if a.instrument_mod > 10
        && a.buff_caster
            .is_some_and(|c| c.as_ref().class != class::BARD)
    {
        effect_value = effect_value.wrapping_mul(a.instrument_mod as i32) / 10;
    }
    effect_value as i64
}

pub(crate) fn get_resist<F: Formulas + ?Sized>(m: &F::M, resist_type: u8) -> i32 {
    let mob = m.as_ref();
    match resist_type {
        resist::FIRE => mob.fr,
        resist::COLD => mob.cr,
        resist::MAGIC => mob.mr,
        resist::DISEASE => mob.dr,
        resist::POISON => mob.pr,
        resist::CORRUPTION => mob.corrup,
        resist::PRISMATIC => (mob.fr + mob.cr + mob.mr + mob.dr + mob.pr) / 5,
        resist::CHROMATIC => mob.fr.min(mob.cr).min(mob.mr).min(mob.dr).min(mob.pr),
        resist::PHYSICAL if mob.is_npc => mob.phr,
        _ => 0,
    }
}

pub(crate) fn calc_resist_chance_bonus<F: Formulas + ?Sized>(m: &F::M) -> i16 {
    let mob = m.as_ref();
    let mut c = mob.spellbonuses.resist_spell_chance + mob.itembonuses.resist_spell_chance;
    if mob.is_of_client_bot() {
        c += mob.aabonuses.resist_spell_chance;
    }
    c as i16
}

pub(crate) fn calc_fear_resist_chance<F: Formulas + ?Sized>(m: &F::M) -> i16 {
    let mob = m.as_ref();
    let mut c = sum3(mob, |b| b.resist_fear_chance);
    if mob.spellbonuses.fearless || mob.itembonuses.fearless || mob.aabonuses.fearless {
        c = 100;
    }
    c as i16
}

pub(crate) fn try_spell_effect_resist<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    spell_id: u16,
    s: &Spell,
    rng: &mut dyn EqRandom,
) -> bool {
    let mob = m.as_ref();
    if !f.is_valid_spell(spell_id, s) {
        return false;
    }
    let (aa, it, sp) = (
        &mob.aabonuses.se_resist,
        &mob.itembonuses.se_resist,
        &mob.spellbonuses.se_resist,
    );
    if aa[1] == 0 && sp[1] == 0 && it[1] == 0 {
        return false;
    }
    for &eff in &s.effect_id {
        if eff == se::BLANK {
            continue;
        }
        for d in (0..MAX_RESISTABLE_EFFECTS * 2).step_by(2) {
            let mut resist_chance = 0;
            for b in [aa, it, sp] {
                if eff == b[d] {
                    resist_chance += b[d + 1];
                }
            }
            if resist_chance != 0 {
                if rng.roll(resist_chance) {
                    return true;
                }
                break;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resist_spell<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    mut resist_type: u8,
    spell_id: u16,
    s: &Spell,
    caster: Option<&F::M>,
    own_owner: Option<&F::M>,
    o: ResistOptions,
    rng: &mut dyn EqRandom,
) -> f32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let Some(caster) = caster else { return 100.0 };
    if spell_id != 0 && !f.is_valid_spell(spell_id, s) {
        return 0.0;
    }
    if mob.special_ability(special::CASTING_FROM_RANGE_IMMUNITY) != 0
        && !caster.as_ref().in_combat_range
    {
        return 0.0;
    }
    if mob.special_ability(special::MAGIC_IMMUNITY) != 0 {
        return 0.0;
    }
    let mut resist_modifier: i32 = if o.use_resist_override {
        o.resist_override
    } else if mob.is_client && caster.as_ref().is_client {
        s.pvp_resist_base
    } else {
        s.resist_difficulty as i32
    };
    if caster
        .as_ref()
        .special_ability(special::CASTING_RESIST_DIFFICULTY)
        != 0
    {
        resist_modifier += caster.as_ref().special_param[special::CASTING_RESIST_DIFFICULTY][0];
    }
    resist_modifier =
        (resist_modifier as i64 - 2 * caster.as_ref().focus[focus::RESIST_RATE]) as i32;
    resist_modifier = (resist_modifier as i64 - mob.focus[focus::FC_RESIST_INCOMING]) as i32;

    let is_fear = f.is_fear_spell(spell_id, s);
    if is_fear && rng.roll(f.calc_fear_resist_chance(m) as i32) {
        return 0.0;
    }
    if !o.charm_tick {
        if resist_type != resist::NONE && f.try_spell_effect_resist(m, spell_id, s, rng) {
            return 0.0;
        }
        if s.no_resist == 0 && resist_type != resist::NONE {
            let resist_bonuses = f.calc_resist_chance_bonus(m) as i32;
            if resist_bonuses != 0
                && rng.roll(resist_bonuses)
                && !f.is_resurrection_sickness_spell(spell_id)
            {
                return 0.0;
            }
        }
    }
    if f.is_harm_touch_spell(spell_id) && caster.as_ref().is_client && caster.as_ref().unholy_aura {
        resist_type = resist::DISEASE;
    }
    if resist_type == resist::NONE || s.no_resist != 0 {
        return 100.0;
    }
    let mut target_resist = f.get_resist(m, resist_type);
    let mut level = mob.level as i32;
    if rules.spells_july242002_pet_resists
        && mob.is_pet_owner_of_client_bot()
        && caster.as_ref().is_npc
        && !caster.as_ref().is_pet_owner_of_client_bot()
        && let Some(ow) = own_owner
    {
        target_resist = target_resist.max(f.get_resist(ow, resist_type));
        // the owner's level, even when the pet is higher
        level = ow.as_ref().level as i32;
    }
    let mut resist_chance = 0;
    let caster_level = if o.level_override > 0 {
        o.level_override as u8
    } else {
        caster.as_ref().level
    } as i32;
    let mut temp_level_diff = level - caster_level;
    let falloff = rules.spells_resist_falloff;
    let level_mod = if resist_type == resist::PHYSICAL {
        f.resist_physical(temp_level_diff, caster_level as u8)
    } else {
        if mob.is_npc && level >= falloff {
            temp_level_diff = ((falloff - 1) - caster_level).max(0);
        }
        if mob.is_of_client_bot() && level >= 21 && temp_level_diff > 15 {
            temp_level_diff = 15;
        }
        if mob.is_npc && temp_level_diff < -9 {
            temp_level_diff = -9;
        }
        let mut lm = temp_level_diff * temp_level_diff / 2;
        if temp_level_diff < 0 {
            lm = -lm;
        }
        if mob.is_npc && (caster_level - level) < -20 {
            lm = 1000;
        }
        if mob.is_npc && f.is_damage_spell(spell_id, s) && level >= 17 {
            let level_diff = if level >= falloff {
                ((falloff - 1) - caster_level).max(0)
            } else {
                level - caster_level
            };
            lm += 2 * level_diff;
        }
        lm
    };
    if o.charisma_check {
        let mut charisma = caster.as_ref().cha as i16;
        if is_fear && s.target_type != ST_UNDEAD {
            if charisma < 100 {
                resist_modifier -= 20;
            } else if charisma <= 255 {
                resist_modifier += (charisma as i32 - 100) / 8;
            }
        } else if charisma >= 75 {
            if charisma as i32 > rules.spells_charisma_effectiveness_cap {
                charisma = rules.spells_charisma_effectiveness_cap as i16;
            }
            resist_modifier -= (charisma as i32 - 75) / rules.spells_charisma_effectiveness;
        } else {
            resist_modifier += ((75 - charisma as i32) / 10) * 6;
        }
    }
    if !o.charisma_check && f.is_harmony_spell(spell_id, s) {
        target_resist = 15;
    }
    resist_chance += level_mod;
    if rules.spells_enable_resist_soft_cap {
        // the C++ leaves this uninitialized at level 60 and below; 0 here
        let soft = if mob.level > 60 {
            (mob.level as i32 - 60) * 10
        } else {
            0
        };
        let cap = rules.spells_spell_resist_soft_cap;
        resist_chance += if target_resist + resist_modifier > cap + soft {
            cap + soft
        } else {
            target_resist + resist_modifier
        };
    } else {
        resist_chance += resist_modifier;
        resist_chance += target_resist;
    }
    if resist_chance > s.max_resist && s.max_resist != 0 {
        resist_chance = s.max_resist;
    }
    if resist_chance < s.min_resist && s.min_resist != 0 {
        resist_chance = s.min_resist;
    }
    if o.charm_tick {
        let min_charm =
            ((100.0f32 / rules.spells_charm_break_check_chance as f32) / 66.0 * 100.0) * 2.0;
        if resist_chance < min_charm as i32 {
            resist_chance = min_charm as i32;
        }
    }
    if o.is_root {
        let min_root =
            ((100.0f32 / rules.spells_root_break_check_chance as f32) / 22.0 * 100.0) * 2.0;
        if resist_chance < min_root as i32 {
            resist_chance = min_root as i32;
        }
    }
    let roll = rng.int(
        0,
        if rules.spells_enable_resist_soft_cap {
            rules.spells_spell_resist_soft_cap
        } else {
            200
        },
    );
    if roll > resist_chance {
        return 100.0;
    }
    if !f.is_partial_resistable_spell(spell_id, s) {
        return 0.0;
    }
    if resist_chance < 1 {
        resist_chance = 1;
    }
    let mut partial_modifier = (150 * (resist_chance - roll)) / resist_chance;
    if mob.is_npc {
        if level > caster_level && level >= 17 && caster_level <= 50 {
            partial_modifier += 5;
        }
        if level >= 30 && caster_level < 50 {
            partial_modifier += caster_level - 25;
        }
        if level < 15 {
            partial_modifier -= 5;
        }
    }
    if caster.as_ref().is_npc && (level - caster_level) >= 20 {
        partial_modifier = (partial_modifier as f64 + (level - caster_level) as f64 * 1.5) as i32;
    }
    if partial_modifier <= 0 {
        100.0
    } else if partial_modifier >= 100 {
        0.0
    } else {
        100.0 - partial_modifier as f32
    }
}

pub(crate) fn specialize_skill_value<F: Formulas + ?Sized>(m: &F::M, s: &Spell) -> u16 {
    let mob = m.as_ref();
    match s.skill {
        4 => mob.skill[43],  // Abjuration -> SpecializeAbjure
        5 => mob.skill[44],  // Alteration
        14 => mob.skill[45], // Conjuration
        18 => mob.skill[46], // Divination
        24 => mob.skill[47], // Evocation
        _ => 0,
    }
}

pub(crate) fn act_spell_cost<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    spell_id: u16,
    s: &Spell,
    mut cost: i32,
    full_focus_buff: bool,
    rng: &mut dyn EqRandom,
) -> i32 {
    let mob = m.as_ref();
    let frenzied_devastation = sum3(mob, |b| b.frenzied_devastation) as i16;
    if frenzied_devastation != 0 && f.is_pure_nuke_spell(spell_id, s) {
        cost *= 2;
    }
    // kept: classes[(class % 17) - 1] reads before the array for class 0 and 17; Rust reads 0 there
    let class_min = ((mob.class % 17) as usize)
        .checked_sub(1)
        .map_or(0, |i| s.classes[i]);
    if mob.itembonuses.clairvoyance != 0 && class_min as i32 >= mob.level as i32 - 5 {
        let mana_back = (mob.itembonuses.clairvoyance * rng.int(1, 100) / 100).min(cost);
        cost -= mana_back;
    }
    let spec = f.specialize_skill_value(m, s) as i32;
    let mut percent_mana_reduction = if spec != 0 { 1 + spec / 20 } else { 0 };
    let focus_redux = mob.focus[focus::MANA_COST] as i16;
    percent_mana_reduction += focus_redux as i32;
    cost -= cost * percent_mana_reduction / 100;
    if focus_redux >= 100 && full_focus_buff {
        cost = 1;
    }
    cost.max(0)
}

pub(crate) fn act_spell_duration<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    spell_id: u16,
    s: &Spell,
    duration: i32,
) -> i32 {
    let mob = m.as_ref();
    // `Bot::GetActSpellDuration` (bot.cpp:5830): the focus and the AAs, whole numbers, no discipline exception and no
    // odd rounding
    if mob.is_bot {
        let increase = (100 + mob.focus[focus::SPELL_DURATION]) as i32 + mob.bot_aa_dur_increase;
        let tic_inc = mob.focus[focus::SPELL_DUR_BY_TIC] + i64::from(mob.bot_aa_dur_tics);
        return (i64::from(duration) * i64::from(increase) / 100 + tic_inc) as i32;
    }
    if f.is_discipline(spell_id, s) && !DISCIPLINE_EXCEPTIONS.contains(&spell_id) {
        return duration;
    }
    let increase = (100 + mob.focus[focus::SPELL_DURATION]) as i32;
    let tic_inc = mob.focus[focus::SPELL_DUR_BY_TIC] as i32;
    let focused = ((duration * increase) as f32 / 100.0) + tic_inc as f32;
    let ifocused = focused as i32;
    if (focused - ifocused as f32).abs() < f32::EPSILON || ifocused % 2 != 0 {
        ifocused
    } else {
        ifocused + 1
    }
}

pub(crate) fn act_spell_casttime<F: Formulas + ?Sized>(
    m: &F::M,
    s: &Spell,
    mut casttime: i32,
) -> i32 {
    let mob = m.as_ref();
    let mut cast_reducer = mob.focus[focus::SPELL_HASTE] as i32;
    let cast_reducer_amt = mob.focus[focus::FC_CAST_TIME_AMT] as i32;
    let cast_reducer_no_limit = mob.focus[focus::FC_CAST_TIME_MOD2] as i32;
    if mob.level > 50
        && casttime >= 3000
        && s.good_effect == 0
        && matches!(
            mob.class,
            class::RANGER | class::SHADOW_KNIGHT | class::PALADIN | class::BEASTLORD
        )
    {
        cast_reducer += 15.min(mob.level as i32 - 50) * 3;
    }
    cast_reducer = cast_reducer.min(50);
    cast_reducer += cast_reducer_no_limit;
    casttime = casttime * (100 - cast_reducer) / 100;
    casttime -= cast_reducer_amt;
    casttime.max(0)
}

pub(crate) fn act_spell_range<F: Formulas + ?Sized>(m: &F::M, range: f32) -> f32 {
    let mob = m.as_ref();
    let mut extrange = 100.0f32;
    extrange += mob.focus[focus::RANGE] as f32;
    (range * extrange) / 100.0
}

/// `Mob::ResistSpell` flags
#[derive(Clone, Copy, Debug, Default)]
pub struct ResistOptions {
    pub use_resist_override: bool,
    pub resist_override: i32,
    pub charisma_check: bool,
    pub charm_tick: bool,
    pub is_root: bool,
    /// -1 (or 0) for none
    pub level_override: i32,
}

pub(crate) fn resist_physical(level_diff: i32, caster_level: u8) -> i32 {
    if level_diff == 0 {
        return 0;
    }
    if level_diff > 0 {
        let fall_off = if caster_level <= 12 {
            3
        } else {
            caster_level as i32 / 4
        };
        if level_diff > fall_off || level_diff >= 15 {
            ((level_diff * 10) + level_diff) * 2
        } else {
            level_diff * level_diff / 2
        }
    } else {
        -(level_diff * level_diff / 2)
    }
}

pub(crate) fn extra_spell_amt<F: Formulas + ?Sized>(
    r: &F::R,
    s: &Spell,
    mut extra_spell_amt: i64,
    base_spell_dmg: i64,
) -> i64 {
    let rules = r.as_ref();
    if rules.spells_flat_item_extra_spell_amt {
        return if rules.spells_item_extra_spell_amt_calc_as_percent {
            base_spell_dmg.abs() * extra_spell_amt / 100
        } else {
            extra_spell_amt
        };
    }
    let total_cast_time = if s.recast_time >= s.recovery_time {
        s.recast_time.wrapping_add(s.cast_time)
    } else {
        s.recovery_time.wrapping_add(s.cast_time)
    } as i32 as i64;
    if total_cast_time > 0 && total_cast_time <= 2500 {
        extra_spell_amt = extra_spell_amt * 25 / 100;
    } else if total_cast_time > 2500 && total_cast_time < 7000 {
        extra_spell_amt = extra_spell_amt * (167 * ((total_cast_time - 1000) / 1000)) / 1000;
    } else {
        extra_spell_amt = extra_spell_amt * total_cast_time / 7000;
    }
    if extra_spell_amt * 2 > base_spell_dmg.abs() {
        extra_spell_amt = base_spell_dmg.abs() / 2;
    }
    if rules.spells_item_extra_spell_amt_calc_as_percent {
        return base_spell_dmg.abs() * extra_spell_amt / 100;
    }
    extra_spell_amt
}

#[cfg(test)]
mod duration_formula_tests {
    use super::calc_buff_duration_formula as f;

    /// spells.cpp:2994: a spell row with duration 50 and formula 0 (a hand-made row that leaves the formula out) has
    /// no buff duration, so no buff lands; formula 200 and up is its own tic count, capped by the duration
    #[test]
    fn a_zero_formula_gives_no_buff() {
        assert_eq!(f(20, 0, 50), 0);
        assert_eq!(f(20, 3, 50), 50);
        assert_eq!(f(20, 200, 50), 50);
        assert_eq!(f(20, 7, 0), 20);
    }
}
