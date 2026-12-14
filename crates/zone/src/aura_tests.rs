//! Tests of aura.rs.
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use eq_db_repos::tables::spells_new::SpellsNew;
use eq_rof2::ops::*;

use crate::Server;
use crate::aura::*;
use crate::buffs::Buff;
use crate::client::{Client, ClientState, ConnState};
use crate::npc::{GRAVITY_FLYING, Npc};
use crate::npc_types::NpcType;
use crate::spell_data::SpellData;
use crate::timer::Timer;

fn spell(id: u16, effect: i32, value: i32, buff: bool, bad: bool) -> SpellData {
    let mut s = SpellData::from_row(SpellsNew::default(), id);
    s.formula.effect_id = [254; 12];
    s.formula.effect_id[0] = effect;
    s.formula.formula[0] = 100;
    s.formula.base_value[0] = value;
    s.formula.buff_duration_formula = if buff { 3 } else { 0 };
    s.formula.buff_duration = if buff { 100 } else { 0 };
    s.formula.detrimental = bad;
    s.formula.target_type = 5;
    s.formula.resist_type = 0;
    s.formula.no_resist = 1;
    s
}

fn fixture() -> (Server, u16) {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 6;
    c.level = 10;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.current_hp = 20;
    c.position = [0.0; 4];
    let owner = s.entity.add_client(c);
    (s, owner)
}

fn enemy(s: &mut Server, at: f32) -> u16 {
    let t = NpcType {
        class_: 1,
        level: 10,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    s.add_npc(Npc::new(Arc::new(t), 0, [at, 0.0, 0.0, 0.0], None))
}

/// What `make_aura` makes after the table reads.
fn aura(s: &mut Server, owner: u16, kind: u8, spell: u16, dist: f32, movement: u8) -> u16 {
    let trap = matches!(
        kind,
        aura_type::TOTEM | aura_type::ENTER_TRAP | aura_type::EXIT_TRAP
    );
    let at = s.entity.clients[&owner].position;
    let t = NpcType {
        class_: 1,
        level: 50,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    let mut npc = Npc::new(Arc::new(t), 0, at, None);
    npc.flymode = GRAVITY_FLYING;
    npc.aura = Some(Box::new(AuraState {
        owner,
        aura_id: 1,
        spell_id: spell,
        distance: dist * dist,
        remove_timer: Timer::new(60_000),
        process_timer: Timer::new(1000),
        cast_timer: Timer::new(0),
        movement_timer: Timer::new(1000),
        kind,
        spawn_type: aura_spawns::GROUP_MEMBERS,
        movement,
        trap,
        icon: -1,
        name: b"Test Aura".to_vec(),
        seq: crate::aura::next_seq(),
        released: false,
        casted_on: BTreeSet::new(),
        spawned_for: BTreeSet::new(),
    }));
    s.add_npc(npc)
}

fn has_buff(s: &Server, who: u16, spell: u16) -> bool {
    s.entity
        .mob_ref(who)
        .unwrap()
        .buffs
        .slots
        .iter()
        .flatten()
        .any(|b: &Buff| b.row.spell_id == spell)
}

/// A group aura of a caster who is alone buffs the caster while in range and takes the buff off when
/// the caster is out of range.
#[tokio::test]
async fn solo_group_aura_buffs_in_range_and_strips_out_of_range() {
    let (mut s, owner) = fixture();
    s.spells.insert_for_test(spell(900, 1, 10, true, false));
    let a = aura(
        &mut s,
        owner,
        aura_type::ON_ALL_GROUP_MEMBERS,
        900,
        60.0,
        aura_movement::STATIONARY,
    );
    s.auras_tick().await;
    assert!(!has_buff(&s, owner, 900), "the process timer is 1 s");
    crate::timer::set_for_test(1001);
    s.auras_tick().await;
    assert!(has_buff(&s, owner, 900));
    // the aura is the buff's caster, and it spawned for its owner
    let caster = s
        .entity
        .mob_ref(owner)
        .unwrap()
        .buffs
        .slots
        .iter()
        .flatten()
        .next()
        .unwrap()
        .caster;
    assert_eq!(caster, a);
    assert!(
        s.entity.npcs[&a]
            .aura
            .as_ref()
            .unwrap()
            .spawned_for
            .contains(&owner)
    );
    assert!(
        s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(o, _)| *o == OP_NewSpawn)
    );
    // out of range
    s.entity.clients.get_mut(&owner).unwrap().position = [500.0, 0.0, 0.0, 0.0];
    crate::timer::set_for_test(2002);
    s.auras_tick().await;
    assert!(!has_buff(&s, owner, 900));
    assert!(
        s.entity.npcs[&a]
            .aura
            .as_ref()
            .unwrap()
            .casted_on
            .is_empty()
    );
}

/// A following aura moves with the caster; `RemoveAllAuras` strips its buffs, frees the slot and the
/// NPC goes.
#[tokio::test]
async fn aura_follows_and_goes_with_remove_all() {
    let (mut s, owner) = fixture();
    s.spells.insert_for_test(spell(901, 1, 10, true, false));
    let a = aura(
        &mut s,
        owner,
        aura_type::ON_ALL_GROUP_MEMBERS,
        901,
        60.0,
        aura_movement::FOLLOW,
    );
    crate::timer::set_for_test(1001);
    s.auras_tick().await;
    s.entity.clients.get_mut(&owner).unwrap().position = [30.0, 0.0, 0.0, 0.0];
    crate::timer::set_for_test(2002);
    s.auras_tick().await;
    assert_eq!(s.entity.npcs[&a].position[0], 30.0);
    assert!(has_buff(&s, owner, 901));
    assert_eq!(s.auras_of(owner, false), vec![a]);
    s.remove_all_auras(owner).await;
    assert!(!has_buff(&s, owner, 901));
    assert!(s.auras_of(owner, false).is_empty());
    assert!(
        s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(o, d)| *o == OP_UpdateAura && d[..] == 2u32.to_le_bytes())
    );
    crate::timer::set_for_test(3003);
    s.auras_tick().await;
    assert!(!s.entity.npcs.contains_key(&a), "the NPC is removed");
}

/// An enter trap casts once on the first enemy in range and is gone; one trap and one aura by default.
#[tokio::test]
async fn enter_trap_fires_once_and_slots_are_counted() {
    let (mut s, owner) = fixture();
    s.spells.insert_for_test(spell(902, 0, -30, false, true));
    let foe = enemy(&mut s, 20.0);
    let t = aura(
        &mut s,
        owner,
        aura_type::ENTER_TRAP,
        902,
        10.0,
        aura_movement::STATIONARY,
    );
    assert!(!s.can_spawn_aura(owner, true), "one trap slot");
    assert!(s.can_spawn_aura(owner, false), "the trap is no aura");
    crate::timer::set_for_test(1001);
    s.auras_tick().await;
    assert_eq!(s.entity.npcs[&foe].current_hp, 100, "out of range");
    s.entity.npcs.get_mut(&foe).unwrap().position[0] = 5.0;
    crate::timer::set_for_test(2002);
    s.auras_tick().await;
    assert_eq!(s.entity.npcs[&foe].current_hp, 70);
    assert!(s.auras_of(owner, true).is_empty());
    assert!(s.entity.npcs[&t].p_depop);
    assert!(s.can_spawn_aura(owner, true));
}

/// OP_RemoveTrap takes a trap of the client's, anything else is "not your trap"; OP_UpdateAura (delete)
/// removes an aura and is sent back.
#[tokio::test]
async fn client_removes_traps_and_auras() {
    let (mut s, owner) = fixture();
    s.spells.insert_for_test(spell(903, 1, 10, true, false));
    let trap = aura(
        &mut s,
        owner,
        aura_type::ENTER_TRAP,
        903,
        10.0,
        aura_movement::STATIONARY,
    );
    let aur = aura(
        &mut s,
        owner,
        aura_type::ON_ALL_GROUP_MEMBERS,
        903,
        10.0,
        aura_movement::FOLLOW,
    );
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    s.handle_remove_trap(owner, &u32::from(aur).to_le_bytes());
    assert_eq!(s.auras_of(owner, false), vec![aur], "an aura is not a trap");
    assert!(
        s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(o, _)| *o == OP_SimpleMessage)
    );
    s.handle_remove_trap(owner, &u32::from(trap).to_le_bytes());
    assert!(s.auras_of(owner, true).is_empty());
    assert!(s.entity.npcs[&trap].p_depop);
    let mut d = 1u32.to_le_bytes().to_vec();
    d.extend(u32::from(aur).to_le_bytes());
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    s.handle_update_aura(owner, &d);
    assert!(s.auras_of(owner, false).is_empty());
    assert!(
        s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(o, b)| *o == OP_UpdateAura && *b == d)
    );
}

/// A totem casts on each enemy that comes into range, and the buff comes off when it leaves.
#[tokio::test]
async fn totem_casts_on_enemies_in_range_and_strips_them_after() {
    let (mut s, owner) = fixture();
    s.spells.insert_for_test(spell(904, 1, -10, true, true));
    let foe = enemy(&mut s, 5.0);
    let t = aura(
        &mut s,
        owner,
        aura_type::TOTEM,
        904,
        20.0,
        aura_movement::STATIONARY,
    );
    crate::timer::set_for_test(1001);
    s.auras_tick().await;
    assert!(has_buff(&s, foe, 904));
    assert!(
        s.entity.npcs[&t]
            .aura
            .as_ref()
            .unwrap()
            .casted_on
            .contains(&foe)
    );
    s.entity.npcs.get_mut(&foe).unwrap().position[0] = 300.0;
    crate::timer::set_for_test(2002);
    s.auras_tick().await;
    assert!(!has_buff(&s, foe, 904));
    let _ = Ordering::Relaxed;
}

/// The aura window and the expiry line say the clean name of the aura's NPC (found by the `spfx` scenario: Champion's
/// Aura went out with its apostrophe and underscore).
#[test]
fn the_aura_window_names_it_by_its_clean_name() {
    assert_eq!(aura_clean_name(b"Champion's_Aura12"), b"Champions Aura");
}
