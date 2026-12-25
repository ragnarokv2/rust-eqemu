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

/// every `int` draw returns this value
struct Draw(i32);
impl EqRandom for Draw {
    fn int_range(&mut self, _low: i32, _high: i32) -> i32 {
        self.0
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

fn client(c: u8, level: u8) -> Mob {
    Mob {
        is_client: true,
        class: c,
        level,
        ..Default::default()
    }
}

#[test]
fn ac_sum_edges() {
    let r = Rules::default();
    let sum = |m: &Mob| Vanilla.ac_sum(m, &r, false);
    // a shield at exactly its recommended level counts in full, as one with none
    let mut full = client(class::WARRIOR, 65);
    full.itembonuses.ac = 600;
    full.shield = true;
    full.has_shield_item = true;
    full.shield_item.ac = 100;
    let mut exact = full.clone();
    exact.shield_item.rec_level = 65;
    assert_eq!(sum(&exact), sum(&full));
    // AGI counts only over 70
    let mut m = client(class::WARRIOR, 65);
    m.agi = 70;
    let at_70 = sum(&m);
    m.agi = 0;
    assert_eq!(at_70, sum(&m));
    // never under 0
    let npc = Mob {
        is_npc: true,
        ac: -100,
        ..Default::default()
    };
    assert_eq!(sum(&npc), 0);
}

#[test]
fn a_monk_one_stone_over_the_hardcap_has_no_penalty() {
    // level 1: hardcap 30, weight counted in tenths
    let mut m = client(class::MONK, 1);
    m.weight = 310;
    assert_eq!(Vanilla.class_race_ac_bonus(&m, &Rules::default()), 0);
}

#[test]
fn level_difference_roll_bonus_needs_more_than_the_check() {
    let r = Rules {
        combat_level_difference_roll_check: 5,
        ..Default::default()
    };
    let defender = Mob {
        level: 50,
        mitigation_ac: 100,
        ..Default::default()
    };
    // equal draws: the middle of the d20 table, x1.0; over the check, +0.5
    for (level, damage) in [(55, 100), (56, 150), (45, 100), (44, 50)] {
        let attacker = Mob {
            level,
            ..Default::default()
        };
        let mut hit = DamageHitInfo {
            offense: 100,
            base_damage: 100,
            damage_done: 100,
            ..Default::default()
        };
        Vanilla.melee_mitigation(&defender, &r, &attacker, &mut hit, None, &mut Draw(0));
        assert_eq!(hit.damage_done, damage, "attacker level {level}");
    }
}

#[test]
fn damage_table_edges() {
    let r = Rules::default();
    // monks change table rows at 51, not after it
    let m = client(class::MONK, 51);
    assert_eq!(Vanilla.damage_table(&m, &r).chance, 35);

    let roll = |level: u8, offense: i32, damage: i64| {
        let mut hit = DamageHitInfo {
            offense,
            damage_done: damage,
            ..Default::default()
        };
        let m = client(class::WARRIOR, level);
        Vanilla.apply_damage_table(&m, &r, &mut hit, &mut Draw(99));
        hit.damage_done
    };
    // the table applies from offense 115 and damage 2: the roll of 99 is +99%
    assert_eq!(roll(30, 115, 100), 199);
    assert_eq!(roll(30, 114, 100), 100);
    assert_eq!(roll(30, 115, 2), 3);
    // the warrior classes' +1 starts after level 54
    assert_eq!(roll(54, 200, 100), 199);
    assert_eq!(roll(55, 200, 100), 200);
}

#[test]
fn a_pet_crit_needs_a_client_owner_or_a_swarm() {
    let r = Rules::default();
    let defender = Mob::default();
    let crit = |m: &Mob, damage: i64| {
        let mut hit = DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        };
        Vanilla.try_critical_hit(m, &r, &defender, &mut hit, &mut Draw(0));
        hit.damage_done
    };
    let mut pet = Mob {
        is_npc: true,
        is_pet: true,
        pet_owner_client: true,
        pet_crit_chance: 50,
        pet_crit_dmg_pct_owner: 20,
        ..Default::default()
    };
    pet.aabonuses.crit_dmg_mod[ALL_SKILLS] = 10;
    // (95 + 5) * (170 + 10 + 20) / 100
    assert_eq!(crit(&pet, 95), 200);
    // one point of damage can still crit: 6 * 200 / 100
    assert_eq!(crit(&pet, 1), 12);
    let mut ownerless = pet.clone();
    ownerless.pet_owner_client = false;
    assert_eq!(crit(&ownerless, 95), 95);
    let mut charmed_client = pet.clone();
    charmed_client.is_pet = false;
    assert_eq!(crit(&charmed_client, 95), 95);
    ownerless.swarm_owner = 7;
    assert_eq!(crit(&ownerless, 95), 200);
}
