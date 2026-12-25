//! `Mob::AvoidDamage`, `TryHeadShot`, `TryAssassinate`, `TryFinishingBlow`: expected numbers worked from the C++
//! (zone/attack.cpp, zone/special_attacks.cpp).
use eq_formulas::combat::{
    DMG_BLOCKED, DMG_DODGED, DMG_PARRIED, DMG_RIPOSTED, DamageHitInfo, SLOT_PRIMARY, SLOT_RANGE,
    SLOT_SECONDARY,
};
use eq_formulas::mob::{skill, special};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

/// every `int` draw returns this value, so `roll(c)` succeeds exactly when it is under `c`
struct Draw(i32);
impl EqRandom for Draw {
    fn int_range(&mut self, _low: i32, _high: i32) -> i32 {
        self.0
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

/// what `m` does to a frontal primary-hand hit, with every roll drawing `draw`
fn outcome(m: &Mob, attacker: &Mob, hand: i32, draw: i32) -> i64 {
    let mut hit = DamageHitInfo {
        hand,
        damage_done: 10,
        ..Default::default()
    };
    Vanilla.avoid_damage(
        m,
        &Rules::default(),
        &mut attacker.clone(),
        &mut hit,
        &mut Draw(draw),
        &mut |_| {},
    );
    hit.damage_done
}

/// the roll's chance is exactly `chance`
#[track_caller]
fn chance_is(m: &Mob, attacker: &Mob, hand: i32, chance: i32, code: i64) {
    assert_eq!(
        outcome(m, attacker, hand, chance - 1),
        code,
        "under {chance}"
    );
    assert_eq!(outcome(m, attacker, hand, chance), 10, "at {chance}");
}

/// an npc with one of the four avoidance skills, so only that check can succeed
fn npc_with(s: usize, value: u16) -> Mob {
    let mut m = Mob {
        is_npc: true,
        ..Default::default()
    };
    m.skill[s] = value;
    m
}

#[test]
fn each_avoidance_skill_has_its_own_divisor() {
    let a = Mob::default();
    // (skill, result, divisor): (500 + 100) / divisor
    for (s, code, chance) in [
        (skill::RIPOSTE, DMG_RIPOSTED, 12),
        (skill::BLOCK, DMG_BLOCKED, 24),
        (skill::PARRY, DMG_PARRIED, 13),
        (skill::DODGE, DMG_DODGED, 13),
    ] {
        let mut m = npc_with(s, 500);
        chance_is(&m, &a, SLOT_PRIMARY, chance, code);
        // +50% from a spell: 900 / divisor
        match s {
            skill::RIPOSTE => m.spellbonuses.riposte_chance = 50,
            skill::BLOCK => m.spellbonuses.increase_block_chance = 50,
            skill::PARRY => m.spellbonuses.parry_chance = 50,
            _ => m.spellbonuses.dodge_chance = 50,
        }
        let boosted = match s {
            skill::RIPOSTE => 18,
            skill::BLOCK => 36,
            _ => 20,
        };
        chance_is(&m, &a, SLOT_PRIMARY, boosted, code);
        // heroic dexterity (agility for dodge) adds value / 25, less the attacker's heroic strikethrough
        m.itembonuses.heroic_dex = 250;
        m.itembonuses.heroic_agi = 250;
        let st = Mob {
            heroic_strikethrough: 4,
            ..Default::default()
        };
        chance_is(&m, &st, SLOT_PRIMARY, boosted + 10 - 4, code);
    }
}

#[test]
fn avoidance_special_abilities_scale_the_chance() {
    for (i, s, code, chance) in [
        (1, skill::RIPOSTE, DMG_RIPOSTED, 12),
        (2, skill::BLOCK, DMG_BLOCKED, 24),
        (3, skill::PARRY, DMG_PARRIED, 13),
        (4, skill::DODGE, DMG_DODGED, 13),
    ] {
        // param 0 (all) + param i (this one) percent: 10 + 15 = 25
        let mut a = Mob::default();
        a.special[special::COUNTER_AVOID_DAMAGE] = 1;
        a.special_param[special::COUNTER_AVOID_DAMAGE][0] = 10;
        a.special_param[special::COUNTER_AVOID_DAMAGE][i] = 15;
        // c -= c * 0.25, truncated on assignment
        let less = (chance as f32 - chance as f32 * 0.25) as i32;
        chance_is(&npc_with(s, 500), &a, SLOT_PRIMARY, less, code);
        let mut m = npc_with(s, 500);
        m.special[special::MODIFY_AVOID_DAMAGE] = 1;
        m.special_param[special::MODIFY_AVOID_DAMAGE][0] = 10;
        m.special_param[special::MODIFY_AVOID_DAMAGE][i] = 15;
        let more = (chance as f32 + chance as f32 * 0.25) as i32;
        chance_is(&m, &Mob::default(), SLOT_PRIMARY, more, code);
    }
}

#[test]
fn what_each_avoidance_needs() {
    let front = Mob::default();
    let behind = Mob {
        behind: true,
        ..Default::default()
    };
    // riposte: not the range slot, not from behind, and not an attacker that itself has a riposte bonus
    let r = npc_with(skill::RIPOSTE, 500);
    assert_eq!(outcome(&r, &front, SLOT_RANGE, 0), 10);
    assert_eq!(outcome(&r, &behind, SLOT_PRIMARY, 0), 10);
    let mut immune = Mob::default();
    immune.itembonuses.riposte_chance = 1;
    assert_eq!(outcome(&r, &immune, SLOT_PRIMARY, 0), 10);
    // offhand: 12 + 12 * -50 / 100 = 6
    let mut slip = npc_with(skill::RIPOSTE, 500);
    slip.aabonuses.offhand_riposte_fail = -50;
    chance_is(&slip, &front, SLOT_SECONDARY, 6, DMG_RIPOSTED);
    // parry: not the range slot, not from behind; dodge: from behind only a monk
    let p = npc_with(skill::PARRY, 500);
    assert_eq!(outcome(&p, &front, SLOT_RANGE, 0), 10);
    assert_eq!(outcome(&p, &behind, SLOT_PRIMARY, 0), 10);
    let mut d = npc_with(skill::DODGE, 500);
    assert_eq!(outcome(&d, &behind, SLOT_PRIMARY, 0), 10);
    d.class = eq_formulas::mob::class::MONK;
    assert_eq!(outcome(&d, &behind, SLOT_PRIMARY, 0), DMG_DODGED);
    // block: from the rear only when the block-behind roll passes
    let mut b = npc_with(skill::BLOCK, 500);
    assert_eq!(outcome(&b, &behind, SLOT_PRIMARY, 0), 10);
    b.aabonuses.block_behind = 1;
    assert_eq!(outcome(&b, &behind, SLOT_PRIMARY, 0), DMG_BLOCKED);
}

#[test]
fn shield_and_two_hand_blunt_blocks_use_the_bonus_as_the_chance() {
    let a = Mob::default();
    let mut counter = Mob::default();
    counter.special[special::COUNTER_AVOID_DAMAGE] = 1;
    counter.special_param[special::COUNTER_AVOID_DAMAGE][2] = 50;
    let mut s = Mob {
        is_npc: true,
        shield: true,
        ..Default::default()
    };
    s.aabonuses.shield_block = 10;
    s.spellbonuses.shield_block = 20;
    s.itembonuses.shield_block = 30;
    chance_is(&s, &a, SLOT_PRIMARY, 60, DMG_BLOCKED);
    chance_is(&s, &counter, SLOT_PRIMARY, 30, DMG_BLOCKED);
    let mut t = Mob {
        is_npc: true,
        two_hand_blunt: true,
        ..Default::default()
    };
    t.aabonuses.two_hand_blunt_block = 10;
    t.spellbonuses.two_hand_blunt_block = 20;
    t.itembonuses.two_hand_blunt_block = 30;
    chance_is(&t, &a, SLOT_PRIMARY, 60, DMG_BLOCKED);
    chance_is(&t, &counter, SLOT_PRIMARY, 30, DMG_BLOCKED);
}

fn defender() -> Mob {
    Mob {
        is_npc: true,
        level: 40,
        bodytype: 1,
        hp_ratio: 5.0,
        ..Default::default()
    }
}

#[test]
fn head_shot_and_assassinate_chance_and_damage() {
    let r = Rules::default();
    let d = defender();
    let mut a = Mob {
        is_client: true,
        level: 80,
        dex: 500,
        heroic_dex: 100,
        target_is_defender: true,
        ..Default::default()
    };
    a.aabonuses.more.head_shot = [1, 1000];
    a.spellbonuses.more.head_shot = [2, 200];
    a.itembonuses.more.head_shot = [3, 30];
    a.aabonuses.more.hs_level = [40, 200];
    // 100 * 500 / 4000 = 12, + 100 / 25 = 16, x10 = 160, x200% = 320, + 1 + 2 + 3
    let shot = |a: &Mob, draw| Vanilla.try_head_shot(a, &r, &d, skill::ARCHERY, &mut Draw(draw));
    assert_eq!((shot(&a, 326), shot(&a, 327)), (1230, 0));

    a.aabonuses.more.assassinate = [1, 1000];
    a.spellbonuses.more.assassinate = [2, 200];
    a.itembonuses.more.assassinate = [3, 30];
    a.aabonuses.more.assassinate_level = [40, 200];
    // backstab: heroic dexterity is not divided: 12 + 100 = 112, x10 x200% = 2240, + 6
    let kill = |a: &Mob, s, draw| Vanilla.try_assassinate(a, &r, &d, s, &mut Draw(draw));
    assert_eq!(kill(&a, skill::BACKSTAB, 2246), 1230);
    assert_eq!(kill(&a, skill::BACKSTAB, 2247), 0);
    // throwing: dex + 5, or 260 above 255
    a.dex = 255;
    assert_eq!(kill(&a, skill::THROWING, 266), 1230);
    assert_eq!(kill(&a, skill::THROWING, 267), 0);
    a.dex = 256;
    assert_eq!(kill(&a, skill::THROWING, 266), 1230);
    assert_eq!(kill(&a, skill::THROWING, 267), 0);
}

#[test]
fn finishing_blow_needs_low_health_level_and_the_roll() {
    let r = Rules::default();
    let mut a = Mob {
        is_client: true,
        ..Default::default()
    };
    a.aabonuses.finishing_blow = [100, 1000];
    a.spellbonuses.finishing_blow = [20, 200];
    a.itembonuses.finishing_blow = [3, 30];
    a.aabonuses.finishing_blow_lvl = [40, 0];
    let blow = |a: &Mob, d: &Mob, draw| {
        let mut damage = 1;
        let hit = Vanilla.try_finishing_blow(a, &r, d, &mut damage, &mut Draw(draw));
        (hit, damage)
    };
    let mut d = defender();
    assert_eq!(blow(&a, &d, 123), (true, 1230));
    assert_eq!(blow(&a, &d, 124), (false, 1));
    d.level = 41;
    assert_eq!(blow(&a, &d, 1), (false, 1));
    // under 10 percent, or the AA's limit in tenths of a percent
    d.level = 40;
    d.hp_ratio = 10.0;
    assert_eq!(blow(&a, &d, 1), (false, 1));
    a.spellbonuses.finishing_blow_lvl[1] = 200;
    assert_eq!(blow(&a, &d, 1), (true, 1230));
    // Combat:FinishingBlowOnlyWhenFleeing: a target that holds its ground is the only one finished
    let fleeing_rule = Rules {
        combat_finishing_blow_only_when_fleeing: true,
        ..Rules::default()
    };
    d.currently_fleeing = true;
    let mut damage = 1;
    assert!(!Vanilla.try_finishing_blow(&a, &fleeing_rule, &d, &mut damage, &mut Draw(1)));
}

#[test]
fn one_avoidance_parameter_alone_is_enough() {
    for (i, s, code, chance) in [
        (1, skill::RIPOSTE, DMG_RIPOSTED, 12),
        (2, skill::BLOCK, DMG_BLOCKED, 24),
        (3, skill::PARRY, DMG_PARRIED, 13),
        (4, skill::DODGE, DMG_DODGED, 13),
    ] {
        let less = (chance as f32 - chance as f32 * 0.25) as i32;
        let more = (chance as f32 + chance as f32 * 0.25) as i32;
        // only the "all" parameter, then only this kind's own
        for param in [0, i] {
            let mut a = Mob::default();
            a.special[special::COUNTER_AVOID_DAMAGE] = 1;
            a.special_param[special::COUNTER_AVOID_DAMAGE][param] = 25;
            chance_is(&npc_with(s, 500), &a, SLOT_PRIMARY, less, code);
            let mut m = npc_with(s, 500);
            m.special[special::MODIFY_AVOID_DAMAGE] = 1;
            m.special_param[special::MODIFY_AVOID_DAMAGE][param] = 25;
            chance_is(&m, &Mob::default(), SLOT_PRIMARY, more, code);
        }
    }
    // shield and two hand blunt blocks take the block parameters, added to the "all" one
    let mut shield = Mob {
        is_npc: true,
        shield: true,
        ..Default::default()
    };
    shield.aabonuses.shield_block = 60;
    let mut blunt = Mob {
        is_npc: true,
        two_hand_blunt: true,
        ..Default::default()
    };
    blunt.aabonuses.two_hand_blunt_block = 60;
    for (all, own) in [(50, 0), (0, 50), (20, 30)] {
        let mut a = Mob::default();
        a.special[special::COUNTER_AVOID_DAMAGE] = 1;
        a.special_param[special::COUNTER_AVOID_DAMAGE][0] = all;
        a.special_param[special::COUNTER_AVOID_DAMAGE][2] = own;
        chance_is(&shield, &a, SLOT_PRIMARY, 30, DMG_BLOCKED);
        chance_is(&blunt, &a, SLOT_PRIMARY, 30, DMG_BLOCKED);
    }
}

#[test]
fn a_full_chance_from_any_one_bonus_source_always_avoids() {
    type Set = fn(&mut eq_formulas::StatBonuses);
    let table: [(usize, i64, Set); 4] = [
        (skill::RIPOSTE, DMG_RIPOSTED, |b| b.riposte_chance = 10000),
        (skill::BLOCK, DMG_BLOCKED, |b| {
            b.increase_block_chance = 10000
        }),
        (skill::PARRY, DMG_PARRIED, |b| b.parry_chance = 10000),
        (skill::DODGE, DMG_DODGED, |b| b.dodge_chance = 10000),
    ];
    for (s, code, set) in table {
        for source in 0..3 {
            let mut m = npc_with(s, 1);
            set([&mut m.spellbonuses, &mut m.aabonuses, &mut m.itembonuses][source]);
            // a draw no percentage roll passes
            assert_eq!(
                outcome(&m, &Mob::default(), SLOT_PRIMARY, i32::MAX),
                code,
                "skill {s} source {source}"
            );
        }
    }
}
