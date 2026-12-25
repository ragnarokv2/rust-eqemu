use super::*;

/// The roll that decides whether a hit or a step breaks a cast reads Channeling (13), as spells.cpp does;
/// it read slot 18, which is Divination.
/// An instant AA (a bard's 0 cast time AA): DoCastingChecksOnCaster stops it when silenced (a spell),
/// under amnesia (a discipline) or feared, and the caster is told.
#[tokio::test]
async fn an_instant_aa_runs_the_caster_checks() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let entry = Arc::new(crate::spell_effects::tests::spell(4400, 0, 0, 0, false));
    let told = |s: &mut Server, id: u32| {
        let c = s.entity.clients.get_mut(&client).unwrap();
        let hit = c.outbox.iter().any(|(_, b)| {
            b.len() >= 8 && (b[0..4] == id.to_le_bytes() || b[4..8] == id.to_le_bytes())
        });
        c.outbox.clear();
        hit
    };
    s.entity.clients.get_mut(&client).unwrap().buffs.silenced = true;
    assert!(
        !s.instant_aa_cast(client, entry.clone(), npc, 1, (0, 0))
            .await
    );
    assert!(told(&mut s, 207), "SILENCED_STRING");
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.buffs.silenced = false;
    c.buffs.feared = true;
    assert!(
        !s.instant_aa_cast(client, entry.clone(), npc, 1, (0, 0))
            .await
    );
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.buffs.feared = false;
    c.buffs.amnesiac = true;
    let mut disc = crate::spell_effects::tests::spell(4401, 0, 0, 0, false);
    disc.extra.ints.is_discipline = 1;
    let disc = Arc::new(disc);
    s.spells.insert_for_test((*disc).clone());
    if s.rules.f().is_discipline(disc.id, &disc.formula) {
        assert!(!s.instant_aa_cast(client, disc, npc, 1, (0, 0)).await);
        assert!(told(&mut s, 5806), "MELEE_SILENCE");
    }
}

#[test]
fn the_interrupt_roll_reads_the_channeling_skill() {
    assert_eq!(eq_formulas::mob::skill::CHANNELING, 13);
    assert_eq!(eq_formulas::mob::skill::DEFENSE, 15);
}

/// Mastery of the Past (SE 265): a spell of a lower class level than the bonus never fizzles.
#[test]
fn a_casting_level_bonus_lowers_the_fizzle_chance() {
    use crate::random::Scripted;
    let rules = crate::rules::Rules::default();
    let mut mob = Mob {
        class: 6,
        level: 1,
        ..Default::default()
    };
    let mut entry = SpellData::from_row(Default::default(), 1);
    entry.formula.classes = [60; 16];
    entry.difficulty = 255;
    // the chance to fizzle is 95 % (a roll of 50 fizzles) until SE_CastingLevel (112) takes it to 1 %
    let roll = |mob: &Mob| {
        passes_fizzle(
            mob,
            &entry,
            &rules,
            &mut FormulaRandom(&mut Scripted::new(&[50.0])),
            0,
            0,
        )
    };
    assert!(!roll(&mob));
    mob.spellbonuses.more.adjusted_casting_skill = 1000;
    assert!(roll(&mob));
}

/// Client::CheckFizzle: Spell Casting Mastery (AA 83) makes the specialization skill count 5 / 15 / 30 %
/// more. Here a specialization of 100 gives a fizzle chance of 14.9 %, rank 3 (130) 13.25 %: a roll of 14
/// fizzles without the AA and passes with it. Before, the AA changed nothing.
#[test]
fn spell_casting_mastery_raises_the_specialization_in_the_fizzle_check() {
    use crate::random::Scripted;
    let rules = crate::rules::Rules::default();
    let mut mob = Mob {
        class: 1,
        level: 1,
        ..Default::default()
    };
    mob.skill[43] = 100;
    let mut entry = SpellData::from_row(Default::default(), 1);
    entry.formula.classes = [60; 16];
    entry.formula.skill = 4;
    entry.difficulty = -242;
    let roll = |mastery| {
        passes_fizzle(
            &mob,
            &entry,
            &rules,
            &mut FormulaRandom(&mut Scripted::new(&[90.0, 14.0])),
            0,
            mastery,
        )
    };
    assert!(!roll(0));
    assert!(roll(3));
}

#[test]
fn mastery_of_the_past_stops_fizzles() {
    use crate::random::Scripted;
    let rules = crate::rules::Rules::default();
    let mob = Mob {
        class: 6,
        level: 1,
        ..Default::default()
    };
    let mut entry = SpellData::from_row(Default::default(), 1);
    entry.formula.classes = [60; 16];
    entry.difficulty = 255;
    // a roll of 0 fizzles (the chance is at least 1 %); the mastery level 61 beats the spell's level 60
    let roll = |lvl| {
        passes_fizzle(
            &mob,
            &entry,
            &rules,
            &mut FormulaRandom(&mut Scripted::new(&[0.0, 0.0])),
            lvl,
            0,
        )
    };
    assert!(!roll(0));
    assert!(!roll(60));
    assert!(roll(61));
    // a class id that is no player class has no level in the spell: the check runs with 255
    for class in [0u8, 17, 41, 255] {
        let odd = Mob {
            class,
            level: 1,
            ..Default::default()
        };
        assert!(!passes_fizzle(
            &odd,
            &entry,
            &rules,
            &mut FormulaRandom(&mut Scripted::new(&[0.0, 0.0])),
            61,
            0,
        ));
    }
}

#[test]
fn moving_and_taking_hits_reduce_concentration() {
    assert_eq!(interrupt_chance([0.0; 4], [0.0; 4], 200, 0, 0), None);
    // ChannelChance bonuses scale the chance before the distance penalty: (80 - 2) * 150 %
    assert_eq!(
        interrupt_chance([0.0; 4], [0.0; 4], 200, 1, 50),
        Some(78.0 * 1.5)
    );
    assert_eq!(
        interrupt_chance([0.0; 4], [1.0, 0.0, 0.0, 0.0], 200, 2, 0),
        Some(51.0)
    );
    assert_eq!(
        interrupt_chance([0.0; 4], [5.0, 0.0, 0.0, 0.0], 200, 0, 0),
        Some(0.0)
    );
    assert_eq!(
        interrupt_chance([-2.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], 200, 0, 0),
        Some(80.0)
    );
}
