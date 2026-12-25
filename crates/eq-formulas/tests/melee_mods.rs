//! The melee damage effects of `Mob::ApplyMeleeDamageMods` and its callers, and the item recommended level:
//! expected numbers worked from the C++ (zone/mob.cpp, zone/attack.cpp, zone/bonuses.cpp).
use eq_formulas::combat::{
    melee_dmg_position_mod, positional_dmg_amt, positional_dmg_taken, positional_dmg_taken_amt,
};
use eq_formulas::mob::{ALL_SKILLS, class, skill};
use eq_formulas::{EqRandom, Formulas, Mob, StatBonuses, Vanilla};

const S: usize = skill::BACKSTAB;

/// runs `f` over the item, spell and AA bonuses with 0, 1, 2
fn each_bonus(m: &mut Mob, mut f: impl FnMut(&mut StatBonuses, i32)) {
    f(&mut m.itembonuses, 0);
    f(&mut m.spellbonuses, 1);
    f(&mut m.aabonuses, 2);
}

#[test]
fn every_damage_modifier_counts_once_for_all_skills_and_the_skill() {
    let mut m = Mob::default();
    each_bonus(&mut m, |b, i| {
        for (s, base) in [(ALL_SKILLS, 0), (S, 3)] {
            b.damage_modifier[s] = 1 + i + base;
            b.damage_modifier2[s] = 100 * (1 + i + base);
            b.damage_modifier3[s] = 10_000 * (1 + i + base);
        }
        b.more.double_melee_round = [7, 1_000_000 * (1 + i)];
    });
    // 1..=6 in each of the three effects
    assert_eq!(Vanilla.melee_damage_mod_se(&m, S), 212_121);
    m.use_double_melee_round_dmg_bonus = true;
    assert_eq!(Vanilla.melee_damage_mod_se(&m, S), 6_212_121);
    m.itembonuses.damage_modifier[S] = -7_000_000;
    assert_eq!(Vanilla.melee_damage_mod_se(&m, S), -100);
}

#[test]
fn minimum_damage_and_damage_taken_modifiers_skip_the_aa() {
    let mut m = Mob::default();
    each_bonus(&mut m, |b, i| {
        for (s, v) in [(ALL_SKILLS, 1), (S, 10)] {
            b.min_damage_modifier[s] = v * (1 + i * 2);
            b.skill_dmg_taken[s] = 100 * v * (1 + i * 2);
        }
    });
    assert_eq!(Vanilla.melee_min_damage_mod_se(&m, S), 1 + 10 + 3 + 30);
    assert_eq!(Vanilla.skill_dmg_taken_se(&m, S), 4400);
    m.spellbonuses.min_damage_modifier[S] = -1000;
    assert_eq!(Vanilla.melee_min_damage_mod_se(&m, S), -100);
}

#[test]
fn flat_skill_damage_is_twelve_values() {
    let mut m = Mob::default();
    each_bonus(&mut m, |b, i| {
        for (s, base) in [(ALL_SKILLS, 0), (S, 3)] {
            b.skill_damage_amount[s] = 1 + i + base;
            b.skill_damage_amount2[s] = 100 * (1 + i + base);
        }
    });
    assert_eq!(Vanilla.skill_dmg_amt(&m, S), 2121);
}

/// each position effect as [behind, front], split over the three bonuses
fn positioned(back: i32, front: i32) -> Mob {
    let mut m = Mob::default();
    each_bonus(&mut m, |b, i| {
        let v = if i == 0 {
            [back - 3, front - 3]
        } else {
            [i, i]
        };
        b.more.melee_damage_position_mod = v;
        b.more.melee_damage_position_amt = v;
        b.more.damage_taken_position_mod = v;
        b.more.damage_taken_position_amt = v;
    });
    m
}

#[test]
fn position_effects_pick_the_side_and_the_percents_are_rounded_tenths() {
    let mut m = positioned(126, -54);
    // defender side: the argument says where the attacker is
    assert_eq!(positional_dmg_taken(&m, true), 13);
    assert_eq!(positional_dmg_taken(&m, false), -5);
    assert_eq!(positional_dmg_taken_amt(&m, true), 126);
    assert_eq!(positional_dmg_taken_amt(&m, false), -54);
    // attacker side: its own `behind`
    assert_eq!(
        (melee_dmg_position_mod(&m), positional_dmg_amt(&m)),
        (-5, -54)
    );
    m.behind = true;
    assert_eq!(
        (melee_dmg_position_mod(&m), positional_dmg_amt(&m)),
        (13, 126)
    );
    // only one side set: the other side gets nothing
    assert_eq!(positional_dmg_taken_amt(&positioned(0, 5), false), 5);
    assert_eq!(positional_dmg_taken_amt(&positioned(0, 5), true), 0);
    assert_eq!(positional_dmg_taken_amt(&positioned(5, 0), true), 5);
    // at least -100 percent
    let m = positioned(-2000, -2000);
    assert_eq!(melee_dmg_position_mod(&m), -100);
    assert_eq!(positional_dmg_taken(&m, true), -100);
}

#[test]
fn melee_damage_adds_the_mods_and_a_player_side_defender_mitigates() {
    let mut a = Mob {
        behind: true,
        ..Default::default()
    };
    a.itembonuses.damage_modifier[ALL_SKILLS] = 30;
    a.spellbonuses.more.melee_damage_position_mod = [100, 0];
    let mut d = Mob {
        class: class::WARRIOR,
        ..Default::default()
    };
    each_bonus(&mut d, |b, i| b.melee_mitigation_effect = -(1 << i));
    let hit = |d: &Mob| {
        let mut damage = 200;
        Vanilla.apply_melee_damage_mods(&a, d, S, &mut damage);
        damage
    };
    // an npc: 30 + 10 percent, its class and mitigation effect are not used
    assert_eq!(hit(&d), 280);
    // a client, bot or mercenary warrior: 40 - 5 - 7
    for f in [
        |d: &mut Mob| d.is_client = true,
        |d: &mut Mob| d.is_bot = true,
        |d: &mut Mob| d.is_merc = true,
    ] {
        let mut d = d.clone();
        f(&mut d);
        assert_eq!(hit(&d), 256);
        d.class = class::CLERIC;
        assert_eq!(hit(&d), 266);
    }
}

struct Draw(i32);
impl EqRandom for Draw {
    fn int_range(&mut self, _low: i32, _high: i32) -> i32 {
        self.0
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

#[test]
fn a_bot_finishing_blow_needs_an_npc_under_a_tenth_of_its_level_and_the_roll() {
    let mut a = Mob {
        is_bot: true,
        ..Default::default()
    };
    a.aabonuses.finishing_blow = [500, 9000];
    a.aabonuses.finishing_blow_lvl = [40, 0];
    let d = Mob {
        level: 40,
        hp_ratio: 9.0,
        ..Default::default()
    };
    let fires = |a: &Mob, d: &Mob, draw: i32| {
        let mut damage = 7;
        let fired =
            Vanilla.try_finishing_blow(a, &Default::default(), d, &mut damage, &mut Draw(draw));
        assert_eq!(damage, if fired { 9000 } else { 7 });
        fired
    };
    assert!(fires(&a, &d, 500));
    assert!(!fires(&a, &d, 501));
    for f in [
        |d: &mut Mob| d.is_client = true,
        |d: &mut Mob| d.hp_ratio = 10.0,
        |d: &mut Mob| d.level = 41,
    ] {
        let mut d = d.clone();
        f(&mut d);
        assert!(!fires(&a, &d, 1));
    }
    a.aabonuses.finishing_blow = [500, 0];
    assert!(!fires(&a, &d, 1));
}

#[test]
fn an_item_under_its_recommended_level_gives_a_rounded_share() {
    // (level, recommended, stat): level * 10000 / recommended * stat, rounded half away from zero
    for (level, rec, stat, expected) in [
        (25, 50, 20, 10),
        (20, 30, 10, 7),
        (20, 30, -10, -7),
        (50, 50, 20, 0),
        (60, 50, 20, 0),
        (20, 0, 20, 0),
    ] {
        assert_eq!(
            Vanilla.calc_recommended_level_bonus(level, rec, stat),
            expected,
            "{level}/{rec} of {stat}"
        );
    }
}
