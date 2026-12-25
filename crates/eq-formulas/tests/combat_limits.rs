//! Edges of `Mob::GetACSoftcap`, `GetSoftcapReturns`, `compute_tohit`, `compute_defense`,
//! `GetTotalToHit`, `GetTotalDefense`, `CheckHitChance` and the damage codes (zone/attack.cpp,
//! zone/common.h).
use eq_formulas::combat::{
    DMG_BLOCKED, DMG_DODGED, DMG_INVULNERABLE, DMG_PARRIED, DMG_RIPOSTED, DamageHitInfo,
};
use eq_formulas::mob::{ALL_SKILLS, class, skill};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

struct Low;
impl EqRandom for Low {
    fn int_range(&mut self, low: i32, _high: i32) -> i32 {
        low
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

#[test]
fn damage_codes() {
    assert_eq!(
        [
            DMG_BLOCKED,
            DMG_PARRIED,
            DMG_RIPOSTED,
            DMG_DODGED,
            DMG_INVULNERABLE
        ],
        [-1, -2, -3, -4, -5]
    );
}

#[test]
fn softcap_and_its_returns_by_class() {
    // the level 60 column of the seven tables
    for (c, softcap, returns) in [
        (class::WARRIOR, 430, 0.35),
        (class::CLERIC, 378, 0.3),
        (class::BARD, 378, 0.3),
        (class::MONK, 378, 0.3),
        (class::PALADIN, 412, 0.33),
        (class::RANGER, 394, 0.315),
        (class::DRUID, 352, 0.265),
        (class::ROGUE, 364, 0.28),
        (class::SHAMAN, 364, 0.28),
        (class::BEASTLORD, 364, 0.28),
        (class::BERSERKER, 364, 0.28),
        (class::WIZARD, 344, 0.25),
    ] {
        let m = Mob {
            class: c,
            level: 60,
            ..Default::default()
        };
        assert_eq!(
            Vanilla.get_ac_softcap(&m, &Rules::default()),
            softcap,
            "class {c}"
        );
        assert_eq!(
            Vanilla.softcap_returns(&m, &Rules::default()),
            returns,
            "class {c}"
        );
    }
}

#[test]
fn intoxication_counts_only_over_a_reduction_of_20() {
    let r = Rules::default();
    let mut m = Mob {
        is_client: true,
        level: 60,
        agi: 40,
        ..Default::default()
    };
    m.skill[skill::OFFENSE] = 193;
    m.skill[skill::DEFENSE] = 225;
    // 40 is a reduction of exactly 20: no change. 42 is 21: x (110 - 21) / 100
    for (intoxication, tohit, defense) in [(40, 200, 400), (42, 178, 356)] {
        m.intoxication = intoxication;
        assert_eq!(Vanilla.compute_tohit(&m, &r, skill::ARCHERY), tohit);
        assert_eq!(Vanilla.compute_defense(&m, &r), defense);
    }
}

#[test]
fn ten_thousand_percent_from_any_source_is_certain() {
    let r = Rules::default();
    let s = skill::ARCHERY;
    let mut spell = Mob::default();
    spell.spellbonuses.hit_chance_effect[s] = 10000;
    let mut aa = Mob::default();
    aa.aabonuses.hit_chance_effect[s] = 10000;
    let mut all = Mob::default();
    all.spellbonuses.hit_chance_effect[ALL_SKILLS] = 10000;
    for m in [&spell, &aa, &all] {
        assert_eq!(Vanilla.total_to_hit(m, &r, s, 0), -1);
    }
    assert_eq!(Vanilla.total_to_hit(&Mob::default(), &r, s, 10000), -1);

    let mut evasive = Mob::default();
    evasive.spellbonuses.avoid_melee_chance_effect = 10000;
    assert_eq!(Vanilla.total_defense(&evasive, &r), -1);
    let hit = DamageHitInfo {
        tohit: 100,
        ..Default::default()
    };
    let attacker = Mob::default();
    assert!(!Vanilla.check_hit_chance(&evasive, &r, &attacker, &hit, &mut Low));
}
