//! A bot's spell type settings and their defaults (`Bot::LoadDefaultBotSettings` bot.cpp:10558, the
//! `GetDefaultSpellType*` family bot.cpp:10789-11260 and 12980-13260, `GetDefaultBotBaseSetting` bot.cpp:10503,
//! `BotSpellSettings` bot_structs.h:111, the setting category namespaces of bot.h).

use super::types as t;
use crate::bot::stance as st;
use crate::rules::Rules;

/// `namespace BotSettingCategories` (bot.h:88)
pub mod category {
    pub const BASE_SETTING: u8 = 0;
    pub const SPELL_HOLD: u8 = 1;
    pub const SPELL_DELAY: u8 = 2;
    pub const SPELL_MIN_THRESHOLD: u8 = 3;
    pub const SPELL_MAX_THRESHOLD: u8 = 4;
    pub const SPELL_TYPE_RESIST_LIMIT: u8 = 5;
    pub const SPELL_TYPE_AGGRO_CHECK: u8 = 6;
    pub const SPELL_TYPE_MIN_MANA_PCT: u8 = 7;
    pub const SPELL_TYPE_MAX_MANA_PCT: u8 = 8;
    pub const SPELL_TYPE_MIN_HP_PCT: u8 = 9;
    pub const SPELL_TYPE_MAX_HP_PCT: u8 = 10;
    pub const SPELL_TYPE_IDLE_PRIORITY: u8 = 11;
    pub const SPELL_TYPE_ENGAGED_PRIORITY: u8 = 12;
    pub const SPELL_TYPE_PURSUE_PRIORITY: u8 = 13;
    pub const SPELL_TYPE_AE_OR_GROUP_TARGET_COUNT: u8 = 14;
    pub const SPELL_TYPE_ANNOUNCE_CAST: u8 = 15;
}

/// `namespace BotBaseSettings` (bot.h:160)
pub mod base {
    pub const SHOW_HELM: u16 = 1;
    pub const FOLLOW_DISTANCE: u16 = 2;
    pub const STOP_MELEE_LEVEL: u16 = 3;
    pub const ENFORCE_SPELL_SETTINGS: u16 = 4;
    pub const RANGED_SETTING: u16 = 5;
    pub const PET_SET_TYPE_SETTING: u16 = 6;
    pub const BEHIND_MOB: u16 = 7;
    pub const DISTANCE_RANGED: u16 = 8;
    pub const ILLUSION_BLOCK: u16 = 9;
    pub const MAX_MELEE_RANGE: u16 = 10;
    pub const MED_IN_COMBAT: u16 = 11;
    pub const SIT_HP_PCT: u16 = 12;
    pub const SIT_MANA_PCT: u16 = 13;
    pub const START: u16 = SHOW_HELM;
    pub const END: u16 = SIT_MANA_PCT;
}

/// `BotPriorityCategories`
pub mod priority {
    pub const IDLE: u8 = 0;
    pub const ENGAGED: u8 = 1;
    pub const PURSUE: u8 = 2;
}

/// `BotSpellSettings` (bot_structs.h:111): what a bot holds for each spell type (without the two timers, which the
/// caller keeps).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellSettings {
    pub spell_type: u16,
    /// 0 = allow the spell type, 1 = hold it
    pub hold: bool,
    /// delay between casts of the type, ms
    pub delay: u16,
    pub min_threshold: u8,
    pub max_threshold: u8,
    /// resist limit to skip the type
    pub resist_limit: u16,
    /// whether to check for possible aggro before casting
    pub aggro_check: bool,
    pub min_mana_pct: u8,
    pub max_mana_pct: u8,
    pub min_hp_pct: u8,
    pub max_hp_pct: u8,
    pub idle_priority: u16,
    pub engaged_priority: u16,
    pub pursue_priority: u16,
    /// the target count to cast an AE or group spell
    pub ae_or_group_target_count: u16,
    pub announce_cast: u16,
}

impl SpellSettings {
    /// `Bot::GetSetting(category, spell_type)` for the spell type categories (bot.cpp:10741): None for the base
    /// settings or an unknown category.
    pub fn get(&self, category: u8) -> Option<i32> {
        use crate::bot::spells::settings::category as c;
        Some(match category {
            c::SPELL_HOLD => i32::from(self.hold),
            c::SPELL_DELAY => i32::from(self.delay),
            c::SPELL_MIN_THRESHOLD => i32::from(self.min_threshold),
            c::SPELL_MAX_THRESHOLD => i32::from(self.max_threshold),
            c::SPELL_TYPE_RESIST_LIMIT => i32::from(self.resist_limit),
            c::SPELL_TYPE_AGGRO_CHECK => i32::from(self.aggro_check),
            c::SPELL_TYPE_MIN_MANA_PCT => i32::from(self.min_mana_pct),
            c::SPELL_TYPE_MAX_MANA_PCT => i32::from(self.max_mana_pct),
            c::SPELL_TYPE_MIN_HP_PCT => i32::from(self.min_hp_pct),
            c::SPELL_TYPE_MAX_HP_PCT => i32::from(self.max_hp_pct),
            c::SPELL_TYPE_IDLE_PRIORITY => i32::from(self.idle_priority),
            c::SPELL_TYPE_ENGAGED_PRIORITY => i32::from(self.engaged_priority),
            c::SPELL_TYPE_PURSUE_PRIORITY => i32::from(self.pursue_priority),
            c::SPELL_TYPE_AE_OR_GROUP_TARGET_COUNT => i32::from(self.ae_or_group_target_count),
            c::SPELL_TYPE_ANNOUNCE_CAST => i32::from(self.announce_cast),
            _ => return None,
        })
    }

    /// `Bot::SetBotSetting` for the spell type categories (bot.cpp:10369): the value is stored with the C++'s
    /// narrowing (`uint8`, `uint16`, `bool`). False for the base settings or an unknown category.
    pub fn set(&mut self, category: u8, value: i32) -> bool {
        use crate::bot::spells::settings::category as c;
        match category {
            c::SPELL_HOLD => self.hold = value != 0,
            c::SPELL_DELAY => self.delay = value as u16,
            c::SPELL_MIN_THRESHOLD => self.min_threshold = value as u8,
            c::SPELL_MAX_THRESHOLD => self.max_threshold = value as u8,
            c::SPELL_TYPE_RESIST_LIMIT => self.resist_limit = value as u16,
            c::SPELL_TYPE_AGGRO_CHECK => self.aggro_check = value != 0,
            c::SPELL_TYPE_MIN_MANA_PCT => self.min_mana_pct = value as u8,
            c::SPELL_TYPE_MAX_MANA_PCT => self.max_mana_pct = value as u8,
            c::SPELL_TYPE_MIN_HP_PCT => self.min_hp_pct = value as u8,
            c::SPELL_TYPE_MAX_HP_PCT => self.max_hp_pct = value as u8,
            c::SPELL_TYPE_IDLE_PRIORITY => self.idle_priority = value as u16,
            c::SPELL_TYPE_ENGAGED_PRIORITY => self.engaged_priority = value as u16,
            c::SPELL_TYPE_PURSUE_PRIORITY => self.pursue_priority = value as u16,
            c::SPELL_TYPE_AE_OR_GROUP_TARGET_COUNT => self.ae_or_group_target_count = value as u16,
            c::SPELL_TYPE_ANNOUNCE_CAST => self.announce_cast = value as u16,
            _ => return false,
        }
        true
    }
}

const WARRIOR: u8 = 1;
const PALADIN: u8 = 3;
const SHADOW_KNIGHT: u8 = 5;
const MONK: u8 = 7;
const BARD: u8 = 8;
const ROGUE: u8 = 9;
const SHAMAN: u8 = 10;
const NECROMANCER: u8 = 11;
const BERSERKER: u8 = 16;

<<<<<<< HEAD
/// The base settings a bot keeps besides `show_helm` (BotState) and the enforce flag (BotState.spell_ai):
/// `_stopMeleeLevel`, `follow_dist`, `_botRangedSetting`, `_petChooserID` ... (bot.h:646-663, 786-909).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BaseSettings {
    /// `follow_dist`: the square of the distance (`Mob::SetFollowDistance`)
    pub follow_distance_squared: u32,
    pub stop_melee_level: u8,
    pub ranged: bool,
    pub pet_chooser_id: u8,
    pub behind_mob: bool,
    pub distance_ranged: u32,
    pub illusion_block: bool,
    pub max_melee_range: bool,
    pub med_in_combat: bool,
    pub sit_hp_pct: u8,
    pub sit_mana_pct: u8,
}

impl BaseSettings {
    /// `Bot::GetBotBaseSetting` (bot.cpp:10468) for the settings held here: None for `ShowHelm` and
    /// `EnforceSpellSettings` (the caller's). An unknown id reads as 1 (`return true`).
    pub fn get(&self, setting: u16) -> Option<i32> {
        Some(match setting {
            base::SHOW_HELM | base::ENFORCE_SPELL_SETTINGS => return None,
            base::FOLLOW_DISTANCE => f64::from(self.follow_distance_squared).sqrt() as i32,
            base::STOP_MELEE_LEVEL => i32::from(self.stop_melee_level),
            base::RANGED_SETTING => i32::from(self.ranged),
            base::PET_SET_TYPE_SETTING => i32::from(self.pet_chooser_id),
            base::BEHIND_MOB => i32::from(self.behind_mob),
            base::DISTANCE_RANGED => self.distance_ranged as i32,
            base::ILLUSION_BLOCK => i32::from(self.illusion_block),
            base::MAX_MELEE_RANGE => i32::from(self.max_melee_range),
            base::MED_IN_COMBAT => i32::from(self.med_in_combat),
            base::SIT_HP_PCT => i32::from(self.sit_hp_pct),
            base::SIT_MANA_PCT => i32::from(self.sit_mana_pct),
            _ => 1,
        })
    }

    /// `Bot::SetBotBaseSetting` (bot.cpp:10422) for the settings held here; the value narrows as the C++ setter's
    /// parameter does. The follow distance is stored squared and clamped to 1..`Bots:MaxFollowDistance` squared.
    /// False for `ShowHelm`, `EnforceSpellSettings` and unknown ids.
    pub fn set(&mut self, setting: u16, value: i32, rules: &Rules) -> bool {
        match setting {
            base::FOLLOW_DISTANCE => {
                let max = rules.i("Bots:MaxFollowDistance") as u32;
                let square = (value.wrapping_mul(value)) as u32;
                self.follow_distance_squared = square.clamp(1, max.wrapping_mul(max).max(1));
            }
            base::STOP_MELEE_LEVEL => self.stop_melee_level = value as u8,
            base::RANGED_SETTING => self.ranged = value != 0,
            base::PET_SET_TYPE_SETTING => self.pet_chooser_id = value as u8,
            base::BEHIND_MOB => self.behind_mob = value != 0,
            base::DISTANCE_RANGED => self.distance_ranged = value as u32,
            base::ILLUSION_BLOCK => self.illusion_block = value != 0,
            base::MAX_MELEE_RANGE => self.max_melee_range = value != 0,
            base::MED_IN_COMBAT => self.med_in_combat = value != 0,
            base::SIT_HP_PCT => self.sit_hp_pct = value as u8,
            base::SIT_MANA_PCT => self.sit_mana_pct = value as u8,
            _ => return false,
        }
        true
    }
}

=======
>>>>>>> origin/main
/// `IsCasterClass`
pub fn is_caster_class(class: u8) -> bool {
    matches!(class, 2 | 6 | SHAMAN | NECROMANCER | 12 | 13 | 14)
}

/// `Mob::IsPureMeleeClass`
pub fn is_pure_melee_class(class: u8) -> bool {
    matches!(class, WARRIOR | MONK | ROGUE | BERSERKER)
}

/// The facts the defaults read: the bot's class, the rules, and its current hold on in-combat buffs (the maximum
/// threshold of a Shaman's heals depends on it, `GetSpellTypeHold(InCombatBuff)`).
#[derive(Clone, Copy)]
pub struct Defaults<'a> {
    pub class: u8,
    pub rules: &'a Rules,
    pub in_combat_buff_held: bool,
}

impl Defaults<'_> {
    /// `Bot::GetDefaultBotBaseSetting` (bot.cpp:10503)
    pub fn base_setting(&self, setting: u16, _stance: u8) -> i32 {
        match setting {
            base::SHOW_HELM => 1,
            base::FOLLOW_DISTANCE => self.rules.i("Bots:DefaultFollowDistance"),
            base::STOP_MELEE_LEVEL => {
                if is_caster_class(self.class) {
                    self.rules.i("Bots:CasterStopMeleeLevel")
                } else {
                    255
                }
            }
            base::PET_SET_TYPE_SETTING => 0,
            base::BEHIND_MOB => i32::from(
                self.class == ROGUE || (is_pure_melee_class(self.class) && self.class != WARRIOR),
            ),
            base::DISTANCE_RANGED => match self.class {
                WARRIOR | MONK | ROGUE | BERSERKER => 0,
                BARD => 30,
                _ => 90,
            },
            base::MED_IN_COMBAT => i32::from(is_caster_class(self.class)),
            base::SIT_HP_PCT | base::SIT_MANA_PCT => 80,
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSpellTypeHold` (bot.cpp:10789)
    pub fn hold(&self, spell_type: u16, stance: u8) -> bool {
        match spell_type {
            t::FAST_HEALS
            | t::VERY_FAST_HEALS
            | t::PET
            | t::ESCAPE
            | t::LIFETAP
            | t::BUFF
            | t::PET_BUFFS
            | t::IN_COMBAT_BUFF
            | t::PRE_COMBAT_BUFF
            | t::DAMAGE_SHIELDS
            | t::RESIST_BUFFS => false,
            t::GROUP_COMPLETE_HEALS
            | t::GROUP_HEALS
            | t::GROUP_HOT_HEALS
            | t::HOT_HEALS
            | t::COMPLETE_HEAL
            | t::PET_FAST_HEALS
            | t::PET_REGULAR_HEALS
            | t::PET_VERY_FAST_HEALS
            | t::REGULAR_HEAL => {
                matches!(stance, st::AGGRESSIVE | st::AE_BURN | st::BURN)
            }
            t::CURE | t::GROUP_CURES => matches!(stance, st::AGGRESSIVE | st::AE_BURN | st::BURN),
            t::IN_COMBAT_BUFF_SONG | t::OUT_OF_COMBAT_BUFF_SONG | t::PRE_COMBAT_BUFF_SONG => {
                self.class != BARD
            }
            t::NUKE | t::DOT | t::STUN => stance == st::ASSIST,
            t::AE_NUKES | t::AE_RAINS | t::AE_STUN | t::AE_DOT | t::AE_LIFETAP | t::PBAE_NUKE => {
                stance != st::AE_BURN
            }
            t::MEZ
            | t::AE_MEZ
            | t::DEBUFF
            | t::AE_DEBUFF
            | t::SLOW
            | t::AE_SLOW
            | t::HATE_REDUX => {
                matches!(stance, st::AE_BURN | st::BURN | st::ASSIST)
            }
            t::SNARE => matches!(stance, st::AE_BURN | st::BURN | st::ASSIST),
            t::HATE_LINE => {
                if matches!(self.class, SHADOW_KNIGHT | PALADIN) {
                    stance != st::AGGRESSIVE
                } else {
                    true
                }
            }
            _ => true,
        }
    }

    /// `Bot::GetDefaultSpellTypeDelay` (bot.cpp:12980)
    pub fn delay(&self, spell_type: u16, stance: u8) -> u16 {
        match spell_type {
            t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => 1500,
            t::FAST_HEALS | t::PET_FAST_HEALS => 2500,
            t::GROUP_HEALS | t::REGULAR_HEAL | t::PET_REGULAR_HEALS => 4000,
            t::COMPLETE_HEAL | t::GROUP_COMPLETE_HEALS | t::PET_COMPLETE_HEALS => 8000,
            t::GROUP_HOT_HEALS | t::HOT_HEALS | t::PET_HOT_HEALS => 22000,
            t::CURE => 2000,
            t::GROUP_CURES => 3000,
            t::PET_CURES => 5000,
            t::AE_DOT | t::DOT => match stance {
                st::AE_BURN | st::BURN => 100,
                st::AGGRESSIVE => 2000,
                st::EFFICIENT => 8000,
                _ => 4000,
            },
            t::AE_NUKES
            | t::AE_RAINS
            | t::PBAE_NUKE
            | t::NUKE
            | t::AE_SNARE
            | t::SNARE
            | t::AE_DEBUFF
            | t::DEBUFF
            | t::AE_SLOW
            | t::SLOW
            | t::AE_STUN
            | t::STUN => match stance {
                st::AE_BURN | st::BURN => 100,
                st::AGGRESSIVE => 3000,
                st::EFFICIENT => 10000,
                _ => 6000,
            },
            t::AE_ROOT | t::ROOT => 8000,
            t::FEAR | t::AE_FEAR => 15000,
            _ => 100,
        }
    }

    /// `Bot::GetDefaultSpellTypeMinThreshold` (bot.cpp:13053)
    pub fn min_threshold(&self, spell_type: u16, stance: u8) -> u8 {
        match spell_type {
            t::AE_DEBUFF | t::DEBUFF | t::AE_DISPEL | t::DISPEL | t::AE_SLOW | t::SLOW => {
                if matches!(stance, st::AE_BURN | st::BURN | st::AGGRESSIVE) {
                    0
                } else {
                    20
                }
            }
            t::AE_NUKES | t::AE_RAINS | t::PBAE_NUKE | t::NUKE => {
                if matches!(stance, st::AE_BURN | st::BURN | st::AGGRESSIVE) {
                    0
                } else {
                    5
                }
            }
            t::AE_DOT | t::DOT => match stance {
                st::AE_BURN | st::BURN | st::AGGRESSIVE => 0,
                st::EFFICIENT => 40,
                _ => 25,
            },
            t::MEZ | t::AE_MEZ => 85,
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSpellTypeMaxThreshold` (bot.cpp:13101)
    pub fn max_threshold(&self, spell_type: u16, stance: u8) -> u8 {
        let class = self.class;
        let by_stance = |aggressive: u8, efficient: u8, other: u8| match stance {
            st::AE_BURN | st::BURN | st::AGGRESSIVE => aggressive,
            st::EFFICIENT => efficient,
            _ => other,
        };
        let shaman_no_buff_hold = class == SHAMAN && !self.in_combat_buff_held;
        match spell_type {
            t::ESCAPE | t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => by_stance(40, 25, 25),
            t::AE_LIFETAP | t::LIFETAP | t::FAST_HEALS | t::PET_FAST_HEALS => by_stance(55, 35, 40),
            t::GROUP_HEALS | t::REGULAR_HEAL => {
                if matches!(class, NECROMANCER | SHAMAN) {
                    60
                } else {
                    by_stance(70, 50, 60)
                }
            }
            t::PET_REGULAR_HEALS => by_stance(70, 50, 60),
            t::COMPLETE_HEAL | t::GROUP_COMPLETE_HEALS => {
                if class == NECROMANCER || shaman_no_buff_hold {
                    55
                } else {
                    by_stance(90, 65, 80)
                }
            }
            t::PET_COMPLETE_HEALS => by_stance(90, 65, 80),
            t::AE_NUKES
            | t::AE_RAINS
            | t::PBAE_NUKE
            | t::AE_STUN
            | t::NUKE
            | t::AE_DOT
            | t::DOT
            | t::AE_ROOT
            | t::ROOT
            | t::AE_SLOW
            | t::SLOW
            | t::AE_SNARE
            | t::SNARE
            | t::AE_FEAR
            | t::FEAR
            | t::AE_DISPEL
            | t::DISPEL
            | t::AE_DEBUFF
            | t::DEBUFF
            | t::STUN => match stance {
                st::AE_BURN | st::BURN => 100,
                st::AGGRESSIVE => 100,
                st::EFFICIENT => 90,
                _ => 99,
            },
            t::GROUP_HOT_HEALS | t::HOT_HEALS | t::PET_HOT_HEALS => {
                if class == NECROMANCER || shaman_no_buff_hold {
                    70
                } else {
                    by_stance(95, 80, 90)
                }
            }
            _ => 100,
        }
    }

    /// `Bot::GetDefaultSpellTypeResistLimit` (bot.cpp:11144)
    pub fn resist_limit(&self, spell_type: u16, _stance: u8) -> u16 {
        if t::is_beneficial(spell_type) {
            0
        } else {
            self.rules.i("Bots:SpellResistLimit") as u16
        }
    }

    /// `Bot::GetDefaultSpellTypeAggroCheck` (bot.cpp:11148)
    pub fn aggro_check(&self, spell_type: u16, stance: u8) -> bool {
        if matches!(stance, st::AE_BURN | st::BURN | st::AGGRESSIVE) {
            return false;
        }
        matches!(
            spell_type,
            t::AE_DEBUFF
                | t::AE_DISPEL
                | t::AE_DOT
                | t::AE_FEAR
                | t::AE_HATE_LINE
                | t::AE_LIFETAP
                | t::AE_NUKES
                | t::AE_RAINS
                | t::AE_ROOT
                | t::AE_SLOW
                | t::AE_SNARE
                | t::AE_STUN
                | t::DOT
                | t::DEBUFF
                | t::DISPEL
                | t::FEAR
                | t::HATE_LINE
                | t::NUKE
                | t::PBAE_NUKE
                | t::ROOT
                | t::SLOW
                | t::SNARE
                | t::STUN
        )
    }

    /// `Bot::GetDefaultSpellTypeMinManaLimit` (bot.cpp:11188)
    pub fn min_mana_limit(&self, _spell_type: u16, _stance: u8) -> u8 {
        0
    }

    /// `Bot::GetDefaultSpellTypeMaxManaLimit` (bot.cpp:11192)
    pub fn max_mana_limit(&self, spell_type: u16, _stance: u8) -> u8 {
        if spell_type == t::IN_COMBAT_BUFF && self.class == SHAMAN {
            75
        } else {
            100
        }
    }

    /// `Bot::GetDefaultSpellTypeMinHPLimit` (bot.cpp:11205)
    pub fn min_hp_limit(&self, spell_type: u16, _stance: u8) -> u8 {
        if spell_type == t::IN_COMBAT_BUFF && self.class == SHAMAN {
            40
        } else {
            0
        }
    }

    /// `Bot::GetDefaultSpellTypeMaxHPLimit` (bot.cpp:11218)
    pub fn max_hp_limit(&self, _spell_type: u16, _stance: u8) -> u8 {
        100
    }

    /// `Bot::GetDefaultSpellTypeAEOrGroupTargetCount` (bot.cpp:11222)
    pub fn ae_or_group_target_count(&self, spell_type: u16, _stance: u8) -> u16 {
        if t::is_ae(spell_type) {
            return self.rules.i("Bots:MinTargetsForAESpell") as u16;
        }
        if t::is_group(spell_type) {
            return self.rules.i("Bots:MinTargetsForGroupSpell") as u16;
        }
        1
    }

    /// `Bot::GetDefaultSpellTypeAnnounceCast` (bot.cpp:11233)
    pub fn announce_cast(&self, spell_type: u16, _stance: u8) -> u16 {
        if self.class == BARD {
            u16::from(matches!(
                spell_type,
                t::MEZ | t::AE_MEZ | t::CURE | t::GROUP_CURES | t::PET_CURES | t::CHARM
            ))
        } else {
            1
        }
    }

    /// `Bot::GetDefaultSpellTypeIdlePriority` (bot.cpp:10931): only beneficial types have one
    pub fn idle_priority(&self, spell_type: u16, _stance: u8) -> u16 {
        if !t::is_beneficial(spell_type) {
            return 0;
        }
        match spell_type {
            t::VERY_FAST_HEALS => 1,
            t::FAST_HEALS => 2,
            t::GROUP_HEALS => 3,
            t::REGULAR_HEAL => 4,
            t::GROUP_COMPLETE_HEALS => 5,
            t::COMPLETE_HEAL => 6,
            t::GROUP_HOT_HEALS => 7,
            t::HOT_HEALS => 8,
            t::GROUP_CURES => 9,
            t::CURE => 10,
            t::PET_VERY_FAST_HEALS => 11,
            t::PET_FAST_HEALS => 12,
            t::PET_REGULAR_HEALS => 13,
            t::PET_COMPLETE_HEALS => 14,
            t::PET_HOT_HEALS => 15,
            t::PET_CURES => 16,
            t::PET => 17,
            t::BUFF => 18,
            t::OUT_OF_COMBAT_BUFF_SONG => 19,
            t::RESIST_BUFFS => 20,
            t::DAMAGE_SHIELDS => 21,
            t::PET_BUFFS => 22,
            t::PRE_COMBAT_BUFF => 23,
            t::PRE_COMBAT_BUFF_SONG => 24,
            t::PET_RESIST_BUFFS => 25,
            t::PET_DAMAGE_SHIELDS => 26,
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSpellTypeEngagedPriority` (bot.cpp:10996)
    pub fn engaged_priority(&self, spell_type: u16, _stance: u8) -> u16 {
        match spell_type {
            t::ESCAPE => 1,
            t::VERY_FAST_HEALS => 2,
            t::FAST_HEALS => 3,
            t::GROUP_HEALS => 4,
            t::REGULAR_HEAL => 5,
            t::GROUP_COMPLETE_HEALS => 6,
            t::COMPLETE_HEAL => 7,
            t::GROUP_HOT_HEALS => 8,
            t::HOT_HEALS => 9,
            t::GROUP_CURES => 10,
            t::CURE => 11,
            t::PET_VERY_FAST_HEALS => 12,
            t::PET_FAST_HEALS => 13,
            t::PET_REGULAR_HEALS => 14,
            t::PET_COMPLETE_HEALS => 15,
            t::PET_HOT_HEALS => 16,
            t::PET_CURES => 17,
            t::AE_LIFETAP => 18,
            t::LIFETAP => 19,
            t::HATE_REDUX => 20,
            t::AE_MEZ => 21,
            t::MEZ => 22,
            t::AE_HATE_LINE => 23,
            t::HATE_LINE => 24,
            t::AE_DISPEL => 25,
            t::DISPEL => 26,
            t::AE_DEBUFF => 27,
            t::DEBUFF => 28,
            t::AE_SNARE => 29,
            t::SNARE => 30,
            t::AE_SLOW => 31,
            t::SLOW => 32,
            t::AE_ROOT => 33,
            t::ROOT => 34,
            t::AE_DOT => 35,
            t::DOT => 36,
            t::AE_STUN => 37,
            t::PBAE_NUKE => 38,
            t::AE_NUKES => 39,
            t::AE_RAINS => 40,
            t::STUN => 41,
            t::NUKE => 42,
            t::IN_COMBAT_BUFF => 43,
            t::IN_COMBAT_BUFF_SONG => 44,
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSpellTypePursuePriority` (bot.cpp:11091)
    pub fn pursue_priority(&self, spell_type: u16, _stance: u8) -> u16 {
        match spell_type {
            t::ESCAPE => 1,
            t::VERY_FAST_HEALS => 2,
            t::FAST_HEALS => 3,
            t::GROUP_HEALS => 4,
            t::REGULAR_HEAL => 5,
            t::GROUP_COMPLETE_HEALS => 6,
            t::COMPLETE_HEAL => 7,
            t::GROUP_HOT_HEALS => 8,
            t::HOT_HEALS => 9,
            t::GROUP_CURES => 10,
            t::CURE => 11,
            t::SNARE => 12,
            t::LIFETAP => 13,
            t::DISPEL => 14,
            t::STUN => 15,
            t::NUKE => 16,
            t::DOT => 17,
            t::PET_VERY_FAST_HEALS => 18,
            t::PET_FAST_HEALS => 19,
            t::PET_REGULAR_HEALS => 20,
            t::PET_COMPLETE_HEALS => 21,
            t::PET_HOT_HEALS => 22,
            t::PET_CURES => 23,
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSpellTypePriority` (bot.cpp:10918)
    pub fn priority(&self, spell_type: u16, priority_type: u8, stance: u8) -> u16 {
        match priority_type {
            priority::IDLE => self.idle_priority(spell_type, stance),
            priority::ENGAGED => self.engaged_priority(spell_type, stance),
            priority::PURSUE => self.pursue_priority(spell_type, stance),
            _ => 0,
        }
    }

    /// `Bot::GetDefaultSetting` (bot.cpp:10711): the default of a category for a type (or base setting)
    pub fn setting(&self, category: u8, setting_type: u16, stance: u8) -> i32 {
        use crate::bot::spells::settings::category as c;
        match category {
            c::BASE_SETTING => self.base_setting(setting_type, stance),
            c::SPELL_HOLD => i32::from(self.hold(setting_type, stance)),
            c::SPELL_DELAY => i32::from(self.delay(setting_type, stance)),
            c::SPELL_MIN_THRESHOLD => i32::from(self.min_threshold(setting_type, stance)),
            c::SPELL_MAX_THRESHOLD => i32::from(self.max_threshold(setting_type, stance)),
            c::SPELL_TYPE_RESIST_LIMIT => i32::from(self.resist_limit(setting_type, stance)),
            c::SPELL_TYPE_AGGRO_CHECK => i32::from(self.aggro_check(setting_type, stance)),
            c::SPELL_TYPE_MIN_MANA_PCT => i32::from(self.min_mana_limit(setting_type, stance)),
            c::SPELL_TYPE_MAX_MANA_PCT => i32::from(self.max_mana_limit(setting_type, stance)),
            c::SPELL_TYPE_MIN_HP_PCT => i32::from(self.min_hp_limit(setting_type, stance)),
            c::SPELL_TYPE_MAX_HP_PCT => i32::from(self.max_hp_limit(setting_type, stance)),
            c::SPELL_TYPE_IDLE_PRIORITY => {
                i32::from(self.priority(setting_type, priority::IDLE, stance))
            }
            c::SPELL_TYPE_ENGAGED_PRIORITY => {
                i32::from(self.priority(setting_type, priority::ENGAGED, stance))
            }
            c::SPELL_TYPE_PURSUE_PRIORITY => {
                i32::from(self.priority(setting_type, priority::PURSUE, stance))
            }
            c::SPELL_TYPE_AE_OR_GROUP_TARGET_COUNT => {
                i32::from(self.ae_or_group_target_count(setting_type, stance))
            }
            c::SPELL_TYPE_ANNOUNCE_CAST => i32::from(self.announce_cast(setting_type, stance)),
            _ => 0,
        }
    }

    /// The spell type part of `Bot::LoadDefaultBotSettings` (bot.cpp:10568): one `SpellSettings` per type
    /// `Nuke` to `PetResistBuffs`.
    pub fn spell_settings(&self, stance: u8) -> Vec<SpellSettings> {
        (t::START..=t::END)
            .map(|i| SpellSettings {
                spell_type: i,
                hold: self.hold(i, stance),
                delay: self.delay(i, stance),
                min_threshold: self.min_threshold(i, stance),
                max_threshold: self.max_threshold(i, stance),
                resist_limit: self.resist_limit(i, stance),
                aggro_check: self.aggro_check(i, stance),
                min_mana_pct: self.min_mana_limit(i, stance),
                max_mana_pct: self.max_mana_limit(i, stance),
                min_hp_pct: self.min_hp_limit(i, stance),
                max_hp_pct: self.max_hp_limit(i, stance),
                idle_priority: self.priority(i, priority::IDLE, stance),
                engaged_priority: self.priority(i, priority::ENGAGED, stance),
                pursue_priority: self.priority(i, priority::PURSUE, stance),
                ae_or_group_target_count: self.ae_or_group_target_count(i, stance),
                announce_cast: self.announce_cast(i, stance),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(class: u8, rules: &Rules) -> Defaults<'_> {
        Defaults {
            class,
            rules,
            in_combat_buff_held: false,
        }
    }

    /// bot.cpp:10789-10916: heals are held in the aggressive and burn stances (and nothing else); buffs never; a
    /// bard does not hold songs; the area nukes are held unless AE burn; a paladin does not hold hate lines when
    /// aggressive.
    #[test]
    fn spell_type_holds_follow_the_stance() {
        let rules = Rules::default();
        let w = d(WARRIOR, &rules);
        assert!(w.hold(t::REGULAR_HEAL, st::AGGRESSIVE) && !w.hold(t::REGULAR_HEAL, st::BALANCED));
        assert!(!w.hold(t::BUFF, st::AGGRESSIVE));
        assert!(w.hold(t::AE_NUKES, st::BALANCED) && !w.hold(t::AE_NUKES, st::AE_BURN));
        assert!(w.hold(t::NUKE, st::ASSIST) && !w.hold(t::NUKE, st::BALANCED));
        assert!(w.hold(t::OUT_OF_COMBAT_BUFF_SONG, st::BALANCED));
        assert!(!d(BARD, &rules).hold(t::OUT_OF_COMBAT_BUFF_SONG, st::BALANCED));
        assert!(d(PALADIN, &rules).hold(t::HATE_LINE, st::BALANCED));
        assert!(!d(PALADIN, &rules).hold(t::HATE_LINE, st::AGGRESSIVE));
        assert!(
            w.hold(t::HATE_LINE, st::AGGRESSIVE),
            "other classes hold it"
        );
    }

    /// bot.cpp:12980-13260: delays and thresholds by stance; a necromancer's heals stop earlier; a shaman's depend on
    /// holding in-combat buffs.
    #[test]
    fn delays_and_thresholds() {
        let rules = Rules::default();
        let w = d(WARRIOR, &rules);
        assert_eq!(w.delay(t::VERY_FAST_HEALS, st::BALANCED), 1500);
        assert_eq!(w.delay(t::NUKE, st::BURN), 100);
        assert_eq!(w.delay(t::NUKE, st::EFFICIENT), 10000);
        assert_eq!(w.delay(t::NUKE, st::BALANCED), 6000);
        assert_eq!(w.delay(t::DOT, st::AGGRESSIVE), 2000);
        assert_eq!(w.min_threshold(t::DOT, st::EFFICIENT), 40);
        assert_eq!(w.min_threshold(t::MEZ, st::BALANCED), 85);
        assert_eq!(w.max_threshold(t::REGULAR_HEAL, st::AGGRESSIVE), 70);
        assert_eq!(
            d(NECROMANCER, &rules).max_threshold(t::REGULAR_HEAL, st::AGGRESSIVE),
            60
        );
        assert_eq!(
            d(NECROMANCER, &rules).max_threshold(t::COMPLETE_HEAL, st::BALANCED),
            55
        );
        let mut shaman = d(SHAMAN, &rules);
        assert_eq!(shaman.max_threshold(t::COMPLETE_HEAL, st::BALANCED), 55);
        shaman.in_combat_buff_held = true;
        assert_eq!(shaman.max_threshold(t::COMPLETE_HEAL, st::BALANCED), 80);
        assert_eq!(w.max_threshold(t::NUKE, st::BALANCED), 99);
    }

    /// bot.cpp:10931-11140: priorities by use; idle only for beneficial types.
    #[test]
    fn priorities() {
        let rules = Rules::default();
        let w = d(WARRIOR, &rules);
        assert_eq!(w.idle_priority(t::VERY_FAST_HEALS, st::BALANCED), 1);
        assert_eq!(w.idle_priority(t::PET_DAMAGE_SHIELDS, st::BALANCED), 26);
        assert_eq!(w.idle_priority(t::NUKE, st::BALANCED), 0, "not beneficial");
        assert_eq!(w.engaged_priority(t::NUKE, st::BALANCED), 42);
        assert_eq!(w.engaged_priority(t::IN_COMBAT_BUFF_SONG, st::BALANCED), 44);
        assert_eq!(w.pursue_priority(t::PET_CURES, st::BALANCED), 23);
        assert_eq!(w.pursue_priority(t::BUFF, st::BALANCED), 0);
        assert_eq!(w.priority(t::NUKE, 9, st::BALANCED), 0);
    }

    /// bot.cpp:11144-11260, 10503: limits and counts from the rules and class.
    #[test]
    fn limits_counts_and_base_settings() {
        let rules = Rules::default();
        let w = d(WARRIOR, &rules);
        assert_eq!(
            w.resist_limit(t::NUKE, st::BALANCED),
            rules.i("Bots:SpellResistLimit") as u16
        );
        assert_eq!(w.resist_limit(t::BUFF, st::BALANCED), 0);
        assert!(w.aggro_check(t::NUKE, st::BALANCED) && !w.aggro_check(t::NUKE, st::BURN));
        assert!(!w.aggro_check(t::REGULAR_HEAL, st::BALANCED));
        assert_eq!(
            d(SHAMAN, &rules).max_mana_limit(t::IN_COMBAT_BUFF, st::BALANCED),
            75
        );
        assert_eq!(
            d(SHAMAN, &rules).min_hp_limit(t::IN_COMBAT_BUFF, st::BALANCED),
            40
        );
        assert_eq!(w.max_mana_limit(t::IN_COMBAT_BUFF, st::BALANCED), 100);
        assert_eq!(
            w.ae_or_group_target_count(t::AE_NUKES, 0),
            rules.i("Bots:MinTargetsForAESpell") as u16
        );
        assert_eq!(
            w.ae_or_group_target_count(t::GROUP_HEALS, 0),
            rules.i("Bots:MinTargetsForGroupSpell") as u16
        );
        assert_eq!(w.ae_or_group_target_count(t::NUKE, 0), 1);
        assert_eq!(d(BARD, &rules).announce_cast(t::NUKE, 0), 0);
        assert_eq!(d(BARD, &rules).announce_cast(t::MEZ, 0), 1);
        assert_eq!(w.announce_cast(t::NUKE, 0), 1);
        assert_eq!(w.base_setting(base::STOP_MELEE_LEVEL, 0), 255);
        assert_eq!(
            d(SHAMAN, &rules).base_setting(base::STOP_MELEE_LEVEL, 0),
            rules.i("Bots:CasterStopMeleeLevel")
        );
        assert_eq!(d(ROGUE, &rules).base_setting(base::BEHIND_MOB, 0), 1);
        assert_eq!(
            w.base_setting(base::BEHIND_MOB, 0),
            0,
            "a warrior is not behind the mob"
        );
        assert_eq!(d(MONK, &rules).base_setting(base::BEHIND_MOB, 0), 1);
        assert_eq!(d(BARD, &rules).base_setting(base::DISTANCE_RANGED, 0), 30);
        assert_eq!(d(SHAMAN, &rules).base_setting(base::DISTANCE_RANGED, 0), 90);
        assert_eq!(w.base_setting(base::SIT_MANA_PCT, 0), 80);
        // the default of every category for every type is reachable through `setting`
        assert_eq!(w.setting(category::SPELL_DELAY, t::NUKE, st::BURN), 100);
        assert_eq!(w.setting(99, 0, 0), 0);
        let all = w.spell_settings(st::BALANCED);
        assert_eq!(all.len(), 58);
        assert_eq!(all[usize::from(t::NUKE)].max_threshold, 99);
    }

    /// bot.cpp:10369, 10741: a setting is set and read by category, narrowed to the C++ field types.
    #[test]
    fn a_setting_is_set_and_read_by_category() {
        let rules = Rules::default();
        let mut s = d(WARRIOR, &rules)
            .spell_settings(st::BALANCED)
            .remove(usize::from(t::NUKE));
        assert_eq!(s.get(category::SPELL_DELAY), Some(6000));
        assert!(s.set(category::SPELL_DELAY, 70_000));
        assert_eq!(
            s.get(category::SPELL_DELAY),
            Some(70_000 % 65_536),
            "a uint16"
        );
        assert!(s.set(category::SPELL_HOLD, 2) && s.hold);
        assert!(!s.set(category::BASE_SETTING, 1));
        assert_eq!(s.get(category::BASE_SETTING), None);
    }
}
