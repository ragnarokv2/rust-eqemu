//! The stat calculations of a bot (zone/bot.cpp:1207-1270, 6322-6700, 6752-6960, 7741-7860, 8686-8725):
//! `CalcBonuses` and the `Calc*` / `GetMax*` of the stats and resists, `GetTotalATK`, `GetATKRating`,
//! `GetPrimarySkillValue`, `MaxSkill`, the regeneration caps, `CalcItemATKCap`, `CalcCurrentWeight`,
//! `GetRawItemAC`, `GetRawACNoShield` and the group leadership AAs. The formulas are pure functions of the three
//! bonus sets (`itembonuses`, `spellbonuses`, `aabonuses`); `Server::bot_calc_bonuses` reads the sets of a bot and
//! keeps the result in `BotState::calc`.
//!
//! Not modelled: `CalcHeroicBonuses` beyond the heroic regen the regeneration reads (the item set is what the
//! NPC item bonuses give).

use eq_formulas::StatBonuses;

use super::WornItem;
use crate::Server;

/// `EQ::invslot::slotPrimary`, `slotSecondary`, `BONUS_BEGIN`, `BONUS_STAT_END`
const SLOT_PRIMARY: i16 = 13;
const SLOT_SECONDARY: i16 = 14;
const BONUS_BEGIN: i16 = 0;
const BONUS_STAT_END: i16 = 21;
/// `EQ::item::ItemTypeShield`, `ItemClassCommon`
const ITEM_TYPE_SHIELD: u8 = 8;
const ITEM_CLASS_COMMON: u8 = 0;

/// `itembonuses`, `spellbonuses`, `aabonuses`
#[derive(Clone, Copy)]
pub struct Bonuses<'a> {
    pub item: &'a StatBonuses,
    pub spell: &'a StatBonuses,
    pub aa: &'a StatBonuses,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    Str,
    Sta,
    Agi,
    Dex,
    Int,
    Wis,
    Cha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resist {
    Mr,
    Fr,
    Dr,
    Pr,
    Cr,
    Corrup,
}

fn stat_of(b: &StatBonuses, s: Stat) -> i32 {
    match s {
        Stat::Str => b.str,
        Stat::Sta => b.sta,
        Stat::Agi => b.agi,
        Stat::Dex => b.dex,
        Stat::Int => b.int,
        Stat::Wis => b.wis,
        Stat::Cha => b.cha,
    }
}

fn stat_cap_mod(b: &StatBonuses, s: Stat) -> i32 {
    match s {
        Stat::Str => b.str_cap_mod,
        Stat::Sta => b.sta_cap_mod,
        Stat::Agi => b.agi_cap_mod,
        Stat::Dex => b.dex_cap_mod,
        Stat::Int => b.int_cap_mod,
        Stat::Wis => b.wis_cap_mod,
        Stat::Cha => b.cha_cap_mod,
    }
}

fn resist_of(b: &StatBonuses, r: Resist) -> i32 {
    match r {
        Resist::Mr => b.mr,
        Resist::Fr => b.fr,
        Resist::Dr => b.dr,
        Resist::Pr => b.pr,
        Resist::Cr => b.cr,
        Resist::Corrup => b.corrup,
    }
}

fn resist_cap_mod(b: &StatBonuses, r: Resist) -> i32 {
    match r {
        Resist::Mr => b.mr_cap_mod,
        Resist::Fr => b.fr_cap_mod,
        Resist::Dr => b.dr_cap_mod,
        Resist::Pr => b.pr_cap_mod,
        Resist::Cr => b.cr_cap_mod,
        Resist::Corrup => b.corrup_cap_mod,
    }
}

/// `Bot::GetMaxStat`: 255 to level 60; after that `255 + 5 * (level - 60)` for an owner on SoF or later (and up to
/// level 70 for any other), then 330.
pub fn max_stat(level: i32, owner_sof_or_later: bool) -> i32 {
    if level < 61 {
        255
    } else if owner_sof_or_later || level < 71 {
        255 + 5 * (level - 60)
    } else {
        330
    }
}

/// `Bot::GetMaxResist`
pub fn max_resist(level: i32) -> i32 {
    let mut base = 500;
    if level > 65 {
        base += (level - 65) * 5;
    }
    base
}

/// `Bot::GetMaxSTR` ... `GetMaxCHA`
pub fn get_max_stat(s: Stat, level: i32, sof: bool, b: Bonuses) -> i32 {
    max_stat(level, sof)
        + stat_cap_mod(b.item, s)
        + stat_cap_mod(b.spell, s)
        + stat_cap_mod(b.aa, s)
}

/// `Bot::GetMaxMR` ... `GetMaxCorrup`
pub fn get_max_resist(r: Resist, level: i32, b: Bonuses) -> i32 {
    max_resist(level)
        + resist_cap_mod(b.item, r)
        + resist_cap_mod(b.spell, r)
        + resist_cap_mod(b.aa, r)
}

/// `Bot::CalcSTR` ... `CalcCHA`: the base stat and the item and spell bonuses (held to 255 up to level 60), the AA
/// bonus, at least 1 and at most `GetMax*`.
pub fn calc_stat(s: Stat, base: i32, level: i32, sof: bool, b: Bonuses) -> i32 {
    let mut val = base + stat_of(b.item, s) + stat_of(b.spell, s);
    if val > 255 && level <= 60 {
        val = 255;
    }
    let v = (val + stat_of(b.aa, s)).max(1);
    v.min(get_max_stat(s, level, sof, b))
}

/// `Bot::CalcMR` ... `CalcCorrup`: the base resist, the class bonuses (a warrior's magic, a ranger's fire and cold,
/// a paladin's and shadow knight's disease, a rogue's and shadow knight's poison), the three bonus sets, at least 1
/// (not for corruption) and at most `GetMax*`.
pub fn calc_resist(r: Resist, base: i32, class: u8, level: i32, b: Bonuses) -> i32 {
    const WARRIOR: u8 = 1;
    const PALADIN: u8 = 3;
    const RANGER: u8 = 4;
    const SHADOWKNIGHT: u8 = 5;
    const ROGUE: u8 = 9;
    let above_49 = if level > 49 { level - 49 } else { 0 };
    let mut v = base;
    match (r, class) {
        (Resist::Mr, WARRIOR) => v += level / 2,
        (Resist::Fr | Resist::Cr, RANGER) => v += 4 + above_49,
        (Resist::Dr, PALADIN) => v += 8 + above_49,
        (Resist::Dr | Resist::Pr, SHADOWKNIGHT) => v += 4 + above_49,
        (Resist::Pr, ROGUE) => v += 8 + above_49,
        _ => {}
    }
    v += resist_of(b.item, r) + resist_of(b.spell, r) + resist_of(b.aa, r);
    if r != Resist::Corrup {
        v = v.max(1);
    }
    v.min(get_max_resist(r, level, b))
}

/// `Bot::CalcATK`
pub fn calc_atk(b: Bonuses, group_offense: i32) -> i32 {
    b.item.atk + b.spell.atk + b.aa.atk + group_offense
}

/// `Bot::GetATKRating`
pub fn atk_rating(offense: i32, str_: i32, primary_skill: i32) -> u32 {
    let r = (f64::from(offense) * 1.345
        + f64::from(str_ - 66) * 0.9
        + f64::from(primary_skill) * 2.69) as u32;
    r.max(10)
}

/// `Bot::GetTotalATK`
pub fn total_atk(
    b: Bonuses,
    offense: i32,
    str_: i32,
    primary_skill: i32,
    group_offense: i32,
) -> u32 {
    let worn_cap = b.item.atk as u32;
    let mut a = (f64::from(worn_cap) * 1.342
        + f64::from(offense) * 1.345
        + f64::from(str_ - 66) * 0.9
        + f64::from(primary_skill) * 2.69) as u32;
    a = a.wrapping_add((b.aa.atk + group_offense) as u32);
    if a < 10 {
        a = 10;
    }
    a.wrapping_add(b.spell.atk as u32)
}

/// `Bot::GetPrimarySkillValue`: the skill (`EQ::skills`) of the primary weapon; hand to hand with none or a
/// martial or unknown type.
pub fn primary_skill(primary: Option<u8>) -> usize {
    use eq_formulas::mob::skill;
    match primary {
        None => skill::HAND_TO_HAND,
        Some(0) => skill::ONE_HAND_SLASHING,
        Some(1) => skill::TWO_HAND_SLASHING,
        Some(2) => skill::ONE_HAND_PIERCING,
        Some(3) => skill::ONE_HAND_BLUNT,
        Some(4) => skill::TWO_HAND_BLUNT,
        Some(35) => skill::TWO_HAND_PIERCING,
        Some(_) => skill::HAND_TO_HAND,
    }
}

/// `Bot::GroupLeadershipAAHealthEnhancement` / `ManaEnhancement`: nothing in a group of under 3
pub fn group_aa_enhancement(group_count: usize, rank: u32) -> i32 {
    if group_count < 3 {
        return 0;
    }
    match rank {
        1 => 30,
        2 => 60,
        3 => 100,
        _ => 0,
    }
}

/// `Bot::GroupLeadershipAAHealthRegeneration`
pub fn group_aa_health_regeneration(group_count: usize, rank: u32) -> i32 {
    if group_count < 3 {
        return 0;
    }
    match rank {
        1 => 4,
        2 => 6,
        3 => 8,
        _ => 0,
    }
}

/// `Bot::GroupLeadershipAAOffenseEnhancement`
pub fn group_aa_offense_enhancement(group_count: usize, rank: u32) -> i32 {
    if group_count < 3 {
        return 0;
    }
    match rank {
        1 => 10,
        2 => 19,
        3 => 28,
        4 => 34,
        5 => 40,
        _ => 0,
    }
}

/// The group leadership AA indexes (zone/aa.h)
pub mod group_aa {
    pub const OFFENSE_ENHANCEMENT: usize = 9;
    pub const MANA_ENHANCEMENT: usize = 10;
    pub const HEALTH_ENHANCEMENT: usize = 11;
    pub const HEALTH_REGENERATION: usize = 12;
}

/// `Bot::CalcHPRegenCap`: `ItemHealthRegenCap` and the heroic STA / 25, the three caps of the bonus sets, times the
/// HP regen multiplier.
pub fn hp_regen_cap(rule_cap: i32, hp_mult: i32, b: Bonuses) -> i64 {
    let mut cap = i64::from(rule_cap + b.item.more.heroic_sta / 25);
    cap += i64::from(
        b.aa.more.item_hp_regen_cap
            + b.spell.more.item_hp_regen_cap
            + b.item.more.item_hp_regen_cap,
    );
    cap * i64::from(hp_mult) / 100
}

/// `Bot::CalcManaRegenCap`: `heroic_mana_regen` is the item set's (`Mob::SetHeroicIntBonuses`, `SetHeroicWisBonuses`).
pub fn mana_regen_cap(rule_cap: i32, mana_mult: i32, heroic_mana_regen: i64, b: Bonuses) -> i64 {
    let cap = i64::from(rule_cap) + i64::from(b.aa.more.item_mana_regen_cap) + heroic_mana_regen;
    cap * i64::from(mana_mult) / 100
}

/// `Bot::CalcEnduranceRegenCap`
pub fn endurance_regen_cap(rule_cap: i32, end_mult: i32, b: Bonuses) -> i64 {
    let cap = rule_cap
        + b.item.more.heroic_str / 25
        + b.item.heroic_dex / 25
        + b.item.heroic_agi / 25
        + b.item.more.heroic_sta / 25;
    i64::from(cap) * i64::from(end_mult) / 100
}

/// `Bot::CalcItemATKCap`
pub fn item_atk_cap(rule_cap: i32, b: Bonuses) -> i32 {
    rule_cap + b.item.more.item_atk_cap + b.spell.more.item_atk_cap + b.aa.more.item_atk_cap
}

/// `Bot::CalcCurrentWeight`: the weight of the worn items, less the Packrat of the spells and AAs
pub fn current_weight(worn: &[WornItem], b: Bonuses) -> u32 {
    let mut total: u32 = worn.iter().map(|w| w.item.Weight as u32).sum();
    let packrat = f32::from(b.spell.more.packrat) + f32::from(b.aa.more.packrat);
    if packrat > 0.0 {
        total = (total as f32 * (1.0 - packrat / 100.0)) as u32;
    }
    total
}

/// `Bot::GetRawItemAC`: the AC of the common items worn in the bonus slots (the ammo slot is skipped)
pub fn raw_item_ac(worn: &[WornItem]) -> i32 {
    worn.iter()
        .filter(|w| {
            (BONUS_BEGIN..=BONUS_STAT_END).contains(&w.slot)
                && w.item.ItemClass == ITEM_CLASS_COMMON
        })
        .map(|w| w.item.AC)
        .sum()
}

/// `Bot::GetRawACNoShield(shield_ac)`: the item and spell AC without the shield's (and its augments'), and the
/// shield's. (The augments of a worn item are not kept here: the shield alone.)
pub fn raw_ac_no_shield(worn: &[WornItem], b: Bonuses) -> (i32, i32) {
    let mut ac = b.item.ac + b.spell.ac;
    let mut shield_ac = 0;
    if let Some(w) = worn.iter().find(|w| w.slot == SLOT_SECONDARY)
        && w.item.ItemType == ITEM_TYPE_SHIELD
    {
        ac -= w.item.AC;
        shield_ac = w.item.AC;
    }
    (ac, shield_ac)
}

/// The `ItemType` of the primary weapon
pub fn primary_item_type(worn: &[WornItem]) -> Option<u8> {
    worn.iter()
        .find(|w| w.slot == SLOT_PRIMARY)
        .map(|w| w.item.ItemType)
}

/// What `Bot::CalcBonuses` leaves in the bot: `STR` ... `Corrup`, `ATK`, the regeneration caps, the item ATK cap and the
/// weight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotCalc {
    pub stats: [i32; 7],
    pub resists: [i32; 6],
    pub atk: i32,
    pub hp_regen_cap: i64,
    pub mana_regen_cap: i64,
    pub endurance_regen_cap: i64,
    pub item_atk_cap: i32,
    pub weight: u32,
    /// `GetTotalATK()`, `GetATKRating()`
    pub total_atk: u32,
    pub atk_rating: u32,
    /// `GetRawItemAC()`, `GetRawACNoShield(shield_ac)`
    pub raw_item_ac: i32,
    pub raw_ac_no_shield: i32,
    pub shield_ac: i32,
}

const STATS: [Stat; 7] = [
    Stat::Str,
    Stat::Sta,
    Stat::Agi,
    Stat::Dex,
    Stat::Int,
    Stat::Wis,
    Stat::Cha,
];
const RESISTS: [Resist; 6] = [
    Resist::Mr,
    Resist::Fr,
    Resist::Dr,
    Resist::Pr,
    Resist::Cr,
    Resist::Corrup,
];

impl Server {
    fn bot_group_rank(&self, bot: u16, idx: usize) -> (usize, u32) {
        let Some(name) = self.mob_latin1_name(bot) else {
            return (0, 0);
        };
        self.groups
            .get_group_by_client_name(&name)
            .map_or((0, 0), |g| (g.count(), g.leader_aas[idx]))
    }

    /// `Bot::GroupLeadershipAAHealthEnhancement()`
    pub(crate) fn bot_group_aa_health_enhancement(&self, bot: u16) -> i32 {
        let (n, r) = self.bot_group_rank(bot, group_aa::HEALTH_ENHANCEMENT);
        group_aa_enhancement(n, r)
    }

    /// `Bot::GroupLeadershipAAManaEnhancement()`
    pub(crate) fn bot_group_aa_mana_enhancement(&self, bot: u16) -> i32 {
        let (n, r) = self.bot_group_rank(bot, group_aa::MANA_ENHANCEMENT);
        group_aa_enhancement(n, r)
    }

    /// `Bot::GroupLeadershipAAHealthRegeneration()`
    pub(crate) fn bot_group_aa_health_regeneration(&self, bot: u16) -> i32 {
        let (n, r) = self.bot_group_rank(bot, group_aa::HEALTH_REGENERATION);
        group_aa_health_regeneration(n, r)
    }

    /// `Bot::GroupLeadershipAAOffenseEnhancement()`
    pub(crate) fn bot_group_aa_offense_enhancement(&self, bot: u16) -> i32 {
        let (n, r) = self.bot_group_rank(bot, group_aa::OFFENSE_ENHANCEMENT);
        group_aa_offense_enhancement(n, r)
    }

    /// `Bot::MaxSkill(skill, class, level)`: the skill cap of the class at the level.
    pub(crate) fn bot_max_skill(&self, skill: usize, class: u8, level: u8) -> u16 {
        self.combat_data.cap(class, level, skill)
    }

    /// `Bot::GetPrimarySkillValue()`: the bot's skill with its primary weapon. (A bot's skills are its caps.)
    pub(crate) fn bot_primary_skill_value(&self, bot: u16) -> i32 {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return 0;
        };
        let Some(b) = n.bot.as_deref() else {
            return 0;
        };
        let skill = primary_skill(primary_item_type(&b.worn));
        i32::from(self.bot_max_skill(skill, n.class_, n.level))
    }

    /// `Bot::CalcBonuses()` for the stats it keeps: reads the item, spell and (empty) AA bonuses of the bot and
    /// stores the stats, resists, ATK, caps and weight in `BotState::calc`. The base stats are those of
    /// `GenerateBaseStats` (`BotState::base`).
    pub(crate) fn bot_calc_bonuses(&mut self, bot: u16) {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return;
        };
        let Some(b) = n.bot.as_deref() else {
            return;
        };
        let (level, class) = (i32::from(n.level), n.class_);
        let zero = StatBonuses::default();
        let item = n.item_bonuses.as_deref().unwrap_or(&zero);
        // `aabonuses` (`Bot::LoadAAs` keeps them with the ranks)
        let bon = Bonuses {
            item,
            spell: &n.mob.buffs.stats,
            aa: n.aa.as_ref().map_or(&zero, |a| &a.bonuses),
        };
        // an owner on SoF or later: the clients of this server are RoF2
        let sof = true;
        let base = &b.base;
        let base_stats = [
            base.str_, base.sta, base.agi, base.dex, base.int_, base.wis, base.cha,
        ];
        let base_resists = [base.mr, base.fr, base.dr, base.pr, base.cr, base.corrup];
        let mut calc = BotCalc::default();
        for (i, s) in STATS.iter().enumerate() {
            calc.stats[i] = calc_stat(*s, base_stats[i], level, sof, bon);
        }
        for (i, r) in RESISTS.iter().enumerate() {
            calc.resists[i] = calc_resist(*r, base_resists[i], class, level, bon);
        }
        let group_offense = self.bot_group_aa_offense_enhancement(bot);
        calc.atk = calc_atk(bon, group_offense);
        calc.hp_regen_cap = hp_regen_cap(
            self.rules.i("Character:ItemHealthRegenCap"),
            self.rules.i("Character:HPRegenMultiplier"),
            bon,
        );
        // CalcHeroicBonuses of the item set: heroic INT / WIS mana regen for the casters of each
        let heroic_mana_regen = match class {
            5 | 11..=14 => {
                (f64::from(item.more.heroic_int)
                    * f64::from(self.rules.r("Character:HeroicIntelligenceMultiplier"))
                    / 25.0) as i64
            }
            2..=4 | 6 | 10 | 15 => {
                (f64::from(item.more.heroic_wis)
                    * f64::from(self.rules.r("Character:HeroicWisdomMultiplier"))
                    / 25.0) as i64
            }
            _ => 0,
        };
        calc.mana_regen_cap = mana_regen_cap(
            self.rules.i("Character:ItemManaRegenCap"),
            self.rules.i("Character:ManaRegenMultiplier"),
            heroic_mana_regen,
            bon,
        );
        calc.endurance_regen_cap = endurance_regen_cap(
            self.rules.i("Character:ItemEnduranceRegenCap"),
            self.rules.i("Character:EnduranceRegenMultiplier"),
            bon,
        );
        calc.item_atk_cap = item_atk_cap(self.rules.i("Character:ItemATKCap"), bon);
        calc.weight = current_weight(&b.worn, bon);
        let (offense, primary) = (
            i32::from(self.bot_max_skill(eq_formulas::mob::skill::OFFENSE, class, n.level)),
            self.bot_primary_skill_value(bot),
        );
        calc.total_atk = total_atk(bon, offense, calc.stats[0], primary, group_offense);
        calc.atk_rating = atk_rating(offense, calc.stats[0], primary);
        calc.raw_item_ac = raw_item_ac(&b.worn);
        (calc.raw_ac_no_shield, calc.shield_ac) = raw_ac_no_shield(&b.worn, bon);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.calc = calc;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bon<'a>(item: &'a StatBonuses, spell: &'a StatBonuses, aa: &'a StatBonuses) -> Bonuses<'a> {
        Bonuses { item, spell, aa }
    }

    /// bot.cpp:6368-6440: the stat cap is 255 to level 60, then grows 5 a level (SoF or later) and the cap mods of the
    /// three sets are added; the resist cap grows from level 66.
    #[test]
    fn the_caps_follow_level_and_the_cap_mods() {
        assert_eq!(max_stat(60, true), 255);
        assert_eq!(max_stat(61, true), 260);
        assert_eq!(max_stat(75, true), 330);
        assert_eq!(max_stat(75, false), 330);
        assert_eq!(max_stat(70, false), 305);
        assert_eq!(max_resist(65), 500);
        assert_eq!(max_resist(70), 525);
        let (mut item, mut spell, mut aa) = Default::default();
        let z = StatBonuses::default();
        let (i, s, a): (&mut StatBonuses, &mut StatBonuses, &mut StatBonuses) =
            (&mut item, &mut spell, &mut aa);
        i.str_cap_mod = 10;
        s.str_cap_mod = 5;
        a.str_cap_mod = 1;
        a.mr_cap_mod = 7;
        let (item, spell, aa) = (item.clone(), spell.clone(), aa.clone());
        let b = bon(&item, &spell, &aa);
        assert_eq!(get_max_stat(Stat::Str, 50, true, b), 271);
        assert_eq!(get_max_stat(Stat::Sta, 50, true, b), 255);
        assert_eq!(get_max_resist(Resist::Mr, 70, b), 532);
        assert_eq!(get_max_resist(Resist::Fr, 70, bon(&z, &z, &z)), 525);
    }

    /// bot.cpp:6443-6475: item and spell bonuses are held to 255 up to level 60, the AA bonus is added after; never
    /// under 1, never over the cap.
    #[test]
    fn a_stat_is_held_to_255_to_level_60_and_to_its_cap() {
        let z = StatBonuses::default();
        let item = StatBonuses {
            str: 100,
            ..Default::default()
        };
        let aa = StatBonuses {
            str: 30,
            sta: -500,
            ..Default::default()
        };
        // 200 + 100 held to 255, + 30 of the AA = 285, cap 255
        assert_eq!(
            calc_stat(Stat::Str, 200, 50, true, bon(&item, &z, &aa)),
            255
        );
        // level 70: not held, cap 305
        assert_eq!(
            calc_stat(Stat::Str, 200, 70, true, bon(&item, &z, &aa)),
            305
        );
        assert_eq!(
            calc_stat(Stat::Str, 100, 70, true, bon(&item, &z, &aa)),
            230
        );
        // never under 1
        assert_eq!(calc_stat(Stat::Sta, 100, 50, true, bon(&z, &z, &aa)), 1);
    }

    /// bot.cpp:6477-6600: the class bonuses to the resists, and corruption has no floor of 1.
    #[test]
    fn resists_have_class_bonuses_and_a_floor() {
        let z = StatBonuses::default();
        let b = bon(&z, &z, &z);
        // warrior: + level / 2 magic
        assert_eq!(calc_resist(Resist::Mr, 20, 1, 51, b), 45);
        // ranger: +4 and the levels over 49 to fire and cold
        assert_eq!(calc_resist(Resist::Fr, 20, 4, 51, b), 26);
        assert_eq!(calc_resist(Resist::Cr, 20, 4, 40, b), 24);
        // paladin disease 8, shadow knight 4; rogue poison 8, shadow knight 4
        assert_eq!(calc_resist(Resist::Dr, 0, 3, 40, b), 8);
        assert_eq!(calc_resist(Resist::Dr, 0, 5, 50, b), 5);
        assert_eq!(calc_resist(Resist::Pr, 0, 9, 40, b), 8);
        assert_eq!(calc_resist(Resist::Pr, 0, 5, 40, b), 4);
        // a cleric: the base alone; at least 1 except corruption
        assert_eq!(calc_resist(Resist::Mr, 0, 2, 40, b), 1);
        assert_eq!(calc_resist(Resist::Corrup, 0, 2, 40, b), 0);
        let aa = StatBonuses {
            corrup: -5,
            ..Default::default()
        };
        assert_eq!(calc_resist(Resist::Corrup, 0, 2, 40, bon(&z, &z, &aa)), -5);
        // the cap
        assert_eq!(calc_resist(Resist::Mr, 900, 2, 40, b), 500);
    }

    /// bot.cpp:1248-1275, 6676: ATK adds the three sets and the group AA; the total and the rating follow the
    /// formulas (a minimum of 10).
    #[test]
    fn atk_total_and_rating() {
        let z = StatBonuses::default();
        let item = StatBonuses {
            atk: 100,
            ..Default::default()
        };
        let spell = StatBonuses {
            atk: 20,
            ..Default::default()
        };
        let aa = StatBonuses {
            atk: 5,
            ..Default::default()
        };
        let b = bon(&item, &spell, &aa);
        assert_eq!(calc_atk(b, 10), 135);
        // 100*1.342 + 200*1.345 + (100-66)*0.9 + 150*2.69 = 134.2+269+30.6+403.5 = 837.3 -> 837, +5+10, +20
        assert_eq!(total_atk(b, 200, 100, 150, 10), 872);
        assert_eq!(atk_rating(200, 100, 150), 703);
        assert_eq!(atk_rating(0, 0, 0), 10);
        assert_eq!(total_atk(bon(&z, &z, &z), 0, 0, 0, 0), 10);
    }

    /// bot.cpp:7780-7860: the group leadership AAs need a group of 3.
    #[test]
    fn group_leadership_aas() {
        assert_eq!(group_aa_enhancement(2, 3), 0);
        assert_eq!(group_aa_enhancement(3, 1), 30);
        assert_eq!(group_aa_enhancement(6, 3), 100);
        assert_eq!(group_aa_enhancement(6, 4), 0);
        assert_eq!(group_aa_health_regeneration(3, 2), 6);
        assert_eq!(group_aa_health_regeneration(2, 2), 0);
        assert_eq!(group_aa_offense_enhancement(3, 5), 40);
        assert_eq!(group_aa_offense_enhancement(3, 6), 0);
        assert_eq!(group_aa_offense_enhancement(3, 0), 0);
    }

    /// bot.cpp:6370, 6930-6945, 8718, 7760: the caps and the weight.
    #[test]
    fn regen_caps_atk_cap_and_weight() {
        let z = StatBonuses::default();
        let mut item = StatBonuses {
            heroic_dex: 25,
            heroic_agi: 25,
            ..Default::default()
        };
        item.more.heroic_sta = 50;
        item.more.heroic_str = 25;
        item.more.item_hp_regen_cap = 3;
        item.more.item_atk_cap = 7;
        let mut spell = StatBonuses::default();
        spell.more.item_atk_cap = 3;
        let b = bon(&item, &spell, &z);
        // (rule 20 + 50/25) + 3 = 25, times 200 / 100
        assert_eq!(hp_regen_cap(20, 200, b), 50);
        // 10 + 1 + 1 + 1 + 2 = 15
        assert_eq!(endurance_regen_cap(10, 100, b), 15);
        assert_eq!(mana_regen_cap(15, 100, 0, bon(&z, &z, &z)), 15);
        assert_eq!(item_atk_cap(250, b), 260);
        let mut spell = StatBonuses::default();
        spell.more.packrat = 50;
        let item = Default::default();
        let heavy = |slot: i16, w: i32| WornItem {
            slot,
            item: std::sync::Arc::new(eq_rof2::structs::emu::ItemData {
                Weight: w,
                ..eq_rof2::pod::zeroed()
            }),
            color: 0,
            inst: None,
            charges: 1,
        };
        let worn = vec![heavy(1, 40), heavy(2, 20)];
        assert_eq!(current_weight(&worn, bon(&item, &z, &z)), 60);
        assert_eq!(current_weight(&worn, bon(&item, &spell, &z)), 30);
    }

    /// bot.cpp:8686, 7741, 1207: the raw AC counts the common items of the bonus slots (not the ammo); the shield's AC
    /// is taken out of the total and reported; the primary skill follows the weapon's type.
    #[test]
    fn raw_ac_and_the_primary_skill() {
        use eq_formulas::mob::skill;
        let item_of = |slot: i16, ac: i32, ty: u8, class: u8| WornItem {
            slot,
            item: std::sync::Arc::new(eq_rof2::structs::emu::ItemData {
                AC: ac,
                ItemType: ty,
                ItemClass: class,
                ..eq_rof2::pod::zeroed()
            }),
            color: 0,
            inst: None,
            charges: 1,
        };
        let worn = vec![
            item_of(2, 10, 10, 0),
            item_of(14, 7, 8, 0),
            item_of(22, 99, 10, 0),
            item_of(3, 50, 10, 1),
        ];
        assert_eq!(raw_item_ac(&worn), 17);
        let z = StatBonuses::default();
        let item = StatBonuses {
            ac: 100,
            ..Default::default()
        };
        assert_eq!(raw_ac_no_shield(&worn, bon(&item, &z, &z)), (93, 7));
        assert_eq!(primary_item_type(&worn), None);
        assert_eq!(primary_skill(None), skill::HAND_TO_HAND);
        assert_eq!(primary_skill(Some(0)), skill::ONE_HAND_SLASHING);
        assert_eq!(primary_skill(Some(35)), skill::TWO_HAND_PIERCING);
        assert_eq!(primary_skill(Some(45)), skill::HAND_TO_HAND);
        assert_eq!(primary_skill(Some(10)), skill::HAND_TO_HAND);
    }
    /// `Bot::CalcBonuses` through the zone: a strength buff and a group leadership AA reach the stored stats; the
    /// group of 3 gives the HP / mana enhancements and the offense ATK.
    #[tokio::test]
    async fn the_bot_keeps_what_calc_bonuses_gives() {
        use crate::spell_effects::tests::spell;
        let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        s.bot_calc_bonuses(bot);
        let before = s.entity.npcs[&bot].bot.as_deref().unwrap().calc.clone();
        let mut sp = spell(986, 4, 20, 100, false);
        sp.name = "Strength".into();
        s.spells.insert_for_test(sp.clone());
        let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 986,
            caster_level: 20,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(bot, &sp, crate::buffs::Buff { row, caster: bot })
            .unwrap();
        s.bot_calc_bonuses(bot);
        let after = s.entity.npcs[&bot].bot.as_deref().unwrap().calc.clone();
        assert_eq!(after.stats[0], before.stats[0] + 20);
        assert_eq!(after.stats[1], before.stats[1]);
        assert_eq!(after.atk, before.atk);
        // a group of 3 whose leader has offense rank 2 (19), health enhancement rank 1 (30), mana rank 3 (100)
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut g = crate::groups::Group::new(4, "Owner".into());
        g.add_member("Owner".into(), 42, false);
        g.add_member(name, 0, false);
        g.add_member("Third".into(), 0, false);
        g.leader_aas[group_aa::OFFENSE_ENHANCEMENT] = 2;
        g.leader_aas[group_aa::HEALTH_ENHANCEMENT] = 1;
        g.leader_aas[group_aa::MANA_ENHANCEMENT] = 3;
        g.leader_aas[group_aa::HEALTH_REGENERATION] = 2;
        s.groups.groups.insert(4, g);
        s.bot_calc_bonuses(bot);
        let c = s.entity.npcs[&bot].bot.as_deref().unwrap().calc.clone();
        assert_eq!(c.atk, before.atk + 19);
        assert_eq!(s.bot_group_aa_health_enhancement(bot), 30);
        assert_eq!(s.bot_group_aa_mana_enhancement(bot), 100);
        assert_eq!(s.bot_group_aa_health_regeneration(bot), 6);
        assert!(c.total_atk >= 10 && c.atk_rating >= 10);
        // a warrior's skill caps: the offense skill cap of level 20
        assert_eq!(
            s.bot_max_skill(eq_formulas::mob::skill::OFFENSE, 1, 20),
            s.combat_data.cap(1, 20, eq_formulas::mob::skill::OFFENSE)
        );
        // the vitals pass adds the group's HP enhancement
        s.entity.npcs.get_mut(&bot).unwrap().mob.max_hp = 0;
        s.bot_calc_vitals(bot);
        let with_aa = s.entity.npcs[&bot].mob.max_hp;
        s.groups.groups.clear();
        s.bot_calc_vitals(bot);
        assert_eq!(with_aa, s.entity.npcs[&bot].mob.max_hp + 30);
    }
}
