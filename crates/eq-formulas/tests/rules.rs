//! Server rules that the formulas read: each case sets one rule to a value that is not its default and
//! looks at what the formula then answers.

use eq_formulas::faction::value::*;
use eq_formulas::spells::{ResistOptions, Spell};
use eq_formulas::{EqRandom, Formulas, Mob, Rules, Vanilla};

fn rules(set: &[(&str, &str)]) -> Rules {
    let mut r = Rules::default();
    for (name, value) in set {
        assert!(r.set(name, value), "{name}");
    }
    r
}

/// common/faction.cpp:63-86 `CalculateFaction`: each `Faction:*FactionMinimum` is the lowest value of its standing.
#[test]
fn faction_standing_thresholds() {
    let cases = [
        ("Faction:AllyFactionMinimum", 1100, ALLY),
        ("Faction:WarmlyFactionMinimum", 750, WARMLY),
        ("Faction:KindlyFactionMinimum", 500, KINDLY),
        ("Faction:AmiablyFactionMinimum", 100, AMIABLY),
        ("Faction:IndifferentlyFactionMinimum", 0, INDIFFERENTLY),
        ("Faction:ApprehensivelyFactionMinimum", -100, APPREHENSIVELY),
        ("Faction:DubiouslyFactionMinimum", -500, DUBIOUSLY),
        ("Faction:ThreateninglyFactionMinimum", -750, THREATENINGLY),
    ];
    for (name, default, standing) in cases {
        let at = |r: &Rules, v| Vanilla.calculate_faction(r, None, v);
        assert_eq!(at(&rules(&[]), default), standing, "{name} default");
        // one higher and the old value is the next standing down
        let raised = rules(&[(name, &(default + 1).to_string())]);
        assert_eq!(at(&raised, default), standing + 1, "{name} raised");
        assert_eq!(at(&raised, default + 1), standing, "{name} raised");
    }
}

/// The roll of the resist check; every other draw is 0.
struct Fixed(i32);

impl EqRandom for Fixed {
    fn int_range(&mut self, _: i32, _: i32) -> i32 {
        self.0
    }
    fn real_range(&mut self, _: f64, _: f64) -> f64 {
        0.0
    }
}

/// How many of the 201 rolls land the spell in full.
fn lands(r: &Rules, target: &Mob, caster: &Mob, owner: Option<&Mob>, o: ResistOptions) -> usize {
    let spell = Spell {
        valid: true,
        detrimental: true,
        resist_type: 1,
        ..Spell::default()
    };
    (0..=200)
        .filter(|&roll| {
            let rng = &mut Fixed(roll);
            let e = Vanilla.resist_spell(target, r, 1, 100, &spell, Some(caster), owner, o, rng);
            e == 100.0
        })
        .count()
}

/// zone/spells.cpp:5379 (July242002PetResists), :5402 (ResistFalloff), :5482-5485 (CharismaEffectiveness and its
/// cap), :5501-5509 (EnableResistSoftCap, SpellResistSoftCap), :5533 (CharmBreakCheckChance). A roll over the
/// resist chance lands the spell, so `200 - chance` of the 201 rolls do.
#[test]
fn spell_resist_rules() {
    let client = Mob {
        is_client: true,
        level: 65,
        mr: 100,
        ..Mob::default()
    };
    let npc = Mob {
        is_npc: true,
        level: 65,
        cha: 175,
        mr: 100,
        ..Mob::default()
    };
    let plain = ResistOptions::default();
    let cha = ResistOptions {
        charisma_check: true,
        ..plain
    };
    // 175 charisma: (175 - 75) / 10 = 10 points off the chance
    let on_npc = |set: &[(&str, &str)], o| lands(&rules(set), &npc, &npc, None, o);
    assert_eq!(on_npc(&[], cha), 110);
    assert_eq!(on_npc(&[("Spells:CharismaEffectiveness", "5")], cha), 120);
    assert_eq!(
        on_npc(&[("Spells:CharismaEffectivenessCap", "125")], cha),
        105
    );

    let on_client = |set: &[(&str, &str)], o| lands(&rules(set), &client, &npc, None, o);
    assert_eq!(on_client(&[], plain), 100);
    let soft = ("Spells:EnableResistSoftCap", "true");
    // chance min(100, 40 + 50 for the five levels over 60); the roll is then 0..=cap, so the scripted rolls stay
    let cap = ("Spells:SpellResistSoftCap", "40");
    assert_eq!(on_client(&[soft, cap], plain), 110);
    // a 25% break check: ((100 / 25) / 66 * 100) * 2 = 12; a 1% one: 303, over every roll
    let tick = ResistOptions {
        charm_tick: true,
        ..plain
    };
    let weak = Mob {
        mr: 0,
        ..client.clone()
    };
    let tick_lands = |v: &str| {
        let r = rules(&[("Spells:CharmBreakCheckChance", v)]);
        lands(&r, &weak, &npc, None, tick)
    };
    assert_eq!(tick_lands("25"), 188);
    assert_eq!(tick_lands("1"), 0);

    // a level 75 NPC counts as level falloff - 1 for a level 65 caster once it is at the falloff
    let old = Mob {
        level: 75,
        ..npc.clone()
    };
    let falloff = |v: &str| {
        let r = rules(&[("Spells:ResistFalloff", v)]);
        lands(&r, &old, &npc, None, plain)
    };
    assert_eq!(falloff("67"), 100);
    assert_eq!(falloff("80"), 100 - 10 * 10 / 2);

    // a client's pet resists an NPC's spell with its owner's resist while the rule is on
    let pet = Mob {
        is_npc: true,
        pet_owner_client: true,
        level: 65,
        mr: 0,
        ..Mob::default()
    };
    let owner = Mob { mr: 150, ..client };
    let pet_lands = |v: &str| {
        let r = rules(&[("Spells:July242002PetResists", v)]);
        lands(&r, &pet, &npc, Some(&owner), plain)
    };
    assert_eq!(pet_lands("true"), 50);
    assert_eq!(pet_lands("false"), 200);
}

/// zone/mob.cpp:5419-5510 `GetHaste`: the Bots caps on worn and spell haste, the over-haste cap, and the rule that
/// drops the level limits. A merc is an NPC as well (merc.h does not override `IsNPC`, bot.h:326 does), so the NPC
/// caps come first and of the Mercs rules only the level limit of the worn haste is ever read.
#[test]
fn bot_and_merc_haste_caps() {
    let haste = |set: &[(&str, &str)], m: &Mob| Vanilla.haste(m, &rules(set), None);
    let mut bot = Mob {
        is_npc: false,
        is_bot: true,
        level: 60,
        ..Mob::default()
    };
    bot.spellbonuses.haste = 90;
    bot.spellbonuses.hastetype3 = 50;
    bot.itembonuses.haste = 40;
    let mut merc = Mob {
        is_npc: true,
        is_bot: false,
        is_merc: true,
        ..bot.clone()
    };
    let ignore = [("Bots:BotsIgnoreLevelBasedHasteCaps", "true")];
    // 130 capped at 100, then 25 of the over haste
    assert_eq!(haste(&[], &bot), 225);
    assert_eq!(haste(&[("Bots:BotsHasteCap", "60")], &bot), 185);
    assert_eq!(haste(&[("Bots:BotsHastev3Cap", "5")], &bot), 205);
    // no limit on the over haste
    assert_eq!(haste(&ignore, &bot), 250);
    // a level 20 one has 10 of its worn haste, unless the level limits are off
    bot.level = 20;
    assert_eq!(haste(&[], &bot), 210);
    assert_eq!(haste(&ignore, &bot), 250);

    // 130 is under the NPC cap of 150
    assert_eq!(haste(&[], &merc), 255);
    for rule in ["Mercs:MercsHasteCap", "Mercs:MercsHastev3Cap"] {
        assert_eq!(haste(&[(rule, "5")], &merc), 255, "{rule}");
    }
    assert_eq!(haste(&[("NPC:NPCHasteCap", "60")], &merc), 185);
    assert_eq!(haste(&[("NPC:NPCHastev3Cap", "5")], &merc), 235);
    merc.level = 20;
    let ignore = [("Mercs:MercsIgnoreLevelBasedHasteCaps", "true")];
    assert_eq!(haste(&[], &merc), 210);
    assert_eq!(haste(&ignore, &merc), 240);
}

/// zone/exp.cpp:41-55 `ScaleAAXPBasedOnCurrentAATotal` (the AA:ModernAAScaling* rules) and :257
/// `CalculateNormalizedAAExp` (AA:NormalizedAANumberOfWhiteConPerAA).
#[test]
fn aa_experience_rules() {
    let m = Mob {
        per_aa: 100,
        ..Mob::default()
    };
    // 1000 experience with 1000 earned AA: x10 at the start percent, less the closer to the limit
    let scaled = |set: &[(&str, &str)]| {
        Vanilla.scale_aa_xp_based_on_current_aa_total(&m, &rules(set), 1000, 1000)
    };
    assert_eq!(scaled(&[]), 7500);
    assert_eq!(scaled(&[("AA:ModernAAScalingStartPercent", "400")]), 3000);
    assert_eq!(scaled(&[("AA:ModernAAScalingAAMinimum", "2000")]), 1000);
    assert_eq!(scaled(&[("AA:ModernAAScalingAALimit", "1000")]), 1000);

    // a white con kill pays one of the configured number of kills an AA takes
    let per_kill = |kills: &str| {
        let r = rules(&[
            ("AA:ExpPerPoint", "1000000"),
            ("AA:NormalizedAANumberOfWhiteConPerAA", kills),
        ]);
        Vanilla.calculate_normalized_aa_exp(&m, &r, 0, 10, false)
    };
    assert_eq!(per_kill("25"), 40000);
    assert_eq!(per_kill("50"), 20000);
}

/// `Mob::GetHaste` and `Client::CalcHaste` (mob.cpp:5425, client_mods.cpp:927) add plain `int`s: `#haste` or a row can
/// hold any of them, and the sum wraps as the server's build does.
#[test]
fn haste_past_int_wraps() {
    let mut m = Mob {
        level: 60,
        extra_haste: i32::MAX,
        ..Mob::default()
    };
    let r = rules(&[]);
    assert_eq!(Vanilla.haste(&m, &r, None), i32::MAX.wrapping_add(100));
    assert_eq!(
        Vanilla.client_calc_haste(&m, &r),
        i32::MAX.wrapping_add(100)
    );
    // every other sum too
    m.spellbonuses.haste = i32::MIN;
    m.spellbonuses.inhibitmelee = i32::MAX;
    Vanilla.haste(&m, &r, None);
    Vanilla.client_calc_haste(&m, &r);
    m.spellbonuses.haste = i32::MAX;
    m.spellbonuses.inhibitmelee = i32::MIN;
    m.spellbonuses.hastetype2 = i32::MAX;
    m.spellbonuses.hastetype3 = i32::MAX;
    m.itembonuses.haste = i32::MAX;
    Vanilla.haste(&m, &r, None);
    Vanilla.client_calc_haste(&m, &r);
}
