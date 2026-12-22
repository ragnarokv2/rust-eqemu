//! Melee combat: to-hit, avoidance, mitigation, damage table, crits, extra attacks and haste
//! (zone/attack.cpp, zone/mob.cpp, zone/client_mods.cpp). `self` is the mob the C++ calls `this`.

use crate::Formulas;
use crate::mob::{ALL_SKILLS, Mob, class, per_skill, skill, special, sum3};
use crate::rng::EqRandom;

/// `DMG_BLOCKED`, `DMG_PARRIED`, `DMG_RIPOSTED`, `DMG_DODGED`, `DMG_INVULNERABLE` (zone/common.h)
pub const DMG_BLOCKED: i64 = -1;
pub const DMG_PARRIED: i64 = -2;
pub const DMG_RIPOSTED: i64 = -3;
pub const DMG_DODGED: i64 = -4;
pub const DMG_INVULNERABLE: i64 = -5;

/// Critical-hit string IDs (zone/string_ids.h).
pub const CRITICAL_HIT_MSG: i32 = 1023;
pub const CRIPPLING_STRIKE_MSG: i32 = 1021;
pub const MALE_SLAY_UNDEAD_MSG: i32 = 1007;
pub const FEMALE_SLAY_UNDEAD_MSG: i32 = 1008;
pub const DEADLY_STRIKE_MSG: i32 = 1024;
pub const FINISHING_BLOW_MSG: i32 = 1009;
pub const OUT_BOW_DOUBLE: u8 = 1;
pub const OUT_HEADSHOT: u8 = 2;
pub const OUT_ASSASSINATE: u8 = 4;

/// `EQ::invslot` slots the combat code compares against
pub const SLOT_RANGE: i32 = 11;
pub const SLOT_PRIMARY: i32 = 13;
pub const SLOT_SECONDARY: i32 = 14;

/// `DamageHitInfo` (zone/common.h)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DamageHitInfo {
    pub base_damage: i64,
    pub min_damage: i64,
    pub damage_done: i64,
    pub offense: i32,
    pub tohit: i32,
    pub hand: i32,
    pub skill: usize,
    pub critical_type: i32,
    /// what `CommonOutgoingHitSuccess` announced: [`OUT_BOW_DOUBLE`], [`OUT_HEADSHOT`], [`OUT_ASSASSINATE`] bits
    pub outgoing: u8,
    /// the swing is the auto attack's (`Client::Attack` / `NPC::Attack`)
    pub main_attack: bool,
    /// a strike through bonus turned an avoided swing into a hit ("You strike through ...")
    pub strike_through: bool,
    /// the heroic STR / DEX damage a client's hit gets after `TryCriticalHit` (the crit messages show the
    /// damage without it)
    pub heroic_extra: i64,
}

/// `DamageTable` (zone/common.h)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageTable {
    pub max_extra: i32,
    pub chance: i32,
    pub minusfactor: i32,
}

/// The `ExtraAttackOptions` fields MeleeMitigation reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ArmorPen {
    pub armor_pen_percent: f32,
    pub armor_pen_flat: i32,
}

const fn dt(max_extra: i32, chance: i32, minusfactor: i32) -> DamageTable {
    DamageTable {
        max_extra,
        chance,
        minusfactor,
    }
}

#[rustfmt::skip]
static DMG_TABLE: [DamageTable; 56] = [
    dt(210, 49, 105), // 1-50
    dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), // 51-55
    dt(265, 28, 70), dt(265, 28, 70), dt(265, 28, 70), dt(265, 28, 70), // 56-59
    dt(285, 23, 65), dt(285, 23, 65), dt(285, 23, 65), // 60-62
    dt(290, 21, 60), dt(290, 21, 60), dt(295, 19, 55), dt(295, 19, 55), // 63-66
    dt(300, 19, 55), dt(300, 19, 55), dt(300, 19, 55), dt(305, 19, 55), dt(305, 19, 55), // 67-71
    dt(310, 17, 50), dt(310, 17, 50), dt(310, 17, 50), dt(315, 17, 50), dt(315, 17, 50), // 72-76
    dt(325, 17, 45), dt(325, 17, 45), dt(325, 17, 45), dt(335, 17, 45), dt(335, 17, 45), // 77-81
    dt(345, 17, 45), dt(345, 17, 45), dt(345, 17, 45), dt(355, 17, 45), dt(355, 17, 45), // 82-86
    dt(365, 17, 45), dt(365, 17, 45), dt(365, 17, 45), dt(375, 17, 45), dt(375, 17, 45), // 87-91
    dt(380, 17, 45), dt(380, 17, 45), dt(380, 17, 45), dt(385, 17, 45), dt(385, 17, 45), // 92-96
    dt(390, 17, 45), dt(390, 17, 45), dt(390, 17, 45), dt(395, 17, 45), dt(395, 17, 45), // 97-101
    dt(400, 17, 45), dt(400, 17, 45), dt(400, 17, 45), dt(405, 17, 45), // 102-105
];

#[rustfmt::skip]
static MNK_TABLE: [DamageTable; 56] = [
    dt(220, 45, 100), // 1-50
    dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), dt(245, 35, 80), // 51-55
    dt(285, 23, 65), dt(285, 23, 65), dt(285, 23, 65), dt(285, 23, 65), // 56-59
    dt(290, 21, 60), dt(290, 21, 60), dt(290, 21, 60), // 60-62
    dt(295, 19, 55), dt(295, 19, 55), dt(300, 17, 50), dt(300, 17, 50), // 63-66
    dt(310, 17, 50), dt(310, 17, 50), dt(310, 17, 50), dt(320, 17, 50), dt(320, 17, 50), // 67-71
    dt(325, 15, 45), dt(325, 15, 45), dt(325, 15, 45), dt(330, 15, 45), dt(330, 15, 45), // 72-76
    dt(335, 15, 40), dt(335, 15, 40), dt(335, 15, 40), dt(345, 15, 40), dt(345, 15, 40), // 77-81
    dt(355, 15, 40), dt(355, 15, 40), dt(355, 15, 40), dt(365, 15, 40), dt(365, 15, 40), // 82-86
    dt(375, 15, 40), dt(375, 15, 40), dt(375, 15, 40), dt(385, 15, 40), dt(385, 15, 40), // 87-91
    dt(390, 15, 40), dt(390, 15, 40), dt(390, 15, 40), dt(395, 15, 40), dt(395, 15, 40), // 92-96
    dt(400, 15, 40), dt(400, 15, 40), dt(400, 15, 40), dt(405, 15, 40), dt(405, 15, 40), // 97-101
    dt(410, 15, 40), dt(410, 15, 40), dt(410, 15, 40), dt(415, 15, 40), // 102-105
];

// GetACSoftcap tables, index level - 1 (from test server Resources/ACMitigation.txt)
#[rustfmt::skip]
static WAR_SOFTCAPS: [i32; 105] = [
    312, 314, 316, 318, 320, 322, 324, 326, 328, 330, 332, 334, 336, 338, 340, 342, 344, 346, 348, 350, 352,
    354, 356, 358, 360, 362, 364, 366, 368, 370, 372, 374, 376, 378, 380, 382, 384, 386, 388, 390, 392, 394,
    396, 398, 400, 402, 404, 406, 408, 410, 412, 414, 416, 418, 420, 422, 424, 426, 428, 430, 432, 434, 436,
    438, 440, 442, 444, 446, 448, 450, 452, 454, 456, 458, 460, 462, 464, 466, 468, 470, 472, 474, 476, 478,
    480, 482, 484, 486, 488, 490, 492, 494, 496, 498, 500, 502, 504, 506, 508, 510, 512, 514, 516, 518, 520,
];
#[rustfmt::skip]
static CLRBRDMNK_SOFTCAPS: [i32; 105] = [
    274, 276, 278, 278, 280, 282, 284, 286, 288, 290, 292, 292, 294, 296, 298, 300, 302, 304, 306, 308, 308,
    310, 312, 314, 316, 318, 320, 322, 322, 324, 326, 328, 330, 332, 334, 336, 336, 338, 340, 342, 344, 346,
    348, 350, 352, 352, 354, 356, 358, 360, 362, 364, 366, 366, 368, 370, 372, 374, 376, 378, 380, 380, 382,
    384, 386, 388, 390, 392, 394, 396, 396, 398, 400, 402, 404, 406, 408, 410, 410, 412, 414, 416, 418, 420,
    422, 424, 424, 426, 428, 430, 432, 434, 436, 438, 440, 440, 442, 444, 446, 448, 450, 452, 454, 454, 456,
];
#[rustfmt::skip]
static PALSHD_SOFTCAPS: [i32; 105] = [
    298, 300, 302, 304, 306, 308, 310, 312, 314, 316, 318, 320, 322, 324, 326, 328, 330, 332, 334, 336, 336,
    338, 340, 342, 344, 346, 348, 350, 352, 354, 356, 358, 360, 362, 364, 366, 368, 370, 372, 374, 376, 378,
    380, 382, 384, 384, 386, 388, 390, 392, 394, 396, 398, 400, 402, 404, 406, 408, 410, 412, 414, 416, 418,
    420, 422, 424, 426, 428, 430, 432, 432, 434, 436, 438, 440, 442, 444, 446, 448, 450, 452, 454, 456, 458,
    460, 462, 464, 466, 468, 470, 472, 474, 476, 478, 480, 480, 482, 484, 486, 488, 490, 492, 494, 496, 498,
];
#[rustfmt::skip]
static RNG_SOFTCAPS: [i32; 105] = [
    286, 288, 290, 292, 294, 296, 298, 298, 300, 302, 304, 306, 308, 310, 312, 314, 316, 318, 320, 322, 322,
    324, 326, 328, 330, 332, 334, 336, 338, 340, 342, 344, 344, 346, 348, 350, 352, 354, 356, 358, 360, 362,
    364, 366, 368, 368, 370, 372, 374, 376, 378, 380, 382, 384, 386, 388, 390, 390, 392, 394, 396, 398, 400,
    402, 404, 406, 408, 410, 412, 414, 414, 416, 418, 420, 422, 424, 426, 428, 430, 432, 434, 436, 436, 438,
    440, 442, 444, 446, 448, 450, 452, 454, 456, 458, 460, 460, 462, 464, 466, 468, 470, 472, 474, 476, 478,
];
#[rustfmt::skip]
static DRU_SOFTCAPS: [i32; 105] = [
    254, 256, 258, 260, 262, 264, 264, 266, 268, 270, 272, 272, 274, 276, 278, 280, 282, 282, 284, 286, 288,
    290, 290, 292, 294, 296, 298, 300, 300, 302, 304, 306, 308, 308, 310, 312, 314, 316, 318, 318, 320, 322,
    324, 326, 328, 328, 330, 332, 334, 336, 336, 338, 340, 342, 344, 346, 346, 348, 350, 352, 354, 354, 356,
    358, 360, 362, 364, 364, 366, 368, 370, 372, 372, 374, 376, 378, 380, 382, 382, 384, 386, 388, 390, 390,
    392, 394, 396, 398, 400, 400, 402, 404, 406, 408, 410, 410, 412, 414, 416, 418, 418, 420, 422, 424, 426,
];
#[rustfmt::skip]
static ROGSHMBSTBER_SOFTCAPS: [i32; 105] = [
    264, 266, 268, 270, 272, 272, 274, 276, 278, 280, 282, 282, 284, 286, 288, 290, 292, 294, 294, 296, 298,
    300, 302, 304, 306, 306, 308, 310, 312, 314, 316, 316, 318, 320, 322, 324, 326, 328, 328, 330, 332, 334,
    336, 338, 340, 340, 342, 344, 346, 348, 350, 350, 352, 354, 356, 358, 360, 362, 362, 364, 366, 368, 370,
    372, 374, 374, 376, 378, 380, 382, 384, 384, 386, 388, 390, 392, 394, 396, 396, 398, 400, 402, 404, 406,
    408, 408, 410, 412, 414, 416, 418, 418, 420, 422, 424, 426, 428, 430, 430, 432, 434, 436, 438, 440, 442,
];
#[rustfmt::skip]
static NECWIZMAGENC_SOFTCAPS: [i32; 105] = [
    248, 250, 252, 254, 256, 256, 258, 260, 262, 264, 264, 266, 268, 270, 272, 272, 274, 276, 278, 280, 280,
    282, 284, 286, 288, 288, 290, 292, 294, 296, 296, 298, 300, 302, 304, 304, 306, 308, 310, 312, 312, 314,
    316, 318, 320, 320, 322, 324, 326, 328, 328, 330, 332, 334, 336, 336, 338, 340, 342, 344, 344, 346, 348,
    350, 352, 352, 354, 356, 358, 360, 360, 362, 364, 366, 368, 368, 370, 372, 374, 376, 376, 378, 380, 382,
    384, 384, 386, 388, 390, 392, 392, 394, 396, 398, 400, 400, 402, 404, 406, 408, 408, 410, 412, 414, 416,
];

/// `RollD20` result table
static D20_MODS: [f64; 20] = [
    0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9,
    2.0,
];

/// The C++ `int op= float` pattern: computed in float, truncated back.
fn fsub_mul(chance: i32, f: f32) -> i32 {
    (chance as f32 - chance as f32 * f) as i32
}
fn fadd_mul(chance: i32, f: f32) -> i32 {
    (chance as f32 + chance as f32 * f) as i32
}

pub(crate) fn mob_fixed_offense_skill<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    let level = (mob.level as i32).clamp(1, 60);
    if level <= 40 {
        level * 5 + 5
    } else if (41..=50).contains(&level) {
        210
    } else if (51..=58).contains(&level) {
        210 + (level - 50) * 5
    } else {
        252
    }
}

pub(crate) fn mob_fixed_weapon_skill<F: Formulas + ?Sized>(m: &F::M, r: &F::R) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let level = (mob.level as i32).clamp(1, 70);
    if !rules.combat_use_enhanced_mob_static_weapon_skill {
        return if level <= 39 {
            level * 5 + 5
        } else if (40..=50).contains(&level) {
            200
        } else if (51..=60).contains(&level) {
            200 + (level - 50) * 5
        } else if (61..=65).contains(&level) {
            250
        } else {
            250 + (level - 65) * 5
        };
    }
    // kept: levels 40-44 fall through to the last line (330 + level - 66)
    if level <= 39 {
        level * 6 - 1
    } else if (45..=49).contains(&level) {
        260
    } else if (50..=54).contains(&level) {
        level * 6 + 1
    } else if (55..=59).contains(&level) {
        level * 7 + 5
    } else if (60..=65).contains(&level) {
        level * 5 + 59
    } else {
        330 + (level - 66)
    }
}

pub(crate) fn compute_tohit<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    skillinuse: usize,
) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let mut tohit = mob.get_skill(skill::OFFENSE) + 7;
    tohit += mob.get_skill(skillinuse);
    if mob.is_npc {
        if rules.combat_use_mob_static_offense_skill {
            tohit = f.mob_fixed_weapon_skill(m, r) + f.mob_fixed_offense_skill(m) + 7;
        }
        tohit += mob.accuracy_rating;
    } else if mob.is_client {
        let mut reduction = mob.intoxication as f64 / 2.0;
        if reduction > 20.0 {
            reduction = ((110.0 - reduction) / 100.0).min(1.0);
            tohit = (reduction * tohit as f64) as i32;
        } else if mob.berserk {
            tohit += (mob.level as i32 * 2) / 5;
        }
    }
    tohit.max(1)
}

pub(crate) fn total_to_hit<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    s: usize,
    chance_mod: i32,
) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    if chance_mod >= 10000 {
        return -1;
    }
    let mut accuracy = f.compute_tohit(m, r, s) + 10;
    if chance_mod > 0 {
        accuracy *= chance_mod;
    }
    accuracy = (accuracy * 121) / 100;
    if s != skill::ARCHERY && s != skill::THROWING {
        accuracy += mob.itembonuses.hit_chance;
    } else {
        accuracy +=
            mob.itembonuses.hit_chance * rules.combat_pc_accuracy_avoidance_mod2_scale / 100;
    }
    let atkhit_bonus = sum3(mob, |b| b.attack_accuracy_max_percent);
    if atkhit_bonus != 0 {
        accuracy =
            (accuracy as f64 + (accuracy as f64 * atkhit_bonus as f64 * 0.0001).round()) as i32;
    }
    accuracy += sum3(mob, |b| b.accuracy[ALL_SKILLS]) + sum3(mob, |b| per_skill(&b.accuracy, s));
    if per_skill(&mob.spellbonuses.hit_chance_effect, s) >= 10000
        || per_skill(&mob.aabonuses.hit_chance_effect, s) >= 10000
    {
        return -1;
    }
    if mob.spellbonuses.hit_chance_effect[ALL_SKILLS] >= 10000 {
        return -1;
    }
    let mut hit_bonus = sum3(mob, |b| b.hit_chance_effect[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.hit_chance_effect, s));
    if s == skill::ARCHERY {
        hit_bonus += mob.spellbonuses.increase_archery
            + mob.aabonuses.increase_archery
            + mob.itembonuses.increase_archery;
        hit_bonus = fsub_mul(hit_bonus, rules.combat_archery_hit_penalty);
    }
    (accuracy * (100 + hit_bonus)) / 100
}

pub(crate) fn compute_defense<F: Formulas + ?Sized>(m: &F::M, r: &F::R) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let mut defense = mob.get_skill(skill::DEFENSE) * 400 / 225;
    if rules.combat_legacy_compute_defense {
        let mut agi_scale_factor = 1000;
        if mob.is_of_client_bot() {
            agi_scale_factor = 1000.min(mob.level as i32 * 1000 / 70);
        }
        // in 64 bits: an AGI at the end of its column overflows the product
        defense = defense.saturating_add(
            (i64::from(agi_scale_factor) * (800 * (i64::from(mob.agi) - 40)) / 3600 / 1000) as i32,
        );
        if mob.is_of_client_bot() {
            defense += mob.heroic_agi / 10;
        }
        defense += mob.itembonuses.avoid_melee_chance
            * rules.combat_pc_accuracy_avoidance_mod2_scale
            / 100;
    } else {
        defense = defense.saturating_add(((8000 * (i64::from(mob.agi) - 40)) / 36000) as i32);
        if mob.is_of_client_bot() {
            defense += mob.itembonuses.heroic_agi_avoidance;
        }
        defense += mob.itembonuses.avoid_melee_chance;
    }
    let ac_bonus = sum3(mob, |b| b.ac_mitigation_max_percent);
    if ac_bonus != 0 {
        defense = (defense as f64 + (defense as f64 * ac_bonus as f64 * 0.0001).round()) as i32;
    }
    if mob.is_npc {
        defense += mob.avoidance_rating;
    }
    if mob.is_client {
        let mut reduction = mob.intoxication as f64 / 2.0;
        if reduction > 20.0 {
            reduction = ((110.0 - reduction) / 100.0).min(1.0);
            defense = (reduction * defense as f64) as i32;
        }
    }
    1.max(defense)
}

pub(crate) fn total_defense<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let mut avoidance = f.compute_defense(m, r) + 10;
    let mut evasion_bonus = mob.spellbonuses.avoid_melee_chance_effect;
    if evasion_bonus >= 10000 {
        return -1;
    }
    let ac_aviodance_bonus = sum3(mob, |b| b.ac_avoidance_max_percent);
    if ac_aviodance_bonus != 0 {
        avoidance = (avoidance as f64
            + (avoidance as f64 * ac_aviodance_bonus as f64 * 0.0001).round())
            as i32;
    }
    evasion_bonus +=
        mob.itembonuses.avoid_melee_chance_effect + mob.aabonuses.avoid_melee_chance_effect;
    evasion_bonus += mob.pet_avoidance_bonus;
    if evasion_bonus != 0 {
        avoidance = (avoidance * (100 + evasion_bonus)) / 100;
    }
    avoidance
}

pub(crate) fn check_hit_chance<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    _attacker: &F::M,
    hit: &DamageHitInfo,
    rng: &mut dyn EqRandom,
) -> bool {
    let mob = m.as_ref();
    if mob.is_of_client_bot_merc() && mob.sitting {
        return true;
    }
    let avoidance = f.total_defense(m, r);
    if avoidance == -1 {
        return false;
    }
    let accuracy = hit.tohit;
    if accuracy == -1 {
        return true;
    }
    let tohit_roll = rng.roll0(accuracy);
    let avoid_roll = rng.roll0(avoidance);
    if tohit_roll == avoid_roll {
        return rng.roll(50);
    }
    tohit_roll > avoid_roll
}

pub(crate) fn avoid_damage<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    attacker: &F::M,
    hit: &mut DamageHitInfo,
    rng: &mut dyn EqRandom,
    skill_up: &mut dyn FnMut(usize),
) -> bool {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let attacker = attacker.as_ref();
    let in_front = !attacker.behind;
    let (
        mut counter_all,
        mut counter_riposte,
        mut counter_block,
        mut counter_parry,
        mut counter_dodge,
    ) = (0, 0, 0, 0, 0);
    if attacker.special_ability(special::COUNTER_AVOID_DAMAGE) != 0 {
        let p = &attacker.special_param[special::COUNTER_AVOID_DAMAGE];
        (
            counter_all,
            counter_riposte,
            counter_block,
            counter_parry,
            counter_dodge,
        ) = (p[0], p[1], p[2], p[3], p[4]);
    }
    let (mut modify_all, mut modify_riposte, mut modify_block, mut modify_parry, mut modify_dodge) =
        (0, 0, 0, 0, 0);
    if mob.special_ability(special::MODIFY_AVOID_DAMAGE) != 0 {
        let p = &mob.special_param[special::MODIFY_AVOID_DAMAGE];
        (
            modify_all,
            modify_riposte,
            modify_block,
            modify_parry,
            modify_dodge,
        ) = (p[0], p[1], p[2], p[3], p[4]);
    }
    let hstrikethrough = attacker.heroic_strikethrough;

    let mut immune_ripo = false;
    if !rules.combat_use_live_riposte_mechanics {
        immune_ripo = attacker.aabonuses.riposte_chance != 0
            || attacker.spellbonuses.riposte_chance != 0
            || attacker.itembonuses.riposte_chance != 0
            || attacker.enraged;
    }
    let heroic = |h: i32| (h / 25) - hstrikethrough.min(h / 25);

    if hit.hand != SLOT_RANGE
        && (f.can_this_class_riposte(m) || mob.enraged)
        && in_front
        && !immune_ripo
    {
        if mob.enraged {
            hit.damage_done = DMG_RIPOSTED;
            return true;
        }
        if mob.is_client {
            skill_up(skill::RIPOSTE);
        }
        if mob.spellbonuses.riposte_chance == 10000
            || mob.aabonuses.riposte_chance == 10000
            || mob.itembonuses.riposte_chance == 10000
        {
            hit.damage_done = DMG_RIPOSTED;
            return true;
        }
        let mut chance = mob.get_skill(skill::RIPOSTE) + 100;
        chance += (chance * sum3(mob, |b| b.riposte_chance)) / 100;
        chance /= 50;
        chance += heroic(mob.itembonuses.heroic_dex);
        if counter_riposte != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_riposte + counter_all) as f32 / 100.0);
        }
        if modify_riposte != 0 || modify_all != 0 {
            chance = fadd_mul(chance, (modify_riposte + modify_all) as f32 / 100.0);
        }
        if hit.hand == SLOT_SECONDARY {
            let slip = sum3(mob, |b| b.offhand_riposte_fail);
            chance += chance * slip / 100;
        }
        if chance > 0 && rng.roll(chance) {
            hit.damage_done = DMG_RIPOSTED;
            return true;
        }
    }

    let mut block_from_rear = false;
    let block_behind_chance = sum3(mob, |b| b.block_behind);
    if block_behind_chance != 0 && rng.roll(block_behind_chance) {
        block_from_rear = true;
    }

    if f.can_this_class_block(m) && (in_front || block_from_rear) {
        if mob.is_client {
            skill_up(skill::BLOCK);
        }
        if mob.spellbonuses.increase_block_chance == 10000
            || mob.aabonuses.increase_block_chance == 10000
            || mob.itembonuses.increase_block_chance == 10000
        {
            hit.damage_done = DMG_BLOCKED;
            return true;
        }
        let mut chance = mob.get_skill(skill::BLOCK) + 100;
        chance += (chance * sum3(mob, |b| b.increase_block_chance)) / 100;
        chance /= 25;
        chance += heroic(mob.itembonuses.heroic_dex);
        if counter_block != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_block + counter_all) as f32 / 100.0);
        }
        if modify_block != 0 || modify_all != 0 {
            chance = fadd_mul(chance, (modify_block + modify_all) as f32 / 100.0);
        }
        if rng.roll(chance) {
            hit.damage_done = DMG_BLOCKED;
            return true;
        }
    }

    if f.can_this_class_parry(m) && in_front && hit.hand != SLOT_RANGE {
        if mob.is_client {
            skill_up(skill::PARRY);
        }
        if mob.spellbonuses.parry_chance == 10000
            || mob.aabonuses.parry_chance == 10000
            || mob.itembonuses.parry_chance == 10000
        {
            hit.damage_done = DMG_PARRIED;
            return true;
        }
        let mut chance = mob.get_skill(skill::PARRY) + 100;
        chance += (chance * sum3(mob, |b| b.parry_chance)) / 100;
        chance /= 45;
        chance += heroic(mob.itembonuses.heroic_dex);
        if counter_parry != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_parry + counter_all) as f32 / 100.0);
        }
        if modify_parry != 0 || modify_all != 0 {
            chance = fadd_mul(chance, (modify_parry + modify_all) as f32 / 100.0);
        }
        if rng.roll(chance) {
            hit.damage_done = DMG_PARRIED;
            return true;
        }
    }

    if f.can_this_class_dodge(m) && (in_front || mob.class == class::MONK) {
        if mob.is_client {
            skill_up(skill::DODGE);
        }
        if mob.spellbonuses.dodge_chance == 10000
            || mob.aabonuses.dodge_chance == 10000
            || mob.itembonuses.dodge_chance == 10000
        {
            hit.damage_done = DMG_DODGED;
            return true;
        }
        let mut chance = mob.get_skill(skill::DODGE) + 100;
        chance += (chance * sum3(mob, |b| b.dodge_chance)) / 100;
        chance /= 45;
        chance += heroic(mob.itembonuses.heroic_agi);
        if counter_dodge != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_dodge + counter_all) as f32 / 100.0);
        }
        if modify_dodge != 0 || modify_all != 0 {
            chance = fadd_mul(chance, (modify_dodge + modify_all) as f32 / 100.0);
        }
        if rng.roll(chance) {
            hit.damage_done = DMG_DODGED;
            return true;
        }
    }

    let shield_block = sum3(mob, |b| b.shield_block);
    if mob.shield
        && (mob.aabonuses.shield_block != 0
            || mob.spellbonuses.shield_block != 0
            || mob.itembonuses.shield_block != 0)
        && (in_front || block_from_rear)
    {
        let mut chance = shield_block;
        if counter_block != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_block + counter_all) as f32 / 100.0);
        }
        if rng.roll(chance) {
            hit.damage_done = DMG_BLOCKED;
            return true;
        }
    }

    if mob.two_hand_blunt
        && (mob.aabonuses.two_hand_blunt_block != 0
            || mob.spellbonuses.two_hand_blunt_block != 0
            || mob.itembonuses.two_hand_blunt_block != 0)
        && (in_front || block_from_rear)
    {
        let mut chance = sum3(mob, |b| b.two_hand_blunt_block);
        if counter_block != 0 || counter_all != 0 {
            chance = fsub_mul(chance, (counter_block + counter_all) as f32 / 100.0);
        }
        if rng.roll(chance) {
            hit.damage_done = DMG_BLOCKED;
            return true;
        }
    }
    false
}

pub(crate) fn get_ac_softcap<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    let level = mob.level.clamp(1, 105) as usize - 1;
    match mob.class {
        class::WARRIOR => WAR_SOFTCAPS[level],
        class::CLERIC | class::BARD | class::MONK => CLRBRDMNK_SOFTCAPS[level],
        class::PALADIN | class::SHADOW_KNIGHT => PALSHD_SOFTCAPS[level],
        class::RANGER => RNG_SOFTCAPS[level],
        class::DRUID => DRU_SOFTCAPS[level],
        class::ROGUE | class::SHAMAN | class::BEASTLORD | class::BERSERKER => {
            ROGSHMBSTBER_SOFTCAPS[level]
        }
        class::NECROMANCER | class::WIZARD | class::MAGICIAN | class::ENCHANTER => {
            NECWIZMAGENC_SOFTCAPS[level]
        }
        _ => 350,
    }
}

pub(crate) fn softcap_returns<F: Formulas + ?Sized>(m: &F::M) -> f64 {
    let mob = m.as_ref();
    match mob.class {
        class::WARRIOR => 0.35,
        class::PALADIN | class::SHADOW_KNIGHT => 0.33,
        class::RANGER => 0.315,
        class::DRUID => 0.265,
        class::ROGUE | class::SHAMAN | class::BEASTLORD | class::BERSERKER => 0.28,
        class::NECROMANCER | class::WIZARD | class::MAGICIAN | class::ENCHANTER => 0.25,
        _ => 0.3,
    }
}

pub(crate) fn class_race_ac_bonus<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    let level = mob.level as i32;
    let mut ac_bonus = 0;
    match mob.class {
        class::MONK => {
            let (hardcap, softcap) = match level {
                100.. => (58, 35),
                95.. => (57, 34),
                90.. => (56, 33),
                85.. => (55, 32),
                80.. => (54, 31),
                75.. => (53, 30),
                70.. => (53, 28),
                65.. => (53, 26),
                64.. => (50, 24),
                62.. => (47, 24),
                60.. => (45, 24),
                55.. => (40, 20),
                51.. => (38, 18),
                45.. => (36, 17),
                30.. => (34, 16),
                15.. => (32, 15),
                _ => (30, 14),
            };
            let weight = if mob.is_client { mob.weight / 10 } else { 0 };
            if weight < hardcap - 1 {
                let mut temp = (level + 5) as f64;
                if weight > softcap {
                    let mut redux = (weight - softcap) as f64 * 6.66667;
                    redux = (100.0 - 100.0f64.min(redux)) * 0.01;
                    temp = 0.0f64.max(temp * redux);
                }
                ac_bonus = ((4.0 * temp) / 3.0) as i32;
            } else if weight > hardcap + 1 {
                let mut temp = (level + 5) as f64;
                let multiplier = 1.0f64.min((weight as f64 - (hardcap as f64 - 10.0)) / 100.0);
                temp = (4.0 * temp) / 3.0;
                ac_bonus -= (temp * multiplier) as i32;
            }
        }
        class::ROGUE => {
            let level_scaler = level - 26;
            let agi = mob.agi;
            ac_bonus = if agi < 80 {
                level_scaler / 4
            } else if agi < 85 {
                (level_scaler * 2) / 4
            } else if agi < 90 {
                (level_scaler * 3) / 4
            } else if agi < 100 {
                level_scaler
            } else {
                (level_scaler * 5) / 4
            };
            ac_bonus = ac_bonus.min(12);
        }
        class::BEASTLORD => {
            let level_scaler = level - 6;
            let agi = mob.agi;
            ac_bonus = if agi < 80 {
                level_scaler / 5
            } else if agi < 85 {
                (level_scaler * 2) / 5
            } else if agi < 90 {
                (level_scaler * 3) / 5
            } else if agi < 100 {
                (level_scaler * 4) / 5
            } else {
                level_scaler
            };
            ac_bonus = ac_bonus.min(16);
        }
        _ => {}
    }
    if mob.race == 128 {
        // Race::Iksar
        ac_bonus += level.clamp(10, 35);
    }
    ac_bonus
}

pub(crate) fn ac_sum<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R, skip_caps: bool) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let mut ac = mob.itembonuses.ac;
    let mut shield_ac = 0;
    if mob.shield && mob.is_of_client_bot() {
        if mob.has_shield_item {
            let it = &mob.shield_item;
            shield_ac = if it.rec_level <= mob.level as i32 {
                it.ac
            } else {
                f.calc_recommended_level_bonus(mob.level, it.rec_level as u8, it.ac)
            };
        }
        shield_ac += mob.itembonuses.heroic_str_shield_ac;
    }
    ac = (ac * 4) / 3;
    if !skip_caps
        && mob.is_of_client_bot()
        && (mob.level as i32) < rules.combat_level_to_stop_ac_twink_control
    {
        ac = ac.min(25 + 6 * mob.level as i32);
    }
    ac = 0.max(ac + f.class_race_ac_bonus(m, r));
    let caster = (class::NECROMANCER..=class::ENCHANTER).contains(&mob.class);
    let spell_aa_ac = mob.aabonuses.ac + mob.spellbonuses.ac;
    if mob.is_npc {
        ac += mob.ac;
        ac += mob.pet_ac_bonus;
        ac += mob.get_skill(skill::DEFENSE) / 5;
        ac += if caster {
            spell_aa_ac / 3
        } else {
            spell_aa_ac / 4
        };
    } else if caster {
        ac += mob.get_skill(skill::DEFENSE) / 2 + spell_aa_ac / 3;
    } else {
        ac += mob.get_skill(skill::DEFENSE) / 3 + spell_aa_ac / 4;
    }
    if mob.agi > 70 {
        ac += mob.agi / 20;
    }
    if ac < 0 {
        ac = 0;
    }
    if !skip_caps && mob.is_of_client_bot() {
        let mut softcap = f.get_ac_softcap(m, r);
        let returns = f.softcap_returns(m, r);
        let total_aclimitmod = sum3(mob, |b| b.combat_stability);
        if total_aclimitmod != 0 {
            softcap = (softcap * (100 + total_aclimitmod)) / 100;
        }
        softcap += shield_ac;
        if ac > softcap {
            let over_cap = ac - softcap;
            ac = (softcap as f64 + over_cap as f64 * returns) as i32;
        }
    }
    ac
}

pub(crate) fn best_melee_skill<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    [
        skill::ONE_HAND_BLUNT,
        skill::ONE_HAND_SLASHING,
        skill::TWO_HAND_BLUNT,
        skill::TWO_HAND_SLASHING,
        skill::HAND_TO_HAND,
        skill::ONE_HAND_PIERCING,
        skill::TWO_HAND_PIERCING,
    ]
    .iter()
    .fold(0, |best, &s| mob.get_skill(s).max(best))
}

pub(crate) fn offense<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R, s: usize) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let mut offense = mob.get_skill(s);
    if rules.combat_use_mob_static_offense_skill && mob.is_npc && !mob.is_pet && !mob.is_temp_pet {
        offense = f.mob_fixed_weapon_skill(m, r);
    }
    let mut stat_bonus = mob.str;
    match s {
        skill::ARCHERY | skill::THROWING => stat_bonus = mob.dex,
        skill::HAND_TO_HAND => offense = f.best_melee_skill(m),
        _ => {}
    }
    if stat_bonus >= 75 {
        offense += (2 * stat_bonus - 150) / 3;
    }
    if mob.is_of_client_bot_merc() {
        offense += (mob.atk / 2 + mob.pet_atk_bonus) * rules.combat_pc_attack_power_scaling / 100;
    } else {
        offense += mob.atk;
    }
    offense
}

pub(crate) fn roll_d20<F: Formulas + ?Sized>(
    m: &F::M,
    offense: i32,
    mitigation: i32,
    rng: &mut dyn EqRandom,
) -> f64 {
    let mob = m.as_ref();
    if mob.is_of_client_bot_merc() && mob.sitting {
        return D20_MODS[19];
    }
    let atk_roll = rng.roll0(offense + 5);
    let def_roll = rng.roll0(mitigation + 5);
    let avg = 1.max((offense + mitigation + 10) / 2);
    let index = 0.max((atk_roll - def_roll) + (avg / 2));
    let index = ((index * 20) / avg).clamp(0, 19);
    D20_MODS[index as usize]
}

pub(crate) fn melee_mitigation<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    attacker: &F::M,
    hit: &mut DamageHitInfo,
    opts: Option<&ArmorPen>,
    rng: &mut dyn EqRandom,
) {
    let rules = r.as_ref();
    let mob = m.as_ref();
    if hit.damage_done < 0 || hit.base_damage == 0 {
        return;
    }
    let mut mitigation = mob.mitigation_ac;
    if mob.is_client && attacker.as_ref().is_client {
        mitigation = mitigation * 80 / 100;
    }
    if let Some(o) = opts {
        mitigation = (mitigation as f32 * (1.0 - o.armor_pen_percent)) as i32;
        mitigation -= o.armor_pen_flat;
    }
    let mut roll = f.roll_d20(m, hit.offense, mitigation, rng);
    let level_diff = attacker.as_ref().level as i32 - mob.level as i32;
    let check = rules.combat_level_difference_roll_check;
    if check >= 0 {
        if level_diff > check {
            roll += rules.combat_level_difference_roll_bonus as f64;
            if roll > 2.0 {
                roll = 2.0;
            }
        } else if level_diff < -check {
            roll -= rules.combat_level_difference_roll_bonus as f64;
            if roll < 0.1f32 as f64 {
                roll = 0.1f32 as f64;
            }
        }
    }
    hit.damage_done = ((roll * hit.base_damage as f64 + 0.5) as i32).max(1) as i64;
}

pub(crate) fn damage_table<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> DamageTable {
    let mob = m.as_ref();
    let monk = mob.class == class::MONK;
    let melee = f.is_warrior_class(m, r);
    let level = (mob.level as i32).min(105);
    if !melee || (!monk && level < 51) {
        return DMG_TABLE[0];
    }
    if monk && level < 51 {
        return MNK_TABLE[0];
    }
    let which = if monk { &MNK_TABLE } else { &DMG_TABLE };
    which[(level - 50) as usize]
}

pub(crate) fn apply_damage_table<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    hit: &mut DamageHitInfo,
    rng: &mut dyn EqRandom,
) {
    let mob = m.as_ref();
    if !mob.is_client && !mob.is_bot {
        return;
    }
    if hit.offense < 115 {
        return;
    }
    if hit.damage_done < 2 {
        return;
    }
    let table = f.damage_table(m, r);
    if rng.roll(table.chance) {
        return;
    }
    let mut basebonus = hit.offense - table.minusfactor;
    basebonus = 10.max(basebonus / 2);
    let extrapercent = rng.roll0(basebonus);
    let percent = (100 + extrapercent).min(table.max_extra);
    hit.damage_done = (hit.damage_done * percent as i64) / 100;
    if f.is_warrior_class(m, r) && mob.level > 54 {
        hit.damage_done += 1;
    }
}

pub(crate) fn critical_chance_bonus<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i32 {
    let mob = m.as_ref();
    let c = sum3(mob, |b| b.critical_hit_chance[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.critical_hit_chance, s));
    c.max(-100)
}

pub(crate) fn crit_dmg_mod<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i16 {
    let mob = m.as_ref();
    let m = sum3(mob, |b| b.crit_dmg_mod[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.crit_dmg_mod, s))
        + sum3(mob, |b| b.crit_dmg_mod_no_stack[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.crit_dmg_mod_no_stack, s));
    m as i16
}

/// `Mob::GetMeleeDamageMod_SE`: the three damage modifier effects, all skills and the skill, at least -100
pub(crate) fn melee_damage_mod_se<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i32 {
    let mob = m.as_ref();
    let d = sum3(mob, |b| b.damage_modifier[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.damage_modifier, s))
        + sum3(mob, |b| b.damage_modifier2[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.damage_modifier2, s))
        + sum3(mob, |b| b.damage_modifier3[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.damage_modifier3, s))
        + if mob.use_double_melee_round_dmg_bonus {
            sum3(mob, |b| b.more.double_melee_round[1])
        } else {
            0
        };
    d.max(-100)
}

/// `Mob::GetMeleeMinDamageMod_SE` (item and spell bonuses only)
pub(crate) fn melee_min_damage_mod_se<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i32 {
    let mob = m.as_ref();
    let d = per_skill(&mob.itembonuses.min_damage_modifier, s)
        + per_skill(&mob.spellbonuses.min_damage_modifier, s)
        + mob.itembonuses.min_damage_modifier[ALL_SKILLS]
        + mob.spellbonuses.min_damage_modifier[ALL_SKILLS];
    d.max(-100)
}

/// `Mob::GetSkillDmgAmt`: the flat damage of SE 220 and 418, all skills and the skill
pub(crate) fn skill_dmg_amt<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i32 {
    let mob = m.as_ref();
    sum3(mob, |b| b.skill_damage_amount[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.skill_damage_amount, s))
        + sum3(mob, |b| b.skill_damage_amount2[ALL_SKILLS])
        + sum3(mob, |b| per_skill(&b.skill_damage_amount2, s))
}

/// The effect part of `Mob::GetSkillDmgTaken` (item and spell bonuses; the script modifier is the zone's)
pub(crate) fn skill_dmg_taken_se<F: Formulas + ?Sized>(m: &F::M, s: usize) -> i32 {
    let mob = m.as_ref();
    mob.itembonuses.skill_dmg_taken[ALL_SKILLS]
        + mob.spellbonuses.skill_dmg_taken[ALL_SKILLS]
        + per_skill(&mob.itembonuses.skill_dmg_taken, s)
        + per_skill(&mob.spellbonuses.skill_dmg_taken, s)
}

/// The item, AA and spell bonus of SPA 503 to 506 for the striking side: slot 0 is a hit from behind, 1 from the
/// front. `Mob::GetMeleeDmgPositionMod` (the percent: tenths, rounded, at least -100) and `GetPositionalDmgAmt`
/// pick the slot by `attacker_behind`.
fn position_slot(
    m: &crate::mob::Mob,
    behind: bool,
    pick: impl Fn(&crate::mob::StatBonuses) -> [i32; 2],
) -> i32 {
    let [back, front] = [&m.itembonuses, &m.aabonuses, &m.spellbonuses]
        .map(pick)
        .into_iter()
        .fold([0, 0], |a, v| [a[0] + v[0], a[1] + v[1]]);
    if back == 0 && front == 0 {
        0
    } else if behind {
        back
    } else {
        front
    }
}

/// `GetMeleeDmgPositionMod` (SPA 503) of the attacker.
pub fn melee_dmg_position_mod(a: &crate::mob::Mob) -> i64 {
    let v = position_slot(a, a.behind, |b| b.more.melee_damage_position_mod);
    ((f64::from(v) * 0.1).round() as i64).max(-100)
}

/// (Mob::GetPositionalDmgAmt)
/// `GetPositionalDmgAmt` (SPA 504) of the attacker.
pub fn positional_dmg_amt(a: &crate::mob::Mob) -> i64 {
    i64::from(position_slot(a, a.behind, |b| {
        b.more.melee_damage_position_amt
    }))
}

/// (Mob::GetPositionalDmgTaken)
/// `GetPositionalDmgTaken` (SPA 505) of the defender; the attacker is behind it when `attacker_behind`.
pub fn positional_dmg_taken(d: &crate::mob::Mob, attacker_behind: bool) -> i64 {
    let v = position_slot(d, attacker_behind, |b| b.more.damage_taken_position_mod);
    ((f64::from(v) * 0.1).round() as i64).max(-100)
}

/// (Mob::GetPositionalDmgTakenAmt)
/// `GetPositionalDmgTakenAmt` (SPA 506) of the defender.
pub fn positional_dmg_taken_amt(d: &crate::mob::Mob, attacker_behind: bool) -> i64 {
    i64::from(position_slot(d, attacker_behind, |b| {
        b.more.damage_taken_position_amt
    }))
}

/// `Mob::ApplyMeleeDamageMods` without the per-call options: the damage effect percent, the position mod
/// of the attacker, a warrior defender -5, a client's melee mitigation effect.
pub(crate) fn apply_melee_damage_mods<F: Formulas + ?Sized>(
    f: &F,
    a: &F::M,
    d: &F::M,
    skill: usize,
    damage: &mut i64,
) {
    let def = d.as_ref();
    let mut bonus = i64::from(f.melee_damage_mod_se(a, skill)) + melee_dmg_position_mod(a.as_ref());
    if def.is_client || def.is_bot || def.is_merc {
        if def.class == class::WARRIOR {
            bonus -= 5;
        }
        bonus += i64::from(sum3(def, |b| b.melee_mitigation_effect));
    }
    *damage += *damage * bonus / 100;
}

pub(crate) fn cripp_blow_chance<F: Formulas + ?Sized>(m: &F::M) -> i16 {
    let mob = m.as_ref();
    let c = sum3(mob, |b| b.cripp_blow_chance) as i16;
    c.max(0)
}

pub(crate) fn try_finishing_blow<F: Formulas + ?Sized>(
    m: &F::M,
    r: &F::R,
    defender: &F::M,
    damage: &mut i64,
    rng: &mut dyn EqRandom,
) -> bool {
    let rules = r.as_ref();
    let mob = m.as_ref();
    // Bot::TryFinishingBlow (bot.cpp:5115): the AA's chance, damage and level only, under 10 percent of the hit points
    if mob.is_bot {
        if mob.aabonuses.finishing_blow[1] != 0
            && !defender.as_ref().is_client
            && defender.as_ref().hp_ratio < 10.0
            && defender.as_ref().level as u32 <= mob.aabonuses.finishing_blow_lvl[0]
            && mob.aabonuses.finishing_blow[0] >= rng.int(1, 1000)
        {
            *damage = mob.aabonuses.finishing_blow[1] as i64;
            return true;
        }
        return false;
    }
    let mut hp_limit = 10.0f32;
    let fb_hp_limit = mob.aabonuses.finishing_blow_lvl[1]
        .max(mob.spellbonuses.finishing_blow_lvl[1])
        .max(mob.itembonuses.finishing_blow_lvl[1]);
    if fb_hp_limit != 0 {
        hp_limit = fb_hp_limit as f32 / 10.0;
    }
    if !defender.as_ref().is_client && defender.as_ref().hp_ratio < hp_limit {
        let finishing_blow_damage = (mob.aabonuses.finishing_blow[1] as u32)
            .wrapping_add(mob.spellbonuses.finishing_blow[1] as u32)
            .wrapping_add(mob.itembonuses.finishing_blow[1] as u32);
        let mut finishing_blow_level = mob.aabonuses.finishing_blow_lvl[0];
        // kept: the item value is only looked at when the spell value is not higher
        if finishing_blow_level < mob.spellbonuses.finishing_blow_lvl[0] {
            finishing_blow_level = mob.spellbonuses.finishing_blow_lvl[0];
        } else if finishing_blow_level < mob.itembonuses.finishing_blow_lvl[0] {
            finishing_blow_level = mob.itembonuses.finishing_blow_lvl[0];
        }
        let proc_chance = mob.aabonuses.finishing_blow[0]
            + mob.itembonuses.finishing_blow[0]
            + mob.spellbonuses.finishing_blow[0];
        if ((rules.combat_finishing_blow_only_when_fleeing && !defender.as_ref().currently_fleeing)
            || !rules.combat_finishing_blow_only_when_fleeing)
            && finishing_blow_level != 0
            && finishing_blow_damage != 0
            && defender.as_ref().level as u32 <= finishing_blow_level
            && proc_chance >= rng.int(1, 1000)
        {
            *damage = finishing_blow_damage as i64;
            return true;
        }
    }
    false
}

pub(crate) fn try_critical_hit<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    defender: &F::M,
    hit: &mut DamageHitInfo,
    rng: &mut dyn EqRandom,
) -> Option<i32> {
    let rules = r.as_ref();
    let mob = m.as_ref();
    if hit.damage_done < 1 {
        return None;
    }
    // a client's pet or a swarm pet: Mob::TryPetCriticalHit (pets do not crit without the owner's bonus)
    if (mob.is_pet && mob.pet_owner_client) || mob.swarm_owner != 0 {
        if mob.pet_crit_chance > 0 && rng.roll(mob.pet_crit_chance) {
            let crit_mod = 170
                + i64::from(f.crit_dmg_mod(m, hit.skill))
                + i64::from(mob.pet_crit_dmg_pct_owner);
            hit.damage_done = (hit.damage_done + 5) * crit_mod / 100;
            hit.critical_type = CRITICAL_HIT_MSG;
        }
        return None;
    }
    if mob.is_npc && !rules.combat_npc_can_crit {
        return None;
    }
    // 1: Slay Undead (bodytypes Undead, SummonedUndead, Vampire)
    if matches!(defender.as_ref().bodytype, 3 | 8 | 12) {
        let slay_rate_bonus = sum3(mob, |b| b.slay_undead[1]);
        if slay_rate_bonus != 0 {
            let slay_chance =
                (slay_rate_bonus as f32 / 10000.0) * rules.combat_slay_rate_multiplier;
            if rng.roll_f(slay_chance as f64) {
                let slay_damage_bonus = sum3(mob, |b| b.slay_undead[0]) as i64;
                hit.damage_done = hit.damage_done.max(hit.base_damage) + 5;
                hit.damage_done = (hit.damage_done * slay_damage_bonus) / 100;
                hit.damage_done =
                    (hit.damage_done as f32 * rules.combat_slay_damage_multiplier) as i32 as i64;
                let min_slay = ((hit.min_damage + 5) * slay_damage_bonus / 100) as i32 as i64;
                if hit.damage_done < min_slay {
                    hit.damage_done = min_slay;
                }
                hit.critical_type = if mob.gender == 1 {
                    FEMALE_SLAY_UNDEAD_MSG
                } else {
                    MALE_SLAY_UNDEAD_MSG
                };
                return None;
            }
        }
    }
    // 2: melee critical
    let crit_chance = f.critical_chance_bonus(m, hit.skill);
    let innate_crit = mob.level >= 12
        && match mob.class {
            class::WARRIOR | class::BERSERKER => true,
            class::RANGER => hit.skill == skill::ARCHERY,
            class::ROGUE => hit.skill == skill::THROWING,
            _ => false,
        };
    if !innate_crit && crit_chance == 0 {
        return None;
    }
    let difficulty = match hit.skill {
        skill::ARCHERY => rules.combat_archery_crit_difficulty,
        skill::THROWING => rules.combat_throwing_crit_difficulty,
        _ => rules.combat_melee_crit_difficulty,
    };
    let roll = rng.int(1, difficulty);
    let mut dex_bonus = if mob.dex > 255 {
        255 + (mob.dex - 255) / 5
    } else {
        mob.dex
    } + 45;
    if !innate_crit || (mob.class == class::BERSERKER && hit.skill == skill::THROWING) {
        dex_bonus = dex_bonus * 3 / 5;
    }
    dex_bonus += dex_bonus * crit_chance / 100;
    if roll >= dex_bonus {
        return None;
    }
    if f.try_finishing_blow(m, r, defender, &mut hit.damage_done, rng) {
        hit.critical_type = FINISHING_BLOW_MSG;
        return None;
    }
    hit.damage_done = hit.damage_done.max(hit.base_damage) + 5;
    let og_damage = hit.damage_done;
    let crit_mod = (170 + f.crit_dmg_mod(m, hit.skill) as i32).max(100);
    hit.damage_done = hit.damage_done * crit_mod as i64 / 100;

    // 3: deadly strike
    if mob.class == class::ROGUE && hit.skill == skill::THROWING && mob.behind {
        let chance = mob.level as i32 * 12;
        if rng.int(1, 1000) < chance {
            // 3a: assassinate (C++ comment: "I don't think this is right")
            // (`assassinate_damage` is a forced result: the oracle vectors stub TryAssassinate with it)
            let assassinate_damage = if mob.assassinate_damage != 0 {
                i64::from(mob.assassinate_damage)
            } else {
                f.try_assassinate(m, r, defender, hit.skill, rng)
            };
            if assassinate_damage != 0 {
                hit.damage_done = assassinate_damage;
                return None;
            }
            hit.damage_done = hit.damage_done * 200 / 100;
            hit.critical_type = DEADLY_STRIKE_MSG;
            return None;
        }
    }

    // 4: crippling blow
    let mut berserk =
        mob.spellbonuses.berserk_spa || mob.itembonuses.berserk_spa || mob.aabonuses.berserk_spa;
    if !berserk && rng.roll(f.cripp_blow_chance(m) as i32) {
        berserk = true;
    }
    if mob.berserk || berserk {
        hit.damage_done += og_damage * 119 / 100;
        hit.critical_type = CRIPPLING_STRIKE_MSG;
        if defender.as_ref().level <= 55
            && defender.as_ref().special_ability(special::STUN_IMMUNITY) == 0
        {
            return Some(rules.combat_stun_duration);
        }
        return None;
    }
    hit.critical_type = CRITICAL_HIT_MSG;
    None
}

pub(crate) fn client_check_double_attack<F: Formulas + ?Sized>(
    m: &F::M,
    rng: &mut dyn EqRandom,
) -> bool {
    let mob = m.as_ref();
    let bonus_give_double_attack = (mob.aabonuses.give_double_attack)
        .wrapping_add(mob.spellbonuses.give_double_attack)
        .wrapping_add(mob.itembonuses.give_double_attack);
    if !mob.has_skill[skill::DOUBLE_ATTACK] && bonus_give_double_attack == 0 {
        return false;
    }
    let s = mob.skill[skill::DOUBLE_ATTACK];
    let bonus_double_attack =
        if matches!(mob.class, class::PALADIN | class::SHADOW_KNIGHT) && !mob.two_hander {
            0
        } else {
            sum3(mob, |b| b.double_attack_chance)
        };
    let chance = if s != 0 {
        (((s as i32 + mob.level as i32) as f32)
            * ((100.0f32 + bonus_double_attack as f32 + bonus_give_double_attack as f32) / 100.0))
            / 500.0
    } else {
        bonus_give_double_attack.wrapping_add(bonus_double_attack as u32) as f32 / 100.0
    };
    rng.roll_f(chance as f64)
}

pub(crate) fn client_check_triple_attack<F: Formulas + ?Sized>(
    m: &F::M,
    r: &F::R,
    rng: &mut dyn EqRandom,
) -> bool {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let mut chance = 0;
    if rules.combat_classic_triple_attack {
        if mob.is_client
            && mob.level >= 60
            && matches!(
                mob.class,
                class::WARRIOR | class::RANGER | class::MONK | class::BERSERKER
            )
        {
            chance = match mob.class {
                class::WARRIOR => rules.combat_classic_triple_attack_chance_warrior,
                class::RANGER => rules.combat_classic_triple_attack_chance_ranger,
                class::MONK => rules.combat_classic_triple_attack_chance_monk,
                class::BERSERKER => rules.combat_classic_triple_attack_chance_berserker,
                _ => 0,
            };
        }
    } else {
        chance = mob.get_skill(skill::TRIPLE_ATTACK);
    }
    if chance < 1 {
        return false;
    }
    let inc = sum3(mob, |b| b.triple_attack_chance);
    chance = (chance as f32 * (1.0 + inc as f32 / 100.0)) as i32;
    chance = (chance * 100) / (chance + 800);
    rng.int(1, 100) <= chance
}

pub(crate) fn check_double_attack<F: Formulas + ?Sized>(m: &F::M, rng: &mut dyn EqRandom) -> bool {
    let mob = m.as_ref();
    let mut chance = mob.get_skill(skill::DOUBLE_ATTACK);
    if mob.level > 35 {
        chance += mob.level as i32;
    }
    let per_inc = sum3(mob, |b| b.double_attack_chance);
    if per_inc != 0 {
        chance += chance * per_inc / 100;
    }
    rng.int(1, 500) <= chance
}

fn dual_wield_roll(m: &Mob, mut chance: i32, rng: &mut dyn EqRandom) -> bool {
    let mob = m;
    chance += sum3(mob, |b| b.ambidexterity);
    let per_inc = sum3(mob, |b| b.dual_wield_chance);
    if per_inc != 0 {
        chance += chance * per_inc / 100;
    }
    rng.int(1, 375) <= chance
}

pub(crate) fn check_dual_wield<F: Formulas + ?Sized>(m: &F::M, rng: &mut dyn EqRandom) -> bool {
    let mob = m.as_ref();
    let mut chance = mob.get_skill(skill::DUAL_WIELD);
    if mob.level > 35 {
        chance += mob.level as i32;
    }
    dual_wield_roll(mob, chance, rng)
}

pub(crate) fn client_check_dual_wield<F: Formulas + ?Sized>(
    m: &F::M,
    rng: &mut dyn EqRandom,
) -> bool {
    let mob = m.as_ref();
    dual_wield_roll(
        mob,
        mob.get_skill(skill::DUAL_WIELD) + mob.level as i32,
        rng,
    )
}

// plain `int` sums in the C++: `#haste` and spell rows can take them past its ends, where the server's build wraps
pub(crate) fn haste<F: Formulas + ?Sized>(m: &F::M, r: &F::R, owner_level: Option<u8>) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let sb = &mob.spellbonuses;
    if sb.haste < 0 {
        return if sb.haste.wrapping_neg() <= sb.inhibitmelee {
            100_i32.wrapping_sub(sb.inhibitmelee)
        } else {
            100_i32.wrapping_add(sb.haste)
        };
    }
    if sb.haste == 0 && sb.inhibitmelee != 0 {
        return 100_i32.wrapping_sub(sb.inhibitmelee);
    }
    let mut h = 0_i32;
    let level = mob.level as i32;
    if sb.haste != 0 {
        h = h.wrapping_add(sb.haste.wrapping_sub(sb.inhibitmelee));
    }
    if sb.hastetype2 != 0 && level > 49 {
        h = h.wrapping_add(sb.hastetype2.min(10));
    }
    let ignore = (mob.is_npc && rules.npc_npc_ignore_level_based_haste_caps)
        || (mob.is_bot && rules.bots_bots_ignore_level_based_haste_caps)
        || (mob.is_merc && rules.mercs_mercs_ignore_level_based_haste_caps);
    if level > 25 || ignore {
        h = h.wrapping_add(mob.itembonuses.haste);
    } else {
        h = h.wrapping_add(mob.itembonuses.haste.min(10));
    }
    let mut cap = match owner_level {
        Some(ol) => 10 + level + 0.max(ol as i32 - 39) + 0.max(ol as i32 - 60),
        None if mob.is_npc => rules.npc_npc_haste_cap,
        None if mob.is_bot => rules.bots_bots_haste_cap,
        None if mob.is_merc => rules.mercs_mercs_haste_cap,
        None => 150,
    };
    if h > cap {
        h = cap;
    }
    if (mob.is_npc && !rules.npc_npc_ignore_level_based_haste_caps)
        || (mob.is_bot && !rules.bots_bots_ignore_level_based_haste_caps)
        || (mob.is_merc && !rules.mercs_mercs_ignore_level_based_haste_caps)
    {
        if level > 50 {
            cap = if mob.is_npc {
                rules.npc_npc_hastev3_cap
            } else if mob.is_bot {
                rules.bots_bots_hastev3_cap
            } else if mob.is_merc {
                rules.mercs_mercs_hastev3_cap
            } else {
                rules.character_hastev3_cap
            };
            h = h.wrapping_add(sb.hastetype3.min(cap));
        } else {
            h = h.wrapping_add(sb.hastetype3.min(10));
        }
    } else {
        h = h.wrapping_add(sb.hastetype3);
    }
    h = h.wrapping_add(mob.extra_haste);
    100_i32.wrapping_add(h)
}

pub(crate) fn client_calc_haste<F: Formulas + ?Sized>(m: &F::M, r: &F::R) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    let sb = &mob.spellbonuses;
    if sb.haste < 0 {
        return if sb.haste.wrapping_neg() <= sb.inhibitmelee {
            100_i32.wrapping_sub(sb.inhibitmelee)
        } else {
            100_i32.wrapping_add(sb.haste)
        };
    }
    if sb.haste == 0 && sb.inhibitmelee != 0 {
        return 100_i32.wrapping_sub(sb.inhibitmelee);
    }
    let ignore = rules.character_ignore_level_based_haste_caps;
    let mut h = 0_i32;
    let level = mob.level as i32;
    if sb.haste != 0 {
        h = h.wrapping_add(sb.haste.wrapping_sub(sb.inhibitmelee));
    }
    if sb.hastetype2 != 0 && level > 49 {
        h = h.wrapping_add(sb.hastetype2.min(10));
    }
    if level > 25 || ignore {
        h = h.wrapping_add(mob.itembonuses.haste);
    } else {
        h = h.wrapping_add(mob.itembonuses.haste.min(10));
    }
    let mut cap = if level > 59 || ignore {
        rules.character_haste_cap
    } else if level > 50 {
        85
    } else {
        level + 25
    };
    if h > cap {
        h = cap;
    }
    if level > 50 || ignore {
        cap = rules.character_hastev3_cap;
        h = h.wrapping_add(sb.hastetype3.min(cap));
    } else {
        h = h.wrapping_add(sb.hastetype3.min(10));
    }
    h = h.wrapping_add(mob.extra_haste);
    100_i32.wrapping_add(h)
}

pub(crate) fn calc_recommended_level_bonus(
    current_level: u8,
    recommended_level: u8,
    base_stat: i32,
) -> i32 {
    if recommended_level != 0 && current_level < recommended_level {
        let mut stat_modifier =
            (current_level as i32 * 10000 / recommended_level as i32) * base_stat;
        stat_modifier += if stat_modifier < 0 { -5000 } else { 5000 };
        return stat_modifier / 10000;
    }
    0
}

/// `Mob::TryHeadShot`: the headshot damage, 0 for none.
pub(crate) fn try_head_shot<F: Formulas + ?Sized>(
    m: &F::M,
    r: &F::R,
    defender: &F::M,
    s: usize,
    rng: &mut dyn EqRandom,
) -> i64 {
    let (rules, a, d) = (r.as_ref(), m.as_ref(), defender.as_ref());
    if d.is_of_client_bot()
        || s != skill::ARCHERY
        || !a.target_is_defender
        || !(d.bodytype == 1 || !rules.combat_headshot_only_humanoids)
        || d.special_ability(special::HEADSHOT_IMMUNITY) != 0
    {
        return 0;
    }
    let dmg = a.aabonuses.more.head_shot[1]
        .wrapping_add(a.spellbonuses.more.head_shot[1])
        .wrapping_add(a.itembonuses.more.head_shot[1]);
    let level = a.aabonuses.more.hs_level[0]
        .max(a.spellbonuses.more.hs_level[0])
        .max(a.itembonuses.more.hs_level[0]);
    if dmg == 0 || level == 0 || d.level > level {
        return 0;
    }
    let mut chance = a.dex;
    chance = 100 * chance / (chance + 3500);
    if a.is_of_client_bot() {
        chance += a.heroic_dex / 25;
    }
    chance *= 10;
    let norm = i32::from(a.aabonuses.more.hs_level[1]);
    if norm > 0 {
        chance = chance * norm / 100;
    }
    chance += (a.aabonuses.more.head_shot[0] as i32)
        .wrapping_add(a.spellbonuses.more.head_shot[0] as i32)
        .wrapping_add(a.itembonuses.more.head_shot[0] as i32);
    if rng.int(1, 1000) <= chance {
        return i64::from(dmg);
    }
    0
}

/// `Mob::TryAssassinate`: the assassinate damage, 0 for none.
pub(crate) fn try_assassinate<F: Formulas + ?Sized>(
    m: &F::M,
    r: &F::R,
    defender: &F::M,
    s: usize,
    rng: &mut dyn EqRandom,
) -> i64 {
    let (rules, a, d) = (r.as_ref(), m.as_ref(), defender.as_ref());
    if d.is_of_client_bot()
        || (a.level as i32) < rules.combat_assassinate_level_requirement
        || !(s == skill::BACKSTAB || s == skill::THROWING)
        || !(d.bodytype == 1 || !rules.combat_assassinate_only_humanoids)
        || d.special_ability(special::ASSASSINATE_IMMUNITY) != 0
    {
        return 0;
    }
    let mut chance = a.dex;
    if s == skill::BACKSTAB {
        chance = 100 * chance / (chance + 3500);
        if a.is_of_client_bot() {
            chance += a.heroic_dex;
        }
        chance *= 10;
        let norm = i32::from(a.aabonuses.more.assassinate_level[1]);
        if norm > 0 {
            chance = chance * norm / 100;
        }
    } else if chance > 255 {
        chance = 260;
    } else {
        chance += 5;
    }
    chance += (a.aabonuses.more.assassinate[0] as i32)
        .wrapping_add(a.spellbonuses.more.assassinate[0] as i32)
        .wrapping_add(a.itembonuses.more.assassinate[0] as i32);
    let dmg = a.aabonuses.more.assassinate[1]
        .wrapping_add(a.spellbonuses.more.assassinate[1])
        .wrapping_add(a.itembonuses.more.assassinate[1]);
    let level = a.aabonuses.more.assassinate_level[0]
        .max(a.spellbonuses.more.assassinate_level[0])
        .max(a.itembonuses.more.assassinate_level[0]);
    if level == 0 {
        return 0;
    }
    if dmg != 0 && d.level <= level && rng.int(1, 1000) <= chance {
        return i64::from(dmg);
    }
    0
}

/// The archery and backstab parts of `Mob::CommonOutgoingHitSuccess` (before the minimum damage and the
/// damage mods); returns `extra_mincap`.
pub(crate) fn outgoing_archery_backstab<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    defender: &F::M,
    hit: &mut DamageHitInfo,
    rng: &mut dyn EqRandom,
) -> i64 {
    let (rules, a, d) = (r.as_ref(), m.as_ref(), defender.as_ref());
    if hit.skill == skill::ARCHERY || (hit.skill == skill::THROWING && a.class != class::BERSERKER)
    {
        hit.damage_done /= 2;
    }
    if hit.damage_done < 1 {
        hit.damage_done = 1;
    }
    if hit.skill == skill::ARCHERY {
        let bonus = (a.aabonuses.more.archery_damage_modifier as i32)
            .wrapping_add(a.itembonuses.more.archery_damage_modifier as i32)
            .wrapping_add(a.spellbonuses.more.archery_damage_modifier as i32);
        hit.damage_done += hit.damage_done * i64::from(bonus) / 100;
        let headshot = f.try_head_shot(m, r, defender, hit.skill, rng);
        if headshot > 0 {
            hit.damage_done = headshot;
            hit.outgoing |= OUT_HEADSHOT;
        } else if a.class == class::RANGER
            && a.level as i32 >= rules.combat_archery_bonus_level_requirement
            && ((d.is_npc && !d.moving && !d.rooted)
                || !rules.combat_archery_bonus_requires_stationary)
        {
            hit.damage_done *= 2;
            hit.outgoing |= OUT_BOW_DOUBLE;
        }
        hit.damage_done =
            (hit.damage_done as f64 * f64::from(rules.combat_archery_base_damage_bonus)) as i64;
    }
    let mut extra_mincap = 0;
    if hit.skill == skill::BACKSTAB {
        let level = i64::from(a.level);
        extra_mincap = if level < 7 { 7 } else { level };
        if level >= 60 {
            extra_mincap = level * 2;
        } else if level > 50 {
            extra_mincap = level * 3 / 2;
        }
        if a.chaotic_stab {
            hit.damage_done = extra_mincap;
        } else {
            let ass = f.try_assassinate(m, r, defender, hit.skill, rng);
            if ass > 0 {
                hit.damage_done = ass;
                hit.outgoing |= OUT_ASSASSINATE;
            }
        }
    } else if hit.skill == skill::FRENZY && a.class == class::BERSERKER && a.level > 50 {
        extra_mincap = 4 * i64::from(a.level) / 5;
    }
    extra_mincap
}
