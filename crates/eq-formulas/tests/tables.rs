//! Tables of upstream 1d9cb5c: `Mob::GetClassRaceACBonus`, `Client::CalcMR` and its five siblings, and
//! the Lua getters of `StatBonuses`.
use eq_formulas::mob::class;
use eq_formulas::stat_bonuses_lua::STAT_BONUS_GETTERS;
use eq_formulas::stats::ResistKind;
use eq_formulas::{Formulas, Mob, Rules, StatBonuses, Vanilla};

fn ac(class: u8, level: u8, agi: i32, weight: i32, race: u16) -> i32 {
    let m = Mob {
        is_client: true,
        class,
        level,
        agi,
        race,
        weight: weight * 10, // `CalcCurrentWeight` counts tenths
        ..Default::default()
    };
    Vanilla.class_race_ac_bonus(&m, &Rules::default())
}

#[test]
fn monk_weight_caps() {
    // (first level of a band, hardcap, softcap)
    let bands = [
        (1, 30, 14),
        (15, 32, 15),
        (30, 34, 16),
        (45, 36, 17),
        (51, 38, 18),
        (55, 40, 20),
        (60, 45, 24),
        (62, 47, 24),
        (64, 50, 24),
        (65, 53, 26),
        (70, 53, 28),
        (75, 53, 30),
        (80, 54, 31),
        (85, 55, 32),
        (90, 56, 33),
        (95, 57, 34),
        (100, 58, 35),
    ];
    for (i, &(first, hardcap, softcap)) in bands.iter().enumerate() {
        let last = bands.get(i + 1).map_or(105, |b| b.0 - 1);
        for level in [first, last] {
            let at = |weight| ac(class::MONK, level, 75, weight, 1);
            let full = 4 * (i32::from(level) + 5) / 3;
            assert_eq!(at(softcap), full, "level {level}");
            assert!(at(softcap + 1) < full, "level {level}");
            assert_eq!(at(hardcap - 1), 0, "level {level}");
            assert_eq!(at(hardcap + 1), 0, "level {level}");
            let heavy = (4.0 * f64::from(level + 5) / 3.0 * 0.12) as i32;
            assert_eq!(at(hardcap + 2), -heavy, "level {level}");
        }
    }
    // level 50: 4/3 of 55, three stone over the softcap of 17, two over the hardcap of 36
    assert_eq!(ac(class::MONK, 50, 75, 20, 1), 58);
    assert_eq!(ac(class::MONK, 50, 75, 38, 1), -8);
}

#[test]
fn rogue_and_beastlord_agility_and_iksar() {
    let agis = [79, 80, 84, 85, 89, 90, 99, 100];
    let rogue = agis.map(|a| ac(class::ROGUE, 34, a, 0, 1));
    assert_eq!(rogue, [2, 4, 4, 6, 6, 8, 8, 10]);
    let beastlord = agis.map(|a| ac(class::BEASTLORD, 16, a, 0, 1));
    assert_eq!(beastlord, [2, 4, 4, 6, 6, 8, 8, 10]);
    assert_eq!(ac(class::ROGUE, 70, 200, 0, 1), 12);
    assert_eq!(ac(class::BEASTLORD, 70, 200, 0, 1), 16);
    let iksar = [5, 20, 60].map(|l| ac(class::WARRIOR, l, 75, 0, 128));
    assert_eq!(iksar, [10, 20, 35]);
}

/// MR, FR, DR, PR, CR
fn resists(race: u16, class: u8, level: u8, heritage: u32) -> [i32; 5] {
    use ResistKind::{Cold, Disease, Fire, Magic, Poison};
    let m = Mob {
        is_client: true,
        base_race: race,
        class,
        level,
        drakkin_heritage: heritage,
        ..Default::default()
    };
    [Magic, Fire, Disease, Poison, Cold].map(|k| Vanilla.calc_resist(&m, k))
}

#[test]
fn resists_by_race_and_heritage() {
    let plain = [25, 25, 15, 15, 25];
    for race in [1, 4, 5, 6, 7, 10, 12, 130] {
        assert_eq!(resists(race, class::CLERIC, 1, 0), plain, "race {race}");
    }
    for (race, expected) in [
        (2, [25, 25, 15, 15, 35]),
        (3, [30, 25, 10, 15, 25]),
        (8, [30, 25, 15, 20, 25]),
        (9, [25, 5, 15, 15, 25]),
        (11, [25, 25, 20, 20, 25]),
        (128, [25, 30, 15, 15, 15]),
        (330, [30, 25, 15, 30, 25]),
        (999, [20, 20, 15, 15, 25]),
    ] {
        assert_eq!(resists(race, class::CLERIC, 1, 0), expected, "race {race}");
    }
    for (heritage, expected) in [
        (0, [25, 35, 15, 15, 25]),
        (1, [25, 25, 25, 15, 25]),
        (2, [35, 25, 15, 15, 25]),
        (3, [25, 25, 15, 25, 25]),
        (4, [25, 25, 15, 15, 35]),
        (5, [27, 27, 17, 17, 27]),
    ] {
        let got = resists(522, class::CLERIC, 1, heritage);
        assert_eq!(got, expected, "heritage {heritage}");
    }
}

#[test]
fn resists_by_class_and_level() {
    let base = resists(1, class::CLERIC, 1, 0);
    let add = |c, level| {
        let got = resists(1, c, level, 0);
        std::array::from_fn::<i32, 5, _>(|i| got[i] - base[i])
    };
    for (c, at_1, at_60) in [
        (class::WARRIOR, [0, 0, 0, 0, 0], [30, 0, 0, 0, 0]),
        (class::BERSERKER, [0, 0, 0, 0, 0], [30, 0, 0, 0, 0]),
        (class::RANGER, [0, 4, 0, 0, 4], [0, 15, 0, 0, 15]),
        (class::MONK, [0, 8, 0, 0, 0], [0, 19, 10, 10, 0]),
        (class::PALADIN, [0, 0, 8, 0, 0], [0, 0, 19, 0, 0]),
        (class::SHADOW_KNIGHT, [0, 0, 4, 4, 0], [0, 0, 15, 15, 0]),
        (class::BEASTLORD, [0, 0, 4, 0, 4], [0, 0, 15, 0, 15]),
        (class::ROGUE, [0, 0, 0, 8, 0], [0, 0, 0, 19, 0]),
    ] {
        assert_eq!(add(c, 1), at_1, "class {c}");
        assert_eq!(add(c, 60), at_60, "class {c}");
    }
    // the monk's disease and poison start a level later than its fire
    assert_eq!(add(class::MONK, 50), [0, 9, 0, 0, 0]);
}

#[test]
fn every_listed_getter_answers() {
    let bonuses = StatBonuses::default();
    for name in STAT_BONUS_GETTERS {
        assert!(bonuses.lua_get(name, 0).is_some(), "{name}");
    }
}

#[test]
fn resist_bonuses_and_caps() {
    let resist = |amount, cap_mod, kind| {
        let mut m = Mob {
            is_client: true,
            class: class::CLERIC,
            ..Default::default()
        };
        // each of items, AAs and spells counts
        for b in [&mut m.itembonuses, &mut m.aabonuses, &mut m.spellbonuses] {
            b.mr = amount;
            b.corrup = amount;
            b.mr_cap_mod = cap_mod;
            b.corrup_cap_mod = cap_mod;
        }
        Vanilla.calc_resist(&m, kind)
    };
    use ResistKind::{Corruption, Magic};
    // human magic 25, corruption 15 for everybody, the cap 500
    assert_eq!(resist(10, 0, Magic), 55);
    assert_eq!(resist(10, 0, Corruption), 45);
    assert_eq!(resist(300, 7, Magic), 521);
    assert_eq!(resist(300, 7, Corruption), 521);
    // only corruption has no floor of 1
    assert_eq!(resist(-20, 0, Magic), 1);
    assert_eq!(resist(-20, 0, Corruption), -45);
}
