//! Melee combat: to-hit, avoidance, mitigation, damage table, crits, extra attacks and haste
//! (zone/attack.cpp, zone/mob.cpp, zone/client_mods.cpp). `self` is the mob the C++ calls `this`.

use crate::Rules;
use crate::mob::{ALL_SKILLS, Mob, class, skill, special, sum3};
use crate::rng::EqRandom;

/// `DMG_BLOCKED`, `DMG_PARRIED`, `DMG_RIPOSTED`, `DMG_DODGED`, `DMG_INVULNERABLE` (zone/common.h)
pub const DMG_BLOCKED: i64 = -1;
pub const DMG_PARRIED: i64 = -2;
pub const DMG_RIPOSTED: i64 = -3;
pub const DMG_DODGED: i64 = -4;
pub const DMG_INVULNERABLE: i64 = -5;

/// Critical message types (zone/crit_string_ids.h)
pub const CRITICAL_HIT_MSG: i32 = 1;
pub const CRIPPLING_STRIKE_MSG: i32 = 2;
pub const SLAY_UNDEAD_MSG: i32 = 3;
pub const DEADLY_STRIKE_MSG: i32 = 4;
pub const CLEAVING_BLOW_MSG: i32 = 5;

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

impl Mob {
    /// `Mob::GetMobFixedOffenseSkill`
    pub fn mob_fixed_offense_skill(&self) -> i32 {
        let level = (self.level as i32).clamp(1, 60);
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

    /// `Mob::GetMobFixedWeaponSkill`
    pub fn mob_fixed_weapon_skill(&self, r: &Rules) -> i32 {
        let level = (self.level as i32).clamp(1, 70);
        if !r.combat_use_enhanced_mob_static_weapon_skill {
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

    /// `Mob::compute_tohit`
    pub fn compute_tohit(&self, r: &Rules, skillinuse: usize) -> i32 {
        let mut tohit = self.get_skill(skill::OFFENSE) + 7;
        tohit += self.get_skill(skillinuse);
        if self.is_npc {
            if r.combat_use_mob_static_offense_skill {
                tohit = self.mob_fixed_weapon_skill(r) + self.mob_fixed_offense_skill() + 7;
            }
            tohit += self.accuracy_rating;
        } else if self.is_client {
            let mut reduction = self.intoxication as f64 / 2.0;
            if reduction > 20.0 {
                reduction = ((110.0 - reduction) / 100.0).min(1.0);
                tohit = (reduction * tohit as f64) as i32;
            } else if self.berserk {
                tohit += (self.level as i32 * 2) / 5;
            }
        }
        tohit.max(1)
    }

    /// `Mob::GetTotalToHit`: -1 means always hit.
    pub fn total_to_hit(&self, r: &Rules, s: usize, chance_mod: i32) -> i32 {
        if chance_mod >= 10000 {
            return -1;
        }
        let mut accuracy = self.compute_tohit(r, s) + 10;
        if chance_mod > 0 {
            accuracy *= chance_mod;
        }
        accuracy = (accuracy * 121) / 100;
        if s != skill::ARCHERY && s != skill::THROWING {
            accuracy += self.itembonuses.hit_chance;
        } else {
            accuracy +=
                self.itembonuses.hit_chance * r.combat_pc_accuracy_avoidance_mod2_scale / 100;
        }
        let atkhit_bonus = sum3(self, |b| b.attack_accuracy_max_percent);
        if atkhit_bonus != 0 {
            accuracy =
                (accuracy as f64 + (accuracy as f64 * atkhit_bonus as f64 * 0.0001).round()) as i32;
        }
        accuracy += sum3(self, |b| b.accuracy[ALL_SKILLS]) + sum3(self, |b| b.accuracy[s]);
        if self.spellbonuses.hit_chance_effect[s] >= 10000
            || self.aabonuses.hit_chance_effect[s] >= 10000
        {
            return -1;
        }
        if self.spellbonuses.hit_chance_effect[ALL_SKILLS] >= 10000 {
            return -1;
        }
        let mut hit_bonus = sum3(self, |b| b.hit_chance_effect[ALL_SKILLS])
            + sum3(self, |b| b.hit_chance_effect[s]);
        if s == skill::ARCHERY {
            hit_bonus += self.spellbonuses.increase_archery
                + self.aabonuses.increase_archery
                + self.itembonuses.increase_archery;
            hit_bonus = fsub_mul(hit_bonus, r.combat_archery_hit_penalty);
        }
        (accuracy * (100 + hit_bonus)) / 100
    }

    /// `Mob::compute_defense`
    pub fn compute_defense(&self, r: &Rules) -> i32 {
        let mut defense = self.get_skill(skill::DEFENSE) * 400 / 225;
        if r.combat_legacy_compute_defense {
            let mut agi_scale_factor = 1000;
            if self.is_of_client_bot() {
                agi_scale_factor = 1000.min(self.level as i32 * 1000 / 70);
            }
            defense += agi_scale_factor * (800 * (self.agi - 40)) / 3600 / 1000;
            if self.is_of_client_bot() {
                defense += self.heroic_agi / 10;
            }
            defense += self.itembonuses.avoid_melee_chance
                * r.combat_pc_accuracy_avoidance_mod2_scale
                / 100;
        } else {
            defense += (8000 * (self.agi - 40)) / 36000;
            if self.is_of_client_bot() {
                defense += self.itembonuses.heroic_agi_avoidance;
            }
            defense += self.itembonuses.avoid_melee_chance;
        }
        let ac_bonus = sum3(self, |b| b.ac_mitigation_max_percent);
        if ac_bonus != 0 {
            defense = (defense as f64 + (defense as f64 * ac_bonus as f64 * 0.0001).round()) as i32;
        }
        if self.is_npc {
            defense += self.avoidance_rating;
        }
        if self.is_client {
            let mut reduction = self.intoxication as f64 / 2.0;
            if reduction > 20.0 {
                reduction = ((110.0 - reduction) / 100.0).min(1.0);
                defense = (reduction * defense as f64) as i32;
            }
        }
        1.max(defense)
    }

    /// `Mob::GetTotalDefense`: -1 means always avoid.
    pub fn total_defense(&self, r: &Rules) -> i32 {
        let mut avoidance = self.compute_defense(r) + 10;
        let mut evasion_bonus = self.spellbonuses.avoid_melee_chance_effect;
        if evasion_bonus >= 10000 {
            return -1;
        }
        let ac_aviodance_bonus = sum3(self, |b| b.ac_avoidance_max_percent);
        if ac_aviodance_bonus != 0 {
            avoidance = (avoidance as f64
                + (avoidance as f64 * ac_aviodance_bonus as f64 * 0.0001).round())
                as i32;
        }
        evasion_bonus +=
            self.itembonuses.avoid_melee_chance_effect + self.aabonuses.avoid_melee_chance_effect;
        evasion_bonus += self.pet_avoidance_bonus;
        if evasion_bonus != 0 {
            avoidance = (avoidance * (100 + evasion_bonus)) / 100;
        }
        avoidance
    }

    /// `Mob::CheckHitChance`; `self` is the defender. (The Lua `CheckHitChance` hook is not ported.)
    pub fn check_hit_chance(
        &self,
        r: &Rules,
        _attacker: &Mob,
        hit: &DamageHitInfo,
        rng: &mut impl EqRandom,
    ) -> bool {
        if self.is_of_client_bot_merc() && self.sitting {
            return true;
        }
        let avoidance = self.total_defense(r);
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

    /// `Mob::AvoidDamage`; `self` is the defender. True when the hit was avoided, with
    /// `hit.damage_done` set to the DMG_ code. `skill_up` is called where the C++ calls
    /// `Client::CheckIncreaseSkill` (clients only; skill-ups are not ported here).
    pub fn avoid_damage(
        &self,
        r: &Rules,
        attacker: &mut Mob,
        hit: &mut DamageHitInfo,
        rng: &mut impl EqRandom,
        mut skill_up: impl FnMut(usize),
    ) -> bool {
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
        let (
            mut modify_all,
            mut modify_riposte,
            mut modify_block,
            mut modify_parry,
            mut modify_dodge,
        ) = (0, 0, 0, 0, 0);
        if self.special_ability(special::MODIFY_AVOID_DAMAGE) != 0 {
            let p = &self.special_param[special::MODIFY_AVOID_DAMAGE];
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
        if !r.combat_use_live_riposte_mechanics {
            immune_ripo = attacker.aabonuses.riposte_chance != 0
                || attacker.spellbonuses.riposte_chance != 0
                || attacker.itembonuses.riposte_chance != 0
                || attacker.enraged;
        }
        let heroic = |h: i32| (h / 25) - hstrikethrough.min(h / 25);

        if hit.hand != SLOT_RANGE
            && (self.can_this_class_riposte() || self.enraged)
            && in_front
            && !immune_ripo
        {
            if self.enraged {
                hit.damage_done = DMG_RIPOSTED;
                return true;
            }
            if self.is_client {
                skill_up(skill::RIPOSTE);
            }
            if self.spellbonuses.riposte_chance == 10000
                || self.aabonuses.riposte_chance == 10000
                || self.itembonuses.riposte_chance == 10000
            {
                hit.damage_done = DMG_PARRIED;
                if !attacker.has_riposted {
                    attacker.has_riposted = true;
                    hit.damage_done = DMG_RIPOSTED;
                }
                return true;
            }
            let mut chance = self.get_skill(skill::RIPOSTE) + 100;
            chance += (chance * sum3(self, |b| b.riposte_chance)) / 100;
            chance /= 50;
            chance += heroic(self.itembonuses.heroic_dex);
            if counter_riposte != 0 || counter_all != 0 {
                chance = fsub_mul(chance, (counter_riposte + counter_all) as f32 / 100.0);
            }
            if modify_riposte != 0 || modify_all != 0 {
                chance = fadd_mul(chance, (modify_riposte + modify_all) as f32 / 100.0);
            }
            if hit.hand == SLOT_SECONDARY {
                let slip = sum3(self, |b| b.offhand_riposte_fail);
                chance += chance * slip / 100;
            }
            if chance > 0 && rng.roll(chance) {
                hit.damage_done = DMG_RIPOSTED;
                return true;
            }
        }

        let mut block_from_rear = false;
        let block_behind_chance = sum3(self, |b| b.block_behind);
        if block_behind_chance != 0 && rng.roll(block_behind_chance) {
            block_from_rear = true;
        }

        if self.can_this_class_block() && (in_front || block_from_rear) {
            if self.is_client {
                skill_up(skill::BLOCK);
            }
            if self.spellbonuses.increase_block_chance == 10000
                || self.aabonuses.increase_block_chance == 10000
                || self.itembonuses.increase_block_chance == 10000
            {
                hit.damage_done = DMG_BLOCKED;
                return true;
            }
            let mut chance = self.get_skill(skill::BLOCK) + 100;
            chance += (chance * sum3(self, |b| b.increase_block_chance)) / 100;
            chance /= 25;
            chance += heroic(self.itembonuses.heroic_dex);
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

        if self.can_this_class_parry() && in_front && hit.hand != SLOT_RANGE {
            if self.is_client {
                skill_up(skill::PARRY);
            }
            if self.spellbonuses.parry_chance == 10000
                || self.aabonuses.parry_chance == 10000
                || self.itembonuses.parry_chance == 10000
            {
                hit.damage_done = DMG_PARRIED;
                return true;
            }
            let mut chance = self.get_skill(skill::PARRY) + 100;
            chance += (chance * sum3(self, |b| b.parry_chance)) / 100;
            chance /= 45;
            chance += heroic(self.itembonuses.heroic_dex);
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

        if self.can_this_class_dodge() && (in_front || self.has_class(r, class::MONK)) {
            if self.is_client {
                skill_up(skill::DODGE);
            }
            if self.spellbonuses.dodge_chance == 10000
                || self.aabonuses.dodge_chance == 10000
                || self.itembonuses.dodge_chance == 10000
            {
                hit.damage_done = DMG_DODGED;
                return true;
            }
            let mut chance = self.get_skill(skill::DODGE) + 100;
            chance += (chance * sum3(self, |b| b.dodge_chance)) / 100;
            chance /= 45;
            chance += heroic(self.itembonuses.heroic_agi);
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

        let shield_block = sum3(self, |b| b.shield_block);
        if self.shield
            && (self.aabonuses.shield_block != 0
                || self.spellbonuses.shield_block != 0
                || self.itembonuses.shield_block != 0)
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

        if self.two_hand_blunt
            && (self.aabonuses.two_hand_blunt_block != 0
                || self.spellbonuses.two_hand_blunt_block != 0
                || self.itembonuses.two_hand_blunt_block != 0)
            && (in_front || block_from_rear)
        {
            let mut chance = sum3(self, |b| b.two_hand_blunt_block);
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

    /// `Mob::GetACSoftcap` (NMS: the best of every class in the bitmask)
    pub fn ac_softcap(&self, r: &Rules) -> i32 {
        let level = (105.min(self.level as i32) - 1) as usize;
        let classes_bits = if self.is_client {
            self.classes_bits(r)
        } else {
            1u32.wrapping_shl((self.class as u32).wrapping_sub(1))
        };
        let mut highest = 0;
        for i in 0..16u8 {
            if classes_bits & (1 << i) != 0 {
                let softcap = match i + 1 {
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
                };
                highest = highest.max(softcap);
            }
        }
        highest
    }

    /// `Mob::GetSoftcapReturns`
    pub fn softcap_returns(&self, r: &Rules) -> f64 {
        let classes_bits = if self.is_client {
            self.classes_bits(r)
        } else {
            1u32.wrapping_shl((self.class as u32).wrapping_sub(1))
        };
        let mut highest = 0.0;
        for i in 0..16u8 {
            if classes_bits & (1 << i) != 0 {
                let ret = match i + 1 {
                    class::WARRIOR => 0.35,
                    class::CLERIC | class::BARD | class::MONK => 0.3,
                    class::PALADIN | class::SHADOW_KNIGHT => 0.33,
                    class::RANGER => 0.315,
                    class::DRUID => 0.265,
                    class::ROGUE | class::SHAMAN | class::BEASTLORD | class::BERSERKER => 0.28,
                    class::NECROMANCER | class::WIZARD | class::MAGICIAN | class::ENCHANTER => 0.25,
                    _ => 0.3,
                };
                if ret > highest {
                    highest = ret;
                }
            }
        }
        if highest > 0.0 { highest } else { 0.3 }
    }

    /// `Mob::GetClassRaceACBonus`
    pub fn class_race_ac_bonus(&self, r: &Rules) -> i32 {
        let classes_bits = if self.is_client {
            self.classes_bits(r)
        } else {
            1u32.wrapping_shl((self.class as u32).wrapping_sub(1))
        };
        let level = self.level as i32;
        let mut max_ac_bonus = 0;
        for i in 0..16u8 {
            if classes_bits & (1 << i) == 0 {
                continue;
            }
            let mut class_ac_bonus = 0;
            match i + 1 {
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
                    let weight = if self.is_client { self.weight / 10 } else { 0 };
                    if weight < hardcap - 1 {
                        let mut temp = (level + 5) as f64;
                        if weight > softcap {
                            let mut redux = (weight - softcap) as f64 * 6.66667;
                            redux = (100.0 - 100.0f64.min(redux)) * 0.01;
                            temp = 0.0f64.max(temp * redux);
                        }
                        class_ac_bonus = ((4.0 * temp) / 3.0) as i32;
                    } else if weight > hardcap + 1 {
                        let mut temp = (level + 5) as f64;
                        let multiplier =
                            1.0f64.min((weight as f64 - (hardcap as f64 - 10.0)) / 100.0);
                        temp = (4.0 * temp) / 3.0;
                        class_ac_bonus -= (temp * multiplier) as i32;
                    }
                }
                class::ROGUE => {
                    let level_scaler = level - 26;
                    if level_scaler > 0 {
                        let agi = self.agi;
                        class_ac_bonus = if agi < 80 {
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
                        class_ac_bonus = class_ac_bonus.min(12);
                    }
                }
                class::BEASTLORD => {
                    let level_scaler = level - 6;
                    if level_scaler > 0 {
                        let agi = self.agi;
                        class_ac_bonus = if agi < 80 {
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
                        class_ac_bonus = class_ac_bonus.min(16);
                    }
                }
                _ => {}
            }
            max_ac_bonus = max_ac_bonus.max(class_ac_bonus);
        }
        if self.race == 128 {
            // IKSAR
            max_ac_bonus += level.clamp(10, 35);
        }
        max_ac_bonus
    }

    /// `Mob::ACSum`
    pub fn ac_sum(&self, r: &Rules, skip_caps: bool) -> i32 {
        let mut ac = self.itembonuses.ac;
        let mut shield_ac = 0;
        if self.shield && self.is_of_client_bot() {
            if self.has_shield_item {
                let it = &self.shield_item;
                shield_ac = if it.rec_level <= self.level as i32 {
                    it.ac
                } else {
                    calc_recommended_level_bonus(self.level, it.rec_level as u8, it.ac)
                };
            }
            shield_ac += self.itembonuses.heroic_str_shield_ac;
        }
        ac = (ac * 4) / 3;
        if !skip_caps
            && self.is_of_client_bot()
            && (self.level as i32) < r.combat_level_to_stop_ac_twink_control
        {
            ac = ac.min(25 + 6 * self.level as i32);
        }
        ac = 0.max(ac + self.class_race_ac_bonus(r));
        let caster = (class::NECROMANCER..=class::ENCHANTER).contains(&self.class);
        let spell_aa_ac = self.aabonuses.ac + self.spellbonuses.ac;
        if self.is_npc {
            ac += self.ac;
            ac += self.pet_ac_bonus;
            ac += self.get_skill(skill::DEFENSE) / 5;
            ac += if caster {
                spell_aa_ac / 3
            } else {
                spell_aa_ac / 4
            };
        } else if caster {
            ac += self.get_skill(skill::DEFENSE) / 2 + spell_aa_ac / 3;
        } else {
            ac += self.get_skill(skill::DEFENSE) / 3 + spell_aa_ac / 4;
        }
        if self.agi > 70 {
            ac += self.agi / 20;
        }
        if ac < 0 {
            ac = 0;
        }
        if !skip_caps && self.is_of_client_bot() {
            let mut softcap = self.ac_softcap(r);
            let returns = self.softcap_returns(r);
            let total_aclimitmod = sum3(self, |b| b.combat_stability);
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

    /// `Mob::GetBestMeleeSkill`
    pub fn best_melee_skill(&self) -> i32 {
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
        .fold(0, |best, &s| self.get_skill(s).max(best))
    }

    /// `Mob::offense`
    pub fn offense(&self, r: &Rules, s: usize) -> i32 {
        let mut offense = self.get_skill(s);
        if r.combat_use_mob_static_offense_skill && self.is_npc && !self.is_pet && !self.is_temp_pet
        {
            offense = self.mob_fixed_weapon_skill(r);
        }
        let mut stat_bonus = self.str;
        match s {
            skill::ARCHERY | skill::THROWING => stat_bonus = self.dex,
            skill::HAND_TO_HAND => offense = self.best_melee_skill(),
            _ => {}
        }
        if stat_bonus >= 75 {
            offense += (2 * stat_bonus - 150) / 3;
        }
        if self.is_of_client_bot_merc() {
            offense += (self.atk / 2 + self.pet_atk_bonus) * r.combat_pc_attack_power_scaling / 100;
        } else {
            offense += self.atk;
        }
        offense
    }

    /// `Mob::RollD20`; `self` is the defender. Returns 0.1 to 2.0.
    pub fn roll_d20(&self, offense: i32, mitigation: i32, rng: &mut impl EqRandom) -> f64 {
        if self.is_of_client_bot_merc() && self.sitting {
            return D20_MODS[19];
        }
        let atk_roll = rng.roll0(offense + 5);
        let def_roll = rng.roll0(mitigation + 5);
        let avg = 1.max((offense + mitigation + 10) / 2);
        let index = 0.max((atk_roll - def_roll) + (avg / 2));
        let index = ((index * 20) / avg).clamp(0, 19);
        D20_MODS[index as usize]
    }

    /// `Mob::MeleeMitigation`; `self` is the defender. (The Lua hook is not ported.)
    pub fn melee_mitigation(
        &self,
        r: &Rules,
        attacker: &Mob,
        hit: &mut DamageHitInfo,
        opts: Option<&ArmorPen>,
        rng: &mut impl EqRandom,
    ) {
        if hit.damage_done < 0 || hit.base_damage == 0 {
            return;
        }
        let mut mitigation = self.mitigation_ac;
        if self.is_client && attacker.is_client {
            mitigation = mitigation * 80 / 100;
        }
        if let Some(o) = opts {
            mitigation = (mitigation as f32 * (1.0 - o.armor_pen_percent)) as i32;
            mitigation -= o.armor_pen_flat;
        }
        let mut roll = self.roll_d20(hit.offense, mitigation, rng);
        let level_diff = attacker.level as i32 - self.level as i32;
        let check = r.combat_level_difference_roll_check;
        if check >= 0 {
            if level_diff > check {
                roll += r.combat_level_difference_roll_bonus as f64;
                if roll > 2.0 {
                    roll = 2.0;
                }
            } else if level_diff < -check {
                roll -= r.combat_level_difference_roll_bonus as f64;
                if roll < 0.1f32 as f64 {
                    roll = 0.1f32 as f64;
                }
            }
        }
        hit.damage_done = ((roll * hit.base_damage as f64 + 0.5) as i32).max(1) as i64;
    }

    /// `Mob::GetDamageTable`
    pub fn damage_table(&self, r: &Rules) -> DamageTable {
        let monk = self.has_class(r, class::MONK);
        let melee = self.is_warrior_class(r);
        let level = (self.level as i32).min(105);
        if !melee || (!monk && level < 51) {
            return DMG_TABLE[0];
        }
        if monk && level < 51 {
            return MNK_TABLE[0];
        }
        let which = if monk { &MNK_TABLE } else { &DMG_TABLE };
        which[(level - 50) as usize]
    }

    /// `Mob::ApplyDamageTable`. (The Lua hook is not ported.)
    pub fn apply_damage_table(&self, r: &Rules, hit: &mut DamageHitInfo, rng: &mut impl EqRandom) {
        if !self.is_client && !self.is_bot {
            return;
        }
        if hit.offense < 115 {
            return;
        }
        if hit.damage_done < 2 {
            return;
        }
        let table = self.damage_table(r);
        if rng.roll(table.chance) {
            return;
        }
        let mut basebonus = hit.offense - table.minusfactor;
        basebonus = 10.max(basebonus / 2);
        let extrapercent = rng.roll0(basebonus);
        let percent = (100 + extrapercent).min(table.max_extra);
        hit.damage_done = (hit.damage_done * percent as i64) / 100;
        if self.is_warrior_class(r) && self.level > 54 {
            hit.damage_done += 1;
        }
    }

    /// `Mob::GetCriticalChanceBonus`
    pub fn critical_chance_bonus(&self, s: usize) -> i32 {
        let c = sum3(self, |b| b.critical_hit_chance[ALL_SKILLS])
            + sum3(self, |b| b.critical_hit_chance[s]);
        c.max(-100)
    }

    /// `Mob::GetBaseCriticalHitChance`
    pub fn base_critical_hit_chance(&self, r: &Rules, s: usize) -> i32 {
        let crit_chance = self.critical_chance_bonus(s);
        let lvl12 = self.level >= 12;
        let innate_crit =
            ((self.has_class(r, class::WARRIOR) || self.has_class(r, class::BERSERKER)) && lvl12)
                || (self.has_class(r, class::RANGER) && lvl12 && s == skill::ARCHERY)
                || (self.has_class(r, class::ROGUE) && lvl12 && s == skill::THROWING);
        if !innate_crit && crit_chance == 0 {
            return 0;
        }
        let difficulty = match s {
            skill::ARCHERY => r.combat_archery_crit_difficulty,
            skill::THROWING => r.combat_throwing_crit_difficulty,
            _ => r.combat_melee_crit_difficulty,
        };
        let mut dex_bonus = self.dex;
        if dex_bonus > 255 {
            dex_bonus = 255 + ((dex_bonus - 255) / 5);
        }
        dex_bonus += 45;
        if !innate_crit {
            dex_bonus = dex_bonus * 3 / 5;
        }
        if crit_chance != 0 {
            dex_bonus += dex_bonus * crit_chance / 100;
        }
        let mut success_chance = 0;
        if dex_bonus > 0 {
            if dex_bonus > difficulty {
                success_chance = 100;
            } else {
                let calc = (dex_bonus - 1) as i64 * 100;
                success_chance = (calc / difficulty as i64) as i32;
                if calc % difficulty as i64 >= (difficulty / 2) as i64 {
                    success_chance += 1;
                }
            }
        }
        success_chance
    }

    /// `Mob::GetCritDmgMod` (without the pet owner, which only TryPetCriticalHit passes)
    pub fn crit_dmg_mod(&self, s: usize) -> i16 {
        let m = sum3(self, |b| b.crit_dmg_mod[ALL_SKILLS])
            + sum3(self, |b| b.crit_dmg_mod[s])
            + sum3(self, |b| b.crit_dmg_mod_no_stack[ALL_SKILLS])
            + sum3(self, |b| b.crit_dmg_mod_no_stack[s]);
        m as i16
    }

    /// `Mob::GetCrippBlowChance`
    pub fn cripp_blow_chance(&self) -> i16 {
        let c = sum3(self, |b| b.cripp_blow_chance) as i16;
        c.max(0)
    }

    /// `Mob::TryFinishingBlow`: true when it fired, with `damage` replaced.
    pub fn try_finishing_blow(
        &self,
        r: &Rules,
        defender: &Mob,
        damage: &mut i64,
        rng: &mut impl EqRandom,
    ) -> bool {
        let mut hp_limit = 10.0f32;
        let fb_hp_limit = self.aabonuses.finishing_blow_lvl[1]
            .max(self.spellbonuses.finishing_blow_lvl[1])
            .max(self.itembonuses.finishing_blow_lvl[1]);
        if fb_hp_limit != 0 {
            hp_limit = fb_hp_limit as f32 / 10.0;
        }
        if !defender.is_client && defender.hp_ratio < hp_limit {
            let finishing_blow_damage = (self.aabonuses.finishing_blow[1] as u32)
                .wrapping_add(self.spellbonuses.finishing_blow[1] as u32)
                .wrapping_add(self.itembonuses.finishing_blow[1] as u32);
            let mut finishing_blow_level = self.aabonuses.finishing_blow_lvl[0];
            // kept: the item value is only looked at when the spell value is not higher
            if finishing_blow_level < self.spellbonuses.finishing_blow_lvl[0] {
                finishing_blow_level = self.spellbonuses.finishing_blow_lvl[0];
            } else if finishing_blow_level < self.itembonuses.finishing_blow_lvl[0] {
                finishing_blow_level = self.itembonuses.finishing_blow_lvl[0];
            }
            let proc_chance = self.aabonuses.finishing_blow[0]
                + self.itembonuses.finishing_blow[0]
                + self.spellbonuses.finishing_blow[0];
            if ((r.combat_finishing_blow_only_when_fleeing && !defender.currently_fleeing)
                || !r.combat_finishing_blow_only_when_fleeing)
                && finishing_blow_level != 0
                && finishing_blow_damage != 0
                && defender.level as u32 <= finishing_blow_level
                && proc_chance >= rng.int(1, 1000)
            {
                *damage = finishing_blow_damage as i64;
                return true;
            }
        }
        false
    }

    /// `Mob::TryCriticalHit`; `self` is the attacker. Returns the stun the C++ puts on the defender
    /// (`defender->Stun(ms)`), if any. The pet branch (`TryPetCriticalHit`) and the Lua hook are not
    /// ported: callers must not pass a pet or swarm pet of a client/bot.
    pub fn try_critical_hit(
        &self,
        r: &Rules,
        defender: &Mob,
        hit: &mut DamageHitInfo,
        rng: &mut impl EqRandom,
    ) -> Option<i32> {
        if hit.damage_done < 1 {
            return None;
        }
        if self.is_npc && !r.combat_npc_can_crit {
            return None;
        }
        // 1: Slay Undead (bodytypes Undead, SummonedUndead, Vampire)
        if matches!(defender.bodytype, 3 | 8 | 12) {
            let slay_rate_bonus = sum3(self, |b| b.slay_undead[1]);
            if slay_rate_bonus != 0 {
                let slay_chance =
                    (slay_rate_bonus as f32 / 10000.0) * r.combat_slay_rate_multiplier;
                if rng.roll_f(slay_chance as f64) {
                    let slay_damage_bonus = sum3(self, |b| b.slay_undead[0]) as i64;
                    hit.damage_done = hit.damage_done.max(hit.base_damage) + 5;
                    hit.damage_done = (hit.damage_done * slay_damage_bonus) / 100;
                    hit.damage_done =
                        (hit.damage_done as f32 * r.combat_slay_damage_multiplier) as i32 as i64;
                    let min_slay = ((hit.min_damage + 5) * slay_damage_bonus / 100) as i32 as i64;
                    if hit.damage_done < min_slay {
                        hit.damage_done = min_slay;
                    }
                    hit.critical_type = SLAY_UNDEAD_MSG;
                    return None;
                }
            }
        }
        // 2: melee critical
        let crit_chance_percent = self.base_critical_hit_chance(r, hit.skill);
        if crit_chance_percent <= 0 {
            return None;
        }
        let mut roll = rng.int(1, 100);
        if self.level >= 51 && hit.skill == skill::FRENZY {
            roll = (roll as f32 * (defender.hp_ratio / 100.0)) as i32;
        }
        if roll > crit_chance_percent {
            return None;
        }
        if self.try_finishing_blow(r, defender, &mut hit.damage_done, rng) {
            return None;
        }
        hit.damage_done = hit.damage_done.max(hit.base_damage) + 5;
        let og_damage = hit.damage_done;
        let crit_mod = (170 + self.crit_dmg_mod(hit.skill) as i32).max(100);
        hit.damage_done = hit.damage_done * crit_mod as i64 / 100;

        if r.custom_devastating_frenzy_damage_multiplier > 0.0
            && self.has_class(r, class::BERSERKER)
            && self.level >= 50
            && hit.skill == skill::FRENZY
        {
            let target_hp_ratio = defender.hp_ratio as i32;
            let scale = (r.custom_devastating_frenzy_damage_multiplier
                * ((100 - target_hp_ratio) / 20) as f32) as u64;
            hit.damage_done = (hit.damage_done as u64)
                .wrapping_add((hit.damage_done as u64).wrapping_mul(scale))
                as i64;
            // kept: adds min_damage + scale instead of min_damage * scale
            hit.min_damage = (hit.min_damage as u64)
                .wrapping_add((hit.min_damage as u64).wrapping_add(scale))
                as i64;
            hit.critical_type = CLEAVING_BLOW_MSG;
            return None;
        }

        // 3: deadly strike
        if self.has_class(r, class::ROGUE) && hit.skill == skill::THROWING && self.behind {
            let chance = self.level as i32 * 12;
            if rng.int(1, 1000) < chance {
                if self.assassinate_damage != 0 {
                    hit.damage_done = self.assassinate_damage as i64;
                    return None;
                }
                hit.damage_done = hit.damage_done * 200 / 100;
                hit.critical_type = DEADLY_STRIKE_MSG;
                return None;
            }
        }

        // 4: crippling blow
        let mut berserk = self.spellbonuses.berserk_spa
            || self.itembonuses.berserk_spa
            || self.aabonuses.berserk_spa;
        if !berserk && rng.roll(self.cripp_blow_chance() as i32) {
            berserk = true;
        }
        if self.berserk || berserk {
            hit.damage_done += og_damage * 119 / 100;
            hit.critical_type = CRIPPLING_STRIKE_MSG;
            if defender.level <= 55 && defender.special_ability(special::STUN_IMMUNITY) == 0 {
                return Some(r.combat_stun_duration);
            }
            return None;
        }
        hit.critical_type = CRITICAL_HIT_MSG;
        None
    }

    /// `Client::CheckDoubleAttack`. `sotk_rank` is the rank id of the Speed of the Knight AA (203)
    /// the client has, 0 for none.
    pub fn client_check_double_attack(
        &self,
        r: &Rules,
        sotk_rank: i32,
        rng: &mut impl EqRandom,
    ) -> bool {
        let bonus_give_double_attack = (self.aabonuses.give_double_attack)
            .wrapping_add(self.spellbonuses.give_double_attack)
            .wrapping_add(self.itembonuses.give_double_attack);
        if !self.has_skill[skill::DOUBLE_ATTACK] && bonus_give_double_attack == 0 {
            return false;
        }
        let s = self.skill[skill::DOUBLE_ATTACK];
        let mut bonus_double_attack = sum3(self, |b| b.double_attack_chance);
        if (self.has_class(r, class::PALADIN) || self.has_class(r, class::SHADOW_KNIGHT))
            && !self.two_hander
        {
            // kept C++ bug: the table is read at [i][2], one past each row, which is the next row's rank id
            // (so rank 602 subtracts 603). The last row would read past the table; Rust subtracts 0 there.
            const MAP: [[u16; 2]; 16] = [
                [602, 2],
                [603, 5],
                [604, 8],
                [1533, 11],
                [1534, 14],
                [1535, 17],
                [4758, 27],
                [4759, 28],
                [4760, 29],
                [5580, 30],
                [5581, 31],
                [5582, 32],
                [10685, 34],
                [10686, 39],
                [10687, 45],
                [13610, 47],
            ];
            if let Some(i) = MAP.iter().position(|row| row[0] as i32 == sotk_rank) {
                bonus_double_attack -= MAP.get(i + 1).map_or(0, |next| next[0] as i32);
            }
        }
        let chance = if s != 0 {
            (((s as i32 + self.level as i32) as f32)
                * ((100.0f32 + bonus_double_attack as f32 + bonus_give_double_attack as f32)
                    / 100.0))
                / 500.0
        } else {
            bonus_give_double_attack.wrapping_add(bonus_double_attack as u32) as f32 / 100.0
        };
        rng.roll_f(chance as f64)
    }

    /// `Client::CheckTripleAttack`. With `Combat:ClassicTripleAttack` the C++ reads an uninitialized
    /// chance unless the client is 60+ and its primary class is Warrior/Ranger/Monk/Berserker; Rust
    /// uses 0 (no triple attack) there.
    pub fn client_check_triple_attack(&self, r: &Rules, rng: &mut impl EqRandom) -> bool {
        let mut chance = 0;
        if r.combat_classic_triple_attack {
            if self.is_client
                && self.level >= 60
                && (self.has_class(r, class::WARRIOR)
                    || self.has_class(r, class::RANGER)
                    || self.has_class(r, class::MONK)
                    || self.has_class(r, class::BERSERKER))
            {
                chance = match self.class {
                    class::WARRIOR => r.combat_classic_triple_attack_chance_warrior,
                    class::RANGER => r.combat_classic_triple_attack_chance_ranger,
                    class::MONK => r.combat_classic_triple_attack_chance_monk,
                    class::BERSERKER => r.combat_classic_triple_attack_chance_berserker,
                    _ => 0,
                };
            }
        } else {
            chance = self.get_skill(skill::TRIPLE_ATTACK);
        }
        if chance < 1 {
            return false;
        }
        let inc = sum3(self, |b| b.triple_attack_chance);
        chance = (chance as f32 * (1.0 + inc as f32 / 100.0)) as i32;
        chance = (chance * 100) / (chance + 800);
        rng.int(1, 100) <= chance
    }

    /// `Mob::CheckDoubleAttack` (NPCs, pets, bots)
    pub fn check_double_attack(&self, rng: &mut impl EqRandom) -> bool {
        let mut chance = self.get_skill(skill::DOUBLE_ATTACK);
        if self.level > 35 {
            chance += self.level as i32;
        }
        let per_inc = sum3(self, |b| b.double_attack_chance);
        if per_inc != 0 {
            chance += chance * per_inc / 100;
        }
        rng.int(1, 500) <= chance
    }

    fn dual_wield_roll(&self, mut chance: i32, rng: &mut impl EqRandom) -> bool {
        chance += sum3(self, |b| b.ambidexterity);
        let per_inc = sum3(self, |b| b.dual_wield_chance);
        if per_inc != 0 {
            chance += chance * per_inc / 100;
        }
        rng.int(1, 375) <= chance
    }

    /// `Mob::CheckDualWield` (NPCs, pets, bots)
    pub fn check_dual_wield(&self, rng: &mut impl EqRandom) -> bool {
        let mut chance = self.get_skill(skill::DUAL_WIELD);
        if self.level > 35 {
            chance += self.level as i32;
        }
        self.dual_wield_roll(chance, rng)
    }

    /// `Client::CheckDualWield`
    pub fn client_check_dual_wield(&self, rng: &mut impl EqRandom) -> bool {
        self.dual_wield_roll(self.get_skill(skill::DUAL_WIELD) + self.level as i32, rng)
    }

    /// `Mob::GetHaste` (NPCs, pets, bots, mercs). `owner_level` is the level of the pet's owner (or of
    /// the swarm pet's owner) when the C++ finds one.
    pub fn haste(&self, r: &Rules, owner_level: Option<u8>) -> i32 {
        let sb = &self.spellbonuses;
        if sb.haste < 0 {
            return if -sb.haste <= sb.inhibitmelee {
                100 - sb.inhibitmelee
            } else {
                100 + sb.haste
            };
        }
        if sb.haste == 0 && sb.inhibitmelee != 0 {
            return 100 - sb.inhibitmelee;
        }
        let mut h = 0;
        let level = self.level as i32;
        if sb.haste != 0 {
            h += sb.haste - sb.inhibitmelee;
        }
        if sb.hastetype2 != 0 && level > 49 {
            h += sb.hastetype2.min(10);
        }
        let ignore = (self.is_npc && r.npc_npc_ignore_level_based_haste_caps)
            || (self.is_bot && r.bots_bots_ignore_level_based_haste_caps)
            || (self.is_merc && r.mercs_mercs_ignore_level_based_haste_caps);
        if level > 25 || ignore {
            h += self.itembonuses.haste;
        } else {
            h += self.itembonuses.haste.min(10);
        }
        let mut cap = match owner_level {
            Some(ol) => 10 + level + 0.max(ol as i32 - 39) + 0.max(ol as i32 - 60),
            None if self.is_npc => r.npc_npc_haste_cap,
            None if self.is_bot => r.bots_bots_haste_cap,
            None if self.is_merc => r.mercs_mercs_haste_cap,
            None => 150,
        };
        if h > cap {
            h = cap;
        }
        if (self.is_npc && !r.npc_npc_ignore_level_based_haste_caps)
            || (self.is_bot && !r.bots_bots_ignore_level_based_haste_caps)
            || (self.is_merc && !r.mercs_mercs_ignore_level_based_haste_caps)
        {
            if level > 50 {
                cap = if self.is_npc {
                    r.npc_npc_hastev3_cap
                } else if self.is_bot {
                    r.bots_bots_hastev3_cap
                } else if self.is_merc {
                    r.mercs_mercs_hastev3_cap
                } else {
                    r.character_hastev3_cap
                };
                h += sb.hastetype3.min(cap);
            } else {
                h += sb.hastetype3.min(10);
            }
        } else {
            h += sb.hastetype3;
        }
        h += self.extra_haste;
        100 + h
    }

    /// `Client::CalcHaste`
    pub fn client_calc_haste(&self, r: &Rules) -> i32 {
        let sb = &self.spellbonuses;
        if sb.haste < 0 {
            return if -sb.haste <= sb.inhibitmelee {
                100 - sb.inhibitmelee
            } else {
                100 + sb.haste
            };
        }
        if sb.haste == 0 && sb.inhibitmelee != 0 {
            return 100 - sb.inhibitmelee;
        }
        let ignore = r.character_ignore_level_based_haste_caps;
        let mut h = 0;
        let level = self.level as i32;
        if sb.haste != 0 {
            h += sb.haste - sb.inhibitmelee;
        }
        if sb.hastetype2 != 0 && level > 49 {
            h += sb.hastetype2.min(10);
        }
        if level > 25 || ignore {
            h += self.itembonuses.haste;
        } else {
            h += self.itembonuses.haste.min(10);
        }
        let mut cap = if level > 59 || ignore {
            r.character_haste_cap
        } else if level > 50 {
            85
        } else {
            level + 25
        };
        if h > cap {
            h = cap;
        }
        if level > 50 || ignore {
            cap = r.character_hastev3_cap;
            h += sb.hastetype3.min(cap);
        } else {
            h += sb.hastetype3.min(10);
        }
        h += self.extra_haste;
        100 + h
    }
}

/// `Mob::CalcRecommendedLevelBonus` (zone/bonuses.cpp)
pub fn calc_recommended_level_bonus(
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

/// Shared by `HeroicSTRScale` and `HeroicDexScale` (zone/attack.cpp, NMS heroic scaling).
fn heroic_scale(v: f32, base_cap: i32, scale_floor: f32, scale_factor: f32) -> f32 {
    let high_cap = (base_cap as f32 + ((1.0 - scale_floor) / scale_factor)) as i32;
    if v <= base_cap as f32 {
        return v;
    }
    let scaler_start = 1.0f32;
    let capped = high_cap.min(v as i32);
    let count = capped - base_cap;
    let sum_scaler =
        count as f32 * scaler_start - scale_factor * (count * (count + 1)) as f32 / 2.0;
    let mut scaled = base_cap as f32 + sum_scaler.max(0.0);
    if v > high_cap as f32 {
        scaled += (v - high_cap as f32) * (scaler_start - scale_factor * count as f32).max(0.0);
    }
    scaled
}

/// `HeroicSTRScale` (NMS: auto-attack bonus from heroic STR)
pub fn heroic_str_scale(r: &Rules, s: f32) -> f32 {
    heroic_scale(
        s,
        r.custom_scale_auto_attack_h_str_soft_cap,
        r.custom_scale_auto_attack_h_str_scale_floor,
        r.custom_scale_auto_attack_h_str_scale_factor,
    ) / 100.0
}

/// `HeroicDexScale` (NMS: bow bonus from heroic DEX)
pub fn heroic_dex_scale(r: &Rules, d: f32) -> f32 {
    heroic_scale(
        d,
        r.custom_scale_bow_h_dex_soft_cap,
        r.custom_scale_bow_h_dex_scale_floor,
        r.custom_scale_bow_h_dex_scale_factor,
    ) / 100.0
        / r.custom_scale_bow_by_h_dex_divide
}
