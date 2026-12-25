//! Client stats: stat and resist caps, base and max HP / mana / endurance, and the seven stats
//! (zone/client_mods.cpp, zone/mob.cpp, zone/zone_base_data.cpp).

use crate::Formulas;
use crate::Rules;
use crate::mob::{Mob, class};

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
    pub hp_regen: f64,
    pub end_regen: f64,
    pub hp_fac: f64,
    pub mana_fac: f64,
    pub end_fac: f64,
}

pub(crate) fn base_data_for(rows: &[BaseData], level: u8, class_id: u8) -> BaseData {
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

fn sod(m: &Mob, r: &Rules) -> bool {
    let rules = r;
    let mob = m;
    mob.client_version >= CLIENT_VERSION_SOF && rules.character_so_d_client_use_so_dhp_mana_end
}

pub(crate) fn max_stat<F: Formulas + ?Sized>(m: &F::M, r: &F::R) -> i32 {
    let rules = r.as_ref();
    let mob = m.as_ref();
    if rules.character_stat_cap > 0 {
        return rules.character_stat_cap;
    }
    let level = mob.level as i32;
    if level < 61 {
        255
    } else if mob.client_version >= CLIENT_VERSION_SOF || level < 71 {
        255 + 5 * (level - 60)
    } else {
        330
    }
}

pub(crate) fn max_resist<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    let level = mob.level as i32;
    500 + if level > 65 { (level - 65) * 5 } else { 0 }
}

/// The resist kinds `calc_resist` knows, in the order of the `Mob` fields.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResistKind {
    Magic,
    Fire,
    Cold,
    Disease,
    Poison,
    Corruption,
}

const WARRIOR: u8 = 1;
const PALADIN: u8 = 3;
const RANGER: u8 = 4;
const SHADOW_KNIGHT: u8 = 5;
const MONK: u8 = 7;
const ROGUE: u8 = 9;
const BEASTLORD: u8 = 15;
const BERSERKER: u8 = 16;
const BARBARIAN: u16 = 2;
const ERUDITE: u16 = 3;
const DWARF: u16 = 8;
const TROLL: u16 = 9;
const HALFLING: u16 = 11;
const IKSAR: u16 = 128;
const FROGLOK: u16 = 330;
const DRAKKIN: u16 = 522;

/// `Client::CalcMR`, `CalcFR`, `CalcCR`, `CalcDR`, `CalcPR` and `CalcCorrup`: the racial base, the class
/// and level additions, the item, spell and AA bonuses, at least 1 and at most the cap (`GetMaxMR` ...).
pub(crate) fn calc_resist<F: Formulas + ?Sized>(f: &F, m: &F::M, kind: ResistKind) -> i32 {
    let mob = m.as_ref();
    let (race, class, level) = (mob.base_race, mob.class, i32::from(mob.level));
    // a Drakkin heritage adds to one resist (and 2 to every one with heritage 5)
    let drakkin = |own: u32| match mob.drakkin_heritage {
        h if h == own => 10,
        5 => 2,
        _ => 0,
    };
    let over = |from: i32| (level - from).max(0);
    let (mut v, cap_mod, bonus): (i32, i32, i32) = match kind {
        ResistKind::Magic => {
            let mut v = match race {
                ERUDITE | DWARF | FROGLOK => 30,
                1 | BARBARIAN | 4..=7 | TROLL | 10 | HALFLING | 12 | IKSAR | 130 => 25,
                DRAKKIN => {
                    25 + if mob.drakkin_heritage == 2 {
                        10
                    } else {
                        drakkin(99)
                    }
                }
                _ => 20,
            };
            if class == WARRIOR || class == BERSERKER {
                v += level / 2;
            }
            (
                v,
                crate::mob::sum3(mob, |b| b.mr_cap_mod),
                crate::mob::sum3(mob, |b| b.mr),
            )
        }
        ResistKind::Fire => {
            let mut v = match race {
                TROLL => 5,
                IKSAR => 30,
                1..=12 | 130 | FROGLOK => 25,
                DRAKKIN => 25 + drakkin(0),
                _ => 20,
            };
            if class == RANGER {
                v += 4 + over(49);
            }
            if class == MONK {
                v += 8 + over(49);
            }
            (
                v,
                crate::mob::sum3(mob, |b| b.fr_cap_mod),
                crate::mob::sum3(mob, |b| b.fr),
            )
        }
        ResistKind::Disease => {
            let mut v = match race {
                ERUDITE => 10,
                HALFLING => 20,
                DRAKKIN => 15 + drakkin(1),
                _ => 15,
            };
            if class == MONK {
                v += over(50);
            }
            if class == PALADIN {
                v += 8 + over(49);
            } else if class == SHADOW_KNIGHT || class == BEASTLORD {
                v += 4 + over(49);
            }
            (
                v,
                crate::mob::sum3(mob, |b| b.dr_cap_mod),
                crate::mob::sum3(mob, |b| b.dr),
            )
        }
        ResistKind::Poison => {
            let mut v = match race {
                DWARF | HALFLING => 20,
                FROGLOK => 30,
                DRAKKIN => 15 + drakkin(3),
                _ => 15,
            };
            if class == MONK {
                v += over(50);
            }
            if class == ROGUE {
                v += 8 + over(49);
            } else if class == SHADOW_KNIGHT {
                v += 4 + over(49);
            }
            (
                v,
                crate::mob::sum3(mob, |b| b.pr_cap_mod),
                crate::mob::sum3(mob, |b| b.pr),
            )
        }
        ResistKind::Cold => {
            let mut v = match race {
                BARBARIAN => 35,
                IKSAR => 15,
                DRAKKIN => 25 + drakkin(4),
                _ => 25,
            };
            if class == RANGER || class == BEASTLORD {
                v += 4 + over(49);
            }
            (
                v,
                crate::mob::sum3(mob, |b| b.cr_cap_mod),
                crate::mob::sum3(mob, |b| b.cr),
            )
        }
        ResistKind::Corruption => {
            // `GetBaseCorrup()` is 15 for everybody and there is no floor of 1
            let v = 15 + crate::mob::sum3(mob, |b| b.corrup);
            let max = f.max_resist(m) + crate::mob::sum3(mob, |b| b.corrup_cap_mod);
            return v.min(max);
        }
    };
    v += bonus;
    v = v.max(1);
    v.min(f.max_resist(m) + cap_mod)
}

pub(crate) fn max_str<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.str_cap_mod)
}

pub(crate) fn max_sta<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.sta_cap_mod)
}

pub(crate) fn max_dex<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.dex_cap_mod)
}

pub(crate) fn max_agi<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.agi_cap_mod)
}

pub(crate) fn max_int<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.int_cap_mod)
}

pub(crate) fn max_wis<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.wis_cap_mod)
}

pub(crate) fn max_cha<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    f.max_stat(m, r) + crate::mob::sum3(mob, |b| b.cha_cap_mod)
}

pub(crate) fn class_level_factor<F: Formulas + ?Sized>(m: &F::M) -> u32 {
    let mob = m.as_ref();
    let l = mob.level;
    match mob.class {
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

pub(crate) fn base_hp<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R, rows: &[BaseData]) -> i64 {
    let mob = m.as_ref();
    if sod(mob, r.as_ref()) {
        let mut stats = mob.sta;
        if stats > 255 {
            stats = (stats - 255) / 2 + 255;
        }
        let mut base_hp: i64 = 5;
        let bd = f.base_data_for(rows, mob.level, mob.class);
        if bd.level == mob.level {
            base_hp = (base_hp as f64 + (bd.hp + bd.hp_fac * stats as f64)) as i64;
            base_hp += mob.itembonuses.heroic_max_hp;
        }
        return base_hp;
    }
    let lm = f.class_level_factor(m);
    let level = mob.level as u32;
    let sta = mob.sta as u32;
    let post255: u32 = if (mob.sta - 255) / 2 > 0 {
        ((mob.sta - 255) / 2) as u32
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

pub(crate) fn calc_max_hp<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    rows: &[BaseData],
) -> Pool {
    let mob = m.as_ref();
    let mut nd = 10000.0f32;
    let mut max_hp = f.base_hp(m, r, rows) + mob.itembonuses.hp;
    let pct = mob.aabonuses.percent_max_hp_change
        + mob.spellbonuses.percent_max_hp_change
        + mob.itembonuses.percent_max_hp_change;
    nd += pct as f32;
    max_hp = (max_hp as f32 * nd / 10000.0) as i64;
    max_hp += mob.spellbonuses.flat_max_hp_change
        + mob.aabonuses.flat_max_hp_change
        + mob.itembonuses.flat_max_hp_change;
    max_hp += mob.group_lead_hp as i64;
    max_hp = r.as_ref().mods.number("GetMaxHP", mob, "max_hp", max_hp);
    let mut current = mob.current_hp;
    if current > max_hp {
        current = max_hp;
    }
    let caps = &mob.spellbonuses.hp_perc_cap;
    current = cap_current(current, max_hp, caps[0] as i64, caps[1] as i64, false);
    Pool {
        max: max_hp,
        current,
    }
}

pub(crate) fn is_intelligence_caster_class<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    matches!(mob.class, 5 | 8 | 11..=14 | 24 | 27 | 30..=33)
}

pub(crate) fn is_wisdom_caster_class<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    matches!(mob.class, 2..=4 | 6 | 10 | 15 | 21..=23 | 25 | 29 | 34)
}

pub(crate) fn base_mana<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R, rows: &[BaseData]) -> i64 {
    let mob = m.as_ref();
    let wis_int = if f.is_intelligence_caster_class(m, r) {
        mob.int
    } else if f.is_wisdom_caster_class(m, r) {
        mob.wis
    } else {
        return 0;
    };
    if sod(mob, r.as_ref()) {
        let mut converted = wis_int;
        let mut over200 = wis_int;
        if wis_int > 100 {
            if wis_int > 200 {
                over200 = (wis_int - 200) / -2 + wis_int;
            }
            converted = (3 * over200 - 300) / 2 + over200;
        }
        let bd = f.base_data_for(rows, mob.level, mob.class);
        if bd.level == mob.level {
            return (bd.mana
                + (converted as f64 * bd.mana_fac)
                + mob.itembonuses.heroic_max_mana as f64) as i64;
        }
        return 0;
    }
    let mind_lesser = if (wis_int - 199) / 2 > 0 {
        (wis_int - 199) / 2
    } else {
        0
    };
    let mind = wis_int - mind_lesser;
    let level = mob.level as i32;
    if wis_int > 100 {
        (((5 * (mind + 20)) / 2) * 3 * level / 40) as i64
    } else {
        (((5 * (mind + 200)) / 2) * 3 * level / 100) as i64
    }
}

pub(crate) fn calc_max_mana<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    rows: &[BaseData],
) -> Pool {
    let mob = m.as_ref();
    let mut max = if f.is_intelligence_caster_class(m, r) || f.is_wisdom_caster_class(m, r) {
        f.base_mana(m, r, rows)
            + mob.itembonuses.mana
            + mob.spellbonuses.mana
            + mob.aabonuses.mana
            + mob.group_lead_mana as i64
    } else {
        0
    };
    if max < 0 {
        max = 0;
    }
    max = r.as_ref().mods.number("GetMaxMana", mob, "max_mana", max);
    let current = mob.current_mana.min(max);
    let caps = &mob.spellbonuses.mana_perc_cap;
    let current = cap_current(current, max, caps[0] as i64, caps[1] as i64, true);
    Pool { max, current }
}

pub(crate) fn base_endurance<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    rows: &[BaseData],
) -> i64 {
    let mob = m.as_ref();
    if sod(mob, r.as_ref()) {
        let mut stats = ((mob.str + mob.sta + mob.dex + mob.agi) as f32 / 4.0) as f64;
        if stats > 201.0 {
            stats = 1.25 * (stats - 201.0) + 352.5;
        } else if stats > 100.0 {
            stats = 2.5 * (stats - 100.0) + 100.0;
        }
        let bd = f.base_data_for(rows, mob.level, mob.class);
        if bd.level == mob.level {
            return (bd.end
                + mob.itembonuses.heroic_max_end as f64
                + (bd.end_fac * (stats as i32) as f64)) as i64;
        }
        return 0;
    }
    let stats = mob.str + mob.sta + mob.dex + mob.agi;
    let level = mob.level as i32;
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

pub(crate) fn calc_max_endurance<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    rows: &[BaseData],
) -> Pool {
    let mob = m.as_ref();
    let max = (f.base_endurance(m, r, rows) + sum3_64(mob, |b| b.endurance)).max(0);
    let current = mob.current_endurance.min(max);
    let caps = &mob.spellbonuses.end_perc_cap;
    let current = cap_current(current, max, caps[0] as i64, caps[1] as i64, true);
    Pool { max, current }
}

pub(crate) fn alcohol_physical_effect<F: Formulas + ?Sized>(m: &F::M) -> i32 {
    let mob = m.as_ref();
    if mob.intoxication <= 55 {
        0
    } else {
        (mob.intoxication - 40) / 16
    }
}

fn stat_base(
    m: &Mob,
    pp: u32,
    bonus: impl Fn(&crate::StatBonuses) -> i32,
    alcohol: i32,
) -> (i32, i32) {
    let mob = m;
    let val = pp
        .wrapping_add(bonus(&mob.itembonuses) as u32)
        .wrapping_add(bonus(&mob.spellbonuses) as u32)
        .wrapping_add(alcohol as u32) as i32;
    (val, bonus(&mob.aabonuses))
}

fn clamp_stat<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R, v: i32, stat: usize) -> i32 {
    let v = if v < 1 { 1 } else { v };
    v.min(match stat {
        0 => f.max_str(m, r),
        1 => f.max_sta(m, r),
        2 => f.max_dex(m, r),
        3 => f.max_agi(m, r),
        4 => f.max_int(m, r),
        5 => f.max_wis(m, r),
        6 => f.max_cha(m, r),
        _ => unreachable!(),
    })
}

pub(crate) fn calc_str<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, mob.pp.str, |b| b.str, f.alcohol_physical_effect(m));
    clamp_stat(f, m, r, val + modifier, 0)
}
pub(crate) fn calc_sta<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, mob.pp.sta, |b| b.sta, f.alcohol_physical_effect(m));
    clamp_stat(f, m, r, val + modifier, 1)
}
pub(crate) fn calc_dex<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, mob.pp.dex, |b| b.dex, -f.alcohol_physical_effect(m));
    clamp_stat(f, m, r, val + modifier, 2)
}
pub(crate) fn calc_agi<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, mob.pp.agi, |b| b.agi, -f.alcohol_physical_effect(m));
    let s = mob.str;
    let agi = if mob.weight > s * 10 {
        let total_agi = (val + modifier) as f32;
        let str_float = s as f32;
        (((-total_agi) / (str_float * 2.0)) * ((mob.weight as f32 / 10.0) - str_float) + total_agi)
            as i32
    } else {
        val + modifier
    };
    clamp_stat(f, m, r, agi, 3)
}
fn calc_mind<F: Formulas + ?Sized>(
    f: &F,
    m: &F::M,
    r: &F::R,
    pp: u32,
    bonus: impl Fn(&crate::StatBonuses) -> i32,
    stat: usize,
) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, pp, bonus, 0);
    let mut v = val + modifier;
    if mob.intoxication != 0 {
        let alc = v - (mob.intoxication as f32 / 200.0 * v as f32) as i32 - 1;
        v = if alc < (0.2 * v as f64) as i32 {
            (0.2f32 * v as f32) as i32
        } else {
            alc
        };
    }
    clamp_stat(f, m, r, v, stat)
}
pub(crate) fn calc_int<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    calc_mind(f, m, r, mob.pp.int, |b| b.int, 4)
}
pub(crate) fn calc_wis<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    calc_mind(f, m, r, mob.pp.wis, |b| b.wis, 5)
}
pub(crate) fn calc_cha<F: Formulas + ?Sized>(f: &F, m: &F::M, r: &F::R) -> i32 {
    let mob = m.as_ref();
    let (val, modifier) = stat_base(mob, mob.pp.cha, |b| b.cha, 0);
    clamp_stat(f, m, r, val + modifier, 6)
}

fn sum3_64(m: &Mob, f: impl Fn(&crate::StatBonuses) -> i64) -> i64 {
    f(&m.spellbonuses) + f(&m.itembonuses) + f(&m.aabonuses)
}
