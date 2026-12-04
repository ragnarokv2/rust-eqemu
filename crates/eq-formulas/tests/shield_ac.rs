//! The display AC delta of a shield, by hand from upstream 1d9cb5c (the live 14 / eq-bot `group5_shield_armor_class`
//! character: a level 65 human warrior, AGI 80 -> 105 and STR 85 -> 103 with Tactician's Shield (AC 65, AGI +25, STR
//! +18); the zone reported display AC 24 -> 134).
//!
//! `Mob::GetDisplayAC` (mob.h:252) is `1000 * (ACSum(true) + compute_defense()) / 847`. The shield changes:
//! - `ACSum` (attack.cpp:895): `ac += itembonuses.AC` (65), `ac = (ac * 4) / 3` (86), and, for AGI over 70,
//!   `ac += GetAGI() / 20` (80 / 20 = 4 -> 105 / 20 = 5: +1); the shield AC itself only raises the soft cap, which
//!   `skip_caps` leaves out;
//! - `compute_defense` (attack.cpp:246, `Combat:LegacyComputeDefense` false): `defense += (8000 * (GetAGI() - 40)) / 36000`
//!   (8 -> 14: +6).
//!
//! So the sum grows by 86 + 1 + 6 = 93, not by the 86 of the AC alone: (X + 93) * 1000 / 847 against X * 1000 / 847.

use eq_formulas::{Formulas, Mob, Rules, Vanilla};

fn warrior(ac: i32, agi: i32, str_: i32) -> Mob {
    let mut m = Mob {
        is_client: true,
        level: 65,
        class: 1,
        race: 1,
        base_race: 1,
        agi,
        str: str_,
        ..Mob::default()
    };
    m.itembonuses.ac = ac;
    m
}

fn display_ac(m: &Mob, r: &Rules) -> (i32, i32, i32) {
    let sum = Vanilla.ac_sum(m, r, true);
    let def = Vanilla.compute_defense(m, r);
    (sum, def, 1000 * (sum + def) / 847)
}

#[test]
fn a_shield_adds_its_ac_and_its_agi_to_the_display_ac() {
    let r = Rules::default();
    let (sum0, def0, disp0) = display_ac(&warrior(0, 80, 85), &r);
    let (sum1, def1, disp1) = display_ac(&warrior(65, 105, 103), &r);
    // ACSum: 65 * 4 / 3 = 86, and AGI / 20 goes from 4 to 5
    assert_eq!(sum1 - sum0, 86 + 1);
    // compute_defense: (8000 * 65) / 36000 = 14 against (8000 * 40) / 36000 = 8
    assert_eq!(def1 - def0, 6);
    // the sum of both, over 0.847
    assert_eq!(1000 * (sum0 + def0 + 93) / 847, disp1);
    // 93 * 1000 / 847 = 109.8: the delta is 109 or 110 by the floor (110 in the live run), not the 101 of 86 alone
    assert!((109..=110).contains(&(disp1 - disp0)), "{}", disp1 - disp0);
}
