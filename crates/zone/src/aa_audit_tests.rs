//! Tests of `docs/AA_AUDIT.md` (overlay main): a client is given the effects of a real PEQ AA rank (the rows of
//! `aa_rank_effects`, rank id and values as in the PEQ dump) and the resulting `aabonuses` field and the code that
//! reads it are checked. The test names are `spa_<number>_...`.

use std::sync::Arc;

use eq_db_repos::tables::aa_ability::AaAbility;
use eq_db_repos::tables::aa_rank_effects::AaRankEffects;
use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_db_repos::tables::spells_new::SpellsNew;
use eq_formulas::mob::ALL_SKILLS;

use crate::Server;
use crate::aa::AaData;
use crate::buffs::Buff;
use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::spell_data::SpellData;
use crate::spell_mods::FocusKind;

/// One rank row of the dump: (slot, effect id, base1, base2).
pub(crate) type Row = (u32, i32, i32, i32);

pub(crate) fn world(class: u8, level: u8) -> (Server, u16, u16) {
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.class_ = class;
    c.level = level;
    c.max_hp = 500;
    c.set_combat_hp(500);
    let client = s.entity.add_client(c);
    let npc = s.add_npc(Npc::new(
        Arc::new(NpcType {
            max_hp: 1000,
            current_hp: 1000,
            level: 30,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    (s, client, npc)
}

/// The client owns rank 1 of each ability `(ability id = rank id, rows)`.
pub(crate) fn give(s: &mut Server, client: u16, abilities: &[(u32, &[Row])]) {
    let mut ab = vec![];
    let mut ranks = vec![];
    let mut effects = vec![];
    for &(id, rows) in abilities {
        ab.push(AaAbility {
            id,
            first_rank_id: id as i32,
            classes: 65535,
            ..Default::default()
        });
        ranks.push(crate::aa_tests::rank(id, 1, 1, -1));
        for &(slot, effect_id, base1, base2) in rows {
            effects.push(AaRankEffects {
                rank_id: id,
                slot,
                effect_id,
                base1,
                base2,
            });
        }
    }
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(ab, ranks, effects, vec![]));
    let c = s.entity.clients.get_mut(&client).unwrap();
    for &(id, _) in abilities {
        c.aa.ranks.insert(id as i32, (1, 0));
    }
    let data = s.zone.as_ref().unwrap().aa.clone();
    let env = crate::aa::Env {
        data: &data,
        rules: crate::aa::AaRules::from_rules(&s.rules),
        who: s.aa_subject(client).unwrap(),
        required_exp: 0,
    };
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.aa.bonuses = env.calc_bonuses(&c.aa);
    c.calc_bonuses(&s.combat_data, &s.rules);
}

pub(crate) fn world_aabonuses(s: &Server, client: u16) -> eq_formulas::StatBonuses {
    aa_bonuses(s, client)
}

fn aa_bonuses(s: &Server, client: u16) -> eq_formulas::StatBonuses {
    s.entity.clients[&client].aa.bonuses.clone()
}

fn mob(s: &Server, client: u16) -> eq_formulas::Mob {
    crate::combat::client_mob(&s.entity.clients[&client], &s.combat_data, &s.rules)
}

fn spell(id: u16) -> SpellData {
    let mut n = SpellData::from_row(SpellsNew::default(), id);
    n.formula.effect_id = [254; 12];
    n.formula.target_type = 5;
    n.formula.classes = [255; 16];
    n.formula.buff_duration = 0;
    n.formula.detrimental = false;
    n
}

/// A buff of the caster with one effect.
fn bonus_buff(s: &mut Server, id: u16, effect: i32, base: i32, limit: i32) {
    let mut b = spell(900 + effect as u16);
    b.formula.buff_duration = 50;
    b.formula.effect_id[0] = effect;
    b.formula.formula[0] = 100;
    b.formula.base_value[0] = base;
    b.limit_value[0] = limit;
    let spell_id = b.id;
    s.spells.insert_for_test(b);
    let buffs = s.buffs_mut(id).unwrap();
    let slot = buffs
        .slots
        .iter()
        .position(Option::is_none)
        .unwrap_or_else(|| {
            buffs.slots.push(None);
            buffs.slots.len() - 1
        });
    buffs.slots[slot] = Some(Buff {
        row: CharacterBuffs {
            spell_id,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    });
}

/// How often `roll` is true over `n` tries.
fn count(n: u32, mut roll: impl FnMut() -> bool) -> u32 {
    (0..n).filter(|_| roll()).count() as u32
}

// ---- group 1: critical chance and damage ------------------------------------------------------------------------

/// SPA 169, rank 113 (Combat Fury: 15, all skills): `aabonuses.CriticalHitChance[all]` and `GetCriticalChanceBonus`
/// for any skill.
#[test]
fn spa_169_critical_hit_chance_of_all_skills() {
    let (mut s, client, _) = world(1, 60);
    give(&mut s, client, &[(113, &[(1, 169, 15, -1)])]);
    assert_eq!(aa_bonuses(&s, client).critical_hit_chance[ALL_SKILLS], 15);
    let m = mob(&s, client);
    assert_eq!(s.rules.f().critical_chance_bonus(&m, 7), 15);
    assert_eq!(s.rules.f().critical_chance_bonus(&m, 51), 15);
}

/// SPA 330, rank 1041 (Veteran's Wrath: 25 for skills 0, 1, 2, 3, 28, 36, 77): per skill, and `GetCritDmgMod`.
#[test]
fn spa_330_critical_damage_per_skill() {
    let (mut s, client, _) = world(1, 60);
    let rows: &[Row] = &[
        (1, 330, 25, 0),
        (2, 330, 25, 1),
        (3, 330, 25, 2),
        (4, 330, 25, 3),
        (5, 330, 25, 28),
        (6, 330, 25, 36),
        (7, 330, 25, 77),
    ];
    give(&mut s, client, &[(1041, rows)]);
    let b = aa_bonuses(&s, client);
    assert_eq!(
        (b.crit_dmg_mod[0], b.crit_dmg_mod[36], b.crit_dmg_mod[5]),
        (25, 25, 0)
    );
    let m = mob(&s, client);
    assert_eq!(s.rules.f().crit_dmg_mod(&m, 36), 25);
    assert_eq!(s.rules.f().crit_dmg_mod(&m, 5), 0);
}

/// SPA 294, rank 92 (Spell Casting Fury: chance 2, limit 100) with a buff of limit 20: the ratio is the base plus the
/// strongest limit of each source added (`aabonuses.SpellCritDmgIncNoStack + spellbonuses...`). Before, only the
/// strongest of all (100) counted, so a critical did 200 percent instead of 220.
#[test]
fn spa_294_critical_spell_ratio_adds_the_limit_of_each_source() {
    let (mut s, client, npc) = world(5, 60);
    s.rules.set("Spells:BaseCritChance", "100");
    give(&mut s, client, &[(92, &[(1, 294, 2, 100)])]);
    assert_eq!(s.aa_effect_sum(client, 294), 2);
    let mut nuke = spell(10);
    nuke.formula.detrimental = true;
    assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -200);
    bonus_buff(&mut s, client, 294, 0, 20);
    assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -220);
}

/// SPA 155 (live only; the AA path is the same as the buff path): `SpellCritDmgIncrease` adds to the ratio.
#[test]
fn spa_155_spell_crit_damage_increase_adds_to_the_ratio() {
    let (mut s, client, npc) = world(5, 60);
    s.rules.set("Spells:BaseCritChance", "100");
    give(&mut s, client, &[(155, &[(1, 155, 30, 0)])]);
    let mut nuke = spell(10);
    nuke.formula.detrimental = true;
    assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -130);
}

/// SPA 273, rank 767 (Critical Affliction: 3): DoT crits at 3 percent.
#[test]
fn spa_273_critical_dot_chance() {
    let (mut s, client, npc) = world(5, 60);
    give(&mut s, client, &[(767, &[(1, 273, 3, 0)])]);
    assert_eq!(s.aa_effect_sum(client, 273), 3);
    let mut dot = spell(20);
    dot.formula.detrimental = true;
    dot.formula.buff_duration = 10;
    let crits = count(4000, || s.act_dot_damage(client, &dot, -10, npc) < -10);
    assert!((60..=190).contains(&crits), "3 percent of 4000: {crits}");
}

/// SPA 375, rank 5347 (Destructive Cascade: 225) on top of a sure DoT crit: twice plus 225 percent.
#[test]
fn spa_375_dot_critical_damage_increase() {
    let (mut s, client, npc) = world(5, 60);
    bonus_buff(&mut s, client, 273, 100, 0);
    give(&mut s, client, &[(5347, &[(1, 375, 225, 0)])]);
    let mut dot = spell(20);
    dot.formula.detrimental = true;
    dot.formula.buff_duration = 10;
    assert_eq!(s.act_dot_damage(client, &dot, -100, npc), -425);
}

/// SPA 274, rank 80 (Healing Gift: 3) and SPA 319, rank 1186 (Healing Boon: 3): heal crit chances, 3 percent.
#[test]
fn spa_274_and_319_critical_heal_chances() {
    let (mut s, client, npc) = world(6, 60);
    give(
        &mut s,
        client,
        &[(80, &[(1, 274, 3, 0)]), (1186, &[(1, 319, 3, 0)])],
    );
    assert_eq!(s.aa_effect_sum(client, 274), 3);
    assert_eq!(s.aa_effect_sum(client, 319), 3);
    let mut heal = spell(30);
    heal.formula.target_type = 5;
    let crits = count(4000, || s.act_spell_healing(client, &heal, 100, npc) > 100);
    assert!((60..=190).contains(&crits), "3 percent of 4000: {crits}");
    let mut hot = spell(31);
    hot.formula.buff_duration = 10;
    let crits = count(4000, || {
        s.act_spell_healing_ex(client, &hot, 100, npc, true) > 100
    });
    assert!((60..=190).contains(&crits), "3 percent of 4000: {crits}");
}

/// SPA 218, rank 724 (Elemental Fury: 1): the sum of the ranks, `aabonuses.PetCriticalHit`, the pet reads.
#[test]
fn spa_218_pet_critical_hit() {
    let (mut s, client, _) = world(13, 60);
    give(&mut s, client, &[(724, &[(1, 218, 1, 0)])]);
    assert_eq!(s.aa_effect_sum(client, 218), 1);
}

// ---- group 2: haste, double and triple attack, flurry, dual wield ---------------------------------------------------

/// SPA 279, rank 255 (Flurry: 7).
#[test]
fn spa_279_flurry_chance() {
    let (mut s, client, _) = world(1, 60);
    give(&mut s, client, &[(255, &[(1, 279, 7, 0)])]);
    assert_eq!(aa_bonuses(&s, client).flurry_chance, 7);
    assert_eq!(mob(&s, client).aabonuses.flurry_chance, 7);
}

/// SPA 280, rank 729 (Companion's Alacrity: 4): the owner's `PetFlurry`.
#[test]
fn spa_280_pet_flurry_chance() {
    let (mut s, client, _) = world(13, 60);
    give(&mut s, client, &[(729, &[(1, 280, 4, 0)])]);
    assert_eq!(s.pet_flurry_chance(client), 4);
}

/// SPA 177, rank 561 (Knight's Advantage: 3, limit -1): `aabonuses.DoubleAttackChance`.
#[test]
fn spa_177_double_attack_chance() {
    let (mut s, client, _) = world(3, 60);
    give(&mut s, client, &[(561, &[(1, 177, 3, -1)])]);
    assert_eq!(aa_bonuses(&s, client).double_attack_chance, 3);
}

/// SPA 225, rank 551 (Bestial Frenzy: 3): `aabonuses.GiveDoubleAttack`; a character without the skill may double
/// attack with it (`CanThisClassDoubleAttack`).
#[test]
fn spa_225_give_double_attack() {
    let (mut s, client, _) = world(15, 60);
    give(&mut s, client, &[(551, &[(1, 225, 3, 0)])]);
    assert_eq!(aa_bonuses(&s, client).give_double_attack, 3);
    assert!(s.rules.f().can_this_class_double_attack(&mob(&s, client)));
}

/// SPA 266, rank 599 (Punishing Blade: 2 chance, limit 0): chance 2 and one attack.
#[test]
fn spa_266_extra_attack_chance() {
    let (mut s, client, _) = world(1, 60);
    give(&mut s, client, &[(599, &[(1, 266, 2, 0)])]);
    assert_eq!(aa_bonuses(&s, client).extra_attack_chance, [2, 1]);
}

/// SPA 276, rank 198 (Ambidexterity: 32).
#[test]
fn spa_276_ambidexterity() {
    let (mut s, client, _) = world(1, 60);
    give(&mut s, client, &[(198, &[(1, 276, 32, 0)])]);
    assert_eq!(aa_bonuses(&s, client).ambidexterity, 32);
}

// ---- group 3: focus and limit effects --------------------------------------------------------------------------

/// Rank 6452 (Quickened Summon Axes): two SE_ReduceReuseTimer (310) effects, each followed by its own limits (spell
/// class 7, subclass 35, cast time at most 2000 / 10000), and a spell of cast time `cast`.
fn recast_of(cast: u32) -> i32 {
    let (mut s, client, _) = world(13, 60);
    let rows: &[Row] = &[
        (1, 310, 1000, 0),
        (2, 403, 7, 0),
        (3, 404, 35, 0),
        (4, 144, 2000, 0),
        (5, 310, 5000, 0),
        (6, 403, 7, 0),
        (7, 404, 35, 0),
        (8, 144, 10000, 0),
    ];
    give(&mut s, client, &[(6452, rows)]);
    let mut sp = spell(40);
    sp.spell_class = 7;
    sp.spell_subclass = 35;
    sp.formula.cast_time = cast;
    s.focus_effect(client, FocusKind::ReduceRecast, &sp)
}

/// SPA 310 (and 403, 404, 144 on the same rank): `CalcAAFocus` walks the focus effects of a rank one by one, each
/// with the limits that follow it, and the first that passes ends it. A spell of cast time 1500 is cut by 1 second
/// (the first effect), one of 5000 by 5 (the second, the first failing its cast time limit). Before, all the limits
/// of the rank were checked together and the last value won: 5 seconds for 1500 and nothing for 5000.
#[test]
fn spa_310_aa_focus_effects_use_their_own_limits() {
    assert_eq!(recast_of(1500), 1);
    assert_eq!(recast_of(5000), 5);
    assert_eq!(recast_of(12000), 0);
}

/// SPA 137 (and 125), rank 77 (Healing Adept): two ImprovedHeal effects, the first limited to instant spells with
/// effect 0 (SE_CurrentHP: a base value of 0 includes the effect, a negative one excludes it) that are not spell 6233 or
/// 6265, the second to instant spells with effect 147. 87 PEQ ranks (117 rows) limit to effect 0. Before, a limit
/// effect of base 0 was read as an exclusion of effect 0, so these AAs focused every spell but the damage and heal
/// ones (a heal of effect 0 got 0 instead of 2).
#[test]
fn spa_137_limit_effect_zero_includes_current_hp_spells() {
    let (mut s, client, _) = world(2, 60);
    let rows: &[Row] = &[
        (1, 125, 2, 2),
        (2, 137, 0, 0),
        (3, 141, 1, 0),
        (4, 139, -6233, 0),
        (5, 139, -6265, 0),
        (6, 125, 2, 2),
        (7, 137, 147, 0),
        (8, 141, 1, 0),
    ];
    give(&mut s, client, &[(77, rows)]);
    let mut heal = spell(5000);
    heal.formula.effect_id[0] = 0;
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &heal), 2);
    let mut excluded = spell(6233);
    excluded.formula.effect_id[0] = 0;
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &excluded), 0);
    let mut percent = spell(5001);
    percent.formula.effect_id[0] = 147;
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &percent), 2);
    let mut hot = spell(5002);
    hot.formula.effect_id[0] = 0;
    hot.formula.buff_duration = 10;
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &hot), 0, "SPA 141");
}

/// SPA 128 and 139, 137, 311, 385, 411, 391 (rank 8040 Extended Ingenuity: 5 duration, beneficial, 1 tick,
/// not combat skills, class mask 256, not effect 40, mana at most 1): the limits of one effect.
#[test]
fn spa_128_limits_137_138_140_311_391_411() {
    let (mut s, client, _) = world(8, 60);
    let rows: &[Row] = &[
        (1, 128, 5, 5),
        (2, 138, 1, 0),
        (3, 140, 1, 0),
        (4, 311, 0, 0),
        (5, 411, 256, 0),
        (6, 137, -40, 0),
        (7, 391, 1, 0),
    ];
    give(&mut s, client, &[(8040, rows)]);
    let mut sp = spell(45);
    sp.formula.buff_duration = 50;
    // a duration formula of the caster's level: SPA 140 works the duration out at the caster's level
    sp.formula.buff_duration_formula = 7;
    sp.formula.mana = 1;
    assert_eq!(
        s.focus_effect(client, FocusKind::Duration, &sp),
        5,
        "mana 1"
    );
    sp.formula.mana = 2;
    assert_eq!(
        s.focus_effect(client, FocusKind::Duration, &sp),
        0,
        "SPA 391"
    );
    sp.formula.mana = 1;
    sp.formula.effect_id[1] = 40;
    assert_eq!(
        s.focus_effect(client, FocusKind::Duration, &sp),
        0,
        "SPA 137"
    );
    sp.formula.effect_id[1] = 254;
    sp.formula.detrimental = true;
    assert_eq!(
        s.focus_effect(client, FocusKind::Duration, &sp),
        0,
        "SPA 138"
    );
    sp.formula.detrimental = false;
    sp.formula.buff_duration = 0;
    sp.formula.buff_duration_formula = 0;
    assert_eq!(
        s.focus_effect(client, FocusKind::Duration, &sp),
        0,
        "SPA 140"
    );
}

/// SPA 385 and 139, rank 86 (Spell Casting Reinforcement: excluded spells 2741 and 16843 and groups 16192, 10547,
/// 13543), SPA 128.
#[test]
fn spa_385_139_exclude_spells_and_groups() {
    let (mut s, client, _) = world(9, 60);
    let rows: &[Row] = &[
        (1, 128, 5, 5),
        (2, 138, 1, 0),
        (3, 140, 1, 0),
        (4, 139, -2741, 0),
        (5, 139, -16843, 0),
        (6, 385, -16192, 0),
        (7, 385, -10547, 0),
        (8, 385, -13543, 0),
    ];
    give(&mut s, client, &[(86, rows)]);
    let mut sp = spell(46);
    sp.formula.buff_duration = 50;
    assert_eq!(s.focus_effect(client, FocusKind::Duration, &sp), 5);
    let mut by_id = spell(2741);
    by_id.formula.buff_duration = 50;
    assert_eq!(s.focus_effect(client, FocusKind::Duration, &by_id), 0);
    sp.spell_group = 10547;
    assert_eq!(s.focus_effect(client, FocusKind::Duration, &sp), 0);
}

/// SPA 272 (CastingLevel2, base1 the levels): `aabonuses.effective_casting_level` adds, `Mob::GetCasterLevel` adds it
/// to the level, and the buff's caster level and effect values read it. Before, the AA was not folded and every
/// reader used the plain level.
#[test]
fn spa_272_casting_level_adds_to_the_caster_level() {
    let (mut s, client, _) = world(2, 60);
    give(&mut s, client, &[(463, &[(1, 272, 3, 0)])]);
    assert_eq!(aa_bonuses(&s, client).more.effective_casting_level, 3);
    assert_eq!(mob(&s, client).caster_level(), 63);
}

// ---- the focus effects of an AA, one rank each --------------------------------------------------------------

/// SPA 124 (damage), 129 (range), 131 (reagent), 132 (mana cost), 287 (duration by tic), 413 (base effects): an AA rank with the effect
/// alone focuses an unrestricted spell by its base value, and the limits 136 (target type), 144 (cast time at most), 403 and 404 (spell class,
/// subclass) cut it. Same as the C++ `CalcAAFocus`.
#[test]
fn spa_124_129_131_132_287_413_value_and_136_144_403_404_limits() {
    let mut nuke = spell(30);
    nuke.formula.detrimental = true;
    nuke.formula.effect_id[0] = 0;
    nuke.formula.base_value[0] = -100;
    nuke.formula.buff_duration = 10;
    nuke.formula.mana = 100;
    for (i, (spa, kind, base)) in [
        (124, FocusKind::Damage, 10),
        (129, FocusKind::Range, 20),
        (131, FocusKind::ReagentCost, 40),
        (132, FocusKind::ManaCost, 5),
        (287, FocusKind::DurByTic, 2),
        (413, FocusKind::BaseEffects, 15),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut s, client, _) = world(2, 60);
        give(&mut s, client, &[(500 + i as u32, &[(1, spa, base, 0)])]);
        assert_eq!(s.focus_effect(client, kind, &nuke), base, "SPA {spa}");
    }
    // limits in front of the effect, each its own AA
    let limited: &[(i32, i32, bool)] = &[
        (136, 5, true),  // target type 5: this spell
        (136, 6, false), // another target type
        (136, -5, false),
        (403, 7, true),
        (403, 8, false),
        (404, 3, true),
        (404, 4, false),
        (144, 4000, true),
        (144, 1000, false),
    ];
    nuke.formula.cast_time = 3000;
    nuke.spell_class = 7;
    nuke.spell_subclass = 3;
    for (i, &(limit, base, pass)) in limited.iter().enumerate() {
        let (mut s, client, _) = world(2, 60);
        let rows: &[Row] = &[(1, limit, base, 0), (2, 124, 10, 0)];
        give(&mut s, client, &[(501 + i as u32, rows)]);
        let got = s.focus_effect(client, FocusKind::Damage, &nuke);
        assert_eq!(got, if pass { 10 } else { 0 }, "limit {limit} {base}");
    }
}

// ---- pass 4: procs ----------------------------------------------------------------------------------------------

/// A direct damage spell for a proc to cast.
fn proc_nuke(id: u16, damage: i32) -> SpellData {
    let mut n = spell(id);
    n.formula.effect_id[0] = 79;
    n.formula.formula[0] = 100;
    n.formula.base_value[0] = -damage;
    n.formula.detrimental = true;
    n
}

/// SPA 427 / 429 / 428 (`aabonuses.SkillProc[i]`, `SkillProcSuccess[i]`, `LimitToSkill`): `Mob::TrySkillProc` walks the
/// ranks of the client; a proc (base1 = the spell, base2 = percent of the skill proc chance) followed by a limit to a
/// skill fires on that skill. Before, only buffs had skill procs.
#[tokio::test]
async fn spa_427_429_428_an_aa_skill_proc_fires_on_its_skill() {
    let (mut s, client, npc) = world(7, 60);
    s.spells.insert_for_test(proc_nuke(820, 40));
    s.rules.set("Combat:AvgProcsPerMinute", "6000");
    give(
        &mut s,
        client,
        &[(480, &[(1u32, 429, 820, 100), (2, 428, 28, 0)] as &[Row])],
    );
    // an attempt effect is not the success list; another skill is not the limit
    s.try_skill_proc(client, npc, 28, 60000, false, 13).await;
    s.try_skill_proc(client, npc, 7, 60000, true, 13).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    s.try_skill_proc(client, npc, 28, 60000, true, 13).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 960);
}

/// SPA 419 with SPA 428 (`PassLimitToSkill`, AA branch): the limit is read over all the ranks of the client, from the
/// first SE_AddMeleeProc on, and limits every AA melee proc, the SE_WeaponProc (85) ones and those of ranks before it
/// too (not the proc's own rank, as before). The fifth AA proc of a kind is not held (`MAX_AA_PROCS / 4`).
#[test]
fn spa_419_428_aa_proc_skill_limits_are_read_over_all_ranks() {
    let (mut s, client, _) = world(7, 60);
    give(
        &mut s,
        client,
        &[
            (480, &[(1u32, 85, 820, 0)] as &[Row]),
            (481, &[(1u32, 419, 821, 0), (2, 428, 7, 0)] as &[Row]),
            (482, &[(1u32, 85, 822, 0)] as &[Row]),
        ],
    );
    let procs = s.aa_procs(client, &[419, 85]);
    let limits: Vec<_> = procs.iter().map(|p| (p.spell, p.skills.clone())).collect();
    // C++: every AA proc of the type is limited, whichever rank holds the limit
    assert_eq!(
        limits,
        vec![
            (820, Some(vec![7])),
            (821, Some(vec![7])),
            (822, Some(vec![7]))
        ]
    );
    let rows: Vec<[Row; 1]> = (0..5).map(|i| [(1, 85, 830 + i, 0)]).collect();
    let many: Vec<(u32, &[Row])> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (490 + i as u32, &r[..]))
        .collect();
    give(&mut s, client, &many);
    assert_eq!(s.aa_procs(client, &[419, 85]).len(), 4);
}

/// SPA 258 / 252 / 473 / 347 / 313 / 223 are read as `itembonuses + spellbonuses + aabonuses` in the C++ (stock
/// `Mob::DoRiposte`, `Client::CheckDoubleRangedAttack`, `Mob::TryBackstab`, `Client::ForageItem`); the Rust read only
/// the buffs and the AAs, so a worn effect with the SPA did nothing.
#[test]
fn spa_347_a_worn_effect_counts_as_much_as_an_aa() {
    let (mut s, client, _) = world(4, 60);
    assert!(!s.check_double_ranged_attack(client));
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_all = vec![crate::spell_bonuses::Fx {
        id: 347,
        value: 100,
        limit: 0,
        base: 100,
        max: 0,
        spell: 0,
        slot: -1,
        additive: false,
    }];
    assert!(s.check_double_ranged_attack(client));
}

/// SPA 328 (DelayDeath): `Client::GetDelayDeath` is `aabonuses + spellbonuses + itembonuses + 11`; a worn effect
/// held a client above the death line as little as a buff. Before, it did not.
#[tokio::test]
async fn spa_328_a_worn_effect_delays_death() {
    let (mut s, client, npc) = world(1, 60);
    {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.max_hp = 100;
        c.set_combat_hp(20);
        c.vitals.worn_all = vec![crate::spell_bonuses::Fx {
            id: 328,
            value: 100,
            limit: 0,
            base: 100,
            max: 0,
            spell: 0,
            slot: -1,
            additive: false,
        }];
    }
    s.apply_spell_damage(npc, client, 50, 0, false).await;
    assert!(!s.entity.clients[&client].combat.dead);
    assert_eq!(s.entity.clients[&client].combat_hp(), -30);
}

/// SPA 474 (`Pet_Crit_Melee_Damage_Pct_Owner`): `Mob::GetCritDmgMod(skill, owner)` adds the owner's value to the
/// pet's own critical damage modifier. Before, the value was folded and never read, and the pet used the owner's
/// own critical damage modifier instead.
#[test]
fn spa_474_the_owners_pet_crit_damage_is_read() {
    let (mut s, client, _) = world(11, 60);
    give(&mut s, client, &[(485, &[(1u32, 474, 25, 0)] as &[Row])]);
    let mut n = Npc::new(
        Arc::new(NpcType {
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        }),
        0,
        [1.0; 4],
        None,
    );
    n.pet = Some(crate::pets::PetState::new(
        client,
        b"Owner".to_vec(),
        0,
        0,
        0,
    ));
    let pet = s.add_npc(n);
    s.refresh_pet_owner_bonuses();
    assert_eq!(
        s.entity.npcs[&pet]
            .pet
            .as_ref()
            .unwrap()
            .owner_bonus
            .crit_dmg_pct,
        25
    );
}

/// `itembonuses.SkillProc[i]` / `SkillProcSuccess[i]` (`Mob::TrySkillProc`, the item part): a worn effect spell holding
/// SE 429 (a proc spell and its percent) and SE 428 (a skill) fires on that skill, each spell held once, four at most.
/// Before, only buffs and AAs had skill procs.
#[tokio::test]
async fn spa_427_429_428_a_worn_effect_skill_proc_fires_on_its_skill() {
    let (mut s, client, npc) = world(7, 60);
    s.spells.insert_for_test(proc_nuke(820, 40));
    let mut worn = spell(821);
    worn.formula.effect_id[0] = 429;
    worn.formula.base_value[0] = 820;
    worn.limit_value[0] = 100;
    worn.formula.effect_id[1] = 428;
    worn.formula.base_value[1] = 28;
    s.spells.insert_for_test(worn);
    s.rules.set("Combat:AvgProcsPerMinute", "6000");
    let fx = |id: i32, spell: u16| crate::spell_bonuses::Fx {
        id,
        spell,
        ..Default::default()
    };
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_all = vec![fx(429, 821), fx(429, 821)];
    // the attempt list is not the success list; another skill is not the limit
    s.try_skill_proc(client, npc, 28, 60000, false, 13).await;
    s.try_skill_proc(client, npc, 7, 60000, true, 13).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    s.try_skill_proc(client, npc, 28, 60000, true, 13).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 960);
    let many: Vec<_> = (0..6).map(|i| fx(427, 900 + i)).collect();
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_all = many;
    assert_eq!(s.item_skill_procs(client, false), [900, 901, 902, 903]);
}
