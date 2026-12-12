//! `Bot::GenerateBaseHitPoints`, `Bot::CalcMaxHP`, `Bot::GenerateBaseManaPoints`, `Bot::CalcMaxMana`
//! (zone/bot.cpp:1274, 6834, 6078, 5750) and `Bot::GetClassHPFactor` (bot.cpp:6803).
//!
//! The stats the formulas read (`GetSTA`, `INT`, `WIS`, ...) are the bot's calculated ones (`BotState::calc`: base stat,
//! item, spell and AA bonuses, capped as `CalcSTA` ... do), and `HPPercCap` / `EndPercCap` hold the current values down.

use crate::npc::Npc;

/// `Bot::GetClassHPFactor` (bot.cpp:6803)
pub fn class_hp_factor(class: u8) -> i64 {
    match class {
        15 | 16 | 7 | 9 | 10 => 255,
        8 | 2 => 264,
        5 | 3 => 288,
        4 => 276,
        1 => 300,
        _ => 240,
    }
}

/// `Bot::GenerateBaseHitPoints` (bot.cpp:1274). `lm` is `GetClassLevelFactor`; `sod` is
/// `Character:SoDClientUseSoDHPManaEnd` (the port serves RoF2 clients, which are past SoD).
pub fn base_hp(level: i32, sta: i32, class: u8, lm: u32, sod: bool) -> i32 {
    if sod {
        let post255 = if (sta - 255) / 2 > 0 {
            (sta - 255) as f32 / 2.0
        } else {
            0.0
        };
        let f = class_hp_factor(class) as i32;
        let s = sta as f32 - post255;
        let (l, f) = (level, f);
        return if l < 41 {
            (5.0 + (l * f / 12) as f32 + (s * (l * f) as f32 / 3600.0)) as i32
        } else if l < 81 {
            (5.0 + (40 * f / 12) as f32
                + ((l - 40) * f / 6) as f32
                + s * f as f32 / 90.0
                + s * ((l - 40) * f) as f32 / 1800.0) as i32
        } else {
            (5.0 + (80 * f / 8) as f32
                + ((l - 80) * f / 10) as f32
                + s * f as f32 / 90.0
                + s * f as f32 / 45.0) as i32
        };
    }
    let post255: i32 = ((sta - 255) / 2).max(0);
    let (lm, l) = (lm as i32, level);
    5 + l * lm / 10 + (sta - post255) * l * lm / 3000 + post255 * lm / 6000
}

/// `Bot::GenerateBaseManaPoints` (bot.cpp:6078)
pub fn base_mana(level: i32, class: u8, int_: i32, wis: i32, sod: bool) -> i32 {
    let wis_int = if matches!(class, 5 | 8 | 11..=14) {
        int_
    } else if matches!(class, 2..=4 | 6 | 10 | 15) {
        wis
    } else {
        return 0;
    };
    if sod {
        let conv = if wis_int > 100 {
            let mut c = (wis_int - 100) * 5 / 2 + 100;
            if wis_int > 201 {
                c -= (wis_int - 201) * 5 / 4;
            }
            c
        } else {
            wis_int
        };
        let (wm, base) = if level < 41 {
            (level * 75 * conv / 1000, level * 15)
        } else if level < 81 {
            (
                3 * conv + (level - 40) * 15 * conv / 100,
                600 + (level - 40) * 30,
            )
        } else {
            (9 * conv, 1800 + (level - 80) * 18)
        };
        base + wm
    } else {
        let lesser = ((wis_int - 199) / 2).max(0);
        let factor = wis_int - lesser;
        if wis_int > 100 {
            (5 * (factor + 20)) / 2 * 3 * level / 40
        } else {
            (5 * (factor + 200)) / 2 * 3 * level / 100
        }
    }
}

impl crate::Server {
    /// `Bot::CalcMaxHP` and `Bot::CalcMaxMana` for the bot `id` (the HP cap of `HPPercCap` and the group
    /// leadership AA enhancements come with the AA and group phases).
    pub(crate) fn bot_calc_vitals(&mut self, id: u16) {
        // CalcBonuses: the stats, resists, ATK and caps that go with the bonuses
        self.bot_calc_bonuses(id);
        let sod = self.rules.b("Character:SoDClientUseSoDHPManaEnd");
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.bot.is_none() {
            return;
        }
        let lm = self.rules.f().class_level_factor(&n.as_formula_mob());
        // GetSTR ... GetCHA: the bot's calculated stats (with the item caps and the AA bonuses), and `aabonuses`
        let stats = n.bot.as_deref().map_or([0; 7], |b| b.calc.stats);
        let zero = eq_formulas::StatBonuses::default();
        let aa = n.aa.as_ref().map_or(&zero, |a| &a.bonuses);
        let (mut hp, mut mana) = calc(n, lm, sod, stats, aa);
        // GroupLeadershipAAHealthEnhancement / ManaEnhancement (flat, a caster's mana only)
        hp += i64::from(self.bot_group_aa_health_enhancement(id));
        if matches!(n.class_, 5 | 8 | 11..=14 | 2..=4 | 6 | 10 | 15) {
            mana += i64::from(self.bot_group_aa_mana_enhancement(id));
        }
        let end = calc_end(n, sod, stats);
        let (hp_cap, end_cap) = (
            n.mob.buffs.stats.hp_perc_cap,
            n.mob.buffs.stats.end_perc_cap,
        );
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.mob.max_hp = hp;
            n.mob.current_hp = n.mob.current_hp.min(hp);
            // HPPercCap / EndPercCap of the spells: the current value is held to a percent (and to a flat amount)
            let capped = |cur: i64, max: i64, cap: [i32; 2]| {
                if cap[0] == 0 {
                    return cur;
                }
                let by_pct = max * i64::from(cap[0]) / 100;
                if cur > by_pct || (cap[1] != 0 && cur > i64::from(cap[1])) {
                    by_pct
                } else {
                    cur
                }
            };
            n.mob.current_hp = capped(n.mob.current_hp, hp, hp_cap);
            n.mob.max_mana = mana;
            n.mob.mana = n.mob.mana.min(mana);
            n.mob.max_end = end;
            n.mob.endurance = capped(n.mob.endurance.min(end), end, end_cap);
        }
    }
}

/// `Bot::CalcBaseEndurance` (bot.cpp:6874): `stats` are STR, STA, DEX, AGI.
pub fn base_endurance(level: i32, stats: [i32; 4], heroic_max_end: i32, sod: bool) -> i32 {
    if sod {
        let st = stats.iter().sum::<i32>() / 4;
        let conv = if st > 100 {
            let mut c = (st - 100) * 5 / 2 + 100;
            if st > 201 {
                c -= (st - 201) * 5 / 4;
            }
            c
        } else {
            st
        };
        let (sta_end, base) = if level < 41 {
            (level * 75 * conv / 1000, level * 15)
        } else if level < 81 {
            (
                3 * conv + (level - 40) * 15 * conv / 100,
                600 + (level - 40) * 30,
            )
        } else {
            (9 * conv, 1800 + (level - 80) * 18)
        };
        return base + sta_end + heroic_max_end;
    }
    let total: i32 = stats.iter().sum();
    let upto800 = total.min(800);
    let (mut b400, mut h400, mut b800, mut h800) = (0, 0, 0, 0);
    if total > 400 {
        b400 = (upto800 - 400) / 4;
        h400 = (upto800 - 400).max(0) / 8;
        if total > 800 {
            b800 = (total - 800) / 8 * 2;
            h800 = (total - 800) / 16;
        }
    }
    let sum = upto800 / 4 + b400 + h400 + b800 + h800;
    level * 15 + sum * 3 * level / 40
}

/// (max HP, max mana) of a bot: `CalcMaxHP` and `CalcMaxMana`.
fn calc(n: &Npc, lm: u32, sod: bool, stats: [i32; 7], aa: &eq_formulas::StatBonuses) -> (i64, i64) {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    let (level, class) = (i32::from(n.level), n.class_);
    let sta = stats[1];
    // CalcMaxHP
    let mut hp = i64::from(base_hp(level, sta, class, lm, sod)) + item.map_or(0, |b| b.hp);
    hp += item.map_or(0, |b| b.heroic_max_hp);
    let pct = 10000
        + aa.percent_max_hp_change
        + spell.percent_max_hp_change
        + item.map_or(0, |b| b.percent_max_hp_change);
    hp = (hp as f32 * pct as f32 / 10000.0) as i64;
    hp +=
        spell.flat_max_hp_change + aa.flat_max_hp_change + item.map_or(0, |b| b.flat_max_hp_change);
    // CalcMaxMana: casters only
    let mana = if matches!(class, 5 | 8 | 11..=14 | 2..=4 | 6 | 10 | 15) {
        let (int_, wis) = (stats[4], stats[5]);
        i64::from(base_mana(level, class, int_, wis, sod))
            + item.map_or(0, |b| b.mana)
            + spell.mana
            + aa.mana
            + item.map_or(0, |b| b.heroic_max_mana)
    } else {
        0
    };
    (hp, mana.max(0))
}

/// `Bot::CalcMaxEndurance` (bot.cpp:6857) without the `EndPercCap`.
fn calc_end(n: &Npc, sod: bool, calc: [i32; 7]) -> i64 {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    // GetSTR, GetSTA, GetDEX, GetAGI
    let stats = [calc[0], calc[1], calc[3], calc[2]];
    let heroic = item.map_or(0, |b| b.heroic_max_end) as i32;
    let base = i64::from(base_endurance(i32::from(n.level), stats, heroic, sod));
    (base + spell.endurance + item.map_or(0, |b| b.endurance)).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// bot.cpp:1303-1308 (old formula): a level 20 warrior (level factor 230 from level 20) with 100 STA:
    /// 5 + 20*230/10 + 100*20*230/3000 + 0 = 5 + 460 + 153.
    #[test]
    fn old_hit_point_formula() {
        assert_eq!(base_hp(20, 100, 1, 230, false), 618);
        // stamina over 255: post255 = (300 - 255) / 2 = 22
        assert_eq!(
            base_hp(10, 300, 1, 220, false),
            428 // 5 + 220 + 278 * 10 * 220 / 3000, the post-255 term truncates to 0
        );
    }

    /// bot.cpp:1285-1294 (SoD formula) below level 41: 5 + L*f/12 + (STA - post255) * L * f / 3600, f = 300.
    #[test]
    fn sod_hit_point_formula() {
        assert_eq!(
            base_hp(30, 100, 1, 0, true),
            (5.0 + (30 * 300 / 12) as f32 + 100.0 * 9000.0 / 3600.0) as i32
        );
        assert_eq!(class_hp_factor(2), 264);
        assert_eq!(class_hp_factor(12), 240);
    }

    /// bot.cpp:6169-6189 (old formula) for a wizard of level 20 with 150 INT; :6099-6119 (SoD) for a cleric.
    #[test]
    fn mana_formulas() {
        assert_eq!(
            base_mana(20, 12, 150, 0, false),
            (5 * (150 + 20)) / 2 * 3 * 20 / 40
        );
        assert_eq!(base_mana(20, 1, 150, 150, true), 0); // a warrior has none
        let conv = (150 - 100) * 5 / 2 + 100;
        assert_eq!(
            base_mana(20, 2, 0, 150, true),
            20 * 15 + 20 * 75 * conv / 1000
        );
    }

    /// bot.cpp:6905-6937 (old formula): 4 stats of 100, level 20: bonus 100 -> 20*15 + 100*3*20/40; and the
    /// SoD branch (:6879-6903): average 100 stays 100, level 20: 20*15 + 20*75*100/1000.
    #[test]
    fn endurance_formulas() {
        assert_eq!(base_endurance(20, [100; 4], 0, false), 300 + 150);
        assert_eq!(base_endurance(20, [100; 4], 7, true), 300 + 150 + 7);
        // over 400: 500 total stats: 125 + (500-400)/4 + 100/8
        assert_eq!(
            base_endurance(40, [125; 4], 0, false),
            600 + (125 + 25 + 12) * 3 * 40 / 40
        );
    }

    /// bot.cpp:6834 `CalcMaxHP` through the NPC item bonus pass: a barbarian warrior of level 20 (STA 75 +
    /// 20 class + 20 race) is a bot with `base_hp` and no caster mana.
    #[tokio::test]
    async fn the_bot_pass_sets_max_hp_and_mana() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 2,
            class_: 1,
            level: 20,
            hp: 1,
            mana: 1,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.refresh_npc_item_bonuses();
        let n = &s.entity.npcs[&id];
        let lm = s.rules.f().class_level_factor(&n.as_formula_mob());
        assert_eq!(n.max_hp, i64::from(base_hp(20, 115, 1, lm, false)));
        assert_eq!(n.max_mana, 0);
        assert!(n.current_hp <= n.max_hp);
    }

    /// bot.cpp:6834 `CalcMaxHP` with `GetSTA()` (held to 255 up to level 60), the AA hit point bonuses and `HPPercCap`.
    #[tokio::test]
    async fn the_hit_points_follow_the_calculated_stamina_the_aas_and_the_percent_cap() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        let sod = s.rules.b("Character:SoDClientUseSoDHPManaEnd");
        {
            // 500 stamina of the items: the stat is held to 255 below level 61
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.item_bonuses = Some(Box::new(eq_formulas::StatBonuses {
                sta: 500,
                ..Default::default()
            }));
        }
        s.bot_calc_vitals(id);
        let n = &s.entity.npcs[&id];
        let lm = s.rules.f().class_level_factor(&n.as_formula_mob());
        let plain = i64::from(base_hp(20, 255, 1, lm, sod));
        assert_eq!(n.max_hp, plain, "STA 255, not 500 or the raw base");
        // AA: +10% and +7 hit points
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            let mut aa = crate::aa::ClientAa::default();
            aa.bonuses.percent_max_hp_change = 1000;
            aa.bonuses.flat_max_hp_change = 7;
            n.aa = Some(Box::new(aa));
        }
        s.bot_calc_vitals(id);
        assert_eq!(
            s.entity.npcs[&id].max_hp,
            (plain as f32 * 11000.0 / 10000.0) as i64 + 7
        );
        // a spell holds the hit points to 50%
        let max = s.entity.npcs[&id].max_hp;
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.current_hp = max;
            n.mob.buffs.stats.hp_perc_cap = [50, 0];
        }
        s.bot_calc_vitals(id);
        assert_eq!(s.entity.npcs[&id].current_hp, max * 50 / 100);
    }

    /// A buff landing or fading works the bot's maximums out with `Bot::CalcMaxHP` again, not with the NPC's formula
    /// (which would put the NPC row's hit points over the bot's).
    #[tokio::test]
    async fn a_buff_change_keeps_the_bots_own_maximums() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 1,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.bot_calc_vitals(id);
        let max = s.entity.npcs[&id].max_hp;
        assert!(max > 100, "{max}");
        s.recalculate_buffs(id);
        assert_eq!(s.entity.npcs[&id].max_hp, max);
    }

    /// A bot fights with its calculated stats and resists (`GetSTR()` ... of `Bot::CalcBonuses`), so gear counts.
    #[tokio::test]
    async fn a_bot_fights_with_its_calculated_stats() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.entity.npcs.get_mut(&id).unwrap().item_bonuses =
            Some(Box::new(eq_formulas::StatBonuses {
                str: 40,
                mr: 30,
                ..Default::default()
            }));
        s.bot_calc_vitals(id);
        let n = &s.entity.npcs[&id];
        let raw = n.npc_type.combat.strength;
        let m = crate::combat::npc_mob(n, &s.combat_data, &s.rules);
        assert_eq!(m.str, raw + 40, "the gear's strength counts");
        assert_eq!(m.str, n.bot.as_deref().unwrap().calc.stats[0]);
        assert_eq!(m.mr, n.bot.as_deref().unwrap().calc.resists[0]);
        assert!(m.mr >= n.npc_type.combat.resists[0] + 30);
    }

    /// bot.h:311 (`Bot::GetATK`): the offense of a bot's blows reads `ATK` + the item and spell ATK + (STR + Offense) * 9 / 10,
    /// the item ATK held to `CalcItemATKCap`.
    #[tokio::test]
    async fn a_bots_attack_is_its_get_atk() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.entity.npcs.get_mut(&id).unwrap().item_bonuses =
            Some(Box::new(eq_formulas::StatBonuses {
                atk: 1000, // far over the cap
                ..Default::default()
            }));
        s.bot_calc_vitals(id);
        let n = &s.entity.npcs[&id];
        let b = n.bot.as_deref().unwrap();
        let cap = b.calc.item_atk_cap;
        assert!(cap > 0 && cap < 1000, "{cap}");
        assert_eq!(b.calc.atk, cap, "CalcATK sees the capped item ATK");
        let m = crate::combat::npc_mob(n, &s.combat_data, &s.rules);
        let offense = i32::from(m.skill[eq_formulas::mob::skill::OFFENSE]);
        assert_eq!(m.itembonuses.atk, cap);
        assert_eq!(m.atk, cap + cap + (m.str + offense) * 9 / 10);
    }

    /// bot.cpp:6347 (`CalcAC`: `ACSum`): a bot's armor class counts the AC of its gear and its shield (the shield lifts the
    /// soft cap), so a geared bot has a higher mitigation than a bare one.
    #[tokio::test]
    async fn a_bot_with_gear_has_more_armor_class() {
        use crate::bot::WornItem;
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        use std::sync::Arc;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = |id: u32| BotData {
            bot_id: id,
            owner_id: 42,
            name: format!("Warbot{id}"),
            race: 1,
            class_: 1,
            level: 50,
            ..Default::default()
        };
        let bare = s.add_bot(bot_from_data(&row(7), None));
        let geared = s.add_bot(bot_from_data(&row(8), None));
        let mut shield: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        shield.ID = 5100;
        shield.ItemType = 8;
        shield.AC = 40;
        {
            let n = s.entity.npcs.get_mut(&geared).unwrap();
            n.bot.as_deref_mut().unwrap().worn.push(WornItem {
                slot: 14,
                item: Arc::new(shield),
                color: 0,
                inst: None,
                charges: 1,
            });
            n.item_bonuses = Some(Box::new(eq_formulas::StatBonuses {
                ac: 150,
                ..Default::default()
            }));
        }
        for id in [bare, geared] {
            s.bot_calc_vitals(id);
        }
        let mob = |s: &crate::Server, id: u16| {
            crate::combat::npc_mob(&s.entity.npcs[&id], &s.combat_data, &s.rules)
        };
        let (a, b) = (mob(&s, bare), mob(&s, geared));
        assert!(b.has_shield_item && b.shield_item.ac == 40 && !a.has_shield_item);
        assert!(
            b.mitigation_ac > a.mitigation_ac,
            "{} against {}",
            b.mitigation_ac,
            a.mitigation_ac
        );
    }

    /// mob.cpp:1750 (`SendStatsWindow`) for a bot: `#showstats` on a bot shows its window (race, class, level, the
    /// mitigation AC with the shield of its secondary slot, the attack of `Bot::GetTotalATK`), else the chat lines.
    #[tokio::test]
    async fn the_stats_window_of_a_bot() {
        use crate::bot::WornItem;
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        use std::sync::Arc;
        let has = |b: &[u8], t: &[u8]| b.windows(t.len()).any(|w| w == t);
        let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
        let bot = s.add_bot(bot_from_data(
            &BotData {
                bot_id: 7,
                owner_id: 42,
                name: "Warbot".into(),
                race: 1,
                class_: 1,
                level: 50,
                ..Default::default()
            },
            None,
        ));
        let mut shield: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        shield.ID = 5100;
        shield.ItemType = 8;
        shield.AC = 40;
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.bot.as_deref_mut().unwrap().worn.push(WornItem {
                slot: 14,
                item: Arc::new(shield),
                color: 0,
                inst: None,
                charges: 1,
            });
            n.item_bonuses = Some(Box::new(eq_formulas::StatBonuses {
                ac: 150,
                atk: 30,
                ..Default::default()
            }));
        }
        s.bot_calc_vitals(bot);
        let (total_atk, ac) = {
            let n = &s.entity.npcs[&bot];
            let m = crate::combat::npc_mob(n, &s.combat_data, &s.rules);
            (n.bot.as_deref().unwrap().calc.total_atk, m.mitigation_ac)
        };
        for window in [true, false] {
            s.rules.set(
                "Character:UseNewStatsWindow",
                if window { "true" } else { "false" },
            );
            s.entity.clients.get_mut(&c).unwrap().outbox.clear();
            s.show_bot_stats(c, bot);
            let outbox = &s.entity.clients[&c].outbox;
            let popup = outbox
                .iter()
                .find(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage);
            assert_eq!(popup.is_some(), window);
            if let Some((_, p)) = popup {
                assert!(has(p, b"Race: HUM") && has(p, b"Class: WAR") && has(p, b"Level: 50"));
                assert!(has(p, format!("Mitigation AC: {ac}").as_bytes()));
                assert!(has(p, b"Shield: 40"), "the shield AC");
                assert!(has(p, b"Item: 30 /"), "the item attack");
            } else {
                assert!(
                    outbox
                        .iter()
                        .any(|(_, b)| has(b, b"Statistics Information for"))
                );
                assert!(outbox.iter().any(|(_, b)| has(
                    b,
                    format!("Attack: {total_atk} Item and Spell Attack: 30/").as_bytes()
                )));
            }
            assert!(outbox.iter().any(|(_, b)| has(b, b"Base Race: Human")));
        }
    }
}
