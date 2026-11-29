//! Experience: exp per level, exp for a kill, AA exp, the con-color and zone modifiers, and the
//! group/raid split (zone/exp.cpp, zone/mob_ai.cpp). `self` is the client.

use crate::Rules;
use crate::input::input_struct;
use crate::mob::{Mob, class};

/// `ConsiderColor` (common/emu_constants.h)
pub mod con {
    pub const GREEN: u32 = 2;
    pub const DARK_BLUE: u32 = 4;
    pub const GRAY: u32 = 6;
    pub const WHITE: u32 = 10;
    pub const RED: u32 = 13;
    pub const YELLOW: u32 = 15;
    pub const LIGHT_BLUE: u32 = 18;
}

const BARBARIAN: u16 = 2;
const TROLL: u16 = 9;
const OGRE: u16 = 10;
const HALFLING: u16 = 11;
const IKSAR: u16 = 128;

input_struct! {
    /// The zone state the exp formulas read.
    pub struct ExpZone {
        /// `newzone_data.zone_exp_multiplier`
        "zone_exp_multiplier" zone_exp_multiplier: f32 = 1.0,
        /// `IsHotzone()`
        "hotzone" hotzone: bool = false,
        /// `level_exp_mod` has an entry for the client's level
        "level_exp_mod" level_exp_mod: bool = false,
        /// that entry's `ExpMod`
        "exp_mod" exp_mod: f32 = 0.0,
        /// that entry's `AAExpMod`
        "aa_exp_mod" aa_exp_mod: f32 = 0.0,
        /// `GetEXPModifier(client)`
        "exp_modifier" exp_modifier: f32 = 1.0,
        /// `GetAAEXPModifier(client)`
        "aa_exp_modifier" aa_exp_modifier: f32 = 1.0,
    }
}

/// `uint64 *= float` and `uint64(float)`: through float, truncated.
fn mul_f(v: u64, f: f32) -> u64 {
    (v as f32 * f) as u64
}
/// `float *= 1.05`: the product is double, stored back as float.
fn bonus(f: f32) -> f32 {
    (f as f64 * 1.05) as f32
}

/// `GetConLevelModifierPercent` (zone/exp.cpp)
pub fn con_level_modifier_percent(r: &Rules, conlevel: u32) -> f32 {
    let m = match conlevel {
        con::GREEN => r.character_green_modifier,
        con::LIGHT_BLUE => r.character_light_blue_modifier,
        con::DARK_BLUE => r.character_blue_modifier,
        con::WHITE => r.character_white_modifier,
        con::YELLOW => r.character_yellow_modifier,
        con::RED => r.character_red_modifier,
        _ => return 0.0,
    };
    m as f32 / 100.0
}

fn con_rule(r: &Rules, conlevel: u32) -> Option<i32> {
    Some(match conlevel {
        con::GREEN => r.character_green_modifier,
        con::LIGHT_BLUE => r.character_light_blue_modifier,
        con::DARK_BLUE => r.character_blue_modifier,
        con::WHITE => r.character_white_modifier,
        con::YELLOW => r.character_yellow_modifier,
        con::RED => r.character_red_modifier,
        _ => return None,
    })
}

/// `Mob::GetLevelCon(mylevel, other)`
pub fn level_con(r: &Rules, mylevel: u8, other: u8) -> u32 {
    let diff = (other as i32 - mylevel as i32) as i16 as i32;
    if r.character_use_old_con_system {
        if diff == 0 {
            return con::WHITE;
        } else if (1..=2).contains(&diff) {
            return con::YELLOW;
        } else if diff >= 3 {
            return con::RED;
        }
        if mylevel <= 8 {
            return if diff <= -4 {
                con::GRAY
            } else {
                con::DARK_BLUE
            };
        }
        // (top level, gray at or below, light blue at or below)
        const TABLE: [(u8, i32, i32); 16] = [
            (9, -6, -4),
            (13, -7, -5),
            (15, -7, -5),
            (17, -8, -6),
            (21, -9, -7),
            (25, -10, -8),
            (29, -11, -9),
            (31, -12, -9),
            (33, -13, -10),
            (37, -14, -11),
            (41, -16, -12),
            (45, -17, -13),
            (49, -18, -14),
            (53, -19, -15),
            (55, -20, -15),
            (255, -21, -16),
        ];
        let &(_, gray, light) = TABLE.iter().find(|t| mylevel <= t.0).unwrap_or(&TABLE[15]);
        return if diff <= gray {
            con::GRAY
        } else if diff <= light {
            con::LIGHT_BLUE
        } else {
            con::DARK_BLUE
        };
    }
    let my = mylevel as i32;
    let con_gray_lvl = (my - (my + 5) / 3) as u32;
    let con_green_lvl = (my - (my + 7) / 4) as u32;
    if diff == 0 {
        return con::WHITE;
    } else if (1..=3).contains(&diff) {
        return con::YELLOW;
    } else if diff >= 4 {
        return con::RED;
    }
    let o = other as u32;
    if mylevel <= 15 {
        if diff <= -6 {
            con::GRAY
        } else {
            con::DARK_BLUE
        }
    } else if mylevel <= 20 {
        if o <= con_gray_lvl {
            con::GRAY
        } else if o <= con_green_lvl {
            con::GREEN
        } else {
            con::DARK_BLUE
        }
    } else if o <= con_gray_lvl {
        con::GRAY
    } else if o <= con_green_lvl {
        con::GREEN
    } else if diff <= -6 {
        con::LIGHT_BLUE
    } else {
        con::DARK_BLUE
    }
}

/// `Mob::IsWithinRewardLevelRange` (NMS: the gate for group/raid exp and reward sharing)
pub fn is_within_reward_level_range(member_level: i32, reference_level: i32) -> bool {
    let diff = member_level - reference_level;
    let max_diff = (-(member_level * 15 / 10 - member_level)).min(-5);
    diff >= max_diff
}

/// `ScaleAAXPBasedOnCurrentAATotal` (modern AA scaling; NMS veterancy). `veteran_aa_spent` is
/// `aa_points_spent` of the account's other characters (read only with `Custom:UseAAEXPVeterancy`).
/// The C++ also messages the client when it scales; not ported.
pub fn scale_aa_xp_based_on_current_aa_total(
    r: &Rules,
    earned_aa: i32,
    add_aaxp: u64,
    veteran_aa_spent: &[u32],
) -> u64 {
    let base_modifier = r.aa_modern_aa_scaling_start_percent;
    let aa_minimum = r.aa_modern_aa_scaling_aa_minimum;
    let mut aa_limit = r.aa_modern_aa_scaling_aa_limit;
    if r.custom_use_aaexp_veterancy {
        let sum: i32 = veteran_aa_spent
            .iter()
            .map(|&s| 0.max(s.wrapping_sub(r.aa_modern_aa_scaling_aa_limit as u32) as i32))
            .sum();
        if sum > 0 {
            aa_limit = aa_limit.max(sum);
        }
    }
    if earned_aa >= aa_limit || earned_aa < aa_minimum {
        return add_aaxp;
    }
    let remaining = aa_limit - earned_aa;
    let scale_range = aa_limit - aa_minimum;
    let normalized = remaining as f32 / scale_range as f32;
    let total = (add_aaxp as f32 * (1.0 + ((base_modifier / 100.0) - 1.0) * normalized)) as u64;
    if total < add_aaxp { add_aaxp } else { total }
}

/// One group member as `Group::SplitExp` sees it.
#[derive(Clone, Copy, Debug)]
pub struct GroupMember {
    pub level: u8,
    pub is_client: bool,
}

/// One raid member slot as `Raid::SplitExp` sees it.
#[derive(Clone, Copy, Debug)]
pub struct RaidMember {
    pub level: u8,
    pub is_bot: bool,
}

/// The killed NPC as the splits see it.
#[derive(Clone, Copy, Debug)]
pub struct SplitTarget {
    pub level: u8,
    /// `CastToNPC()->MerchantType`
    pub merchant_type: u32,
    /// `GetOwner() && GetOwner()->IsClient()`
    pub owner_is_client: bool,
}

/// An `AddEXP` call a split makes: member slot, exp, con level.
pub type ExpShare = (usize, u64, u8);

fn level_formula(level: u8) -> u64 {
    let l = level as i32;
    ((l + 3) * (l + 3) * 75 * 35 / 10) as u64
}

/// `Group::SplitExp`: the `AddEXP(exp, con)` each member gets. `count` is `GroupCount()`,
/// `highest` is `GetHighestLevel()`.
pub fn group_split_exp(
    r: &Rules,
    exp: u64,
    members: &[Option<GroupMember>],
    count: u32,
    highest: u8,
    other: SplitTarget,
) -> Vec<ExpShare> {
    if other.merchant_type != 0 || other.owner_is_client || count == 0 {
        return Vec::new();
    }
    let mut group_experience = exp;
    let mut group_modifier = 1.0f32;
    if r.character_enable_group_member_exp_modifier {
        if (2..=5).contains(&count) {
            group_modifier = 1.0 + r.character_group_member_exp_modifier * (count - 1) as f32;
        } else if count == 6 {
            group_modifier = r.character_full_group_exp_modifier;
        }
    }
    if (2..=6).contains(&count) {
        group_experience += if r.character_enable_group_exp_modifier {
            (exp as f32 * group_modifier * r.character_group_exp_multiplier) as u64
        } else {
            (exp as f32 * group_modifier) as u64
        };
    }
    let consider_level = level_con(r, highest, other.level) as u8;
    if consider_level as u32 == con::GRAY {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, m) in members.iter().enumerate() {
        if let Some(m) = m
            && m.is_client
            && is_within_reward_level_range(m.level as i32, highest as i32)
        {
            out.push((
                i,
                level_formula(m.level).min(group_experience / count as u64),
                consider_level,
            ));
        }
    }
    out
}

/// `Raid::SplitExp`: the `AddEXP(exp, con)` each member gets. `count` is `RaidCount()`.
pub fn raid_split_exp(
    r: &Rules,
    exp: u64,
    members: &[Option<RaidMember>],
    count: u32,
    highest: u8,
    other: SplitTarget,
) -> Vec<ExpShare> {
    if other.merchant_type != 0 || other.owner_is_client || count == 0 {
        return Vec::new();
    }
    let mut raid_experience = exp;
    if r.character_enable_raid_exp_modifier {
        raid_experience = (raid_experience as f32 * (1.0 - r.character_raid_exp_multiplier)) as u64;
    }
    raid_experience = (raid_experience as f32 * r.character_final_raid_exp_multiplier) as u64;
    let consider_level = level_con(r, highest, other.level) as u8;
    if consider_level as u32 == con::GRAY {
        return Vec::new();
    }
    let member_modifier = if r.character_enable_raid_member_exp_modifier {
        count
    } else {
        1
    };
    let mut out = Vec::new();
    for (i, m) in members.iter().enumerate() {
        if let Some(m) = m
            && !m.is_bot
            && is_within_reward_level_range(m.level as i32, highest as i32)
        {
            let tmp2 = (raid_experience / member_modifier as u64) + 1;
            out.push((i, level_formula(m.level).min(tmp2), consider_level));
        }
    }
    out
}

impl Mob {
    fn race_class_bonus(&self, r: &Rules) -> bool {
        self.has_class(r, class::ROGUE) || self.has_class(r, class::WARRIOR)
    }

    /// `Client::GetEXPForLevel` (the Lua hook is not ported)
    pub fn exp_for_level(&self, r: &Rules, check_level: u16) -> u32 {
        let m1 = check_level.wrapping_sub(1) as i32;
        let mut m: f32 = match check_level {
            0..31 => 1.0,
            31..36 => 1.1,
            36..41 => 1.2,
            41..46 => 1.3,
            46..52 => 1.4,
            52 => 1.5,
            53 => 1.6,
            54 => 1.7,
            55 => 1.9,
            56 => 2.1,
            57 => 2.3,
            58 => 2.5,
            59 => 2.7,
            60 => 3.0,
            _ => 3.1,
        };
        let base = m1.wrapping_mul(m1).wrapping_mul(m1) as f32;
        m *= 1000.0;
        // float to uint32 the way MSVC x64 converts it: through int64, low 32 bits
        let mut finalxp = (base * m) as i64 as u32;
        if r.character_use_old_race_exp_penalties {
            let racemod: f32 = match self.base_race {
                TROLL | IKSAR => 1.2,
                OGRE => 1.15,
                BARBARIAN => 1.05,
                HALFLING => 0.95,
                _ => 1.0,
            };
            finalxp = (finalxp as f32 * racemod) as u64 as u32;
        }
        if r.character_use_old_class_exp_penalties {
            let h = |c| self.has_class(r, c);
            let classmod: f32 = if h(class::PALADIN)
                || h(class::SHADOW_KNIGHT)
                || h(class::RANGER)
                || h(class::BARD)
            {
                1.4
            } else if h(class::MONK) {
                1.2
            } else if h(class::WIZARD)
                || h(class::ENCHANTER)
                || h(class::MAGICIAN)
                || h(class::NECROMANCER)
            {
                1.1
            } else if h(class::ROGUE) {
                0.91
            } else if h(class::WARRIOR) {
                0.9
            } else {
                1.0
            };
            finalxp = (finalxp as f32 * classmod) as u64 as u32;
        }
        finalxp
    }

    /// `Client::CalcEXP`: exp for a kill of the client's own level (`EXP_FORMULA`) with modifiers.
    pub fn calc_exp(
        &self,
        r: &Rules,
        z: &ExpZone,
        consider_level: u8,
        ignore_modifiers: bool,
    ) -> u64 {
        let level = self.level as i32;
        let mut in_add_exp = (level * level * 75 * 35 / 10) as u64;
        if self.xp_rate != 0 {
            in_add_exp = mul_f(in_add_exp, self.xp_rate as f32 / 100.0);
        }
        if !ignore_modifiers {
            let mut total_modifier = 1.0f32;
            let mut zone_modifier = 1.0f32;
            if r.character_exp_multiplier >= 0.0 {
                total_modifier *= r.character_exp_multiplier;
            }
            if z.zone_exp_multiplier >= 0.0 {
                zone_modifier *= z.zone_exp_multiplier;
            }
            if r.character_use_race_class_exp_bonuses
                && (self.race_class_bonus(r) || self.base_race == HALFLING)
            {
                total_modifier = bonus(total_modifier);
            }
            if z.hotzone {
                total_modifier += r.zone_hot_zone_bonus;
            }
            in_add_exp = (in_add_exp as f32 * total_modifier * zone_modifier) as u64;
        }
        if r.character_use_xp_con_scaling && consider_level != 0xFF {
            if consider_level as u32 == con::GRAY {
                return 0;
            }
            if let Some(m) = con_rule(r, consider_level as u32) {
                in_add_exp = in_add_exp.wrapping_mul(m as i64 as u64) / 100;
            }
        }
        if !ignore_modifiers {
            if r.zone_level_based_exp_mods && z.level_exp_mod && z.exp_mod != 0.0 {
                in_add_exp = mul_f(in_add_exp, z.exp_mod);
            }
            if r.character_final_exp_multiplier >= 0.0 {
                in_add_exp = mul_f(in_add_exp, r.character_final_exp_multiplier);
            }
            if r.character_enable_character_exp_mods {
                in_add_exp = mul_f(in_add_exp, z.exp_modifier);
            }
        }
        in_add_exp
    }

    /// `Client::CalculateNormalizedAAExp`
    pub fn calculate_normalized_aa_exp(
        &self,
        r: &Rules,
        add_aaxp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> u64 {
        if conlevel as u32 == con::GRAY || resexp {
            return 0;
        }
        let white_con_kills_per_aa = r.aa_normalized_aa_number_of_white_con_per_aa as u32;
        let xp_per_aa = r.aa_exp_per_point as u32;
        let color_modifier = con_level_modifier_percent(r, conlevel as u32);
        let percent_to_aa_xp = self.per_aa as f32 / 100.0;
        let _ = add_aaxp; // the C++ ignores the incoming value
        (percent_to_aa_xp * (xp_per_aa as f32 / (white_con_kills_per_aa as f32 / color_modifier)))
            as u64
    }

    /// `Client::CalculateStandardAAExp`
    pub fn calculate_standard_aa_exp(
        &self,
        r: &Rules,
        z: &ExpZone,
        mut add_aaxp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> u64 {
        if !resexp && r.character_use_xp_con_scaling && conlevel != 0xFF {
            add_aaxp = mul_f(add_aaxp, con_level_modifier_percent(r, conlevel as u32));
        }
        let mut aatotalmod = 1.0f32;
        if z.zone_exp_multiplier >= 0.0 {
            aatotalmod *= z.zone_exp_multiplier;
        }
        if r.character_use_race_class_exp_bonuses {
            if self.base_race == HALFLING {
                aatotalmod = bonus(aatotalmod);
            }
            if self.race_class_bonus(r) {
                aatotalmod = bonus(aatotalmod);
            }
        }
        if z.hotzone {
            aatotalmod += r.zone_hot_zone_bonus;
        }
        if r.zone_level_based_exp_mods && z.level_exp_mod && z.exp_mod != 0.0 {
            add_aaxp = mul_f(add_aaxp, z.aa_exp_mod);
        }
        if r.character_final_exp_multiplier >= 0.0 {
            add_aaxp = mul_f(add_aaxp, r.character_final_exp_multiplier);
        }
        if r.character_enable_character_exp_mods {
            add_aaxp = mul_f(add_aaxp, z.aa_exp_modifier);
        }
        (r.character_aa_exp_multiplier * add_aaxp as f32 * aatotalmod) as u64
    }

    /// `Client::CalculateExp`: returns `(add_exp, add_aaxp)`. `add_exp` is the client's new total exp
    /// (`GetEXP() + gain`). Leadership exp (`CalculateLeadershipExp`, which also takes 20% when
    /// leadership exp is on) is not ported.
    pub fn calculate_exp(
        &self,
        r: &Rules,
        z: &ExpZone,
        in_add_exp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> (u64, u64) {
        let mut add_exp = in_add_exp;
        if !resexp && self.xp_rate != 0 {
            add_exp = mul_f(in_add_exp, self.xp_rate as f32 / 100.0);
        }
        let mut add_aaxp = 0;
        if !resexp {
            add_aaxp = add_exp.wrapping_mul(self.per_aa as u64) / 100;
            add_exp -= add_aaxp;
            let mut totalmod = 1.0f32;
            let mut zemmod = 1.0f32;
            if r.character_exp_multiplier >= 0.0 {
                totalmod *= r.character_exp_multiplier;
            }
            if z.zone_exp_multiplier >= 0.0 {
                zemmod *= z.zone_exp_multiplier;
            }
            if r.character_use_race_class_exp_bonuses {
                if self.base_race == HALFLING {
                    totalmod = bonus(totalmod);
                }
                if self.race_class_bonus(r) {
                    totalmod = bonus(totalmod);
                }
            }
            if z.hotzone {
                totalmod += r.zone_hot_zone_bonus;
            }
            add_exp = (add_exp as f32 * totalmod * zemmod) as u64;
            if r.character_use_xp_con_scaling && conlevel != 0xFF {
                add_exp = mul_f(add_exp, con_level_modifier_percent(r, conlevel as u32));
            }
        }
        if r.zone_level_based_exp_mods && z.level_exp_mod && z.exp_mod != 0.0 {
            add_exp = mul_f(add_exp, z.exp_mod);
        }
        if r.character_final_exp_multiplier >= 0.0 {
            add_exp = mul_f(add_exp, r.character_final_exp_multiplier);
        }
        if r.character_enable_character_exp_mods {
            add_exp = mul_f(add_exp, z.exp_modifier);
        }
        let cap = r.character_experience_percent_cap_per_kill;
        if cap >= 0 {
            let lvl = self.level as u16;
            let experience_for_level = self
                .exp_for_level(r, lvl + 1)
                .wrapping_sub(self.exp_for_level(r, lvl));
            let exp_percent = (add_exp as f32 / experience_for_level as f32) * 100.0;
            if exp_percent > cap as f32 {
                let capped = (experience_for_level as f32 * (cap as f32 / 100.0)).floor() as u64;
                return (self.exp as u64 + capped, add_aaxp);
            }
        }
        (self.exp as u64 + add_exp, add_aaxp)
    }
}

/// `Client::GetExperienceForKill` (the Lua hook is not ported): `EXP_FORMULA` at the NPC's level
/// times its `GetKillExpMod()`. Only NPCs give exp.
pub fn experience_for_kill(against: Option<&Mob>) -> u64 {
    match against {
        Some(a) if a.is_npc => {
            let level = a.level as u32;
            let mut ret = (level.wrapping_mul(level).wrapping_mul(75).wrapping_mul(35) / 10) as u64;
            if a.kill_exp_mod >= 0 {
                ret = ret.wrapping_mul(a.kill_exp_mod as u64);
                ret /= 100;
            }
            ret
        }
        _ => 0,
    }
}
