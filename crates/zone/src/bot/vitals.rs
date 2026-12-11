//! `Bot::GenerateBaseHitPoints`, `Bot::CalcMaxHP`, `Bot::GenerateBaseManaPoints`, `Bot::CalcMaxMana`
//! (zone/bot.cpp:1274, 6834, 6078, 5750) and `Bot::GetClassHPFactor` (bot.cpp:6803).
//!
//! shortcut: the stats the formulas read (`GetSTA`, `INT`, `WIS`) are the bot's base stat plus the item
//! and spell bonuses, without the item caps of `ProcessItemCaps` (`CalcSTA` ...): add them with the rest of
//! `CalcBonuses`.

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
    /// `Bot::CalcBotStats(false)` (bot.cpp:7355) for what exists here: the bot takes its owner's level, its taunt timer
    /// (and a monk's tiger claw timer) start, the maximums are worked out again. The skills are the class caps of
    /// the level wherever they are read. Not yet: `LoadAAs`, `GenerateSpecialAttacks`, the `statsupdate` report.
    pub(crate) fn bot_calc_stats(&mut self, id: u16) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let level = self.entity.clients.get(&owner).map(|c| c.level);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            if let Some(l) = level {
                n.level = l;
            }
            let (monk, lv) = (n.class_ == 7, n.level);
            if let Some(b) = n.bot.as_deref_mut() {
                b.process.taunt.start(1000);
                if monk && lv >= 10 {
                    b.process.monk_attack.start(1000);
                }
            }
        }
        self.bot_calc_vitals(id);
    }

    /// `Bot::LevelBotWithClient` (bot.cpp:4002): the bots of a client that levelled follow it (the caller checks
    /// `Bots:Enabled` and `Bots:BotLevelsWithOwner`). Not yet: `SendLevelAppearance`, `AI_AddBotSpells`.
    pub(crate) fn bot_level_with_client(&mut self, owner: u16, new_level: u8) {
        let Some(owner_level) = self.entity.clients.get(&owner).map(|c| c.level) else {
            return;
        };
        let bots: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| {
                n.bot.as_deref().is_some_and(|b| b.owner == Some(owner)) && n.level != owner_level
            })
            .map(|(&i, _)| i)
            .collect();
        for b in bots {
            // EVENT_LEVEL_DOWN / EVENT_LEVEL_UP with the size of the change
            let change =
                i32::from(new_level) - self.entity.npcs.get(&b).map_or(0, |n| i32::from(n.level));
            let event = if change < 0 {
                crate::quest::Event::LevelDown
            } else {
                crate::quest::Event::LevelUp
            };
            self.quest_event_npc(event, b, None, &change.abs().to_string(), 0, &[]);
            self.bot_calc_stats(b);
            let heal = self.rules.b("Bots:BotHealOnLevel");
            if let Some(n) = self.entity.npcs.get_mut(&b) {
                if heal {
                    n.mob.current_hp = n.mob.max_hp;
                    n.mob.mana = n.mob.max_mana;
                } else {
                    n.mob.current_hp = n.mob.current_hp.min(n.mob.max_hp);
                }
            }
            self.bot_send_hp_update(b);
            // SendAppearancePacket(WhoLevel, new_level, true, true)
            self.send_appearance(b, 1, u32::from(new_level), false);
        }
    }

    /// `Bot::CalcMaxHP` and `Bot::CalcMaxMana` for the bot `id` (the HP cap of `HPPercCap` and the group
    /// leadership AA enhancements come with the AA and group phases).
    pub(crate) fn bot_calc_vitals(&mut self, id: u16) {
        let sod = self.rules.b("Character:SoDClientUseSoDHPManaEnd");
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.bot.is_none() {
            return;
        }
        let lm = self.rules.f().class_level_factor(&n.as_formula_mob());
        let (hp, mana) = calc(n, lm, sod);
        let end = calc_end(n, sod);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.mob.max_hp = hp;
            n.mob.current_hp = n.mob.current_hp.min(hp);
            n.mob.max_mana = mana;
            n.mob.mana = n.mob.mana.min(mana);
            n.mob.max_end = end;
            n.mob.endurance = n.mob.endurance.min(end);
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
fn calc(n: &Npc, lm: u32, sod: bool) -> (i64, i64) {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    let c = &n.npc_type.combat;
    let (level, class) = (i32::from(n.level), n.class_);
    let sta = c.stamina + item.map_or(0, |b| b.sta) + spell.sta;
    // CalcMaxHP
    let mut hp = i64::from(base_hp(level, sta, class, lm, sod)) + item.map_or(0, |b| b.hp);
    hp += item.map_or(0, |b| b.heroic_max_hp);
    let pct = 10000 + spell.percent_max_hp_change + item.map_or(0, |b| b.percent_max_hp_change);
    hp = (hp as f32 * pct as f32 / 10000.0) as i64;
    hp += spell.flat_max_hp_change + item.map_or(0, |b| b.flat_max_hp_change);
    // CalcMaxMana: casters only
    let mana = if matches!(class, 5 | 8 | 11..=14 | 2..=4 | 6 | 10 | 15) {
        let int_ = c.intelligence + item.map_or(0, |b| b.int) + spell.int;
        let wis = c.wisdom + item.map_or(0, |b| b.wis) + spell.wis;
        i64::from(base_mana(level, class, int_, wis, sod))
            + item.map_or(0, |b| b.mana)
            + spell.mana
            + item.map_or(0, |b| b.heroic_max_mana)
    } else {
        0
    };
    (hp, mana.max(0))
}

/// `Bot::CalcMaxEndurance` (bot.cpp:6857) without the `EndPercCap`.
fn calc_end(n: &Npc, sod: bool) -> i64 {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    let c = &n.npc_type.combat;
    let st = |base: i32, i: fn(&eq_formulas::StatBonuses) -> i32| -> i32 {
        base + item.map_or(0, i) + i(spell)
    };
    let stats = [
        st(c.strength, |b| b.str),
        st(c.stamina, |b| b.sta),
        st(c.dexterity, |b| b.dex),
        st(c.agility, |b| b.agi),
    ];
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
}
