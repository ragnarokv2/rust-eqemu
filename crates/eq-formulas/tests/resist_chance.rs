//! The odds `Mob::ResistSpell` gives a level 65 client with real resists against Tjudawos the Ancient's
//! nuke (PEQ npc_types 128043: level 70, npc_spells 112 -> spell 2390 "Crumbling Earth Breath":
//! resisttype 1 magic, ResistDiff -300, MaxResist 190), worked out from spells.cpp by hand.

use eq_formulas::spells::{ResistOptions, Spell};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

/// The roll of `Random::Int(0, 200)` is the given value; every other draw is 0.
struct Fixed(i32);

impl EqRandom for Fixed {
    fn int_range(&mut self, _: i32, _: i32) -> i32 {
        self.0
    }
    fn real_range(&mut self, _: f64, _: f64) -> f64 {
        0.0
    }
}

/// How many of the 201 rolls land the spell in full (effectiveness 100) on a level 65 client holding `mr`.
fn landing_rolls(mr: i32, resist_difficulty: i16, max_resist: i32) -> usize {
    let spell = Spell {
        valid: true,
        detrimental: true,
        resist_type: 1,
        resist_difficulty,
        max_resist,
        ..Spell::default()
    };
    let client = Mob {
        is_client: true,
        level: 65,
        mr,
        ..Mob::default()
    };
    let npc = Mob {
        is_npc: true,
        level: 70,
        ..Mob::default()
    };
    (0..=200)
        .filter(|&roll| {
            let e = Vanilla.resist_spell(
                &client,
                &Rules::default(),
                1,
                2390,
                &spell,
                Some(&npc),
                None,
                ResistOptions::default(),
                &mut Fixed(roll),
            );
            e == 100.0
        })
        .count()
}

/// Level 70 NPC on a level 65 client: level_mod = -(5*5/2) = -12. Tjudawos' nuke has ResistDiff -300, so
/// the chance is -12 - 300 + MR: negative at 25 MR and at 240 MR (the stats window's 25 + 215), it lands
/// on every roll either way. A nuke with ResistDiff 0 and the same MaxResist 190: MR 25 gives chance 13
/// (lands on the 187 rolls above it), MR 240 gives 228, capped at 190 (lands on the 10 rolls above it).
/// Before, the server held MR 25 for that client (item resists were dropped) and the second case read 187.
#[test]
fn a_level_65_client_with_240_magic_resist_against_a_level_70_npc_nuke() {
    assert_eq!(landing_rolls(25, -300, 190), 201);
    assert_eq!(landing_rolls(240, -300, 190), 201);
    assert_eq!(landing_rolls(25, 0, 190), 187);
    assert_eq!(landing_rolls(240, 0, 190), 10);
}
