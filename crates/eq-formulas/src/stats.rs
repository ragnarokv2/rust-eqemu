//! Client stats: stat and resist caps, base and max HP / mana / endurance, and the seven stats
//! (zone/client_mods.cpp, zone/mob.cpp, zone/zone_base_data.cpp). NMS: with multiclassing, base
//! HP, mana and endurance are the best of the client's classes.

use crate::Rules;
use crate::mob::{Mob, class, has_class_in, player_class_bit};

/// `EQ::versions::ClientVersion::SoF`; `Mob::client_version` holds the enum value.
pub const CLIENT_VERSION_SOF: u32 = 3;

/// A `base_data` row (`BaseDataRepository::BaseData`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaseData {
    pub level: u8,
    pub class: u8,
    pub hp: f64,
    pub mana: f64,
    pub end: f64,
    pub hp_fac: f64,
    pub mana_fac: f64,
    pub end_fac: f64,
}

/// `Zone::GetBaseData`: the row for (level, class), or an empty one (level 0).
pub fn base_data_for(rows: &[BaseData], level: u8, class_id: u8) -> BaseData {
    rows.iter()
        .find(|e| e.level == level && e.class == class_id)
        .copied()
        .unwrap_or_default()
}

/// One pool's result: the new max and the (clamped) current value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pool {
    pub max: i64,
    pub current: i64,
}

/// the `*PercCap` spell limit; `int_cap`: the C++ holds the cap in an `int` (mana, endurance)
fn cap_current(current: i64, max: i64, perc_cap: i64, amount_cap: i64, int_cap: bool) -> i64 {
    if perc_cap != 0 {
        let mut cap = (max * perc_cap) / 100;
        if int_cap {
            cap = cap as i32 as i64;
        }
        if current > cap || (amount_cap != 0 && current > amount_cap) {
            return cap;
        }
    }
    current
}

impl Mob {
    fn sod(&self, r: &Rules) -> bool {
        self.client_version >= CLIENT_VERSION_SOF && r.character_so_d_client_use_so_dhp_mana_end
    }

    /// `Client::GetMaxStat`
    pub fn max_stat(&self, r: &Rules) -> i32 {
        if r.character_stat_cap > 0 {
            return r.character_stat_cap;
        }
        let level = self.level as i32;
        if level < 61 {
            255
        } else if self.client_version >= CLIENT_VERSION_SOF || level < 71 {
            255 + 5 * (level - 60)
        } else {
            330
        }
    }

    /// `Client::GetMaxResist`
    pub fn max_resist(&self) -> i32 {
        let level = self.level as i32;
        500 + if level > 65 { (level - 65) * 5 } else { 0 }
    }

    /// `Client::GetMaxSTR` ... `GetMaxCHA`: `stat` is 0..7 for STR, STA, DEX, AGI, INT, WIS, CHA.
    pub fn max_of_stat(&self, r: &Rules, stat: usize) -> i32 {
        let caps = |b: &crate::StatBonuses| {
            [
                b.str_cap_mod,
                b.sta_cap_mod,
                b.dex_cap_mod,
                b.agi_cap_mod,
                b.int_cap_mod,
                b.wis_cap_mod,
                b.cha_cap_mod,
            ][stat]
        };
        self.max_stat(r)
            + caps(&self.itembonuses)
            + caps(&self.spellbonuses)
            + caps(&self.aabonuses)
    }

    /// `Mob::GetClassLevelFactor` (by the primary class)
    pub fn class_level_factor(&self) -> u32 {
        let l = self.level;
        match self.class {
            class::WARRIOR => match l {
                0..20 => 220,
                20..30 => 230,
                30..40 => 250,
                40..53 => 270,
                53..57 => 280,
                57..60 => 290,
                60..70 => 300,
                _ => 311,
            },
            class::DRUID | class::CLERIC | class::SHAMAN => {
                if l < 70 {
                    150
                } else {
                    157
                }
            }
            class::BERSERKER | class::PALADIN | class::SHADOW_KNIGHT => match l {
                0..35 => 210,
                35..45 => 220,
                45..51 => 230,
                51..56 => 240,
                56..60 => 250,
                60..68 => 260,
                _ => 270,
            },
            class::MONK | class::BARD | class::ROGUE | class::BEASTLORD => match l {
                0..51 => 180,
                51..58 => 190,
                58..70 => 200,
                _ => 210,
            },
            class::RANGER => match l {
                0..58 => 200,
                58..70 => 210,
                _ => 220,
            },
            class::MAGICIAN | class::WIZARD | class::NECROMANCER | class::ENCHANTER => {
                if l < 70 {
                    120
                } else {
                    127
                }
            }
            _ => match l {
                0..35 => 210,
                35..45 => 220,
                45..51 => 230,
                51..56 => 240,
                56..60 => 250,
                _ => 260,
            },
        }
    }

    /// The best value of `f(class)` over the client's classes (NMS multiclass), at least 5;
    /// the primary class alone without multiclassing.
    fn best_class(&self, r: &Rules, f: impl Fn(u8) -> i64) -> i64 {
        if !r.custom_multiclassing_enabled {
            return f(self.class);
        }
        let bits = self.classes_bits(r);
        let best = (class::WARRIOR..=class::BERSERKER)
            .filter(|&c| bits & player_class_bit(c) != 0)
            .map(&f)
            .fold(0, i64::max);
        if best > 0 { best } else { 5 }
    }

    /// `Client::_CalcBaseHP`. Kept: the pre-SoD formula uses the primary class's level factor
    /// whatever `class_id` is.
    pub fn base_hp_for_class(&self, r: &Rules, class_id: u8, rows: &[BaseData]) -> i64 {
        if self.sod(r) {
            let mut stats = self.sta;
            if stats > 255 {
                stats = (stats - 255) / 2 + 255;
            }
            let mut base_hp: i64 = 5;
            let bd = base_data_for(rows, self.level, class_id);
            if bd.level == self.level {
                base_hp = (base_hp as f64 + (bd.hp + bd.hp_fac * stats as f64)) as i64;
                base_hp += self.itembonuses.heroic_max_hp;
            }
            return base_hp;
        }
        let lm = self.class_level_factor();
        let level = self.level as u32;
        let sta = self.sta as u32;
        let post255: u32 = if (self.sta - 255) / 2 > 0 {
            ((self.sta - 255) / 2) as u32
        } else {
            0
        };
        let v = 5u32
            .wrapping_add(level.wrapping_mul(lm) / 10)
            .wrapping_add(
                sta.wrapping_sub(post255)
                    .wrapping_mul(level)
                    .wrapping_mul(lm)
                    / 3000,
            )
            .wrapping_add(post255.wrapping_mul(level).wrapping_mul(lm) / 6000);
        v as i64
    }

    /// `Client::CalcBaseHP`
    pub fn base_hp(&self, r: &Rules, rows: &[BaseData]) -> i64 {
        self.best_class(r, |c| self.base_hp_for_class(r, c, rows))
    }

    /// `Client::CalcMaxHP`: the new max (at least 1) and current HP (kept at the old ratio when the
    /// max grows). `self.max_hp` / `self.current_hp` are the values before.
    pub fn calc_max_hp(&self, r: &Rules, rows: &[BaseData]) -> Pool {
        let old_max_hp = self.max_hp;
        let hp_ratio = if old_max_hp > 0 {
            self.current_hp as f64 / old_max_hp as f64
        } else {
            1.0
        };
        let mut nd = 10000.0f32;
        let mut max_hp = self.base_hp(r, rows) + self.itembonuses.hp;
        let pct = self.aabonuses.percent_max_hp_change
            + self.spellbonuses.percent_max_hp_change
            + self.itembonuses.percent_max_hp_change;
        nd += pct as f32;
        max_hp = (max_hp as f32 * nd / 10000.0) as i64;
        max_hp += self.spellbonuses.flat_max_hp_change
            + self.aabonuses.flat_max_hp_change
            + self.itembonuses.flat_max_hp_change;
        max_hp += self.group_lead_hp as i64;
        let mut current = self.current_hp;
        if old_max_hp > 0 && max_hp > old_max_hp {
            current = (max_hp as f64 * hp_ratio) as i64;
        }
        if current > max_hp {
            current = max_hp;
        }
        let caps = &self.spellbonuses.hp_perc_cap;
        current = cap_current(current, max_hp, caps[0] as i64, caps[1] as i64, false);
        Pool {
            max: max_hp.max(1),
            current,
        }
    }

    /// `Mob::IsIntelligenceCasterClass(class_id)` (0: any of the client's classes)
    pub fn is_intelligence_caster_class(&self, r: &Rules, class_id: u8) -> bool {
        let bits = if class_id == class::NONE {
            self.classes_bits(r)
        } else {
            player_class_bit(class_id)
        };
        [
            class::SHADOW_KNIGHT,
            class::BARD,
            class::NECROMANCER,
            class::WIZARD,
            class::MAGICIAN,
            class::ENCHANTER,
        ]
        .iter()
        .any(|&c| has_class_in(c, bits))
    }

    /// `Mob::IsWisdomCasterClass(class_id)` (0: any of the client's classes)
    pub fn is_wisdom_caster_class(&self, r: &Rules, class_id: u8) -> bool {
        let bits = if class_id == class::NONE {
            self.classes_bits(r)
        } else {
            player_class_bit(class_id)
        };
        [
            class::CLERIC,
            class::PALADIN,
            class::RANGER,
            class::DRUID,
            class::SHAMAN,
            class::BEASTLORD,
        ]
        .iter()
        .any(|&c| has_class_in(c, bits))
    }

    /// `Client::_CalcBaseMana`. Kept: the SoD formula reads the primary class's base_data row.
    pub fn base_mana_for_class(&self, r: &Rules, class_id: u8, rows: &[BaseData]) -> i64 {
        let wis_int = if self.is_intelligence_caster_class(r, class_id) {
            self.int
        } else if self.is_wisdom_caster_class(r, class_id) {
            self.wis
        } else {
            return 0;
        };
        if self.sod(r) {
            let mut converted = wis_int;
            let mut over200 = wis_int;
            if wis_int > 100 {
                if wis_int > 200 {
                    over200 = (wis_int - 200) / -2 + wis_int;
                }
                converted = (3 * over200 - 300) / 2 + over200;
            }
            let bd = base_data_for(rows, self.level, self.class);
            if bd.level == self.level {
                return (bd.mana
                    + (converted as f64 * bd.mana_fac)
                    + self.itembonuses.heroic_max_mana as f64) as i64;
            }
            return 0;
        }
        let mind_lesser = if (wis_int - 199) / 2 > 0 {
            (wis_int - 199) / 2
        } else {
            0
        };
        let mind = wis_int - mind_lesser;
        let level = self.level as i32;
        if wis_int > 100 {
            (((5 * (mind + 20)) / 2) * 3 * level / 40) as i64
        } else {
            (((5 * (mind + 200)) / 2) * 3 * level / 100) as i64
        }
    }

    /// `Client::CalcBaseMana`: the best of the client's classes.
    pub fn base_mana(&self, r: &Rules, rows: &[BaseData]) -> i64 {
        (class::WARRIOR..=class::BERSERKER)
            .filter(|&c| self.has_class(r, c))
            .map(|c| self.base_mana_for_class(r, c, rows))
            .fold(0, i64::max)
    }

    /// `Client::CalcMaxMana`
    pub fn calc_max_mana(&self, r: &Rules, rows: &[BaseData]) -> Pool {
        let mut max =
            if self.is_intelligence_caster_class(r, 0) || self.is_wisdom_caster_class(r, 0) {
                self.base_mana(r, rows)
                    + self.itembonuses.mana
                    + self.spellbonuses.mana
                    + self.aabonuses.mana
                    + self.group_lead_mana as i64
            } else {
                0
            };
        if max < 0 {
            max = 0;
        }
        let current = self.current_mana.min(max);
        let caps = &self.spellbonuses.mana_perc_cap;
        let current = cap_current(current, max, caps[0] as i64, caps[1] as i64, true);
        Pool { max, current }
    }

    /// `Client::_CalcBaseEndurance`
    pub fn base_endurance_for_class(&self, r: &Rules, class_id: u8, rows: &[BaseData]) -> i64 {
        if self.sod(r) {
            let mut stats = ((self.str + self.sta + self.dex + self.agi) as f32 / 4.0) as f64;
            if stats > 201.0 {
                stats = 1.25 * (stats - 201.0) + 352.5;
            } else if stats > 100.0 {
                stats = 2.5 * (stats - 100.0) + 100.0;
            }
            let bd = base_data_for(rows, self.level, class_id);
            if bd.level == self.level {
                return (bd.end
                    + self.itembonuses.heroic_max_end as f64
                    + (bd.end_fac * (stats as i32) as f64)) as i64;
            }
            return 0;
        }
        let stats = self.str + self.sta + self.dex + self.agi;
        let level = self.level as i32;
        let at_most_800 = stats.min(800);
        let bonus_upto_800 = at_most_800 / 4;
        let (mut b400, mut hb400, mut b800, mut hb800) = (0, 0, 0, 0);
        if stats > 400 {
            b400 = (at_most_800 - 400) / 4;
            hb400 = (at_most_800 - 400).max(0) / 8;
            if stats > 800 {
                b800 = ((stats - 800) / 8) * 2;
                hb800 = (stats - 800) / 16;
            }
        }
        let bonus_sum = (bonus_upto_800 + b400 + hb400 + b800 + hb800) as i64;
        (level * 15) as i64 + (bonus_sum * 3 * level as i64) / 40
    }

    /// `Client::CalcBaseEndurance`
    pub fn base_endurance(&self, r: &Rules, rows: &[BaseData]) -> i64 {
        self.best_class(r, |c| self.base_endurance_for_class(r, c, rows))
    }

    /// `Client::CalcMaxEndurance`
    pub fn calc_max_endurance(&self, r: &Rules, rows: &[BaseData]) -> Pool {
        let max = (self.base_endurance(r, rows) + sum3_64(self, |b| b.endurance)).max(0);
        let current = self.current_endurance.min(max);
        let caps = &self.spellbonuses.end_perc_cap;
        let current = cap_current(current, max, caps[0] as i64, caps[1] as i64, true);
        Pool { max, current }
    }

    /// `Client::CalcAlcoholPhysicalEffect`
    pub fn alcohol_physical_effect(&self) -> i32 {
        if self.intoxication <= 55 {
            0
        } else {
            (self.intoxication - 40) / 16
        }
    }

    fn stat_base(
        &self,
        pp: u32,
        f: impl Fn(&crate::StatBonuses) -> i32,
        alcohol: i32,
    ) -> (i32, i32) {
        let val = pp
            .wrapping_add(f(&self.itembonuses) as u32)
            .wrapping_add(f(&self.spellbonuses) as u32)
            .wrapping_add(alcohol as u32) as i32;
        (val, f(&self.aabonuses))
    }

    fn clamp_stat(&self, r: &Rules, v: i32, stat: usize) -> i32 {
        let v = if v < 1 { 1 } else { v };
        v.min(self.max_of_stat(r, stat))
    }

    /// `Client::CalcSTR`
    pub fn calc_str(&self, r: &Rules) -> i32 {
        let (val, m) = self.stat_base(self.pp.str, |b| b.str, self.alcohol_physical_effect());
        self.clamp_stat(r, val + m, 0)
    }
    /// `Client::CalcSTA`
    pub fn calc_sta(&self, r: &Rules) -> i32 {
        let (val, m) = self.stat_base(self.pp.sta, |b| b.sta, self.alcohol_physical_effect());
        self.clamp_stat(r, val + m, 1)
    }
    /// `Client::CalcDEX`
    pub fn calc_dex(&self, r: &Rules) -> i32 {
        let (val, m) = self.stat_base(self.pp.dex, |b| b.dex, -self.alcohol_physical_effect());
        self.clamp_stat(r, val + m, 2)
    }
    /// `Client::CalcAGI` (halved when carrying twice STR*10 weight, gone at three times). `self.str` is
    /// the current STR.
    pub fn calc_agi(&self, r: &Rules) -> i32 {
        let (val, m) = self.stat_base(self.pp.agi, |b| b.agi, -self.alcohol_physical_effect());
        let s = self.str;
        let agi = if self.weight > s * 10 {
            let total_agi = (val + m) as f32;
            let str_float = s as f32;
            (((-total_agi) / (str_float * 2.0)) * ((self.weight as f32 / 10.0) - str_float)
                + total_agi) as i32
        } else {
            val + m
        };
        self.clamp_stat(r, agi, 3)
    }
    fn calc_mind(
        &self,
        r: &Rules,
        pp: u32,
        f: impl Fn(&crate::StatBonuses) -> i32,
        stat: usize,
    ) -> i32 {
        let (val, m) = self.stat_base(pp, f, 0);
        let mut v = val + m;
        if self.intoxication != 0 {
            let alc = v - (self.intoxication as f32 / 200.0 * v as f32) as i32 - 1;
            v = if alc < (0.2 * v as f64) as i32 {
                (0.2f32 * v as f32) as i32
            } else {
                alc
            };
        }
        self.clamp_stat(r, v, stat)
    }
    /// `Client::CalcINT`
    pub fn calc_int(&self, r: &Rules) -> i32 {
        self.calc_mind(r, self.pp.int, |b| b.int, 4)
    }
    /// `Client::CalcWIS`
    pub fn calc_wis(&self, r: &Rules) -> i32 {
        self.calc_mind(r, self.pp.wis, |b| b.wis, 5)
    }
    /// `Client::CalcCHA`
    pub fn calc_cha(&self, r: &Rules) -> i32 {
        let (val, m) = self.stat_base(self.pp.cha, |b| b.cha, 0);
        self.clamp_stat(r, val + m, 6)
    }
}

fn sum3_64(m: &Mob, f: impl Fn(&crate::StatBonuses) -> i64) -> i64 {
    f(&m.spellbonuses) + f(&m.itembonuses) + f(&m.aabonuses)
}
