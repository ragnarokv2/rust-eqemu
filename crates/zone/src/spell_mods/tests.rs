use super::*;
use eq_db_repos::tables::spells_new::SpellsNew;

/// A cast asks for its cast time focus as it begins and for the rest as it finishes (spells.cpp:372, 2518-2765): the
/// message of a focus goes out at the moment its number is used, once.
#[test]
fn a_focus_message_goes_out_when_its_number_is_used() {
    assert!(focus_read_now(FocusKind::Duration), "outside a cast: all");
    with_focus_reads(true, CAST_TIME_FOCI, || {
        assert!(focus_read_now(FocusKind::Haste));
        assert!(!focus_read_now(FocusKind::Duration));
        assert!(!focus_read_now(FocusKind::ManaCost));
    });
    with_focus_reads(false, CAST_TIME_FOCI, || {
        assert!(!focus_read_now(FocusKind::Haste));
        assert!(focus_read_now(FocusKind::Range));
        assert!(focus_read_now(FocusKind::Duration));
    });
    assert!(focus_read_now(FocusKind::Haste), "restored");
}

fn sp(id: u16) -> SpellData {
    let mut s = SpellData::from_row(SpellsNew::default(), id);
    s.formula.effect_id = [254; 12];
    s
}

fn focus_spell(limits: &[(i32, i32)]) -> SpellData {
    let mut f = sp(500);
    for (i, (e, b)) in limits.iter().enumerate() {
        f.formula.effect_id[i] = *e;
        f.formula.base_value[i] = *b;
    }
    f
}

#[test]
fn focus_limits_follow_calc_focus_effect() {
    let mut nuke = sp(10);
    nuke.formula.detrimental = true;
    nuke.formula.resist_type = 2; // fire
    nuke.formula.target_type = 5;
    nuke.formula.effect_id[0] = 0;
    nuke.formula.cast_time = 3000;
    nuke.formula.buff_duration = 0;
    // max level 60: a level 61 spell is out; 2 (fire) included: cold is out; detrimental only
    assert!(focus_allows(
        &focus_spell(&[(134, 60), (135, 2), (138, 0)]),
        &nuke,
        60
    ));
    assert!(!focus_allows(&focus_spell(&[(134, 60)]), &nuke, 61));
    assert!(!focus_allows(&focus_spell(&[(135, 3)]), &nuke, 10));
    assert!(!focus_allows(&focus_spell(&[(135, -2)]), &nuke, 10));
    assert!(!focus_allows(&focus_spell(&[(138, 1)]), &nuke, 10));
    // target types: one of the included ones must match
    assert!(focus_allows(&focus_spell(&[(136, 4), (136, 5)]), &nuke, 10));
    assert!(!focus_allows(
        &focus_spell(&[(136, 4), (136, 6)]),
        &nuke,
        10
    ));
    // instant (no duration): 141 = 1 allows only instants, 0 excludes them
    assert!(focus_allows(&focus_spell(&[(141, 1)]), &nuke, 10));
    assert!(!focus_allows(&focus_spell(&[(141, 0)]), &nuke, 10));
    // cast time window and effects
    assert!(focus_allows(
        &focus_spell(&[(143, 2000), (144, 4000)]),
        &nuke,
        10
    ));
    assert!(!focus_allows(&focus_spell(&[(143, 3500)]), &nuke, 10));
    assert!(!focus_allows(&focus_spell(&[(137, 15)]), &nuke, 10));
    assert!(focus_allows(&focus_spell(&[(137, -15)]), &nuke, 10));
    assert!(!focus_allows(&focus_spell(&[(139, 11)]), &nuke, 10));
    assert!(focus_allows(&focus_spell(&[(139, 10)]), &nuke, 10));
}

use std::sync::Arc;

use crate::buffs::Buff;
use crate::client::{Client, ClientState, ConnState};
use crate::item_instance::{ItemInstance, Serials};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_formulas::combat::DamageHitInfo;

/// GetDamageShieldType: the spell's `damageshieldtypes` row wins over the guess from the resist type.
#[test]
fn the_damage_shield_type_row_wins_over_the_resist_guess() {
    let (mut s, _, _) = world();
    let mut sp = SpellData::from_row(SpellsNew::default(), 900);
    sp.formula.resist_type = 2;
    s.spells.insert_for_test(sp.clone());
    assert_eq!(s.damage_shield_type(Some(900)), 248, "fire: DS_BURN");
    sp.damage_shield_type = 250;
    s.spells.insert_for_test(sp.clone());
    assert_eq!(s.damage_shield_type(Some(900)), 250);
    assert_eq!(
        crate::quest_spell_fields::spell_field(&sp, "DamageShieldType", 0),
        Some(eq_quest_lua::ItemVal::Int(250))
    );
    assert_eq!(s.damage_shield_type(None), 249, "DS_THORNS");
}

fn world() -> (Server, u16, u16) {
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
    c.class_ = 5;
    c.level = 30;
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

fn put_buff(s: &mut Server, id: u16, spell: u16, f: impl FnOnce(&mut CharacterBuffs)) {
    let mut row = CharacterBuffs {
        spell_id: spell,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    f(&mut row);
    let b = s.buffs_mut(id).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(Buff { row, caster: 0 });
}

fn hit(damage: i64) -> DamageHitInfo {
    DamageHitInfo {
        damage_done: damage,
        ..Default::default()
    }
}

#[tokio::test]
async fn runes_soak_melee_then_fade() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(ds_spell(900, RUNE, 30, 0));
    s.spells
        .insert_for_test(ds_spell(901, ABSORB_MAGIC, 100, 0));
    put_buff(&mut s, client, 900, |r| r.melee_rune = 30);
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        500,
        "the rune took it all"
    );
    assert_eq!(
        s.entity.clients[&client].buffs.slots[0]
            .as_ref()
            .unwrap()
            .row
            .melee_rune,
        10
    );
    s.apply_melee_damage(npc, client, &hit(25)).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        485,
        "10 absorbed, 15 through"
    );
    assert!(
        s.entity.clients[&client].buffs.slots[0].is_none(),
        "an empty rune fades"
    );
    // a magic rune does not stop melee, and the melee rune does not stop spells
    put_buff(&mut s, client, 901, |r| r.magic_rune = 100);
    s.apply_melee_damage(npc, client, &hit(5)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 480);
    s.apply_spell_damage(npc, client, 40, 777, false).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 480);
    assert_eq!(
        s.entity.clients[&client].buffs.slots[0]
            .as_ref()
            .unwrap()
            .row
            .magic_rune,
        60
    );
}

/// `ReduceDamage` has no hit point check (attack.cpp:3595): a rune absorbs a hit on an NPC at 0 hit points.
#[tokio::test]
async fn a_rune_absorbs_a_hit_on_an_npc_at_0_hit_points() {
    let (mut s, _client, npc) = world();
    s.spells.insert_for_test(ds_spell(900, RUNE, 300, 0));
    s.entity.npcs.get_mut(&npc).unwrap().current_hp = 0;
    put_buff(&mut s, npc, 900, |r| r.melee_rune = 300);
    assert_eq!(
        s.reduce_damage(npc, 20, DamageKind::Melee),
        DMG_RUNE,
        "the rune takes it whole"
    );
}

/// `Mob::CommonDamage` tests `damage > 0` on the damage before the runes: a melee hit that a rune takes whole still ends the
/// target's sneaking (attack.cpp:4086, 4199-4207).
#[tokio::test]
async fn a_hit_that_a_rune_eats_whole_still_ends_sneaking() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(ds_spell(900, RUNE, 300, 0));
    put_buff(&mut s, client, 900, |r| r.melee_rune = 300);
    s.entity.clients.get_mut(&client).unwrap().combat.sneaking = true;
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        500,
        "the rune took it all"
    );
    assert!(!s.entity.clients[&client].combat.sneaking);
}

/// A spell that a client's rune takes whole: "%s tries to cast on YOU, but YOUR magical skin absorbs the spell." (attack.cpp:4191).
#[tokio::test]
async fn a_spell_the_magical_skin_absorbs_whole_is_told_to_the_client() {
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(901, ABSORB_MAGIC, 1000, 0));
    put_buff(&mut s, client, 901, |r| r.magic_rune = 1000);
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.apply_spell_damage(npc, client, 40, 777, false).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 500);
    let told = s.entity.clients[&client]
        .outbox
        .iter()
        .any(|(_, b)| b.windows(10).any(|w| w == b"magical sk"));
    assert!(told, "the magical skin line");
}

/// The spell that kills sends "%1 hit %2 for %3 points of non-melee damage." (9073) to those near the victim, the caster
/// included: its damage packet is never sent (attack.cpp:2517-2530); a NPC's spell says nothing.
#[tokio::test]
async fn a_killing_spell_tells_the_damage_to_everybody_near() {
    for by_client in [true, false] {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(sp(777));
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let (killer, victim) = if by_client {
            (client, npc)
        } else {
            (npc, client)
        };
        if !by_client {
            s.entity.clients.get_mut(&client).unwrap().set_combat_hp(10);
        }
        s.apply_spell_damage(killer, victim, 2000, 777, false).await;
        let told = s.entity.clients[&client].outbox.iter().any(|(o, b)| {
            *o == eq_rof2::ops::OP_FormattedMessage
                && b.len() > 8
                && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 9073
        });
        assert_eq!(told, by_client, "killed by a client: {by_client}");
    }
}

/// The attacker's worn effects count in a damage shield's mitigation too (`itembonuses.DS_Mitigation_Amount` and `_Percentage`,
/// attack.cpp:3353, 3369): a -7 shield with a worn -3 amount and a worn -50 percent takes 2 off the attacker.
#[tokio::test]
async fn worn_effects_mitigate_a_damage_shield() {
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
    put_buff(&mut s, npc, 902, |_| {});
    let fx = |id: i32, value: i32| crate::spell_bonuses::Fx {
        id,
        value,
        ..Default::default()
    };
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx =
        vec![fx(DS_MITIGATION_AMOUNT, -3), fx(DS_MITIGATION_PERCENT, -50)];
    s.apply_melee_damage(client, npc, &hit(10)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 500 - 2);
}

/// The OP_Death of a kill by a buff tic names no spell (attack.cpp:1879-1890, 2580-2590); a direct spell's kill names it. This
/// pins the packet of a tic kill through `apply_damage`; that a nested damage call (a spell on death, a trigger, a script) cannot
/// change it is by construction (the tic state is a parameter of the death calls, not state of the server), not by this test.
#[tokio::test]
async fn the_death_packet_of_a_killing_tic_names_no_spell() {
    for (tic, wire_spell) in [(true, u32::MAX), (false, 777)] {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(sp(777));
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.apply_spell_damage(client, npc, 5000, 777, tic).await;
        assert!(!s.entity.npcs.contains_key(&npc), "the NPC died");
        let death = s.entity.clients[&client]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Death)
            .map(|(_, p)| p.clone())
            .expect("OP_Death");
        let word = |i: usize| u32::from_le_bytes(death[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(word(4), wire_spell, "spell_id of a tic: {tic}");
        if tic {
            assert_ne!(word(5), 0xe7, "a plain tic gives its skill's damage type");
        } else {
            assert_eq!(word(5), 0xe7);
        }
    }
}

/// A lifetap heals the caster by the damage before the rune (attack.cpp:4092-4098): a target whose spell rune absorbs it all
/// still gives the caster the heal.
#[tokio::test]
async fn a_lifetap_heals_by_the_damage_before_the_rune() {
    let (mut s, client, npc) = world();
    let mut tap = sp(777);
    tap.formula.target_type = 13;
    s.spells.insert_for_test(tap);
    s.spells
        .insert_for_test(ds_spell(901, ABSORB_MAGIC, 1000, 0));
    put_buff(&mut s, npc, 901, |r| r.magic_rune = 1000);
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .set_combat_hp(300);
    s.apply_spell_damage(client, npc, 100, 777, false).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 1000, "the rune took it all");
    assert_eq!(s.entity.clients[&client].combat_hp(), 400);
}

#[tokio::test]
async fn a_damage_shield_hurts_the_melee_attacker() {
    let (mut s, client, npc) = world();
    let mut ds = sp(902);
    ds.formula.effect_id[0] = DAMAGE_SHIELD;
    ds.formula.formula[0] = 100;
    ds.formula.base_value[0] = -7;
    ds.formula.buff_duration = 50;
    s.spells.insert_for_test(ds);
    put_buff(&mut s, client, 902, |_| {});
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 490);
    assert_eq!(
        s.entity.npcs[&npc].current_hp, 993,
        "the attacker took the shield"
    );
    // a spell does not trigger the shield
    s.apply_spell_damage(npc, client, 10, 777, true).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 993);
}

fn ds_spell(id: u16, effect: i32, base: i32, resist: i32) -> SpellData {
    let mut ds = sp(id);
    ds.formula.effect_id[0] = effect;
    ds.formula.formula[0] = 100;
    ds.formula.base_value[0] = base;
    ds.formula.buff_duration = 50;
    ds.formula.resist_type = resist;
    ds
}

fn damage_packets(s: &Server, id: u16) -> Vec<eq_rof2::structs::emu::CombatDamage_Struct> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_Damage)
        .filter_map(|(_, b)| eq_rof2::pod::read(b).ok())
        .collect()
}

/// The shield sends OP_Damage (type from the spell: burn for fire) and the "was hit by non-melee"
/// line, before a killing hit too; a shield that is only a worn item's does nothing.
#[tokio::test]
async fn the_damage_shield_packet_message_and_killing_hits() {
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 2));
    put_buff(&mut s, client, 902, |_| {});
    s.apply_melee_damage(npc, client, &hit(10)).await;
    let ds: Vec<_> = damage_packets(&s, client)
        .into_iter()
        .filter(|p| p.spellid == 0 && p.source == client)
        .collect();
    assert_eq!(ds.len(), 1, "one damage shield packet");
    assert_eq!(
        (ds[0].target, ds[0].r#type, ds[0].damage as i32),
        (npc, 248, -7)
    );
    // the shield answers a hit that kills the wearer too (Mob::Damage runs it first)
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
    put_buff(&mut s, npc, 902, |_| {});
    s.entity.npcs.get_mut(&npc).unwrap().current_hp = 5;
    s.apply_melee_damage(client, npc, &hit(10)).await;
    assert!(!s.entity.npcs.contains_key(&npc) || s.entity.npcs[&npc].current_hp <= 0);
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        493,
        "the killer took the shield"
    );
    // a +damage shield on an item without a shield spell does nothing
    let (mut s, client, npc) = world();
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9100;
    d.Slots = 0x7f_ffff;
    d.DamageShield = 5;
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .items
        .inv
        .put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
}

/// A bystander 120 units from the shield's wearer sees the shield hit, as anyone within 200 does
/// (Mob::DamageShield's QueueCloseClients). Before, only those within Range:DamageMessages (50) did.
#[tokio::test]
async fn a_bystander_within_200_sees_the_damage_shield() {
    let (mut s, client, npc) = world();
    let mut b = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    b.client_state = ClientState::Connected;
    b.conn_state = ConnState::ClientConnectFinished;
    b.position[0] = 120.0;
    let bystander = s.entity.add_client(b);
    s.spells
        .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 2));
    put_buff(&mut s, client, 902, |_| {});
    s.apply_melee_damage(npc, client, &hit(10)).await;
    let seen = damage_packets(&s, bystander)
        .into_iter()
        .filter(|p| p.spellid == 0 && p.source == client && p.target == npc)
        .count();
    assert_eq!(seen, 1);
}

/// `Mob::DamageShield(attacker, true)`: the spell damage shield counts the worn items' effects too. Before, only
/// the buffs and the AAs did and a worn shield never answered a spell.
#[tokio::test]
async fn a_worn_spell_damage_shield_answers_a_spell() {
    let (mut s, client, npc) = world();
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx = vec![crate::spell_bonuses::Fx {
        id: SPELL_DAMAGE_SHIELD,
        value: -7,
        ..Default::default()
    }];
    let before = s.entity.npcs[&npc].current_hp;
    s.damage_shield(client, npc, true, false).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, before - 7);
}

/// A reverse damage shield is on the attacker; a positive shield heals the attacker; the attacker's
/// mitigation reduces the shield (amount, then percent).
#[tokio::test]
async fn reverse_shields_healing_shields_and_mitigation() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(ds_spell(903, REVERSE_DS, -9, 0));
    put_buff(&mut s, npc, 903, |_| {});
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(
        s.entity.npcs[&npc].current_hp, 991,
        "the reverse shield hurt its own wearer"
    );
    // healing shield
    let (mut s, client, npc) = world();
    s.entity.npcs.get_mut(&npc).unwrap().current_hp = 900;
    s.spells
        .insert_for_test(ds_spell(904, DAMAGE_SHIELD, 20, 0));
    put_buff(&mut s, client, 904, |_| {});
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.npcs[&npc].current_hp, 920);
    // mitigation: 3 off the amount (-7 + 3 = -4), then 50 percent
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
    put_buff(&mut s, client, 902, |_| {});
    s.spells
        .insert_for_test(ds_spell(905, DS_MITIGATION_AMOUNT, -3, 0));
    s.spells
        .insert_for_test(ds_spell(906, DS_MITIGATION_PERCENT, -50, 0));
    let b = s.buffs_mut(npc).unwrap();
    b.slots.resize_with(4, || None);
    for (i, sid) in [(0usize, 905u16), (1, 906)] {
        b.slots[i] = Some(Buff {
            row: CharacterBuffs {
                spell_id: sid,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }
    s.apply_melee_damage(npc, client, &hit(10)).await;
    // 7 - 3 = 4, and the percent buff (-50 means 50 percent less): 4 - 4 * 50 / 100... the sign of the
    // percent is the C++'s: ds_mitigation = item - spell percent = 0 - (-50) = 50; DS -= DS * 50 / 100
    assert_eq!(s.entity.npcs[&npc].current_hp, 1000 - 2);
    // Shielding Resistance (SE 305): the attacker's off-hand hit takes 50 percent off a -10 shield; a
    // primary hit takes none
    for (hand, left) in [(14, 1000 - 5), (13, 1000 - 10)] {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(907, DAMAGE_SHIELD, -10, 0));
        put_buff(&mut s, client, 907, |_| {});
        s.spells.insert_for_test(ds_spell(908, 305, 50, 0));
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: 908,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        let h = DamageHitInfo {
            damage_done: 10,
            hand,
            ..Default::default()
        };
        s.apply_melee_damage(npc, client, &h).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, left, "hand {hand}");
    }
}

#[test]
fn worn_focus_items_improve_the_matching_casts_only() {
    let (mut s, client, _npc) = world();
    let mut focus = sp(600);
    focus.formula.effect_id[0] = IMPROVED_DAMAGE;
    focus.formula.base_value[0] = 20;
    focus.formula.effect_id[1] = 138; // detrimental spells only
    focus.formula.base_value[1] = 0;
    s.spells.insert_for_test(focus);
    let mut cost = sp(601);
    cost.formula.effect_id[0] = REDUCE_MANA_COST;
    cost.formula.base_value[0] = 10;
    s.spells.insert_for_test(cost);
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9001;
    d.Slots = 0x7f_ffff;
    d.Focus.Effect = 600;
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.items.inv.put_item(
        2,
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
    );
    let mut d2: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d2.ID = 9002;
    d2.Slots = 0x7f_ffff;
    d2.Focus.Effect = 601;
    c.items.inv.put_item(
        3,
        ItemInstance::new(Arc::new(d2), 0, &mut Serials::default()),
    );
    let mut nuke = sp(10);
    nuke.formula.detrimental = true;
    nuke.formula.classes = [10; 16];
    nuke.formula.classes[7] = 255;
    let mut heal = sp(11);
    heal.formula.classes = [10; 16];
    heal.formula.classes[7] = 255;
    heal.formula.detrimental = false;
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 20);
    assert_eq!(
        s.focus_effect(client, FocusKind::Damage, &heal),
        0,
        "limited to detrimental"
    );
    assert_eq!(s.focus_effect(client, FocusKind::ManaCost, &nuke), 10);
    assert_eq!(s.focus_effect(client, FocusKind::Haste, &nuke), 0);
    // the formulas read them from the caster's Mob
    let m = s.spell_mob_for(client, &nuke).unwrap();
    assert_eq!(m.focus[focus::MANA_COST], 10);
}

/// DoCastSpell reads the cast time's focus after the refusals (spells.cpp:196-228): a stunned caster's press of a
/// gem says no "feels alive with power" line. Before, the focus was read and named before the refusal.
#[tokio::test]
async fn a_refused_cast_names_no_focus() {
    let (mut s, client, npc) = world();
    let mut haste = sp(620);
    haste.formula.effect_id[0] = INCREASE_SPELL_HASTE;
    haste.formula.base_value[0] = 20;
    s.spells.insert_for_test(haste);
    let mut nuke = sp(12);
    nuke.formula.detrimental = true;
    nuke.formula.classes = [10; 16];
    nuke.formula.classes[7] = 255; // not a bard song
    nuke.formula.cast_time = 3000;
    nuke.formula.target_type = 5;
    s.spells.insert_for_test(nuke);
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9003;
    d.Slots = 0x7f_ffff;
    d.Focus.Effect = 620;
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells[0] = 12;
    c.pp.gm = 1;
    c.items.inv.put_item(
        2,
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
    );
    let mut press: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
    press.spell_id = 12;
    press.inventoryslot = 0xFFFF;
    press.target_id = u32::from(npc);
    let press = eq_rof2::pod::to_vec(&press);
    for stunned in [true, false] {
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.combat.stun.disable();
        if stunned {
            c.combat.stun.start(5000);
        }
        c.outbox.clear();
        s.handle_cast_spell(client, &press).await;
        let named = s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage);
        assert_eq!(named, !stunned, "stunned {stunned}");
    }
    // too little mana: DoCastSpell has read the cast time, and named its focus, by then (spells.cpp:381, :423)
    let mut dear = s.spells.get(12).unwrap().as_ref().clone();
    dear.formula.mana = 50;
    s.spells.insert_for_test(dear);
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.casting = Default::default();
    c.mana = 0;
    c.outbox.clear();
    s.handle_cast_spell(client, &press).await;
    assert!(
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage),
        "no mana, the focus spoke"
    );
    // an AA's spell too: nothing of the focus while stunned
    let entry = s.spells.get(12).unwrap().clone();
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.casting = Default::default();
    c.combat.stun.start(5000);
    c.outbox.clear();
    assert!(!s.begin_aa_cast(client, entry, npc, 1, (1, 0)).await);
    assert!(
        !s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage),
        "a refused AA"
    );
}

/// A range focus (SE 129) on a buff with three hits, a haste focus on another, and a nuke of range 100 at a target
/// 130 units away.
fn focused_caster(cast_time: u32) -> (Server, u16, u16) {
    let (mut s, client, npc) = world();
    s.zone.as_mut().unwrap().can_combat = true;
    for (id, effect) in [(621, INCREASE_RANGE), (622, INCREASE_SPELL_HASTE)] {
        let mut f = sp(id);
        f.formula.effect_id[0] = effect;
        f.formula.base_value[0] = 50;
        s.spells.insert_for_test(f);
    }
    let mut nuke = crate::spell_effects::tests::spell(12, 0, -10, 0, true);
    nuke.formula.classes = [10; 16];
    nuke.formula.classes[7] = 255;
    nuke.formula.cast_time = cast_time;
    nuke.formula.target_type = 5;
    nuke.formula.mana = 5;
    nuke.range = 100.0;
    nuke.npc_no_los = true;
    s.spells.insert_for_test(nuke);
    s.entity.npcs.get_mut(&npc).unwrap().position = [130.0, 0.0, 0.0, 0.0];
    let b = s.buffs_mut(client).unwrap();
    b.slots.resize_with(4, || None);
    for (slot, spell_id) in [(0, 621), (1, 622)] {
        b.slots[slot] = Some(Buff {
            row: CharacterBuffs {
                spell_id,
                caster_level: 30,
                ticsremaining: 50,
                numhits: 3,
                ..Default::default()
            },
            caster: 0,
        });
    }
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.position = [0.0; 4];
    c.pp.gm = 1;
    c.pp.mem_spells[0] = 12;
    c.max_mana = 100;
    c.mana = 100;
    (s, client, npc)
}

/// `CastSpell` asks no range of an AA's spell (spells.cpp:196-228); `SpellFinished` does, with the focused range
/// (:2505-2552). Before, a target beyond the spell's own range and inside the focused one was refused at once.
#[tokio::test]
async fn an_aa_reaches_as_far_as_the_range_focus_takes_it() {
    let (mut s, client, npc) = focused_caster(0);
    let entry = s.spells.get(12).unwrap().clone();
    assert!(s.begin_aa_cast(client, entry, npc, 1, (1, 0)).await);
    assert_eq!(s.entity.npcs[&npc].current_hp, 990);
}

/// A cast reads the cast time's foci as it begins, a timed spell's only (`if (cast_time)`, spells.cpp:377-382), and the
/// others as it finishes, each once: a refused one uses no hit of the others' buffs, a finished one a hit of each.
/// Before, an instant spell took a hit of the haste focus too.
#[tokio::test]
async fn a_cast_takes_one_hit_of_each_focus_buff() {
    for (cast_time, refused, finished) in [(3000, [3, 2], [2, 1]), (0, [3, 3], [2, 3])] {
        let (mut s, client, npc) = focused_caster(cast_time);
        let mut press: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        press.spell_id = 12;
        press.inventoryslot = 0xFFFF;
        press.target_id = u32::from(npc);
        let press = eq_rof2::pod::to_vec(&press);
        let hits = |s: &Server| {
            let slots = &s.entity.clients[&client].buffs.slots;
            [0, 1].map(|i| slots[i].as_ref().map_or(0, |b| b.row.numhits))
        };
        s.entity.clients.get_mut(&client).unwrap().mana = 0;
        s.handle_cast_spell(client, &press).await;
        assert_eq!(hits(&s), refused, "no mana, cast time {cast_time}");
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.casting = Default::default();
        c.mana = 100;
        s.handle_cast_spell(client, &press).await;
        crate::timer::set_for_test(20_000);
        s.process_client_spells().await;
        assert_eq!(hits(&s), finished, "a finished cast, cast time {cast_time}");
    }
}

/// `CastSpell` hastes a click's cast time (spells.cpp:385) by a focus whose limit (SE 415) takes item clicks.
/// Before, the click's cast time was read without any focus.
#[tokio::test]
async fn a_clicks_cast_time_takes_a_haste_focus() {
    let (mut s, client, npc) = focused_caster(0);
    let mut f = (*s.spells.get(622).unwrap().clone()).clone();
    f.formula.effect_id[1] = 415;
    f.formula.base_value[1] = -1;
    f.limit_value[1] = -1;
    f.formula.max_value[1] = -1;
    s.spells.insert_for_test(f);
    let entry = s.spells.get(12).unwrap().clone();
    s.cast_spell_from_item_slot(client, npc, &entry, 23, 3000)
        .await;
    let left = s.entity.clients[&client]
        .casting
        .active
        .as_ref()
        .map(|c| c.timer.remaining());
    assert!(left.is_some_and(|ms| ms < 3000), "{left:?}");
}

/// `NPC::GetFocusEffect`: an NPC's equipped focus item counts with Spells:NPC_UseFocusFromItems only.
#[test]
fn an_npcs_focus_item_counts_under_the_rule() {
    let (mut s, _client, npc) = world();
    let mut focus = sp(610);
    focus.formula.effect_id[0] = IMPROVED_DAMAGE;
    focus.formula.base_value[0] = 25;
    s.spells.insert_for_test(focus);
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9010;
    d.Focus.Effect = 610;
    s.entity.npcs.get_mut(&npc).unwrap().equipment[2] = Some(Arc::new(d));
    let mut nuke = sp(12);
    nuke.formula.detrimental = true;
    let level = s.entity.npcs[&npc].level;
    nuke.formula.classes = [level; 16];
    nuke.formula.classes[7] = 255; // not a bard song
    assert_eq!(
        s.focus_effect(npc, FocusKind::Damage, &nuke),
        0,
        "the rule is off"
    );
    s.rules.set("Spells:NPC_UseFocusFromItems", "true");
    assert_eq!(s.focus_effect(npc, FocusKind::Damage, &nuke), 25);
}

/// The real Burning Affliction II (2367): +100 % damage (limit 100), max level 44 (5 percent less per level
/// over), detrimental only: a level 32 nuke of the caster's class gets the full 100.
#[test]
fn a_worn_damage_focus_with_a_level_limit_applies_to_a_nuke_of_the_casters_class() {
    let (mut s, client, _npc) = world();
    let class = s.entity.clients[&client].class_;
    let mut focus = sp(2367);
    focus.formula.effect_id[0] = IMPROVED_DAMAGE;
    focus.formula.base_value[0] = 100;
    focus.limit_value[0] = 100;
    focus.formula.effect_id[1] = 134;
    focus.formula.base_value[1] = 44;
    focus.limit_value[1] = 5;
    focus.formula.effect_id[2] = 138;
    focus.formula.base_value[2] = 0;
    s.spells.insert_for_test(focus);
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 1501;
    d.Slots = 4;
    d.Focus.Effect = 2367;
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .items
        .inv
        .put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
    let mut nuke = sp(71);
    nuke.formula.detrimental = true;
    nuke.formula.classes = [255; 16];
    nuke.formula.classes[usize::from(class) - 1] = 32;
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 100);
}

fn worn(s: &mut Server, client: u16, slot: i16, id: u32, focus: i32, aug_focus: i32) {
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    d.Slots = 0x7f_ffff;
    d.Focus.Effect = focus;
    let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
    if aug_focus != 0 {
        let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        a.ID = id + 1;
        a.Focus.Effect = aug_focus;
        inst.put_augment(
            0,
            ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
        );
    }
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .items
        .inv
        .put_item(slot, inst);
}

fn focus_of(id: u16, effect: i32, base: i32, limit: i32) -> SpellData {
    let mut f = sp(id);
    f.formula.effect_id[0] = effect;
    f.formula.base_value[0] = base;
    f.limit_value[0] = limit;
    f
}

fn nuke() -> SpellData {
    let mut n = sp(10);
    n.formula.detrimental = true;
    n.formula.classes = [10; 16];
    n.formula.classes[7] = 255; // not a bard song
    n
}

/// SE_CastonFocusEffect (407): a focus whose limits pass queues a self cast of the named spell, but not
/// when it is the spell being focused, and not when a limit fails.
#[test]
fn caston_focus_effect_queues_the_named_spell() {
    let (mut s, client, _) = world();
    let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
    f.formula.effect_id[1] = 407;
    f.formula.base_value[1] = 777;
    s.spells.insert_for_test(f);
    s.spells.insert_for_test(sp(777));
    worn(&mut s, client, 2, 9001, 600, 0);
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 20);
    // LiveLikeFocusEffects reads the focus twice (the best pick, then the roll) and C++ casts on both
    assert!(!s.fade_casts.is_empty() && s.fade_casts.iter().all(|c| *c == (client, 777)));
    // the focused spell is the named one: no cast
    s.fade_casts.clear();
    let mut same = nuke();
    same.id = 777;
    s.focus_effect(client, FocusKind::Damage, &same);
    assert!(s.fade_casts.is_empty());
}

/// Item, augment, buff and AA foci add up (GetFocusEffect: realTotal + realTotal2 + realTotal3), the item
/// is named in the "feels alive with power" message.
#[test]
fn item_augment_buff_and_aa_foci_add_up() {
    let (mut s, client, _) = world();
    s.spells
        .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
    s.spells
        .insert_for_test(focus_of(601, IMPROVED_DAMAGE, 9, 0));
    s.spells
        .insert_for_test(focus_of(602, IMPROVED_DAMAGE, 7, 0));
    // the item's own focus (20) loses to its augment's focus: the best of them counts
    worn(&mut s, client, 2, 9001, 600, 601);
    put_buff(&mut s, client, 602, |_| {});
    // AA ability 10, rank 100 carries a damage focus
    use eq_db_repos::tables::{aa_ability::AaAbility, aa_rank_effects::AaRankEffects};
    let data = crate::aa::AaData::from_rows(
        vec![AaAbility {
            id: 10,
            first_rank_id: 100,
            classes: 65535,
            ..Default::default()
        }],
        vec![crate::aa_tests::rank(100, 1, 1, -1)],
        vec![AaRankEffects {
            rank_id: 100,
            slot: 1,
            effect_id: IMPROVED_DAMAGE,
            base1: 3,
            base2: 0,
        }],
        vec![],
    );
    s.zone.as_mut().unwrap().aa = Arc::new(data);
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .aa
        .ranks
        .insert(10, (1, 0));
    assert_eq!(
        s.focus_effect(client, FocusKind::Damage, &nuke()),
        20 + 7 + 3
    );
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(
        c.outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == 1235u32.to_le_bytes())),
        "the item's message (ALIVE_WITH_POWER)"
    );
    // an augment alone
    let (mut s, client, _) = world();
    s.spells
        .insert_for_test(focus_of(601, IMPROVED_HEAL, 11, 0));
    worn(&mut s, client, 2, 9001, 0, 601);
    let mut heal = nuke();
    heal.formula.detrimental = false;
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &heal), 11);
}

/// GetSympatheticProcChances: (6 per minute / 100) x (rate / 10) x the cast time mod x the item rate;
/// a buff with SE_SympatheticProc whose chance is sure gives its limit value as the proc.
#[tokio::test]
async fn a_sympathetic_focus_buff_procs_its_spell() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let mut nuke = spell(332, 0, -10, 0, true);
    nuke.formula.cast_time = 2000;
    assert!((sympathetic_proc_chance(&nuke, 100, 0, 6.0) - 0.15).abs() < 1e-6);
    assert!((sympathetic_proc_chance(&nuke, 100, 100, 6.0) - 0.30).abs() < 1e-6);
    nuke.formula.cast_time = 4000;
    assert!((sympathetic_proc_chance(&nuke, 100, 0, 6.0) - 0.6 * 0.501).abs() < 1e-4);

    let (mut s, caster, _) = zone_fixture();
    assert_eq!(s.sympathetic_proc(caster, &nuke), None);
    let mut focus = spell(330, 383, 1000, 10, false);
    focus.limit_value[0] = 331;
    s.spells.insert_for_test(focus.clone());
    s.spells.insert_for_test(nuke.clone());
    let m = s.spell_mob(caster).unwrap();
    s.land_spell(caster, caster, &m, &focus).await;
    assert_eq!(s.sympathetic_proc(caster, &nuke), Some(331));
}

/// `GetSympatheticFocusEffect` reads the AA ranks too (spell_effects.cpp:6476): a purchased AA rank with SE_SympatheticProc (the proc
/// is the effect's limit value) procs after a spell it is not limited out of (here a minimum of 2 tics, SE_LimitMinDur).
#[tokio::test]
async fn a_sympathetic_aa_rank_procs_its_spell() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    use eq_db_repos::tables::{aa_ability::AaAbility, aa_rank_effects::AaRankEffects};
    let mut dot = spell(333, 0, -10, 10, true);
    dot.formula.cast_time = 2000;
    let mut nuke = spell(334, 0, -10, 0, true);
    nuke.formula.cast_time = 2000;
    let (mut s, caster, _) = zone_fixture();
    s.spells.insert_for_test(dot.clone());
    s.spells.insert_for_test(nuke.clone());
    let effect = |slot, effect_id, base1, base2| AaRankEffects {
        rank_id: 100,
        slot,
        effect_id,
        base1,
        base2,
    };
    let data = crate::aa::AaData::from_rows(
        vec![AaAbility {
            id: 10,
            first_rank_id: 100,
            classes: 65535,
            ..Default::default()
        }],
        vec![crate::aa_tests::rank(100, 1, 1, -1)],
        vec![effect(1, 383, 1000, 331), effect(2, 140, 2, 0)],
        vec![],
    );
    s.zone.as_mut().unwrap().aa = Arc::new(data);
    assert_eq!(s.sympathetic_proc(caster, &dot), None, "not bought");
    s.entity
        .clients
        .get_mut(&caster)
        .unwrap()
        .aa
        .ranks
        .insert(10, (1, 0));
    assert_eq!(s.sympathetic_proc(caster, &dot), Some(331));
    assert_eq!(
        s.sympathetic_proc(caster, &nuke),
        None,
        "under the duration limit"
    );
}

/// `Mob::TrySympatheticProc` is for a client, bot or merc: a bot's worn item with a sympathetic focus procs.
#[tokio::test]
async fn a_bots_worn_item_procs_a_sympathetic_spell() {
    use crate::bot::spawn::bot_from_data;
    use crate::spell_effects::tests::spell;
    use eq_db_repos::tables::bot_data::BotData;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    s.zone = Some(z);
    let mut nuke = spell(332, 0, -10, 0, true);
    nuke.formula.cast_time = 2000;
    let mut focus = spell(330, 383, 1000, 10, false);
    focus.limit_value[0] = 331;
    s.spells.insert_for_test(focus);
    s.spells.insert_for_test(nuke.clone());
    let row = BotData {
        bot_id: 3,
        owner_id: 42,
        name: "Zapper".into(),
        race: 1,
        class_: 12,
        level: 60,
        hp: 500,
        ..Default::default()
    };
    let bot = s.add_bot(bot_from_data(&row, None));
    assert_eq!(s.sympathetic_proc(bot, &nuke), None, "no item, no buff");
    let mut item: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    item.Focus.Effect = 330;
    s.entity
        .npcs
        .get_mut(&bot)
        .unwrap()
        .bot
        .as_mut()
        .unwrap()
        .worn
        .push(crate::bot::WornItem {
            slot: 1,
            item: std::sync::Arc::new(item),
            color: 0,
            inst: None,
            charges: 1,
        });
    assert_eq!(s.sympathetic_proc(bot, &nuke), Some(331));
}

/// A focus limited by a maximum level loses `limit` percent per level over it (lvlModifier),
/// `not_focusable` spells get nothing unless the focus overrides it, a base and a limit roll between.
#[test]
fn focus_level_modifier_not_focusable_and_rolls() {
    let (mut s, client, _) = world();
    let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
    f.formula.effect_id[1] = 134; // max level 8, 5 percent less per level over
    f.formula.base_value[1] = 8;
    f.limit_value[1] = 5;
    s.spells.insert_for_test(f);
    worn(&mut s, client, 2, 9001, 600, 0);
    let mut at = |level: u8| {
        let mut n = nuke();
        n.formula.classes = [level; 16];
        n.formula.classes[7] = 255;
        s.focus_effect(client, FocusKind::Damage, &n)
    };
    assert_eq!(at(8), 20);
    assert_eq!(at(10), 20 * 90 / 100, "two levels over: 90 percent");
    assert_eq!(at(40), 0, "30 percent... 160 percent off: nothing left");
    // not_focusable
    let (mut s, client, _) = world();
    s.spells
        .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
    worn(&mut s, client, 2, 9001, 600, 0);
    let mut n = nuke();
    n.not_focusable = true;
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 0);
    let mut over = focus_of(601, IMPROVED_DAMAGE, 20, 0);
    over.formula.effect_id[1] = FF_OVERRIDE_NOT_FOCUSABLE;
    over.formula.base_value[1] = 1;
    s.spells.insert_for_test(over);
    worn(&mut s, client, 3, 9003, 601, 0);
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
    // improved heal rolls between base and limit like damage does
    let (mut s, client, _) = world();
    s.spells
        .insert_for_test(focus_of(600, IMPROVED_HEAL, 10, 30));
    worn(&mut s, client, 2, 9001, 600, 0);
    let mut heal = nuke();
    heal.formula.detrimental = false;
    let rolls: Vec<i32> = (0..40)
        .map(|_| s.focus_effect(client, FocusKind::Heal, &heal))
        .collect();
    assert!(rolls.iter().all(|r| (10..=30).contains(r)));
    assert!(
        rolls.iter().min() != rolls.iter().max(),
        "it varies: {rolls:?}"
    );
}

/// buff slot `slot` of `id` is spell `spell` (rows set by `f`)
fn buff_at(s: &mut Server, id: u16, slot: usize, spell: u16, f: impl FnOnce(&mut CharacterBuffs)) {
    let mut row = CharacterBuffs {
        spell_id: spell,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    f(&mut row);
    let b = s.buffs_mut(id).unwrap();
    if b.slots.len() < 6 {
        b.slots.resize_with(6, || None);
    }
    b.slots[slot] = Some(Buff { row, caster: 0 });
}

fn rune_spell(id: u16, effect: i32, base: i32, limit: i32, max: i32) -> SpellData {
    let mut r = ds_spell(id, effect, base, 0);
    r.limit_value[0] = limit;
    r.formula.max_value[0] = max;
    r
}

fn melee_rune_of(s: &Server, id: u16, slot: usize) -> Option<u32> {
    s.entity.clients[&id].buffs.slots[slot]
        .as_ref()
        .map(|b| b.row.melee_rune)
}

/// Only the lowest rune takes a hit (spellbonuses.MeleeRune names one slot); a rune that is taken whole
/// shows as DMG_RUNE (-6); spells meet the plain runes then the magic runes, a DoT neither.
#[tokio::test]
async fn one_rune_per_hit_and_spells_meet_both_kinds() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(ds_spell(910, RUNE, 10, 0));
    buff_at(&mut s, client, 0, 910, |r| r.melee_rune = 10);
    buff_at(&mut s, client, 1, 910, |r| r.melee_rune = 30);
    s.apply_melee_damage(npc, client, &hit(25)).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        485,
        "10 absorbed, 15 through"
    );
    assert_eq!(melee_rune_of(&s, client, 0), None, "the first rune is gone");
    assert_eq!(
        melee_rune_of(&s, client, 1),
        Some(30),
        "the second one was not touched"
    );
    // taken whole: the packet shows DMG_RUNE
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    let taken = s.reduce_damage(client, 20, DamageKind::Melee);
    let from = s.combat_body(npc).unwrap();
    s.send_melee_damage(
        npc,
        client,
        &DamageHitInfo {
            damage_done: taken,
            ..Default::default()
        },
        from,
    );
    assert!(
        damage_packets(&s, client)
            .iter()
            .any(|p| p.damage as i32 == -6)
    );
    assert_eq!(melee_rune_of(&s, client, 1), Some(10));
    // a spell: the plain rune (10) first, then the magic rune
    s.spells.insert_for_test(ds_spell(911, ABSORB_MAGIC, 50, 0));
    buff_at(&mut s, client, 2, 911, |r| r.magic_rune = 50);
    assert_eq!(s.reduce_damage(client, 30, DamageKind::Spell), 0);
    assert_eq!(
        melee_rune_of(&s, client, 1),
        None,
        "the plain rune (10) was used up"
    );
    let magic = s.entity.clients[&client].buffs.slots[2]
        .as_ref()
        .unwrap()
        .row
        .magic_rune;
    assert_eq!(magic, 30, "the magic rune took the other 20");
    // a DoT tick meets neither
    assert_eq!(s.reduce_damage(client, 15, DamageKind::Dot), 15);
}

/// A threshold guard that is used up goes through Mob::TryFadeEffect (SE_CastOnRuneFadeEffect), melee
/// and spell alike. Before, the buff faded and cast nothing.
#[tokio::test]
async fn a_used_up_threshold_guard_casts_its_fade_spell() {
    let (mut s, client, _npc) = world();
    s.spells.insert_for_test(ds_spell(931, RUNE, 10, 0));
    for (guard, kind) in [
        (MELEE_THRESHOLD_GUARD, DamageKind::Melee),
        (SPELL_THRESHOLD_GUARD, DamageKind::Spell),
    ] {
        let mut g = rune_spell(930, guard, 50, 1, 5);
        g.formula.effect_id[1] = 333; // SE_CastOnRuneFadeEffect
        g.formula.base_value[1] = 931;
        s.spells.insert_for_test(g);
        buff_at(&mut s, client, 0, 930, |r| {
            r.melee_rune = 5;
            r.magic_rune = 5;
        });
        assert_eq!(s.reduce_damage(client, 100, kind), 95);
        assert_eq!(std::mem::take(&mut s.fade_casts), vec![(client, 931)]);
    }
}

/// SE_MitigateMeleeDamage: a percent, capped per hit, out of a pool; SE_MitigateSpellDamage and
/// SE_MitigateDotDamage the same for spells and DoTs.
#[tokio::test]
async fn mitigation_runes_cap_per_hit_and_draw_on_their_pool() {
    let (mut s, client, _npc) = world();
    // 50 percent, at most 4 a hit, a pool of 20
    s.spells
        .insert_for_test(rune_spell(920, MITIGATE_MELEE, 50, 4, 20));
    buff_at(&mut s, client, 0, 920, |r| r.melee_rune = 20);
    assert_eq!(s.reduce_damage(client, 10, DamageKind::Melee), 6);
    assert_eq!(melee_rune_of(&s, client, 0), Some(16));
    // a small hit: 50 percent of 6 = 3 (under the cap)
    assert_eq!(s.reduce_damage(client, 6, DamageKind::Melee), 3);
    assert_eq!(melee_rune_of(&s, client, 0), Some(13));
    // the pool runs dry: what is left of the rune is taken and the buff fades
    buff_at(&mut s, client, 0, 920, |r| r.melee_rune = 3);
    assert_eq!(s.reduce_damage(client, 10, DamageKind::Melee), 7);
    assert_eq!(melee_rune_of(&s, client, 0), None);
    // spells
    s.spells
        .insert_for_test(rune_spell(921, MITIGATE_SPELL, 25, 0, 100));
    buff_at(&mut s, client, 1, 921, |r| r.magic_rune = 100);
    assert_eq!(s.reduce_damage(client, 40, DamageKind::Spell), 30);
    assert_eq!(
        s.entity.clients[&client].buffs.slots[1]
            .as_ref()
            .unwrap()
            .row
            .magic_rune,
        90
    );
    // a worn SPA 161 / 450 is shielding too (AffectMagicalDamage's itembonuses.Mitigate*Rune). Before, it was ignored.
    s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx = vec![
        crate::spell_bonuses::Fx {
            id: MITIGATE_SPELL,
            value: 20,
            ..Default::default()
        },
        crate::spell_bonuses::Fx {
            id: MITIGATE_DOT,
            value: 10,
            ..Default::default()
        },
    ];
    assert_eq!(s.reduce_damage(client, 100, DamageKind::Spell), 60);
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .vitals
        .worn_fx
        .clear();
    // DoTs
    s.spells
        .insert_for_test(rune_spell(922, MITIGATE_DOT, 50, 0, 100));
    buff_at(&mut s, client, 2, 922, |r| r.dot_rune = 100);
    assert_eq!(s.reduce_damage(client, 20, DamageKind::Dot), 10);
    assert_eq!(
        s.entity.clients[&client].buffs.slots[2]
            .as_ref()
            .unwrap()
            .row
            .dot_rune,
        90
    );
}

/// SE_NegateAttacks takes the hits it has, then fades.
#[tokio::test]
async fn negate_attacks_absorbs_its_hits_and_fades() {
    let (mut s, client, npc) = world();
    let spell = rune_spell(930, NEGATE_ATTACKS, 2, 0, 0);
    s.spells.insert_for_test(spell.clone());
    let mob = s.spell_mob(client).unwrap();
    let mut buff = Buff {
        row: CharacterBuffs {
            spell_id: 930,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    };
    s.init_buff_runes(&mut buff, &spell, &mob, 0, &mob);
    assert_eq!(buff.row.numhits, 2);
    let b = s.buffs_mut(client).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(buff);
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 500);
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 500);
    assert!(
        s.entity.clients[&client].buffs.slots[0].is_none(),
        "out of hits"
    );
    s.apply_melee_damage(npc, client, &hit(10)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 490);
}

/// A NegateAttacks buff without a hit count keeps absorbing (the C++ counts below zero); one with a
/// count fades at its last hit.
#[tokio::test]
async fn negate_attacks_without_a_count_never_fades() {
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(rune_spell(931, NEGATE_ATTACKS, 2, 0, 0));
    buff_at(&mut s, client, 0, 931, |r| r.numhits = 0);
    for _ in 0..3 {
        s.apply_melee_damage(npc, client, &hit(10)).await;
    }
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        500,
        "every hit absorbed"
    );
    assert!(
        s.entity.clients[&client].buffs.slots[0].is_some(),
        "still there"
    );
}

/// ReduceAllDamage: a mana absorb pays its share with mana (only when there is enough), an endurance
/// absorb with endurance; both leave the hit smaller.
#[tokio::test]
async fn mana_and_endurance_absorb_part_of_a_melee_hit() {
    let (mut s, client, npc) = world();
    s.spells
        .insert_for_test(ds_spell(940, MANA_ABSORB_PERCENT_DAMAGE, 50, 0));
    buff_at(&mut s, client, 0, 940, |_| {});
    s.entity.clients.get_mut(&client).unwrap().max_mana = 100;
    s.entity.clients.get_mut(&client).unwrap().mana = 100;
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 490);
    assert_eq!(s.entity.clients[&client].mana, 90);
    // not enough mana: the whole hit
    s.entity.clients.get_mut(&client).unwrap().mana = 5;
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(s.entity.clients[&client].combat_hp(), 470);
    assert_eq!(s.entity.clients[&client].mana, 5);
    // endurance: 10 percent (base 1000 of 10000), 1 percent of that hit paid in endurance (limit 100)
    let (mut s, client, npc) = world();
    let mut e = ds_spell(941, ENDURANCE_ABSORB_PCT_DAMAGE, 1000, 0);
    e.limit_value[0] = 100;
    s.spells.insert_for_test(e);
    buff_at(&mut s, client, 0, 941, |_| {});
    s.entity.clients.get_mut(&client).unwrap().max_end = 100;
    s.entity.clients.get_mut(&client).unwrap().endurance = 50;
    s.apply_melee_damage(npc, client, &hit(100)).await;
    assert_eq!(
        s.entity.clients[&client].combat_hp(),
        410,
        "10 percent less"
    );
    assert_eq!(
        s.entity.clients[&client].endurance, 49,
        "at least one point"
    );
}

/// A buff counted in incoming hits or incoming damage loses a hit per melee hit and fades at none left.
#[tokio::test]
async fn incoming_hit_counters_fade_their_buffs() {
    let (mut s, client, npc) = world();
    let mut a = ds_spell(950, 254, 0, 0);
    a.numhits_type = NUMHIT_INCOMING_HIT_SUCCESS;
    let mut b = ds_spell(951, 254, 0, 0);
    b.numhits_type = NUMHIT_INCOMING_DAMAGE;
    s.spells.insert_for_test(a);
    s.spells.insert_for_test(b);
    buff_at(&mut s, client, 0, 950, |r| r.numhits = 2);
    buff_at(&mut s, client, 1, 951, |r| r.numhits = 1);
    // `Mob::CommonDamage` (attack.cpp:4173) counts an incoming hit success inside `if (damage > 0)` only: a
    // miss (0) or a dodge (-4) costs no counter
    for missed in [0, -4] {
        s.apply_melee_damage(npc, client, &hit(missed)).await;
    }
    let left = |s: &Server| {
        s.entity.clients[&client].buffs.slots[0]
            .as_ref()
            .map(|b| b.row.numhits)
    };
    assert_eq!(left(&s), Some(2), "no success, no counter");
    s.apply_melee_damage(npc, client, &hit(5)).await;
    assert_eq!(left(&s), Some(1));
    assert!(
        s.entity.clients[&client].buffs.slots[1].is_none(),
        "one damage hit"
    );
    s.apply_melee_damage(npc, client, &hit(5)).await;
    assert!(
        s.entity.clients[&client].buffs.slots[0].is_none(),
        "two hits"
    );
}

/// The attempt counters count every swing, hit or miss (`CommonDamage`: incoming on the defender, outgoing on
/// the attacker); the outgoing success counter only a hit (`CommonOutgoingHitSuccess`).
#[tokio::test]
async fn swing_attempt_and_success_counters() {
    let (mut s, client, npc) = world();
    for (id, kind) in [
        (952, NUMHIT_INCOMING_HIT_ATTEMPTS),
        (953, NUMHIT_OUTGOING_HIT_ATTEMPTS),
        (954, NUMHIT_OUTGOING_HIT_SUCCESS),
    ] {
        let mut sp = ds_spell(id, 254, 0, 0);
        sp.numhits_type = kind;
        s.spells.insert_for_test(sp);
    }
    buff_at(&mut s, npc, 0, 952, |r| r.numhits = 5);
    buff_at(&mut s, client, 0, 953, |r| r.numhits = 5);
    buff_at(&mut s, client, 1, 954, |r| r.numhits = 5);
    let left = |s: &mut Server, id: u16, slot: usize| {
        s.buffs_mut(id).unwrap().slots[slot]
            .as_ref()
            .map(|b| b.row.numhits)
    };
    // a miss
    s.deliver_hit(client, npc, hit(0), None).await;
    assert_eq!(
        (
            left(&mut s, npc, 0),
            left(&mut s, client, 0),
            left(&mut s, client, 1)
        ),
        (Some(4), Some(4), Some(5))
    );
    // a hit
    s.deliver_hit(client, npc, hit(5), None).await;
    assert_eq!(
        (
            left(&mut s, npc, 0),
            left(&mut s, client, 0),
            left(&mut s, client, 1)
        ),
        (Some(3), Some(3), Some(4))
    );
}

/// `Mob::CommonDamage` (attack.cpp:4062-4066) counts the attempts of every hit that is no spell: the /shield
/// share that `Damage` hands to the shielder and a script's `Damage` too, not only a swing's.
#[tokio::test]
async fn attempt_counters_count_the_shield_share_and_script_damage() {
    let (mut s, client, npc) = world();
    for (id, kind) in [
        (952, NUMHIT_INCOMING_HIT_ATTEMPTS),
        (953, NUMHIT_OUTGOING_HIT_ATTEMPTS),
    ] {
        let mut sp = ds_spell(id, 254, 0, 0);
        sp.numhits_type = kind;
        s.spells.insert_for_test(sp);
    }
    let shielder = s.add_npc(Npc::new(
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
    buff_at(&mut s, shielder, 0, 952, |r| r.numhits = 5);
    buff_at(&mut s, npc, 0, 953, |r| r.numhits = 5);
    let left = |s: &mut Server, id: u16| {
        s.buffs_mut(id).unwrap().slots[0]
            .as_ref()
            .map(|b| b.row.numhits)
    };
    s.entity.mob_mut(client).unwrap().combat.shield.shielder_id = shielder;
    s.entity
        .mob_mut(shielder)
        .unwrap()
        .combat
        .shield
        .shielder_max_distance = 100;
    // one hit on the shielded client is two damages: the shielder's share and the client's rest
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(
        (left(&mut s, shielder), left(&mut s, npc)),
        (Some(4), Some(3))
    );
    s.quest_damage(npc, shielder, 5, 0, 0).await;
    assert_eq!(
        (left(&mut s, shielder), left(&mut s, npc)),
        (Some(3), Some(2))
    );
    // `Client::Damage` returns for a dead player before anything (attack.cpp:1779)
    s.entity.clients.get_mut(&client).unwrap().combat.dead = true;
    s.apply_melee_damage(npc, client, &hit(20)).await;
    assert_eq!(
        (left(&mut s, shielder), left(&mut s, npc)),
        (Some(3), Some(2))
    );
}

/// `Mob::Damage(this, amount, 0, SkillEvocation, false)` (a resource tap with a negative base, spell_effects.cpp:9747;
/// SE_Duration_HP_Pct with a negative base, :4190): spell 0 is no spell, so it is a counted hit.
#[tokio::test]
async fn damage_to_oneself_of_no_spell_is_a_counted_hit() {
    let (mut s, client, _npc) = world();
    let mut counted = ds_spell(952, 254, 0, 0);
    counted.numhits_type = NUMHIT_INCOMING_HIT_ATTEMPTS;
    s.spells.insert_for_test(counted);
    let bleed = ds_spell(959, 524, -10, 0);
    s.spells.insert_for_test(bleed);
    buff_at(&mut s, client, 0, 952, |r| r.numhits = 5);
    let left = |s: &Server| {
        s.entity.clients[&client].buffs.slots[0]
            .as_ref()
            .map(|b| b.row.numhits)
    };
    let tap = ds_spell(958, 457, -500, 0);
    s.resource_tap(client, 100, &tap).await;
    assert_eq!(left(&s), Some(4), "resource tap");
    buff_at(&mut s, client, 1, 959, |_| {});
    crate::timer::set_for_test(20_000);
    s.process_spell_ticks().await;
    assert_eq!(left(&s), Some(3), "percent of hit points");
    // a melee lifetap of a negative percent (mob.cpp:6850-6866)
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .buffs
        .stats
        .melee_lifetap = -50;
    s.melee_life_tap(client, 100).await;
    assert_eq!(left(&s), Some(2), "negative melee lifetap");
}

/// A detrimental spell that lands or is resisted counts for the caster's outgoing and the target's incoming spells
/// (`SpellOnTarget`, spells.cpp:4527, :4636); a beneficial one counts for neither.
#[tokio::test]
async fn detrimental_spells_count_for_the_spell_hit_counters() {
    for (detrimental, resisted, counted) in [
        (true, false, true),
        (true, true, true),
        (false, false, false),
    ] {
        let (mut s, client, npc) = world();
        for (id, kind) in [(955, NUMHIT_OUTGOING_SPELLS), (956, NUMHIT_INCOMING_SPELLS)] {
            let mut sp = ds_spell(id, 254, 0, 0);
            sp.numhits_type = kind;
            s.spells.insert_for_test(sp);
        }
        buff_at(&mut s, client, 0, 955, |r| r.numhits = 5);
        buff_at(&mut s, npc, 0, 956, |r| r.numhits = 5);
        let mut sp = crate::spell_effects::tests::spell(
            957,
            79,
            if detrimental { -5 } else { 5 },
            0,
            detrimental,
        );
        sp.formula.target_type = 5;
        if resisted {
            // a resist that cannot fail
            sp.formula.resist_type = 1;
            sp.formula.resist_difficulty = 10_000;
        }
        s.spells.insert_for_test(sp);
        s.spell_on_target(client, npc, 957).await;
        let left = |s: &mut Server, id: u16| {
            s.buffs_mut(id).unwrap().slots[0]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        let want = if counted { Some(4) } else { Some(5) };
        assert_eq!(
            (left(&mut s, client), left(&mut s, npc)),
            (want, want),
            "detrimental {detrimental} resisted {resisted}"
        );
    }
}

#[test]
fn spell_class_and_subclass_limits() {
    let mut n = nuke();
    n.spell_class = 5;
    n.spell_subclass = 2;
    assert!(focus_allows(&focus_spell(&[(403, 5)]), &n, 10));
    assert!(!focus_allows(&focus_spell(&[(403, 6)]), &n, 10));
    assert!(!focus_allows(&focus_spell(&[(403, -5)]), &n, 10));
    assert!(focus_allows(&focus_spell(&[(403, 4), (403, 5)]), &n, 10));
    assert!(focus_allows(&focus_spell(&[(404, 2)]), &n, 10));
    assert!(!focus_allows(&focus_spell(&[(404, -2)]), &n, 10));
    assert!(!focus_allows(&focus_spell(&[(404, 3)]), &n, 10));
}

/// The flat and percent focus kinds take the base value of their effect from a buff of the caster, honour the
/// limits, and a matching buff with a hit count loses one hit per focused cast.
#[test]
fn fc_focus_kinds_read_buffs_and_count_hits() {
    let (mut s, client, _) = world();
    for (id, e, b) in [
        (600, 286, 50),
        (601, 392, 20),
        (602, 399, 25),
        (603, 357, 30),
        (604, 130, -20),
        (605, 131, 40),
    ] {
        s.spells.insert_for_test(focus_of(id, e, b, 0));
    }
    let n = nuke();
    let kinds = [
        (600, FocusKind::FcDamageAmt, 50),
        (601, FocusKind::FcHealAmt, 20),
        (602, FocusKind::Twincast, 25),
        (603, FocusKind::Mute, 30),
        (604, FocusKind::HateMod, -20),
        (605, FocusKind::ReagentCost, 40),
    ];
    for (i, (spell, kind, want)) in kinds.into_iter().enumerate() {
        buff_at(&mut s, client, i, spell, |_| {});
        assert_eq!(s.focus_effect(client, kind, &n), want, "{kind:?}");
        // a different kind finds nothing in that buff
        assert_eq!(s.focus_effect(client, FocusKind::Range, &n), 0);
        s.buffs_mut(client).unwrap().slots[i] = None;
    }
    // SE_TwinCastBlocker (39) in the spell takes the twincast away; a summon item spell no reagent focus
    buff_at(&mut s, client, 0, 602, |_| {});
    let mut blocked = nuke();
    blocked.formula.effect_id[1] = 39;
    assert_eq!(s.focus_effect(client, FocusKind::Twincast, &blocked), 0);
    buff_at(&mut s, client, 1, 605, |_| {});
    let mut summon = nuke();
    summon.formula.effect_id[1] = 32;
    assert_eq!(s.focus_effect(client, FocusKind::ReagentCost, &summon), 0);
    // the hit count of the focusing buff
    let (mut s, client, _) = world();
    s.spells.insert_for_test(focus_of(600, 286, 50, 0));
    buff_at(&mut s, client, 0, 600, |r| r.numhits = 2);
    assert_eq!(s.focus_effect(client, FocusKind::FcDamageAmt, &n), 50);
    assert_eq!(
        s.buffs_mut(client).unwrap().slots[0]
            .as_ref()
            .unwrap()
            .row
            .numhits,
        1
    );
    // a DoT tick does not count
    assert_eq!(
        s.focus_effect_ex(client, FocusKind::FcDamageAmt, &n, true),
        50
    );
    assert_eq!(
        s.buffs_mut(client).unwrap().slots[0]
            .as_ref()
            .unwrap()
            .row
            .numhits,
        1
    );
    assert_eq!(s.focus_effect(client, FocusKind::FcDamageAmt, &n), 50);
    assert!(
        s.buffs_mut(client).unwrap().slots[0].is_none(),
        "last hit fades the buff"
    );
}

/// A targeted focus (vulnerability, incoming damage) is read from the buffs of an NPC target.
#[test]
fn targeted_focus_reads_npc_buffs() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(focus_of(600, 296, 50, 0));
    s.spells.insert_for_test(focus_of(601, 297, 30, 0));
    buff_at(&mut s, npc, 0, 600, |_| {});
    buff_at(&mut s, npc, 1, 601, |_| {});
    let n = nuke();
    assert_eq!(s.focus_effect(npc, FocusKind::Vulnerability, &n), 50);
    assert_eq!(s.focus_effect(npc, FocusKind::DamageAmtIncoming, &n), 30);
    // a caster focus is not read from an NPC's buffs unless the rule says so
    s.spells.insert_for_test(focus_of(602, 286, 9, 0));
    buff_at(&mut s, npc, 2, 602, |_| {});
    assert_eq!(s.focus_effect(npc, FocusKind::FcDamageAmt, &n), 9);
    s.rules.set("Spells:NPC_UseFocusFromSpells", "false");
    assert_eq!(s.focus_effect(npc, FocusKind::FcDamageAmt, &n), 0);
    let _ = client;
}

#[test]
fn cast_spell_on_land_fires_from_the_targets_buffs() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(focus_of(600, 481, 100, 700));
    buff_at(&mut s, npc, 0, 600, |r| r.numhits = 2);
    assert_eq!(s.cast_spell_on_land_spells(npc, client, &nuke()), vec![700]);
    // the buff loses a hit per landing spell, and fades with the last
    assert_eq!(
        s.buffs_mut(npc).unwrap().slots[0]
            .as_ref()
            .unwrap()
            .row
            .numhits,
        1
    );
    // its own spell never triggers it
    let mut own = nuke();
    own.id = 600;
    assert!(s.cast_spell_on_land_spells(npc, client, &own).is_empty());
    // a failed chance roll casts nothing but still costs the hit
    s.spells.insert_for_test(focus_of(601, 481, 0, 701));
    buff_at(&mut s, npc, 1, 601, |r| r.numhits = 3);
    assert!(s.cast_spell_on_land_spells(npc, client, &nuke()).len() <= 1);
    assert_eq!(
        s.buffs_mut(npc).unwrap().slots[1]
            .as_ref()
            .unwrap()
            .row
            .numhits,
        2
    );
    s.cast_spell_on_land_spells(npc, client, &nuke());
    assert!(s.buffs_mut(npc).unwrap().slots[0].is_none());
}

/// `Mob:CheckNumHitsRemaining(type, slot, spell)`: the spell's buff, the slot for Matching Spells (7), else
/// every buff of the type loses a hit.
#[test]
fn script_check_numhits_remaining() {
    let (mut s, client, _) = world();
    let mut f = focus_of(600, 481, 100, 700);
    f.numhits_type = 3;
    s.spells.insert_for_test(f);
    buff_at(&mut s, client, 0, 600, |r| r.numhits = 5);
    buff_at(&mut s, client, 1, 600, |r| r.numhits = 5);
    let hits = |s: &mut crate::Server, slot: usize| {
        s.buffs_mut(client).unwrap().slots[slot]
            .as_ref()
            .map(|b| b.row.numhits)
    };
    let check = |s: &mut crate::Server, kind: f64, slot: f64, spell: f64| {
        s.quest_mob_set(client, "CheckNumHitsRemaining", [kind, slot, spell, 0.0]);
    };
    check(&mut s, 7.0, 1.0, 0.0);
    assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(5), Some(4)));
    check(&mut s, 3.0, -1.0, 0.0);
    assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(4), Some(3)));
    check(&mut s, 2.0, -1.0, 0.0);
    assert_eq!(
        (hits(&mut s, 0), hits(&mut s, 1)),
        (Some(4), Some(3)),
        "not its type"
    );
    check(&mut s, 3.0, -1.0, 600.0);
    assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(3), Some(2)));
}

/// SE 420 / 421 grow the numhits of a buff the caster lands; SE 422 / 423 limit a focus to spells by numhits.
#[test]
fn use_foci_grow_numhits_and_limit_by_them() {
    let (mut s, client, _) = world();
    s.spells.insert_for_test(focus_of(600, 420, 50, 0));
    s.spells.insert_for_test(focus_of(601, 421, 2, 0));
    buff_at(&mut s, client, 0, 600, |_| {});
    buff_at(&mut s, client, 1, 601, |_| {});
    let mut spell = sp(930);
    spell.formula.classes = [10; 16];
    spell.formula.classes[7] = 255;
    spell.numhits = 4;
    spell.numhits_type = 3;
    let mob = s.spell_mob(client).unwrap();
    let mut buff = Buff {
        row: CharacterBuffs {
            spell_id: 930,
            ..Default::default()
        },
        caster: client,
    };
    s.init_buff_runes(&mut buff, &spell, &mob, client, &mob);
    // 4 + 4 * 50% + 2
    assert_eq!(buff.row.numhits, 8);
    let who = FocusWho {
        level: Some(10),
        class: 5,
        race: 1,
        level_cap_applies: false,
        item_click: None,
        caster_level: 0,
        spell_caster: None,
        buff_caster: 0,
        timer: None,
        combat: (false, false),
    };
    let eff = |id, base| FocusEff {
        id,
        base,
        limit: 0,
        max: -1,
    };
    assert!(focus_limits(&[eff(422, 4)], &spell, &who).is_some());
    assert!(focus_limits(&[eff(422, 5)], &spell, &who).is_none());
    assert!(focus_limits(&[eff(423, 3)], &spell, &who).is_some());
    assert!(focus_limits(&[eff(423, 2)], &spell, &who).is_none());
}

/// GetActDoTDamage: the landing of a DoT uses up a hit of the damage focus that counts it (SpellEffect's
/// "dots with hit counters tic down on initial cast"); its ticks leave the count alone.
#[test]
fn a_dot_landing_uses_a_focus_hit_and_its_ticks_do_not() {
    let (mut s, client, npc) = world();
    s.spells.insert_for_test(focus_of(600, 286, 50, 0));
    buff_at(&mut s, client, 0, 600, |r| r.numhits = 3);
    let mut dot = nuke();
    dot.formula.buff_duration = 10;
    dot.formula.buff_duration_formula = 3;
    let hits = |s: &mut Server| {
        s.buffs_mut(client).unwrap().slots[0]
            .as_ref()
            .unwrap()
            .row
            .numhits
    };
    s.act_dot_damage_ex(client, &dot, -10, npc, false);
    assert_eq!(hits(&mut s), 2);
    s.act_dot_damage(client, &dot, -10, npc);
    assert_eq!(hits(&mut s), 2);
}

/// SE 511: a focus with a timer applies once per `limit` ms.
#[test]
fn focus_timer_min_limits_how_often_a_focus_applies() {
    let (mut s, client, _) = world();
    let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
    f.formula.effect_id[1] = 511;
    f.formula.base_value[1] = 1;
    f.limit_value[1] = 5000;
    s.spells.insert_for_test(f);
    buff_at(&mut s, client, 0, 600, |_| {});
    let n = nuke();
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 0);
    crate::timer::set_for_test(10_000 + 6000);
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
}

/// SE 389 clears the recast of the memorized spells it allows, SE 390 locks them out for its milliseconds
/// (but not the spell being cast).
#[test]
fn timer_refresh_and_lockout_touch_the_memorized_spells() {
    let (mut s, client, _) = world();
    s.spells.insert_for_test(nuke());
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells = [u32::MAX; 12];
    c.pp.mem_spells[0] = 10;
    c.casting.start_recast(10, 60_000);
    let refresh = focus_of(600, 389, 1, 0);
    s.focus_timer_effect(client, &refresh, false);
    assert!(!s.entity.clients[&client].casting.recast.contains_key(&10));
    let lock = focus_of(601, 390, 12_000, 0);
    s.focus_timer_effect(client, &lock, true);
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert_eq!(c.casting.recast[&10].remaining(), 12_000);
}

/// The same two effects through `land_spell` (the dispatch list of the ids it walks names them).
#[tokio::test]
async fn timer_effects_run_when_a_spell_lands() {
    let (mut s, client, _) = world();
    s.spells.insert_for_test(nuke());
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.pp.mem_spells = [u32::MAX; 12];
    c.pp.mem_spells[0] = 10;
    c.casting.start_recast(10, 60_000);
    let mob = s.spell_mob(client).unwrap();
    let refresh = focus_of(600, 389, 1, 0);
    s.spells.insert_for_test(refresh.clone());
    s.land_spell(client, client, &mob, &refresh).await;
    assert!(!s.entity.clients[&client].casting.recast.contains_key(&10));
    let lock = focus_of(601, 390, 12_000, 0);
    s.spells.insert_for_test(lock.clone());
    s.land_spell(client, client, &mob, &lock).await;
    assert_eq!(
        s.entity.clients.get_mut(&client).unwrap().casting.recast[&10].remaining(),
        12_000
    );
}

/// `CheckHealAggroAmount`: 2/3 of the heal that is needed, a flat 9 for a buff, the hate focus on top.
#[test]
fn heal_aggro_follows_the_heal_and_the_hate_focus() {
    let (mut s, client, npc) = world();
    let mut heal = sp(940);
    heal.formula.effect_id[0] = 0;
    heal.formula.base_value[0] = 300;
    heal.formula.classes = [10; 16];
    heal.formula.classes[7] = 255;
    assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 150), 100);
    assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 0), 1);
    // capped at 800 against a target up to level 50
    heal.formula.base_value[0] = 5000;
    assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 800);
    // a hate focus scales it
    s.spells.insert_for_test(focus_of(600, 130, 50, 0));
    buff_at(&mut s, client, 0, 600, |_| {});
    assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 1200);
    // hate_added overrides, never below 0
    heal.hate_added = -5;
    assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 0);
}

#[test]
fn trigger_on_cast_fires_the_limit_spell() {
    let (mut s, client, _) = world();
    s.spells.insert_for_test(focus_of(600, 339, 100, 700));
    buff_at(&mut s, client, 0, 600, |_| {});
    assert_eq!(s.trigger_on_cast_spells(client, &nuke()), vec![700]);
    // a focus never answers its own spell
    let mut own = nuke();
    own.id = 600;
    assert!(s.trigger_on_cast_spells(client, &own).is_empty());
    s.spells.insert_for_test(focus_of(601, 339, 0, 701));
    s.buffs_mut(client).unwrap().slots[0] = None;
    buff_at(&mut s, client, 1, 601, |_| {});
    assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
}

/// `Mob::TryTriggerOnCastFocusEffect` also walks the client's purchased AA ranks (`CalcAAFocus` per rank, then
/// `TryTriggerOnCastProc(0, ...)`): an AA rank with SE_TriggerOnCast (339) fires its limit spell after a cast.
/// Before, only worn items, augments and buffs were walked.
#[test]
fn an_aa_rank_with_trigger_on_cast_fires_its_spell() {
    let (mut s, client, _) = world();
    assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
    crate::aa_audit_tests::give(&mut s, client, &[(900, &[(1, 339, 100, 700)])]);
    assert_eq!(s.trigger_on_cast_spells(client, &nuke()), vec![700]);
    // never the spell that is the proc itself
    let mut own = nuke();
    own.id = 700;
    assert!(s.trigger_on_cast_spells(client, &own).is_empty());
    // a chance of 0 never rolls
    crate::aa_audit_tests::give(&mut s, client, &[(901, &[(1, 339, 0, 701)])]);
    assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
}

/// `CalcFocusEffect` limits (spell_effects.cpp:5457): SE 140 `LimitMinDur` compares with the duration the spell has
/// at the caster's level (not its maximum), SE 138 / 141 with another base limit nothing, SE 143 / 144 take
/// `(uint16)base`, SE 415 reads the item's slot mask. Before, each of them read otherwise.
#[test]
fn focus_limit_quirks_follow_calc_focus_effect() {
    let eff = |id, base, limit, max| FocusEff {
        id,
        base,
        limit,
        max,
    };
    let mut n = sp(10);
    n.formula.detrimental = true;
    n.formula.buff_duration = 100;
    n.formula.buff_duration_formula = 0; // worked out as no duration
    let who = FocusWho {
        level: Some(10),
        class: 5,
        race: 1,
        level_cap_applies: true,
        item_click: None,
        caster_level: 30,
        spell_caster: None,
        buff_caster: 0,
        timer: None,
        combat: (false, false),
    };
    assert!(focus_limits(&[eff(140, 50, 0, -1)], &n, &who).is_none());
    assert!(focus_limits(&[eff(140, 0, 0, -1)], &n, &who).is_some());
    assert!(focus_limits(&[eff(138, 2, 0, -1)], &n, &who).is_some());
    assert!(focus_limits(&[eff(138, 1, 0, -1)], &n, &who).is_none());
    n.formula.buff_duration = 0;
    assert!(focus_limits(&[eff(141, 2, 0, -1)], &n, &who).is_some());
    // (uint16) -1 is 65535: no cast time is above it
    n.formula.cast_time = 3000;
    assert!(focus_limits(&[eff(144, -1, 0, -1)], &n, &who).is_some());
    // an item click of an item in slot mask 4 only passes a limit that asks for slot 4
    let click = FocusWho {
        item_click: Some(Some((10, 0, 4))),
        ..who
    };
    assert!(focus_limits(&[eff(415, -1, -1, 4)], &n, &click).is_some());
    assert!(focus_limits(&[eff(415, -1, -1, 8)], &n, &click).is_none());
    // excluding every item click from slot 4
    assert!(focus_limits(&[eff(415, -1000, -1, 4)], &n, &click).is_none());
    assert!(focus_limits(&[eff(415, -1000, -1, 8)], &n, &click).is_some());
}

#[test]
fn extra_focus_limits_and_item_click_rules() {
    let mut n = nuke();
    n.formula.recast_time = 5000;
    n.formula.buff_duration = 10;
    n.formula.base_value[1] = 40;
    n.formula.effect_id[1] = 0;
    // reuse time window, duration max, value min / max of the slot with the effect named by the limit
    assert!(focus_allows(
        &focus_spell(&[(490, 5000), (491, 6000), (495, 10)]),
        &n,
        10
    ));
    assert!(!focus_allows(&focus_spell(&[(491, 4000)]), &n, 10));
    assert!(!focus_allows(&focus_spell(&[(495, 11)]), &n, 10));
    let mut f = focus_spell(&[(479, 50)]);
    f.limit_value[0] = 0;
    assert!(!focus_allows(&f, &n, 10), "base 40 under the minimum 50");
    let mut f = focus_spell(&[(480, 50)]);
    f.limit_value[0] = 0;
    assert!(focus_allows(&f, &n, 10));
    // an item-click only focus fails for a plain cast
    let who = FocusWho {
        level: Some(10),
        class: 0,
        race: 0,
        level_cap_applies: true,
        item_click: None,
        caster_level: 0,
        spell_caster: None,
        buff_caster: 0,
        timer: None,
        combat: (false, false),
    };
    let effs = [FocusEff {
        id: 415,
        base: 10,
        limit: -1,
        max: -1,
    }];
    assert!(focus_limits(&effs, &n, &who).is_none());
    let click = FocusWho {
        item_click: Some(Some((10, 0, 0))),
        ..who
    };
    assert!(focus_limits(&effs, &n, &click).is_some());
    let other = FocusWho {
        item_click: Some(Some((11, 0, 0))),
        ..who
    };
    assert!(focus_limits(&effs, &n, &other).is_none());
    // exclude every click
    let ex = [FocusEff {
        id: 415,
        base: -1000,
        limit: -1,
        max: -1,
    }];
    assert!(focus_limits(&ex, &n, &click).is_none());
    assert!(focus_limits(&ex, &n, &who).is_some());
    // SE 311 LimitCombatSkills: 0 keeps disciplines and procs out; 1 (as the C++ tests it) needs both
    let combat = |base| {
        [FocusEff {
            id: 311,
            base,
            limit: 0,
            max: -1,
        }]
    };
    let with = |combat: (bool, bool)| FocusWho { combat, ..who };
    assert!(focus_limits(&combat(0), &n, &with((false, false))).is_some());
    assert!(focus_limits(&combat(0), &n, &with((true, false))).is_none());
    assert!(focus_limits(&combat(0), &n, &with((false, true))).is_none());
    assert!(focus_limits(&combat(1), &n, &with((false, false))).is_none());
    assert!(focus_limits(&combat(1), &n, &with((true, false))).is_none());
    assert!(focus_limits(&combat(1), &n, &with((true, true))).is_some());
    // same caster (486): 0 fails when the buff was cast by the spell's caster
    let same = FocusWho {
        spell_caster: Some((7, 1)),
        buff_caster: 7,
        timer: None,
        combat: (false, false),
        ..who
    };
    let e0 = [FocusEff {
        id: 486,
        base: 0,
        limit: 0,
        max: -1,
    }];
    assert!(focus_limits(&e0, &n, &same).is_none());
    let e1 = [FocusEff {
        id: 486,
        base: 1,
        limit: 0,
        max: -1,
    }];
    assert!(focus_limits(&e1, &n, &same).is_some());
}

/// Spells:UseAdditiveFocusFromWornSlot[WithLimits]: an improved damage focus on an item's worn effect is no
/// focus of its own, unless a rule makes the worn slot add up (the plain one by the base value, the other
/// through the focus limits).
#[test]
fn a_focus_in_the_worn_effect_slot_adds_up_only_under_the_rules() {
    let (mut s, client, _) = world();
    let mut f = focus_of(700, IMPROVED_DAMAGE, 15, 0);
    f.formula.effect_id[1] = 138; // detrimental spells only
    s.spells.insert_for_test(f);
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9101;
    d.Slots = 0x7f_ffff;
    d.Worn.Effect = 700;
    d.Worn.Type = 2;
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.items.inv.put_item(
        2,
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
    );
    c.vitals.item.worn_effects = vec![(700, 0, false)];
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 0);
    s.rules.set("Spells:UseAdditiveFocusFromWornSlot", "true");
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 15);
    assert_eq!(s.focus_effect(client, FocusKind::Heal, &nuke()), 0);
    // with limits the focus checks pass for the spell: the same amount, and the detrimental limit counts
    s.rules.set("Spells:UseAdditiveFocusFromWornSlot", "false");
    s.rules
        .set("Spells:UseAdditiveFocusFromWornSlotWithLimits", "true");
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 15);
    let mut heal = nuke();
    heal.formula.detrimental = false;
    assert_eq!(s.focus_effect(client, FocusKind::Damage, &heal), 0);
}
