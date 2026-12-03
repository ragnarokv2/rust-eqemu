//! The archery and backstab parts of `Mob::CommonOutgoingHitSuccess`, `TryHeadShot`, `TryAssassinate`.
use eq_formulas::combat::{DamageHitInfo, OUT_ASSASSINATE, OUT_BOW_DOUBLE, OUT_HEADSHOT};
use eq_formulas::mob::{class, skill};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

/// every `int` draw returns `low` (a success), `high` when `fail`
struct Fixed(bool);
impl EqRandom for Fixed {
    fn int_range(&mut self, low: i32, high: i32) -> i32 {
        if self.0 { high } else { low }
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

fn hit(s: usize, dmg: i64) -> DamageHitInfo {
    DamageHitInfo {
        skill: s,
        damage_done: dmg,
        base_damage: dmg,
        ..Default::default()
    }
}

fn npc() -> Mob {
    Mob {
        is_npc: true,
        level: 40,
        bodytype: 1,
        ..Default::default()
    }
}

fn attacker(c: u8, level: u8) -> Mob {
    Mob {
        is_client: true,
        class: c,
        level,
        dex: 200,
        ..Default::default()
    }
}

#[test]
fn archery_is_halved_boosted_and_a_ranger_doubles_on_a_stationary_npc() {
    let (r, d) = (Rules::default(), npc());
    let mut a = attacker(class::RANGER, 60);
    a.aabonuses.more.archery_damage_modifier = 50;
    let mut h = hit(skill::ARCHERY, 101);
    Vanilla.outgoing_archery_backstab(&a, &r, &d, &mut h, &mut Fixed(true));
    // 101 / 2 = 50, +50% = 75, ranger 51+ on a stationary npc x2
    assert_eq!((h.damage_done, h.outgoing), (150, OUT_BOW_DOUBLE));
    // a moving target: no bonus (ArcheryBonusRequiresStationary)
    let mut d2 = npc();
    d2.moving = true;
    let mut h = hit(skill::ARCHERY, 101);
    Vanilla.outgoing_archery_backstab(&a, &r, &d2, &mut h, &mut Fixed(true));
    assert_eq!((h.damage_done, h.outgoing), (75, 0));
    // throwing is halved too, but a berserker's is not; nothing goes under 1
    let mut h = hit(skill::THROWING, 1);
    Vanilla.outgoing_archery_backstab(
        &attacker(class::ROGUE, 60),
        &r,
        &d,
        &mut h,
        &mut Fixed(true),
    );
    assert_eq!(h.damage_done, 1);
    let mut h = hit(skill::THROWING, 100);
    Vanilla.outgoing_archery_backstab(
        &attacker(class::BERSERKER, 60),
        &r,
        &d,
        &mut h,
        &mut Fixed(true),
    );
    assert_eq!(h.damage_done, 100);
}

#[test]
fn headshot_needs_the_target_a_humanoid_and_the_level() {
    let r = Rules::default();
    let mut a = attacker(class::RANGER, 60);
    a.target_is_defender = true;
    a.aabonuses.more.head_shot = [0, 3000];
    a.aabonuses.more.hs_level = [50, 0];
    let mut h = hit(skill::ARCHERY, 100);
    let e = Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!((h.damage_done, h.outgoing, e), (3000, OUT_HEADSHOT, 0));
    // not humanoid, too high a level, not the target: an ordinary hit
    let mut animal = npc();
    animal.bodytype = 21;
    let mut high = npc();
    high.level = 51;
    for d in [&animal, &high] {
        let mut h = hit(skill::ARCHERY, 100);
        Vanilla.outgoing_archery_backstab(&a, &r, d, &mut h, &mut Fixed(false));
        assert_ne!(h.damage_done, 3000);
    }
    a.target_is_defender = false;
    let mut h = hit(skill::ARCHERY, 100);
    Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!(h.outgoing & OUT_HEADSHOT, 0);
}

#[test]
fn backstab_minimum_chaotic_stab_and_assassinate() {
    let r = Rules::default();
    for (level, mincap) in [(3, 7), (30, 30), (55, 82), (60, 120)] {
        let a = attacker(class::ROGUE, level);
        let mut h = hit(skill::BACKSTAB, 10);
        let e = Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(true));
        assert_eq!((e, h.damage_done), (mincap, 10));
    }
    // a chaotic stab does the minimum itself
    let mut a = attacker(class::ROGUE, 60);
    a.chaotic_stab = true;
    let mut h = hit(skill::BACKSTAB, 500);
    Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(true));
    assert_eq!(h.damage_done, 120);
    // assassinate: level 60+, an AA level, a humanoid
    let mut a = attacker(class::ROGUE, 60);
    a.aabonuses.more.assassinate = [0, 32000];
    a.aabonuses.more.assassinate_level = [55, 0];
    let mut h = hit(skill::BACKSTAB, 500);
    Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!((h.damage_done, h.outgoing), (32000, OUT_ASSASSINATE));
    a.level = 59;
    let mut h = hit(skill::BACKSTAB, 500);
    Vanilla.outgoing_archery_backstab(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!(h.outgoing, 0);
}

#[test]
fn deadly_strike_tries_assassinate_first() {
    use eq_formulas::combat::DEADLY_STRIKE_MSG;
    let r = Rules::default();
    let mut a = attacker(class::ROGUE, 60);
    a.behind = true;
    // every draw is the lowest: the crit, the deadly strike chance and the assassinate chance all pass
    let mut h = hit(skill::THROWING, 100);
    Vanilla.try_critical_hit(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!((h.damage_done, h.critical_type), (356, DEADLY_STRIKE_MSG));
    // with an AA assassinate the deadly strike does the assassinate damage (and no deadly strike message)
    a.aabonuses.more.assassinate = [0, 32000];
    a.aabonuses.more.assassinate_level = [55, 0];
    let mut h = hit(skill::THROWING, 100);
    Vanilla.try_critical_hit(&a, &r, &npc(), &mut h, &mut Fixed(false));
    assert_eq!((h.damage_done, h.critical_type), (32000, 0));
}
