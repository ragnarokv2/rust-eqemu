//! Spell formulas and resist chances; every expected number is worked out by hand from the C++
//! (zone/spell_effects.cpp, zone/spells.cpp, common/spdat.cpp at 1d9cb5c).

use eq_formulas::mob::special;
use eq_formulas::spells::{ResistOptions, Spell, focus, se};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

/// The resist roll (`Int(0, 200)`, or up to the soft cap) is the given value; percent rolls miss.
struct Fixed(i32);

impl EqRandom for Fixed {
    fn int_range(&mut self, _: i32, high: i32) -> i32 {
        if high == 99 { 99 } else { self.0 }
    }
    fn real_range(&mut self, _: f64, _: f64) -> f64 {
        0.0
    }
}

fn value(formula: u32, base: i64, max: i64, level: i32, tics: i32) -> (i64, bool) {
    // formula 200 with 20 tics of duration: a buff that lasts 20 tics
    let spell = Spell {
        buff_duration_formula: 200,
        buff_duration: 20,
        ..Spell::default()
    };
    let e = Vanilla.calc_spell_effect_value_formula(
        &Mob::default(),
        formula,
        base,
        max,
        level,
        &spell,
        tics,
        &mut Fixed(0),
    );
    (e.value, e.degenerating)
}

#[test]
fn effect_value_by_formula() {
    // formula, base, max, caster level, value
    #[rustfmt::skip]
    let table = [
        (60, 250, 0, 60, 2), (70, 250, 0, 60, 2), (0, 10, 0, 60, 10), (100, 10, 0, 60, 10),
        (101, 10, 0, 60, 40), (102, 10, 0, 60, 70), (103, 10, 0, 60, 130), (104, 10, 0, 60, 190),
        (105, 10, 0, 60, 250), (109, 10, 0, 60, 25), (110, 10, 0, 60, 20), (111, 10, 0, 60, 274),
        (112, 10, 0, 60, 298), (113, 10, 0, 60, 270), (114, 10, 0, 60, 250),
        (115, 10, 0, 60, 325), (116, 10, 0, 60, 370), (117, 10, 0, 60, 348), (118, 10, 0, 60, 330),
        (115, 10, 0, 10, 10), (116, 10, 0, 10, 10), (117, 10, 0, 10, 10), (118, 10, 0, 10, 10),
        (119, 10, 0, 60, 17), (121, 10, 0, 60, 30),
        (124, 10, 0, 60, 20), (125, 10, 0, 60, 30), (126, 10, 0, 60, 40), (127, 10, 0, 60, 50),
        (128, 10, 0, 60, 60), (129, 10, 0, 60, 110), (130, 10, 0, 60, 160), (131, 10, 0, 60, 210),
        (132, 10, 0, 60, 260), (124, 10, 0, 40, 10), (132, 10, 0, 40, 10),
        (139, 10, 0, 60, 25), (139, 10, 0, 20, 10), (140, 10, 0, 60, 40), (141, 10, 0, 60, 55),
        (142, 10, 0, 60, 70), (143, 10, 0, 60, 55), (144, 10, 0, 60, 1010),
        (201, 10, 77, 60, 77), (203, 10, 77, 60, 77),
        (5, 10, 0, 60, 310), (2005, 3, 0, 10, 153), (2000, 3, 0, 10, 3),
        (1000, 10, 0, 60, 0), (1999, 10, 0, 60, 0), (2651, 10, 0, 60, 0),
        // max equal to base counts up; max below base counts down
        (110, 10, 10, 60, 10), (102, 100, 50, 10, 50),
        // a negative base gives a negative value, whichever way it grows
        (102, -10, 50, 20, -30), (102, -10, -50, 20, -30), (102, -10, -25, 20, -25),
    ];
    for (formula, base, max, level, want) in table {
        let got = value(formula, base, max, level, 11).0;
        assert_eq!(
            got, want,
            "formula {formula} base {base} max {max} level {level}"
        );
    }
}

#[test]
fn effect_value_of_a_fading_buff() {
    // 11 tics left of 20: 10 tics gone
    for (formula, want) in [(107, 190), (108, 180), (120, 150), (122, 80), (1003, 170)] {
        assert_eq!(
            value(formula, 200, 0, 60, 11),
            (want, true),
            "formula {formula}"
        );
    }
    assert_eq!(value(107, 200, 0, 60, 0).0, 180);
    assert_eq!(value(107, 200, 0, 60, 25).0, 200);
}

#[test]
fn effect_value_by_health() {
    let at = |formula, hp_ratio, current_hp| {
        let mob = Mob {
            hp_ratio,
            current_hp,
            max_hp: 1000,
            ..Mob::default()
        };
        Vanilla
            .calc_spell_effect_value_formula(
                &mob,
                formula,
                200,
                0,
                60,
                &Spell::default(),
                0,
                &mut Fixed(0),
            )
            .value
    };
    assert_eq!(at(137, 25.0, 250), 150);
    assert_eq!(at(138, 25.0, 250), -100);
    assert_eq!(at(138, 50.0, 500), -200);
    assert_eq!(at(138, 60.0, 600), -200);
}

#[test]
fn buff_duration_by_formula() {
    // formula, level, duration cap (0 = none), tics
    for (formula, level, cap, want) in [
        (1, 3, 0, 1),
        (1, 4, 0, 2),
        (2, 3, 0, 6),
        (2, 4, 0, 7),
        (12, 7, 0, 1),
        (12, 8, 0, 2),
        (7, 40, 0, 40),
        (7, 40, 30, 30),
        (7, 40, 50, 40),
        (11, 10, 0, 390),
        (199, 10, 5, 0),
        (200, 10, 0, 200),
    ] {
        let got = Vanilla.calc_buff_duration_formula(level, formula, cap);
        assert_eq!(got, want, "formula {formula} level {level} cap {cap}");
    }
}

#[test]
fn physical_resist_level_mod() {
    // level difference, caster level, modifier
    for (diff, caster, want) in [
        (0, 50, 0),
        (-4, 50, -8),
        (3, 12, 4),
        (4, 12, 88),
        (3, 13, 4),
        (4, 13, 88),
        (10, 40, 50),
        (11, 40, 242),
        (14, 80, 98),
        (15, 80, 330),
    ] {
        assert_eq!(
            Vanilla.resist_physical(diff, caster),
            want,
            "{diff} {caster}"
        );
    }
}

fn magic() -> Spell {
    Spell {
        valid: true,
        resist_type: 1,
        no_partial_resist: true,
        ..Spell::default()
    }
}

fn effect(effect: i32) -> Spell {
    let mut s = magic();
    s.effect_id = [se::BLANK; 12];
    s.effect_id[0] = effect;
    s
}

/// A nuke: hitpoints with a negative base.
fn nuke() -> Spell {
    let mut s = effect(se::CURRENT_HP);
    s.base_value[0] = -100;
    s
}

fn mob(level: u8, mr: i32) -> Mob {
    Mob {
        level,
        mr,
        cha: 0,
        ..Mob::default()
    }
}
fn client(level: u8, mr: i32) -> Mob {
    Mob {
        is_client: true,
        ..mob(level, mr)
    }
}
fn npc(level: u8, mr: i32) -> Mob {
    Mob {
        is_npc: true,
        ..mob(level, mr)
    }
}

fn resist(target: &Mob, caster: &Mob, s: &Spell, o: ResistOptions, r: &Rules, roll: i32) -> f32 {
    Vanilla.resist_spell(
        target,
        r,
        s.resist_type as u8,
        1000,
        s,
        Some(caster),
        None,
        o,
        &mut Fixed(roll),
    )
}

/// The resist chance: the highest roll that still resists a spell without partial resists.
fn chance_with(target: &Mob, caster: &Mob, s: &Spell, o: ResistOptions, r: &Rules) -> i32 {
    (-2000..2000)
        .find(|&roll| resist(target, caster, s, o, r, roll) == 100.0)
        .expect("lands on a high roll")
        - 1
}
fn chance(target: &Mob, caster: &Mob, s: &Spell) -> i32 {
    chance_with(
        target,
        caster,
        s,
        ResistOptions::default(),
        &Rules::default(),
    )
}

#[test]
fn resist_level_modifier() {
    let s = magic();
    // target, caster level, chance with no resists
    for (target, caster, want) in [
        (npc(70, 0), 50, 128),
        (npc(70, 0), 70, 0),
        (npc(67, 0), 60, 18),
        (client(21, 0), 1, 112),
        (client(20, 0), 1, 180),
        (npc(40, 0), 55, -40),
        (npc(40, 0), 19, 1000),
        (npc(40, 0), 20, 200),
        (mob(40, 0), 50, -50),
    ] {
        let got = chance(&target, &mob(caster, 0), &s);
        assert_eq!(got, want, "target {} caster {caster}", target.level);
    }
    // damage spells add twice the level difference against NPCs of level 17 and up
    for (level, caster, want) in [
        (16, 11, 12),
        (17, 12, 22),
        (30, 25, 22),
        (67, 60, 30),
        (70, 50, 160),
        (70, 70, 0),
    ] {
        let got = chance(&npc(level, 0), &mob(caster, 0), &nuke());
        assert_eq!(got, want, "target {level} caster {caster}");
    }
}

#[test]
fn resist_modifiers_and_caps() {
    let (t, c) = (mob(50, 100), mob(50, 0));
    assert_eq!(chance(&t, &c, &magic()), 100);
    let s = Spell {
        resist_difficulty: -30,
        pvp_resist_base: -60,
        ..magic()
    };
    assert_eq!(chance(&t, &c, &s), 70);
    assert_eq!(chance(&client(50, 100), &client(50, 0), &s), 40);
    let override_with = ResistOptions {
        use_resist_override: true,
        resist_override: 25,
        ..ResistOptions::default()
    };
    assert_eq!(
        chance_with(&t, &c, &s, override_with, &Rules::default()),
        125
    );

    let mut caster = c.clone();
    caster.focus[focus::RESIST_RATE] = 5;
    assert_eq!(chance(&t, &caster, &magic()), 90);
    let mut target = t.clone();
    target.focus[focus::FC_RESIST_INCOMING] = 7;
    assert_eq!(chance(&target, &c, &magic()), 93);
    let mut caster = c.clone();
    caster.special[special::CASTING_RESIST_DIFFICULTY] = 1;
    caster.special_param[special::CASTING_RESIST_DIFFICULTY][0] = -30;
    assert_eq!(chance(&t, &caster, &magic()), 70);

    let capped = Spell {
        max_resist: 80,
        ..magic()
    };
    assert_eq!(chance(&t, &c, &capped), 80);
    let floored = Spell {
        min_resist: 130,
        ..magic()
    };
    assert_eq!(chance(&t, &c, &floored), 130);

    let tick = ResistOptions {
        charm_tick: true,
        ..ResistOptions::default()
    };
    let root = ResistOptions {
        is_root: true,
        ..ResistOptions::default()
    };
    let none = mob(50, 0);
    for o in [tick, root] {
        assert_eq!(chance_with(&none, &c, &magic(), o, &Rules::default()), 12);
        assert_eq!(chance_with(&t, &c, &magic(), o, &Rules::default()), 100);
    }

    let soft = Rules {
        spells_enable_resist_soft_cap: true,
        ..Rules::default()
    };
    // cap 255, plus 10 for every target level above 60
    for (level, mr, want) in [
        (60, 400, 255),
        (61, 400, 265),
        (70, 300, 300),
        (70, 400, 355),
    ] {
        let got = chance_with(
            &client(level, mr),
            &mob(level, 0),
            &magic(),
            ResistOptions::default(),
            &soft,
        );
        assert_eq!(got, want, "level {level} mr {mr}");
    }
}

#[test]
fn resist_by_charisma() {
    let charisma = ResistOptions {
        charisma_check: true,
        ..ResistOptions::default()
    };
    let t = mob(50, 100);
    let with = |cha, s: &Spell| {
        let caster = Mob { cha, ..mob(50, 0) };
        chance_with(&t, &caster, s, charisma, &Rules::default())
    };
    for (cha, want) in [(45, 118), (74, 100), (75, 100), (175, 90), (300, 82)] {
        assert_eq!(with(cha, &magic()), want, "cha {cha}");
    }
    for (cha, want) in [(50, 80), (100, 100), (180, 110), (255, 119), (300, 100)] {
        assert_eq!(with(cha, &effect(se::FEAR)), want, "fear, cha {cha}");
    }
    let undead = Spell {
        target_type: 10,
        ..effect(se::FEAR)
    };
    assert_eq!(with(175, &undead), 90);
    // a lull uses a flat 15 except on the charisma check
    assert_eq!(chance(&t, &mob(50, 0), &effect(se::HARMONY)), 15);
    assert_eq!(with(75, &effect(se::HARMONY)), 100);
}

#[test]
fn partial_resists() {
    let partial = Spell {
        no_partial_resist: false,
        ..nuke()
    };
    let land = |t: &Mob, c: &Mob, roll| {
        resist(
            t,
            c,
            &partial,
            ResistOptions::default(),
            &Rules::default(),
            roll,
        )
    };
    // chance 150: 150 * (150 - roll) / 150 percent is lost
    let (t, c) = (mob(50, 150), mob(50, 0));
    for (roll, want) in [
        (151, 100.0),
        (150, 100.0),
        (100, 50.0),
        (51, 1.0),
        (50, 0.0),
    ] {
        assert_eq!(land(&t, &c, roll), want, "roll {roll}");
    }
    // against an NPC the levels shift the lost part; chance 150 and roll 100 in every row
    for (level, caster, mr, want) in [
        (30, 30, 150, 45.0),
        (14, 14, 150, 55.0),
        (15, 15, 150, 50.0),
        (20, 19, 148, 45.0),
        (16, 15, 150, 50.0),
        (17, 16, 148, 45.0),
        (30, 50, 230, 50.0),
    ] {
        let got = land(&npc(level, mr), &mob(caster, 0), 100);
        assert_eq!(got, want, "npc {level} caster {caster}");
    }
    // an NPC 20 levels below its target loses 1.5 percent per level more
    let caster = Mob {
        is_npc: true,
        ..mob(30, 0)
    };
    assert_eq!(land(&mob(50, -50), &caster, 100), 20.0);
    let caster = Mob {
        is_npc: true,
        ..mob(31, 0)
    };
    assert_eq!(land(&mob(50, -30), &caster, 100), 50.0);
}

#[test]
fn spell_kinds() {
    let v = &Vanilla;
    for (id, want) in [(88, true), (2821, true), (2774, true), (89, false)] {
        assert_eq!(v.is_harm_touch_spell(id), want, "{id}");
    }
    assert!(v.is_dispel_spell(1000, &effect(se::CANCEL_MAGIC)));
    assert!(v.is_dispel_spell(1000, &effect(se::DISPEL_BENEFICIAL)));
    assert!(!v.is_dispel_spell(1000, &nuke()));

    assert!(v.is_pure_nuke_spell(1000, &nuke()));
    let lasting = Spell {
        buff_duration: 1,
        ..nuke()
    };
    let mut two_effects = nuke();
    two_effects.effect_id[1] = se::FEAR;
    let mut heal = nuke();
    heal.base_value[0] = 100;
    let invalid = Spell {
        valid: false,
        ..nuke()
    };
    for s in [lasting, two_effects, heal, invalid, effect(se::FEAR)] {
        assert!(!v.is_pure_nuke_spell(1000, &s));
    }
}

/// spdat.cpp: `IsBlankSpellEffect` (CHA with base 0 and formula 100 is a spacer), `IsLifetapSpell` and `IsDamageSpell`
#[test]
fn spacer_lifetap_and_damage_spells() {
    let v = &Vanilla;
    let mut spacer = effect(se::CHA);
    spacer.formula[0] = 100;
    assert!(v.is_blank_spell_effect(1000, &spacer, 0));
    let mut charisma = spacer.clone();
    charisma.base_value[0] = 1;
    assert!(!v.is_blank_spell_effect(1000, &charisma, 0));
    spacer.formula[0] = 101;
    assert!(!v.is_blank_spell_effect(1000, &spacer, 0));

    // ST_Tap, ST_TargetAETap, and Ancient Lifebane (2115) whatever its target type
    let tap = |target_type| Spell {
        target_type,
        ..nuke()
    };
    for s in [tap(13), tap(20)] {
        assert!(v.is_lifetap_spell(1000, &s));
        assert!(!v.is_damage_spell(1000, &s));
    }
    assert!(v.is_lifetap_spell(2115, &nuke()));
    assert!(!v.is_lifetap_spell(1000, &nuke()));

    assert!(v.is_damage_spell(1000, &nuke()));
    let mut once = nuke();
    once.effect_id[0] = se::CURRENT_HP_ONCE;
    assert!(v.is_damage_spell(1000, &once));
    let mut heal = nuke();
    heal.base_value[0] = 100;
    assert!(!v.is_damage_spell(1000, &heal));
}

#[test]
fn npc_physical_resist_and_the_last_effect_resist_slot() {
    let target = Mob {
        phr: 30,
        ..npc(50, 0)
    };
    assert_eq!(Vanilla.get_resist(&target, 8), 30);
    let target = Mob {
        is_npc: false,
        ..target
    };
    assert_eq!(Vanilla.get_resist(&target, 8), 0);

    // the twelfth pair of (effect, chance); the gate reads only the first chance
    let mut m = mob(50, 0);
    m.aabonuses.se_resist[1] = 1;
    m.aabonuses.se_resist[22] = se::FEAR;
    m.aabonuses.se_resist[23] = 100;
    assert!(Vanilla.try_spell_effect_resist(&m, 1000, &effect(se::FEAR), &mut Fixed(0)));
}

#[test]
fn resist_chance_of_zero_and_soft_cap_with_a_modifier() {
    // spells.cpp: a chance of 0 is raised to 1 before the partial division, so a roll of 0 is a full resist
    let partial = Spell {
        no_partial_resist: false,
        ..nuke()
    };
    let got = resist(
        &mob(50, 0),
        &mob(50, 0),
        &partial,
        ResistOptions::default(),
        &Rules::default(),
        0,
    );
    assert_eq!(got, 0.0);

    let soft = Rules {
        spells_enable_resist_soft_cap: true,
        ..Rules::default()
    };
    let s = Spell {
        resist_difficulty: -30,
        ..magic()
    };
    let got = chance_with(
        &mob(60, 270),
        &mob(60, 0),
        &s,
        ResistOptions::default(),
        &soft,
    );
    assert_eq!(got, 240);
}

/// effects.cpp `GetActSpellCost`
#[test]
fn spell_cost_frenzied_devastation_and_clairvoyance() {
    let cost = |m: &Mob, s: &Spell| Vanilla.act_spell_cost(m, 1000, s, 100, false, &mut Fixed(50));
    let mut m = mob(60, 0);
    assert_eq!(cost(&m, &nuke()), 100);
    m.aabonuses.frenzied_devastation = 1;
    assert_eq!(cost(&m, &nuke()), 200);
    assert_eq!(cost(&m, &effect(se::FEAR)), 100);

    // clairvoyance 40 and a draw of 50 give 20 mana back, for spells within 5 levels of the caster
    let mut m = Mob {
        class: 5,
        ..mob(60, 0)
    };
    m.itembonuses.clairvoyance = 40;
    let mut s = magic();
    s.classes[4] = 55;
    assert_eq!(cost(&m, &s), 80);
    s.classes[4] = 54;
    assert_eq!(cost(&m, &s), 100);
}

/// bot.cpp:5830 `Bot::GetActSpellDuration`
#[test]
fn bot_spell_duration() {
    let mut m = Mob {
        is_bot: true,
        bot_aa_dur_increase: 20,
        bot_aa_dur_tics: 2,
        ..mob(60, 0)
    };
    m.focus[focus::SPELL_DURATION] = 50;
    m.focus[focus::SPELL_DUR_BY_TIC] = 3;
    assert_eq!(Vanilla.act_spell_duration(&m, 1000, &magic(), 40), 73);
}

/// effects.cpp `GetExtraSpellAmt`: no cast time at all, and the 7 second edge
#[test]
fn extra_spell_amt_cast_time_edges() {
    let at = |cast_time| {
        let s = Spell {
            cast_time,
            ..magic()
        };
        Vanilla.extra_spell_amt(&Rules::default(), &s, 1000, -10_000)
    };
    assert_eq!(at(0), 0);
    assert_eq!(at(7000), 1000);
}
