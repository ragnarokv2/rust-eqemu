//! Spell formulas: effect values, buff durations, resists, mana cost, cast time and duration focus
//! (zone/spell_effects.cpp, zone/spells.cpp, zone/effects.cpp, zone/mob.cpp) and the spell predicates
//! of common/spdat.cpp they use.

use crate::Rules;
use crate::input::input_struct;
use crate::mob::{Mob, class, player_class_bit, special, sum3};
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

/// `IsValidSpell(id)` for a record the caller looked up (`id < SPDAT_RECORDS`).
pub fn is_valid_spell(id: u16, s: &Spell) -> bool {
    id >= 2 && s.valid
}
/// `IsEffectInSpell`
pub fn is_effect_in_spell(id: u16, s: &Spell, effect: i32) -> bool {
    is_valid_spell(id, s) && s.effect_id.contains(&effect)
}
/// `IsBlankSpellEffect`
pub fn is_blank_spell_effect(id: u16, s: &Spell, i: usize) -> bool {
    if !is_valid_spell(id, s) {
        return false;
    }
    let e = s.effect_id[i];
    e == se::BLANK
        || (e == se::CHA && s.base_value[i] == 0 && s.formula[i] == 100)
        || e == se::STACKING_COMMAND_BLOCK
        || e == se::STACKING_COMMAND_OVERWRITE
}
/// `IsInstrumentModifierAppliedToSpellEffect`
pub fn is_instrument_modifier_applied(id: u16, s: &Spell, effect: i32) -> bool {
    if !is_valid_spell(id, s) {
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
/// `IsLifetapSpell`
pub fn is_lifetap_spell(id: u16, s: &Spell) -> bool {
    is_valid_spell(id, s)
        && (s.target_type == ST_TAP
            || s.target_type == ST_TARGET_AE_TAP
            || id == SPELL_ANCIENT_LIFEBANE)
}
/// `IsDamageSpell`
pub fn is_damage_spell(id: u16, s: &Spell) -> bool {
    if !is_valid_spell(id, s) || is_lifetap_spell(id, s) {
        return false;
    }
    (0..EFFECT_COUNT).any(|i| {
        s.base_value[i] < 0
            && (s.effect_id[i] == se::CURRENT_HP_ONCE || s.effect_id[i] == se::CURRENT_HP)
    })
}
/// `IsPartialResistableSpell`: decided by the first non-blank effect.
pub fn is_partial_resistable_spell(id: u16, s: &Spell) -> bool {
    if !is_valid_spell(id, s) || s.no_partial_resist {
        return false;
    }
    match (0..EFFECT_COUNT).find(|&i| !is_blank_spell_effect(id, s, i)) {
        Some(i) => {
            s.base_value[i] < 0
                && (s.effect_id[i] == se::CURRENT_HP_ONCE || s.effect_id[i] == se::CURRENT_HP)
        }
        None => false,
    }
}
/// `IsDispelSpell`
pub fn is_dispel_spell(id: u16, s: &Spell) -> bool {
    is_valid_spell(id, s)
        && (is_effect_in_spell(id, s, se::CANCEL_MAGIC)
            || is_effect_in_spell(id, s, se::DISPEL_BENEFICIAL))
}
/// `IsFearSpell`
pub fn is_fear_spell(id: u16, s: &Spell) -> bool {
    is_effect_in_spell(id, s, se::FEAR)
}
/// `IsHarmonySpell`
pub fn is_harmony_spell(id: u16, s: &Spell) -> bool {
    is_effect_in_spell(id, s, se::CHANGE_FRENZY_RAD)
        || is_effect_in_spell(id, s, se::HARMONY)
        || is_effect_in_spell(id, s, se::LULL)
}
/// `IsHarmTouchSpell`
pub fn is_harm_touch_spell(id: u16) -> bool {
    id == SPELL_HARM_TOUCH || id == SPELL_HARM_TOUCH2 || id == SPELL_IMP_HARM_TOUCH
}
/// `IsResurrectionSicknessSpell`
pub fn is_resurrection_sickness_spell(id: u16) -> bool {
    SPELL_RESURRECTION_SICKNESS.contains(&(id as u32))
}
/// `IsDiscipline`
pub fn is_discipline(id: u16, s: &Spell) -> bool {
    is_valid_spell(id, s) && s.mana == 0 && (s.endurance_cost != 0 || s.endurance_upkeep != 0)
}
/// `IsPureNukeSpell`
pub fn is_pure_nuke_spell(id: u16, s: &Spell) -> bool {
    if !is_valid_spell(id, s) {
        return false;
    }
    let effect_count = (0..EFFECT_COUNT)
        .filter(|&i| !is_blank_spell_effect(id, s, i))
        .count();
    effect_count == 1
        && is_effect_in_spell(id, s, se::CURRENT_HP)
        && s.buff_duration == 0
        && is_damage_spell(id, s)
}
/// `EQ::skills::IsBardInstrumentSkill` (brass, singing, stringed, wind, percussion)
pub fn is_bard_instrument_skill(skill: i32) -> bool {
    matches!(skill, 12 | 41 | 49 | 54 | 70)
}

/// `CalcBuffDuration_formula` (zone/spells.cpp)
pub fn calc_buff_duration_formula(level: i32, formula: i32, duration: i32) -> i32 {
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

/// `Mob::CalcBuffDuration`. (The C++ substitutes one mob for the other when either is null.)
pub fn calc_buff_duration(
    r: &Rules,
    spell_id: u16,
    s: &Spell,
    caster: &Mob,
    target: &Mob,
    caster_level_override: i32,
) -> i32 {
    if !is_valid_spell(spell_id, s) {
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
    let mut res = calc_buff_duration_formula(castlevel, formula, duration);
    if (target.aabonuses.illusion_persistence != 0
        || target.spellbonuses.illusion_persistence != 0
        || target.itembonuses.illusion_persistence != 0
        || r.spells_illusions_always_persist)
        && spell_id != SPELL_MINOR_ILLUSION
        && spell_id != SPELL_ILLUSION_TREE
        && is_effect_in_spell(spell_id, s, se::ILLUSION)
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
pub struct EffectArgs<'a> {
    pub caster_level: i32,
    pub instrument_mod: u32,
    pub caster: Option<&'a Mob>,
    pub ticsremaining: i32,
}

impl Mob {
    /// `Mob::CalcSpellEffectValue_formula` (the Lua hook is not ported). `s` is `spells[spell_id]`.
    #[allow(clippy::too_many_arguments)]
    pub fn calc_spell_effect_value_formula(
        &self,
        formula: u32,
        base_value: i64,
        max_value: i64,
        caster_level: i32,
        s: &Spell,
        ticsremaining: i32,
        rng: &mut impl EqRandom,
    ) -> EffectValue {
        let ubase = base_value.abs();
        let updownsign: i64 = if max_value < base_value && max_value != 0 {
            -1
        } else {
            1
        };
        let mut degenerating = false;
        let cl = caster_level;
        let buff_tics = || {
            calc_buff_duration_formula(cl, s.buff_duration_formula as i32, s.buff_duration as i32)
        };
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
            111 => updownsign * (ubase + 6 * 0.max(cl - 16) as i64),
            112 => updownsign * (ubase + 8 * 0.max(cl - 24) as i64),
            113 => updownsign * (ubase + 10 * 0.max(cl - 34) as i64),
            114 => updownsign * (ubase + 15 * 0.max(cl - 44) as i64),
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
                updownsign * (ubase - 12 * ticdif(ticsremaining.min(s.buff_duration as i32)))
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
            137 => ubase - (ubase as f32 * (self.hp_ratio / 100.0)) as i32 as i64,
            138 => {
                let maxhps = self.max_hp / 2;
                if self.current_hp <= maxhps {
                    // fixed vs C++: GetMaxHP() < 2 divides by zero there (a crash); 0 here
                    if maxhps == 0 {
                        0
                    } else {
                        -(ubase * self.current_hp / maxhps)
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

    /// `Mob::CalcSpellEffectValue`
    pub fn calc_spell_effect_value(
        &self,
        r: &Rules,
        spell_id: u16,
        s: &Spell,
        effect_id: i32,
        a: EffectArgs,
        rng: &mut impl EqRandom,
    ) -> i64 {
        if !is_valid_spell(spell_id, s) || effect_id < 0 || effect_id >= EFFECT_COUNT as i32 {
            return 0;
        }
        let e = effect_id as usize;
        if is_blank_spell_effect(spell_id, s, e) {
            return 0;
        }
        let formula = s.formula[e] as i32 as u32;
        let mut effect_value = self
            .calc_spell_effect_value_formula(
                formula,
                s.base_value[e] as i64,
                s.max_value[e] as i64,
                a.caster_level,
                s,
                a.ticsremaining,
                rng,
            )
            .value as i32;
        if is_bard_instrument_skill(s.skill)
            && is_instrument_modifier_applied(spell_id, s, s.effect_id[e])
        {
            effect_value = effect_value * a.instrument_mod as i32 / 10;
        }
        if let Some(c) = a.caster
            && c.has_class(r, class::BARD)
            && c.base_effect_focus
        {
            let m = c.focus[focus::FC_BASE_EFFECTS] as i32;
            effect_value += effect_value * m / 100;
        }
        effect_value as i64
    }

    /// `Mob::GetResist`
    pub fn get_resist(&self, resist_type: u8) -> i32 {
        match resist_type {
            resist::FIRE => self.fr,
            resist::COLD => self.cr,
            resist::MAGIC => self.mr,
            resist::DISEASE => self.dr,
            resist::POISON => self.pr,
            resist::CORRUPTION => self.corrup,
            resist::PRISMATIC => (self.fr + self.cr + self.mr + self.dr + self.pr) / 5,
            resist::CHROMATIC => self.fr.min(self.cr).min(self.mr).min(self.dr).min(self.pr),
            resist::PHYSICAL if self.is_npc => self.phr,
            _ => 0,
        }
    }

    /// `Mob::CalcResistChanceBonus`
    pub fn calc_resist_chance_bonus(&self) -> i16 {
        let mut c = self.spellbonuses.resist_spell_chance + self.itembonuses.resist_spell_chance;
        if self.is_of_client_bot() {
            c += self.aabonuses.resist_spell_chance;
        }
        c as i16
    }

    /// `Mob::CalcFearResistChance`
    pub fn calc_fear_resist_chance(&self) -> i16 {
        let mut c = sum3(self, |b| b.resist_fear_chance);
        if self.spellbonuses.fearless || self.itembonuses.fearless || self.aabonuses.fearless {
            c = 100;
        }
        c as i16
    }

    /// `Mob::TrySpellEffectResist`
    pub fn try_spell_effect_resist(
        &self,
        spell_id: u16,
        s: &Spell,
        rng: &mut impl EqRandom,
    ) -> bool {
        if !is_valid_spell(spell_id, s) {
            return false;
        }
        let (aa, it, sp) = (
            &self.aabonuses.se_resist,
            &self.itembonuses.se_resist,
            &self.spellbonuses.se_resist,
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

    /// `Mob::ResistSpell`; `self` is the target. Returns the effectiveness, 0 (resisted) to 100.
    /// `caster_owner` / `own_owner` are `GetOwner()` of the caster and of the target. The C++
    /// `Message` calls are not ported.
    #[allow(clippy::too_many_arguments)]
    pub fn resist_spell(
        &self,
        r: &Rules,
        mut resist_type: u8,
        spell_id: u16,
        s: &Spell,
        caster: Option<&Mob>,
        caster_owner: Option<&Mob>,
        own_owner: Option<&Mob>,
        o: ResistOptions,
        rng: &mut impl EqRandom,
    ) -> f32 {
        let Some(caster) = caster else { return 100.0 };
        if spell_id != 0 && !is_valid_spell(spell_id, s) {
            return 0.0;
        }
        if caster.is_client
            && is_dispel_spell(spell_id, s)
            && (self.is_client || self.is_pet_owner_of_client_bot())
        {
            return 100.0;
        }
        if s.no_resist == 0 && resist_type != resist::NONE {
            if self.special_ability(special::CASTING_FROM_RANGE_IMMUNITY) != 0
                && !caster.in_combat_range
            {
                return 0.0;
            }
            if self.special_ability(special::MAGIC_IMMUNITY) != 0 {
                return 0.0;
            }
        }
        let mut resist_modifier: i32 = if o.use_resist_override {
            o.resist_override
        } else if self.is_client && caster.is_client {
            s.pvp_resist_base
        } else {
            s.resist_difficulty as i32
        };
        if caster.is_client {
            resist_modifier -= caster.heroic_cha;
        }
        if caster.is_pet
            && let Some(ow) = caster_owner
            && ow.is_client
        {
            resist_modifier -= ow.heroic_cha;
        }
        if caster.special_ability(special::CASTING_RESIST_DIFFICULTY) != 0 {
            resist_modifier += caster.special_param[special::CASTING_RESIST_DIFFICULTY][0];
        }
        resist_modifier = (resist_modifier as i64 - 2 * caster.focus[focus::RESIST_RATE]) as i32;
        resist_modifier = (resist_modifier as i64 - self.focus[focus::FC_RESIST_INCOMING]) as i32;

        let is_fear = is_fear_spell(spell_id, s);
        if is_fear && rng.roll(self.calc_fear_resist_chance() as i32) {
            return 0.0;
        }
        if !o.charm_tick {
            if resist_type != resist::NONE && self.try_spell_effect_resist(spell_id, s, rng) {
                return 0.0;
            }
            if s.no_resist == 0 && resist_type != resist::NONE {
                let resist_bonuses = self.calc_resist_chance_bonus() as i32;
                if resist_bonuses != 0
                    && rng.roll(resist_bonuses)
                    && !is_resurrection_sickness_spell(spell_id)
                {
                    return 0.0;
                }
            }
        }
        if is_harm_touch_spell(spell_id) && caster.is_client && caster.unholy_aura {
            resist_type = resist::DISEASE;
        }
        if resist_type == resist::NONE || s.no_resist != 0 {
            return 100.0;
        }
        let mut target_resist = self.get_resist(resist_type);
        let mut level = self.level as i32;
        if r.spells_july242002_pet_resists
            && self.is_pet_owner_of_client_bot()
            && caster.is_npc
            && !caster.is_pet_owner_of_client_bot()
            && let Some(ow) = own_owner
        {
            target_resist = target_resist.max(target_resist + ow.get_resist(resist_type));
            level = ow.level.max(self.level) as i32;
        }
        let mut resist_chance = 0;
        let caster_level = if o.level_override > 0 {
            o.level_override as u8
        } else {
            caster.level
        } as i32;
        let mut temp_level_diff = level - caster_level;
        let falloff = r.spells_resist_falloff;
        let level_mod = if resist_type == resist::PHYSICAL {
            resist_physical(temp_level_diff, caster_level as u8)
        } else {
            if self.is_npc && level >= falloff {
                temp_level_diff = ((falloff - 1) - caster_level).max(0);
            }
            if self.is_of_client_bot() && level >= 21 && temp_level_diff > 15 {
                temp_level_diff = 15;
            }
            if self.is_npc && temp_level_diff < -9 {
                temp_level_diff = -9;
            }
            let mut lm = temp_level_diff * temp_level_diff / 2;
            if temp_level_diff < 0 {
                lm = -lm;
            }
            if self.is_npc && (caster_level - level) < -20 {
                lm = 1000;
            }
            if self.is_npc && is_damage_spell(spell_id, s) && level >= 17 {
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
            let mut charisma = caster.cha as i16;
            if is_fear && s.target_type != ST_UNDEAD {
                if charisma < 100 {
                    resist_modifier -= 20;
                } else if charisma <= 255 {
                    resist_modifier += (charisma as i32 - 100) / 8;
                }
            } else if charisma >= 75 {
                if charisma as i32 > r.spells_charisma_effectiveness_cap {
                    charisma = r.spells_charisma_effectiveness_cap as i16;
                }
                resist_modifier -= (charisma as i32 - 75) / r.spells_charisma_effectiveness;
            } else {
                resist_modifier += ((75 - charisma as i32) / 10) * 6;
            }
        }
        if !o.charisma_check && is_harmony_spell(spell_id, s) {
            target_resist = 15;
        }
        resist_chance += level_mod;
        if r.spells_enable_resist_soft_cap {
            // the C++ leaves this uninitialized at level 60 and below; 0 here
            let soft = if self.level > 60 {
                (self.level as i32 - 60) * 10
            } else {
                0
            };
            let cap = r.spells_spell_resist_soft_cap;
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
                ((100.0f32 / r.spells_charm_break_check_chance as f32) / 66.0 * 100.0) * 2.0;
            if resist_chance < min_charm as i32 {
                resist_chance = min_charm as i32;
            }
        }
        if o.is_root {
            let min_root =
                ((100.0f32 / r.spells_root_break_check_chance as f32) / 22.0 * 100.0) * 2.0;
            if resist_chance < min_root as i32 {
                resist_chance = min_root as i32;
            }
        }
        let roll = rng.int(
            0,
            if r.spells_enable_resist_soft_cap {
                r.spells_spell_resist_soft_cap
            } else {
                200
            },
        );
        if roll > resist_chance {
            return 100.0;
        }
        if !is_partial_resistable_spell(spell_id, s) {
            return 0.0;
        }
        if resist_chance < 1 {
            resist_chance = 1;
        }
        let mut partial_modifier = (150 * (resist_chance - roll)) / resist_chance;
        if self.is_npc {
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
        if caster.is_npc && (level - caster_level) >= 20 {
            partial_modifier =
                (partial_modifier as f64 + (level - caster_level) as f64 * 1.5) as i32;
        }
        if partial_modifier <= 0 {
            100.0
        } else if partial_modifier >= 100 {
            0.0
        } else {
            100.0 - partial_modifier as f32
        }
    }

    /// `Mob::GetSpecializeSkillValue`
    pub fn specialize_skill_value(&self, s: &Spell) -> u16 {
        match s.skill {
            4 => self.skill[43],  // Abjuration -> SpecializeAbjure
            5 => self.skill[44],  // Alteration
            14 => self.skill[45], // Conjuration
            18 => self.skill[46], // Divination
            24 => self.skill[47], // Evocation
            _ => 0,
        }
    }

    /// `Mob::GetActSpellCost`. `full_focus_buff`: one of the caster's buffs has SE_ReduceManaCost and
    /// `CalcFocusEffect(focusManaCost, buff, spell) == 100` (the C++ loop over the buff slots).
    pub fn act_spell_cost(
        &self,
        spell_id: u16,
        s: &Spell,
        mut cost: i32,
        full_focus_buff: bool,
        rng: &mut impl EqRandom,
    ) -> i32 {
        let frenzied_devastation = sum3(self, |b| b.frenzied_devastation) as i16;
        if frenzied_devastation != 0 && is_pure_nuke_spell(spell_id, s) {
            cost *= 2;
        }
        // kept: classes[(class % 17) - 1] reads before the array for class 0 and 17; Rust reads 0 there
        let class_min = ((self.class % 17) as usize)
            .checked_sub(1)
            .map_or(0, |i| s.classes[i]);
        if self.itembonuses.clairvoyance != 0 && class_min as i32 >= self.level as i32 - 5 {
            let mana_back = (self.itembonuses.clairvoyance * rng.int(1, 100) / 100).min(cost);
            cost -= mana_back;
        }
        let spec = self.specialize_skill_value(s) as i32;
        let mut percent_mana_reduction = if spec != 0 { 1 + spec / 20 } else { 0 };
        let focus_redux = self.focus[focus::MANA_COST] as i16;
        percent_mana_reduction += focus_redux as i32;
        cost -= cost * percent_mana_reduction / 100;
        if focus_redux >= 100 && full_focus_buff {
            cost = 1;
        }
        cost.max(0)
    }

    /// `Mob::GetActSpellDuration`
    pub fn act_spell_duration(&self, spell_id: u16, s: &Spell, duration: i32) -> i32 {
        if is_discipline(spell_id, s) && !DISCIPLINE_EXCEPTIONS.contains(&spell_id) {
            return duration;
        }
        let increase = (100 + self.focus[focus::SPELL_DURATION]) as i32;
        let tic_inc = self.focus[focus::SPELL_DUR_BY_TIC] as i32;
        let focused = ((duration * increase) as f32 / 100.0) + tic_inc as f32;
        let ifocused = focused as i32;
        if (focused - ifocused as f32).abs() < f32::EPSILON || ifocused % 2 != 0 {
            ifocused
        } else {
            ifocused + 1
        }
    }

    /// `Mob::GetActSpellCasttime`
    pub fn act_spell_casttime(&self, r: &Rules, s: &Spell, mut casttime: i32) -> i32 {
        let mut cast_reducer = self.focus[focus::SPELL_HASTE] as i32;
        let cast_reducer_amt = self.focus[focus::FC_CAST_TIME_AMT] as i32;
        let cast_reducer_no_limit = self.focus[focus::FC_CAST_TIME_MOD2] as i32;
        if !r.custom_multiclassing_enabled {
            let hybrids = player_class_bit(class::RANGER)
                | player_class_bit(class::SHADOW_KNIGHT)
                | player_class_bit(class::PALADIN)
                | player_class_bit(class::BEASTLORD);
            if self.level > 50
                && casttime >= 3000
                && s.good_effect == 0
                && self.classes_bits(r) & hybrids != 0
            {
                cast_reducer += 15.min(self.level as i32 - 50) * 3;
            }
        }
        cast_reducer = cast_reducer.min(50);
        cast_reducer += cast_reducer_no_limit;
        casttime = casttime * (100 - cast_reducer) / 100;
        casttime -= cast_reducer_amt;
        casttime.max(0)
    }

    /// `Mob::GetActSpellRange`
    pub fn act_spell_range(&self, range: f32) -> f32 {
        let mut extrange = 100.0f32;
        extrange += self.focus[focus::RANGE] as f32;
        (range * extrange) / 100.0
    }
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

/// `Mob::ResistPhysical`
pub fn resist_physical(level_diff: i32, caster_level: u8) -> i32 {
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

/// `Mob::GetExtraSpellAmt` (item spell damage / heal amount scaled by cast time)
pub fn extra_spell_amt(r: &Rules, s: &Spell, mut extra_spell_amt: i64, base_spell_dmg: i64) -> i64 {
    if r.spells_flat_item_extra_spell_amt {
        return if r.spells_item_extra_spell_amt_calc_as_percent {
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
    if r.spells_item_extra_spell_amt_calc_as_percent {
        return base_spell_dmg.abs() * extra_spell_amt / 100;
    }
    let max_pct = r.custom_item_extra_spell_amt_maximum_percentage;
    if max_pct != 0.0 {
        extra_spell_amt = ((base_spell_dmg as f32 * max_pct).floor() as i64).min(extra_spell_amt);
    }
    extra_spell_amt
}
