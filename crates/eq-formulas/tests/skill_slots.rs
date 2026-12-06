//! A skill id past `HIGHEST_SKILL` (a spell row or a hit can carry one, e.g. 98) has no bonus slot: it adds
//! nothing and must never index out of bounds. The all-skills slot still counts.

use eq_formulas::{Formulas, Mob, Rules, Vanilla};

#[test]
fn skill_ids_past_the_bonus_arrays_read_as_zero() {
    let mut m = Mob {
        level: 98,
        class: 1,
        ..Mob::default()
    };
    m.itembonuses.skill_damage_amount[78] = 7;
    for s in [78, 79, 98, 255, usize::MAX] {
        let _ = Vanilla.skill_dmg_amt(&m, s);
        let _ = Vanilla.skill_dmg_taken_se(&m, s);
        let _ = Vanilla.melee_min_damage_mod_se(&m, s);
        let _ = Vanilla.melee_damage_mod_se(&m, s);
        let _ = Vanilla.critical_chance_bonus(&m, s);
        let _ = Vanilla.crit_dmg_mod(&m, s);
        assert_eq!(m.get_skill(s), 0);
    }
    assert_eq!(Vanilla.skill_dmg_amt(&m, 98), 7, "only the all-skills slot");
}

#[test]
fn level_and_heroic_tables_hold_past_the_stock_range() {
    let r = Rules::default();
    for level in [1, 79, 98, 105, 200, 255] {
        let m = Mob {
            level,
            class: 1,
            ..Mob::default()
        };
        let _ = Vanilla.get_ac_softcap(&m, &r);
        let _ = Vanilla.damage_table(&m, &r);
    }
}
