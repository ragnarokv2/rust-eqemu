use std::sync::Arc;

use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::pets::PetState;
use crate::{Server, itest};

fn add_client(s: &mut Server, name: &[u8]) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = name.to_vec();
    c.level = 10;
    c.current_hp = 100;
    c.max_hp = 100;
    s.entity.add_client(c)
}

fn add_npc(s: &mut Server, id: u16, owner: Option<u16>) {
    let t = NpcType {
        max_hp: 100,
        current_hp: 100,
        level: 10,
        ..Default::default()
    };
    let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
    n.id = id;
    n.current_hp = 100;
    n.pet = owner.map(|o| PetState::new(o, b"Owner".to_vec(), 0, 0, 0));
    s.entity.npcs.insert(id, n.into());
}

/// F-CMB-1: players may fight monsters, not another player's pet (nor their own).
#[test]
fn a_players_pet_is_not_a_legal_target_for_players() {
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
    let a = add_client(&mut s, b"Attacker");
    let b = add_client(&mut s, b"Owner");
    add_npc(&mut s, 900, None);
    add_npc(&mut s, 901, Some(b));
    assert!(s.attack_allowed(a, 900), "a monster");
    assert!(!s.attack_allowed(a, 901), "somebody else's pet");
    assert!(!s.attack_allowed(b, 901), "your own pet");
    // the monster may attack the pet
    assert!(s.attack_allowed(900, 901));
}

fn helps(s: &Server, a: u16, b: u16) -> bool {
    s.pvp_spell_allowed(a, b, false) != Some(false)
}

/// The IsAttackAllowed / IsBeneficialAllowed matrix for players: the PVP flag, a duel, pets.
#[test]
fn pvp_flags_and_duels_decide_player_fights() {
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
    let a = add_client(&mut s, b"Alpha");
    let b = add_client(&mut s, b"Bravo");
    add_npc(&mut s, 901, Some(b));
    add_npc(&mut s, 902, Some(a));
    let flag = |s: &mut Server, id: u16, on: u8| s.entity.clients.get_mut(&id).unwrap().pp.pvp = on;
    // neither flagged: no fight, no pet fight, helping is fine (flags match)
    assert!(!s.attack_allowed(a, b) && !s.attack_allowed(b, a));
    assert!(!s.attack_allowed(a, 901));
    assert!(helps(&s, a, b));
    // one flagged: still no fight, no help
    flag(&mut s, a, 1);
    assert!(!s.attack_allowed(a, b) && !s.attack_allowed(b, a));
    assert!(!helps(&s, a, b) && !helps(&s, b, a));
    // both flagged: they fight, and so do their pets, but never a player and their own pet
    flag(&mut s, b, 1);
    assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
    assert!(s.attack_allowed(a, 901) && s.attack_allowed(902, b) && s.attack_allowed(902, 901));
    assert!(!s.attack_allowed(a, 902) && !s.attack_allowed(901, b));
    assert!(helps(&s, a, b) && helps(&s, b, a));
    // a corpse-bound / dead target is never allowed
    s.entity.clients.get_mut(&b).unwrap().combat.dead = true;
    assert!(!s.attack_allowed(a, b));
    s.entity.clients.get_mut(&b).unwrap().combat.dead = false;
    // a duel needs both ends to agree, each naming the other
    flag(&mut s, a, 0);
    flag(&mut s, b, 0);
    let duel = |s: &mut Server, id: u16, with: u16, on: bool| {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.dueling = on;
        c.duel_target = with;
    };
    duel(&mut s, a, b, true);
    assert!(!s.attack_allowed(a, b), "only one side agreed");
    duel(&mut s, b, 99, true);
    assert!(!s.attack_allowed(a, b), "b duels somebody else");
    duel(&mut s, b, a, true);
    assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
    flag(&mut s, a, 1);
    assert!(helps(&s, a, b), "dueling players may help each other");
    duel(&mut s, a, 0, false);
    assert!(!s.attack_allowed(a, b));
}
