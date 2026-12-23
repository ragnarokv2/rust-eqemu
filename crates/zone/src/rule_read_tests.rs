//! Tests of the rules the port reads by name (rule on vs off), one per rule that changes behaviour.
use std::sync::Arc;

use crate::Server;
use crate::npc::Npc;
use crate::npc_types::NpcType;

fn fixture() -> Server {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s
}

fn npc(s: &mut Server, level: u8, specials: &str) -> u16 {
    let t = NpcType {
        class_: 1,
        level,
        max_hp: 100,
        current_hp: 100,
        special_abilities: specials.into(),
        ..Default::default()
    };
    s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None))
}

/// `Combat:NPCAttackMagicLevel`: an NPC at or above the level hurts a "melee immune except
/// magical" target without a magical weapon.
#[test]
fn npc_attack_magic_level_lets_npcs_hit_magic_only_targets() {
    let mut s = fixture();
    let a = npc(&mut s, 20, "");
    let d = npc(&mut s, 20, "23,1");
    let against = *s.fighter(d).unwrap();
    assert_eq!(
        against.special[crate::special_attacks::spec::MELEE_IMMUNITY_EXCEPT_MAGICAL],
        1
    );
    assert_eq!(s.rules.i("Combat:NPCAttackMagicLevel"), 10);
    assert_eq!(s.weapon_damage_against(a, &against, None, false), 1);
    s.rules.set("Combat:NPCAttackMagicLevel", "21");
    assert_eq!(s.weapon_damage_against(a, &against, None, false), 0);
}

/// `NPC::Process` regeneration and `NPC:OOCRegen`: a hurt mob heals its `hp_regen` on the 6 s tick,
/// a percent of its maximum when the rule is on and larger, and only the plain regen while engaged.
#[test]
fn npc_regen_tick_and_the_ooc_regen_rule() {
    let mut s = fixture();
    let id = npc(&mut s, 20, "");
    {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        Arc::make_mut(&mut n.npc_type).combat.hp_regen = 2;
        n.max_hp = 100;
        n.current_hp = 50;
    }
    crate::timer::set_for_test(6001);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 52);
    s.rules.set("NPC:OOCRegen", "10");
    crate::timer::set_for_test(12002);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 62);
    let other = npc(&mut s, 20, "");
    s.entity
        .npcs
        .get_mut(&id)
        .unwrap()
        .combat
        .hate
        .add(other, 1, 1);
    crate::timer::set_for_test(18003);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 64);
    // Mob::SetOOCRegen: this NPC's own percent replaces the rule's
    s.entity.npcs.get_mut(&id).unwrap().combat.hate = Default::default();
    s.quest_mob_set(id, "SetOOCRegen", [25.0, 0.0, 0.0, 0.0]);
    crate::timer::set_for_test(24004);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 89);
    // a script's absurd percent does not overflow the tick
    s.quest_mob_set(id, "SetOOCRegen", [1e30, 0.0, 0.0, 0.0]);
    crate::timer::set_for_test(30005);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 100);
}

/// `Combat:BerserkerFrenzyStart` / `End`: a Warrior goes berserk under the start percent of its hit
/// points and stops above the end percent; other classes never do.
#[test]
fn berserk_follows_the_frenzy_rules() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.class_ = 1;
    c.level = 20;
    c.current_hp = 1000;
    let id = s.entity.add_client(c);
    // the maximum the formulas give this character: 1000 hit points are `ratio` percent of it
    let max = (1000.0 * 100.0 / s.fighter(id).unwrap().hp_ratio) as i64;
    let set_hp = move |s: &mut Server, pct: i64| {
        s.entity.clients.get_mut(&id).unwrap().current_hp = max * pct / 1000
    };
    let berserk = |s: &Server| s.entity.clients[&id].combat.berserk;
    set_hp(&mut s, 400);
    s.berserk_check(id);
    assert!(!berserk(&s));
    set_hp(&mut s, 300);
    s.berserk_check(id);
    assert!(berserk(&s));
    set_hp(&mut s, 440);
    s.berserk_check(id);
    assert!(berserk(&s), "still below the end percent (45)");
    set_hp(&mut s, 500);
    s.berserk_check(id);
    assert!(!berserk(&s));
    s.rules.set("Combat:BerserkerFrenzyStart", "50");
    set_hp(&mut s, 400);
    s.berserk_check(id);
    assert!(berserk(&s));
    s.entity.clients.get_mut(&id).unwrap().class_ = 2;
    s.entity.clients.get_mut(&id).unwrap().combat.berserk = false;
    s.berserk_check(id);
    assert!(!berserk(&s));
}

/// `Zone:GraveyardTimeMS`: a new player corpse in a zone with a graveyard gets the graveyard timer
/// set to the rule; without a graveyard the timer stays off.
#[tokio::test]
async fn the_graveyard_timer_follows_the_rule() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 10;
    let id = s.entity.add_client(c);
    let corpse = s.make_player_corpse(id, 77, 0, 0).await.expect("a corpse");
    assert!(!corpse.player.as_ref().unwrap().graveyard_timer.enabled());
    s.zone.as_mut().unwrap().graveyard_id = 3.0;
    s.rules.set("Zone:GraveyardTimeMS", "60000");
    let corpse = s.make_player_corpse(id, 78, 0, 0).await.expect("a corpse");
    let t = &corpse.player.as_ref().unwrap().graveyard_timer;
    assert!(t.enabled());
    assert_eq!(t.remaining(), 60000);
}

/// `Character:ProcessFearedProximity`: a feared client keeps its proximity timer (and so the proximity
/// events) only while the rule is on.
#[test]
fn feared_clients_process_proximity_only_with_the_rule() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    s.client_ai_start(id);
    assert!(s.entity.clients[&id].fear_run.is_some());
    s.client_fear_process();
    assert!(!s.quest_prox.timers.contains_key(&id));
    s.rules.set("Character:ProcessFearedProximity", "true");
    s.client_fear_process();
    assert!(s.quest_prox.timers.contains_key(&id));
}

/// `Character:ShowExpValues`: 0 sends the stock "You gain experience!" string, 2 the amount and the
/// percent of the level as plain text.
#[test]
fn exp_gain_messages_follow_show_exp_values() {
    use crate::client::{Client, ClientState, ConnState};
    use eq_rof2::ops::{OP_SimpleMessage, OP_SpecialMesg};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 10;
    let id = s.entity.add_client(c);
    let give = |s: &mut Server| {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox.clear();
        c.combat.exp_gain = Some((500, 0));
        s.send_exp_message(id);
    };
    give(&mut s);
    let out = &s.entity.clients[&id].outbox;
    assert_eq!(
        out.iter().filter(|(o, _)| *o == OP_SimpleMessage).count(),
        1
    );
    s.rules.set("Character:ShowExpValues", "2");
    give(&mut s);
    let out = &s.entity.clients[&id].outbox;
    let text = out
        .iter()
        .find(|(o, _)| *o == OP_SpecialMesg)
        .expect("a plain message");
    let body = String::from_utf8_lossy(&text.1).to_string();
    assert!(
        body.contains("You have gained (500) experience! ("),
        "{body}"
    );
    assert!(body.contains("%)"), "{body}");
}

/// `Client::UnmemSpellAll` (`Character:UnmemSpellsOnDeath`): the gems empty; the client is told only
/// when asked to.
#[tokio::test]
async fn unmem_spell_all_empties_the_gems() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    for sp in [200, 300, 400] {
        s.spells
            .insert_for_test(crate::spell_data::SpellData::from_row(
                eq_db_repos::tables::spells_new::SpellsNew::default(),
                sp,
            ));
    }
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.pp.mem_spells = [u32::MAX; 12];
    c.pp.mem_spells[0] = 200;
    c.pp.mem_spells[5] = 300;
    // `IsValidSpell`: a spell that is not in the data (a stale id) is left alone
    c.pp.mem_spells[7] = 9999;
    let id = s.entity.add_client(c);
    let n = |s: &Server| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_MemorizeSpell)
            .count()
    };
    s.unmem_spell_all(id, false).await;
    let mut want = [u32::MAX; 12];
    want[7] = 9999;
    let gems = s.entity.clients[&id].pp.mem_spells;
    assert_eq!(gems, want);
    assert_eq!(n(&s), 0);
    s.entity.clients.get_mut(&id).unwrap().pp.mem_spells[3] = 400;
    s.unmem_spell_all(id, true).await;
    assert_eq!(n(&s), 1);
}

/// `Aggro:TunnelVisionAggroMod` and the ability's own percent: hate for anyone but the current target
/// is scaled; `Aggro:InitialPetAggroBonus` replaces the initial bonus for a charmed NPC.
#[test]
fn tunnel_vision_and_the_pet_initial_aggro_bonus() {
    use crate::aggro::tunnel_vision_hate;
    let mut s = fixture();
    let id = npc(&mut s, 30, "29,1");
    let n = s.entity.npcs.get_mut(&id).unwrap();
    // no current target: not scaled
    assert_eq!(tunnel_vision_hate(n, 7, 100, 0.75), 100);
    n.combat.target = Some(9);
    assert_eq!(
        tunnel_vision_hate(n, 9, 100, 0.75),
        100,
        "the target itself"
    );
    assert_eq!(
        tunnel_vision_hate(n, 7, 100, 0.75),
        75,
        "the rule's default"
    );
    Arc::make_mut(&mut n.npc_type).special_abilities = "29,1,50".into();
    n.ai = crate::ai::AiState::new(&n.npc_type.special_abilities);
    assert_eq!(
        tunnel_vision_hate(n, 7, 100, 0.75),
        50,
        "the ability's percent wins"
    );
}

/// The AFK state belongs to the client, not to its entity id: it is gone when the client leaves the zone,
/// and it follows the client to the new id its death gives it (moving still ends the AFK).
#[test]
fn the_afk_state_leaves_with_the_client_and_follows_it_through_death() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    s.zone.as_mut().unwrap().can_combat = false; // the NonCombatZone seconds below
    s.rules.set("Character:EnableAutoAFK", "true");
    s.rules.set("Character:SecondsBeforeIdleNonCombatZone", "5");
    s.rules.set("Character:SecondsBeforeAFKNonCombatZone", "10");
    let here = [1.0, 2.0, 3.0, 4.0];
    let client = |s: &crate::Server| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.character_id = 5;
        c.position = here;
        c
    };
    let stand = |s: &mut crate::Server, id: u16, from: u32| {
        for (i, ms) in [0u32, 6_000, 11_000].into_iter().enumerate() {
            crate::timer::set_for_test(from + ms);
            if i == 0 {
                s.reset_afk_timer(id);
            }
            s.check_auto_idle_afk(id, here);
        }
    };
    crate::timer::set_for_test(1_000_000);
    let c = client(&s);
    let id = s.entity.add_client(c);
    stand(&mut s, id, 1_000_000);
    assert!(s.entity.clients[&id].is_afk);

    // the client leaves: nothing of it stays under its entity id (ids are given out again, and the same
    // character back on that id would find its old flags and its old time of the last move)
    assert!(s.remove_entity(id, None).client.is_some());
    assert!(!s.afk.states.contains_key(&id));
    crate::timer::set_for_test(1_600_000);
    let c = client(&s);
    let back = s.entity.add_client(c);
    s.check_auto_idle_afk(back, here);
    assert!(
        !s.entity.clients[&back].is_afk && !s.entity.clients[&back].afk_idle,
        "a fresh client is neither idle nor AFK"
    );

    // AFK again, then the death: the corpse keeps the id, the client gets a new one
    stand(&mut s, back, 1_600_000);
    assert!(s.entity.clients[&back].is_afk);
    let new = s.entity.rekey_client(back).unwrap();
    s.afk_rekey(back, new);
    assert!(!s.afk.states.contains_key(&back));
    s.check_auto_idle_afk(new, [9.0, 2.0, 3.0, 4.0]);
    assert!(
        !s.entity.clients[&new].is_afk,
        "moving ends the AFK after the death too"
    );
}

/// `Character:EnableAutoAFK` and the idle/AFK seconds: a client that stands still turns idle, then AFK;
/// moving ends both; `AutoIdleFilterPackets` stops position updates reaching the idle client.
#[test]
fn auto_idle_and_afk_follow_the_rules() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    s.zone.as_mut().unwrap().can_combat = false; // the NonCombatZone seconds below
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.character_id = 5;
    c.position = [1.0, 2.0, 3.0, 4.0];
    let id = s.entity.add_client(c);
    let here = [1.0, 2.0, 3.0, 4.0];
    // the rule is off: nothing happens however long it stands
    crate::timer::set_for_test(1_000_000);
    s.check_auto_idle_afk(id, here);
    assert!(!s.entity.clients[&id].is_afk && !s.entity.clients[&id].afk_idle);
    s.rules.set("Character:EnableAutoAFK", "true");
    s.rules.set("Character:SecondsBeforeIdleNonCombatZone", "5");
    s.rules.set("Character:SecondsBeforeAFKNonCombatZone", "10");
    s.reset_afk_timer(id);
    crate::timer::set_for_test(1_003_000);
    s.check_auto_idle_afk(id, here);
    assert!(!s.entity.clients[&id].afk_idle);
    crate::timer::set_for_test(1_006_000);
    s.check_auto_idle_afk(id, here);
    assert!(s.entity.clients[&id].afk_idle, "idle after 5 s");
    assert!(!s.entity.clients[&id].is_afk);
    // the idle client no longer gets position updates
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .queue(eq_rof2::ops::OP_ClientUpdate, vec![1]);
    assert!(s.entity.clients[&id].outbox.is_empty());
    crate::timer::set_for_test(1_011_000);
    s.check_auto_idle_afk(id, here);
    assert!(s.entity.clients[&id].is_afk, "AFK after 10 s");
    // moving ends both
    s.check_auto_idle_afk(id, [9.0, 2.0, 3.0, 4.0]);
    assert!(!s.entity.clients[&id].is_afk);
    assert!(!s.entity.clients[&id].afk_idle);
    // without the filter rule the idle client keeps its updates
    s.rules.set("Character:AutoIdleFilterPackets", "false");
    s.entity.clients.get_mut(&id).unwrap().position = [9.0, 2.0, 3.0, 4.0];
    s.reset_afk_timer(id);
    crate::timer::set_for_test(1_018_000);
    s.check_auto_idle_afk(id, [9.0, 2.0, 3.0, 4.0]);
    assert!(!s.entity.clients[&id].afk_idle);
}

/// `Combat:EnableSneakPull`: a sneaking attacker is heard only within the flat sneak range, not at all
/// from behind; everyone else within the squared assist range.
#[test]
fn sneak_pull_changes_the_assist_range() {
    use crate::aggro::assist_range_squared;
    assert_eq!(assist_range_squared(70.0, false, 400.0, false), 4900.0);
    assert_eq!(assist_range_squared(70.0, true, 400.0, false), 400.0);
    assert_eq!(assist_range_squared(70.0, true, 400.0, true), 0.0);
}

/// `Combat:MaxProcs`: the spell procs a mob holds, the hard cap 11, a poison takes a slot.
#[test]
fn max_procs_caps_the_spell_procs() {
    use crate::procs::{SpellProc, cap_spell_procs};
    let p = |n: u16| SpellProc {
        spell: n,
        chance: 100,
        base_spell: n,
        origin: 0,
        reuse: 0,
        skills: None,
        level: -1,
    };
    let list = |n: u16| (1..=n).map(p).collect::<Vec<_>>();
    let mut v = list(6);
    cap_spell_procs(&mut v, 4, false);
    assert_eq!(v.len(), 4);
    let mut v = list(6);
    cap_spell_procs(&mut v, 4, true);
    assert_eq!(v.len(), 3);
    let mut v = list(13);
    cap_spell_procs(&mut v, 50, false);
    assert_eq!(v.len(), 11);
    let mut v = list(2);
    cap_spell_procs(&mut v, 0, false);
    assert!(v.is_empty());
}

/// `Combat:UseExtendedPoisonProcs`: off, a rogue's poison fires once for sure and is used up; on, it
/// stays on the weapon and rolls its own chance.
#[tokio::test]
async fn poison_procs_are_one_shot_unless_extended() {
    use crate::bandolier::PoisonProc;
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 30;
    let id = s.entity.add_client(c);
    let target = npc(&mut s, 30, "");
    let mut dagger: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    dagger.ItemType = 2;
    let dagger = Arc::new(dagger);
    // no poison spell is loaded: exec_weapon_proc does nothing, the rule alone decides what stays
    s.entity.clients.get_mut(&id).unwrap().poison_proc = Some(PoisonProc {
        spell: 555,
        chance: 0,
    });
    s.rules.set("Combat:UseExtendedPoisonProcs", "true");
    s.try_spell_proc(id, target, 13, Some(&dagger)).await;
    assert!(
        s.entity.clients[&id].poison_proc.is_some(),
        "extended: kept (chance 0)"
    );
    s.rules.set("Combat:UseExtendedPoisonProcs", "false");
    s.try_spell_proc(id, target, 13, Some(&dagger)).await;
    assert!(
        s.entity.clients[&id].poison_proc.is_none(),
        "one shot: used up"
    );
}

/// `AddProcToWeapon(.., POISON_PROC)` on an NPC (a rogue bot, `^applypoison`): the poison is the NPC's own and a
/// one-shot poison is used up by its first proc, as a client's.
#[tokio::test]
async fn an_npcs_poison_proc_is_one_shot_unless_extended() {
    use crate::bandolier::PoisonProc;
    let mut s = fixture();
    let attacker = npc(&mut s, 30, "");
    let target = npc(&mut s, 30, "");
    let mut dagger: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    dagger.ItemType = 2;
    let dagger = Arc::new(dagger);
    s.entity.npcs.get_mut(&attacker).unwrap().poison_proc = Some(PoisonProc {
        spell: 555,
        chance: 0,
    });
    s.rules.set("Combat:UseExtendedPoisonProcs", "true");
    s.try_spell_proc(attacker, target, 13, Some(&dagger)).await;
    assert!(s.entity.npcs[&attacker].poison_proc.is_some());
    s.rules.set("Combat:UseExtendedPoisonProcs", "false");
    s.try_spell_proc(attacker, target, 13, Some(&dagger)).await;
    assert!(s.entity.npcs[&attacker].poison_proc.is_none());
}

/// `Client::GetQuiverHaste`: a quiver with weight reduction in the general slots takes
/// `BagWR * 0.0025 * delay + 1` ms off; no quiver, no haste.
#[test]
fn quiver_haste_follows_the_bag_weight_reduction() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    assert_eq!(
        crate::special_attacks::quiver_haste(&s.entity.clients[&id], 2000),
        0
    );
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 7000;
    d.BagSlots = 10;
    d.BagSize = 4;
    d.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
    d.BagType = crate::item_data::item::BAG_TYPE_QUIVER;
    d.BagWR = 80;
    let inst =
        crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .items
        .inv
        .put_item(23, inst);
    // 80 * 0.0025f * 2000 + 1 in f32, as the C++: 0.0025f is a little under, the sum truncates to 400
    assert_eq!(
        crate::special_attacks::quiver_haste(&s.entity.clients[&id], 2000),
        400
    );
}

/// Mobs of body type NoTarget cannot be attacked; `Pets:UnTargetableSwarmPet` lets a swarm pet be (it is
/// untargetable by body type instead).
#[test]
fn untargetable_mobs_and_swarm_pets() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let me = s.entity.add_client(c);
    let foe = npc(&mut s, 20, "");
    assert!(s.attack_allowed(me, foe), "an ordinary mob");
    // a script's IsAttackAllowed(self) is true; the combat paths still never target themselves
    assert!(s.is_attack_allowed(me, me) && s.is_attack_allowed(foe, foe));
    assert!(!s.attack_allowed(me, me));
    s.entity.npcs.get_mut(&foe).unwrap().bodytype = 11;
    assert!(s.untargetable(foe));
    assert!(!s.attack_allowed(me, foe));
    s.entity.npcs.get_mut(&foe).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
        owner_bonus: Default::default(),
        owner: me,
        duration: crate::timer::Timer::new(1000),
        target: 0,
    });
    assert!(!s.attack_allowed(me, foe), "a swarm pet without the rule");
    s.rules.set("Pets:UnTargetableSwarmPet", "true");
    assert!(!s.untargetable(foe));
}

/// `Pets:PetTauntRange`: a taunting pet tells its owner it taunts only a target within the range.
#[tokio::test]
async fn pet_taunt_follows_the_range_rule() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let owner = s.entity.add_client(c);
    let pet = npc(&mut s, 20, "");
    let foe = npc(&mut s, 20, "");
    let mut p = crate::pets::PetState::new(
        owner,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        0,
        0,
    );
    p.taunting = true;
    s.entity.npcs.get_mut(&pet).unwrap().pet = Some(p);
    s.entity.npcs.get_mut(&foe).unwrap().position = [200.0, 0.0, 0.0, 0.0];
    let told = |s: &mut Server| {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_SimpleMessage)
            .count();
        c.outbox.clear();
        n
    };
    told(&mut s);
    s.pet_taunt(pet, foe).await;
    assert_eq!(told(&mut s), 0, "200 away, the range is 150");
    s.rules.set("Pets:PetTauntRange", "300");
    s.pet_taunt(pet, foe).await;
    assert_eq!(told(&mut s), 1, "within 300");
}

/// `NPC::CalcBonuses` and `Mob::AddItemBonuses` for an NPC: what it wears counts without the equip and
/// level checks and caps of a client; `Items:NPCUseRecommendedLevels` scales a too-high recommended level
/// down, `Spells:NPC_UseFocusFromItems` lets its focus items work.
#[test]
fn npc_item_bonuses_follow_the_npc_rules() {
    let mut s = fixture();
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 8000;
    d.AC = 100;
    d.RecLevel = 50;
    d.ReqLevel = 60;
    d.Classes = 1;
    d.Races = 1;
    d.Focus.Effect = 1234;
    d.Focus.Type = 6;
    let d = Arc::new(d);
    let mut equipment: Vec<Option<Arc<crate::item_data::ItemData>>> = vec![None; 23];
    equipment[1] = Some(d);
    // no class or race check, no required level, no recommended level scaling by default
    let b = crate::bonuses::ItemBonuses::calc_npc(10, &equipment, &s.rules);
    assert_eq!(b.ac, 100);
    assert!(b.focus_effects.is_empty(), "NPC_UseFocusFromItems is off");
    s.rules.set("Spells:NPC_UseFocusFromItems", "true");
    s.rules.set("Items:NPCUseRecommendedLevels", "true");
    let b = crate::bonuses::ItemBonuses::calc_npc(10, &equipment, &s.rules);
    assert!(b.ac < 100, "scaled down for a level 10 NPC: {}", b.ac);
    assert_eq!(b.focus_effects, vec![(1234, 0)]);

    // the cached bonuses: a non-pet only with NPC:UseItemBonusesForNonPets
    s.rules.set("Items:NPCUseRecommendedLevels", "false");
    let id = npc(&mut s, 10, "");
    s.entity.npcs.get_mut(&id).unwrap().equipment[1] = Some(equipment[1].clone().unwrap());
    s.rules.set("NPC:UseItemBonusesForNonPets", "false");
    s.refresh_npc_item_bonuses();
    assert!(s.entity.npcs[&id].item_bonuses.is_none());
    s.rules.set("NPC:UseItemBonusesForNonPets", "true");
    s.refresh_npc_item_bonuses();
    let ac = s.entity.npcs[&id].item_bonuses.as_ref().map(|b| b.ac);
    assert_eq!(ac, Some(100));
}

/// `Combat:BackstabIgnoresBane`: a piercer's bane damage joins the backstab base against the right
/// body type, unless the rule says to ignore it.
#[test]
fn backstab_adds_bane_damage_unless_ignored() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 9;
    let me = s.entity.add_client(c);
    let foe = npc(&mut s, 50, "");
    s.entity.npcs.get_mut(&foe).unwrap().bodytype = 3;
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9000;
    d.ItemType = 2;
    d.Damage = 10;
    d.Delay = 20;
    d.BackstabDmg = 20;
    d.BaneDmgBody = 3;
    d.BaneDmgAmt = 15;
    d.Slots = 0xffff_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    let inst =
        crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
    s.entity
        .clients
        .get_mut(&me)
        .unwrap()
        .items
        .inv
        .put_item(13, inst);
    let with = s.base_skill_damage_vs(me, crate::special_attacks::sk::BACKSTAB, foe);
    s.rules.set("Combat:BackstabIgnoresBane", "true");
    let without = s.base_skill_damage_vs(me, crate::special_attacks::sk::BACKSTAB, foe);
    assert!(with > without, "{with} vs {without}");
}

/// `Client::Attack`'s `GetWeaponDamage`: a player's swing adds the weapon's bane damage against the target's
/// body type and its elemental damage (nothing of it against a magic immune target), and a bane weapon hurts
/// a target that only bane weapons hurt. Before, the swing had the weapon's plain damage only and such a
/// target took nothing from any weapon.
#[test]
fn a_players_swing_adds_the_bane_and_elemental_damage_of_the_weapon() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    // no damage cap: the numbers are the weapon's
    s.rules.set("Combat:LevelToStopDamageCaps", "1");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 9;
    c.pp.race = 1;
    let me = s.entity.add_client(c);
    let foe = npc(&mut s, 50, "");
    let wield = |s: &mut Server, bane: i32, elem: u8| {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000;
        d.ItemType = 2;
        d.Damage = 10;
        d.Delay = 20;
        d.BaneDmgBody = 3;
        d.BaneDmgAmt = bane;
        // magic damage; the test NPC resists nothing of a roll above its resist
        d.ElemDmgType = 1;
        d.ElemDmgAmt = elem;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let inst =
            crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
        let inv = &mut s.entity.clients.get_mut(&me).unwrap().items.inv;
        inv.pop_item(13);
        inv.put_item(13, inst);
    };
    let base = |s: &mut Server| {
        s.single_swing(me, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    wield(&mut s, 0, 0);
    let plain = base(&mut s);
    assert!(plain > 0);
    // bane against another body type: nothing
    wield(&mut s, 15, 0);
    assert_eq!(base(&mut s), plain);
    s.entity.npcs.get_mut(&foe).unwrap().bodytype = 3;
    assert_eq!(base(&mut s), plain + 15, "bane damage");
    // elemental: each swing adds between nothing and the whole amount
    wield(&mut s, 0, 40);
    let rolls: Vec<i64> = (0..200).map(|_| base(&mut s)).collect();
    assert!(rolls.iter().all(|b| (plain..=plain + 40).contains(b)));
    assert!(rolls.iter().any(|&b| b > plain), "elemental damage");
    let immune = |specials: &str| {
        Arc::new(NpcType {
            class_: 1,
            level: 50,
            max_hp: 100,
            current_hp: 100,
            special_abilities: specials.into(),
            ..Default::default()
        })
    };
    s.entity.npcs.get_mut(&foe).unwrap().npc_type = immune("20,1");
    assert!((0..40).all(|_| base(&mut s) == plain), "magic immune");
    // only a bane weapon hurts this one
    s.entity.npcs.get_mut(&foe).unwrap().npc_type = immune("22,1");
    assert_eq!(base(&mut s), -1, "no bane damage");
    wield(&mut s, 15, 0);
    assert_eq!(base(&mut s), plain + 15, "a bane weapon");
}

/// Lord Inquisitor Seru of sseru (npc 159691: race 236, bodytype 16, "melee immune except bane" and the other
/// immunities of the stock PEQ row) against a Yttrium Long Sword (item 22904: damage 13, delay 21, magic, bane damage
/// 6 against race 236, no bane body): the sword hurts him, a plain sword does not.
#[test]
fn a_yttrium_weapon_hurts_lord_seru() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    s.rules.set("Combat:LevelToStopDamageCaps", "1");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 65;
    c.class_ = 1;
    c.pp.race = 1;
    let me = s.entity.add_client(c);
    let foe = s.add_npc(Npc::new(
        Arc::new(NpcType {
            class_: 1,
            race: 236,
            bodytype: 16,
            level: 66,
            max_hp: 1_201_500,
            current_hp: 1_201_500,
            special_abilities: "1,1^2,1^5,1^8,1^13,1^14,1^15,1^16,1^17,1^21,1^22,1^31,1".into(),
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    ));
    let wield = |s: &mut Server, bane_race: u32, bane_amt: u32| {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 22904;
        d.ItemType = 0;
        d.Damage = 13;
        d.Delay = 21;
        d.Magic = 1;
        d.BaneDmgRace = bane_race;
        d.BaneDmgRaceAmt = bane_amt;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 413;
        let inst =
            crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
        let inv = &mut s.entity.clients.get_mut(&me).unwrap().items.inv;
        inv.pop_item(13);
        inv.put_item(13, inst);
    };
    let base = |s: &mut Server| {
        s.single_swing(me, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    wield(&mut s, 0, 0);
    assert_eq!(base(&mut s), -1, "a plain sword does nothing");
    wield(&mut s, 236, 6);
    let hit = base(&mut s);
    assert!(hit >= 19, "the Yttrium sword hurts him: {hit}");
}

/// `NPC::Attack` against a target that is "melee immune except bane" (attack.cpp:1194, Lord Inquisitor Seru: race 236,
/// bodytype 16): an NPC (a pet too) hurts it with a weapon whose bane damage matches the target's race or body type, or with
/// the BaneAttack special ability (9); a plain weapon or none does nothing (DMG_INVULNERABLE).
#[test]
fn an_npc_hurts_a_bane_only_target_with_a_bane_weapon_or_the_bane_attack_special() {
    let mut s = fixture();
    let foe = s.add_npc(Npc::new(
        Arc::new(NpcType {
            class_: 1,
            race: 236,
            bodytype: 16,
            level: 66,
            max_hp: 1_201_500,
            current_hp: 1_201_500,
            special_abilities: "22,1".into(),
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    ));
    let attacker = |s: &mut Server, specials: &str, bane: Option<(u32, u32, u32, u32)>| {
        let a = npc(s, 60, specials);
        let n = s.entity.npcs.get_mut(&a).unwrap();
        let ty = Arc::make_mut(&mut n.npc_type);
        ty.combat.min_damage = 10;
        ty.combat.max_damage = 20;
        if let Some((body, body_amt, race, race_amt)) = bane {
            let mut w: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            w.ID = 8002;
            w.BaneDmgBody = body;
            w.BaneDmgAmt = body_amt as i32;
            w.BaneDmgRace = race;
            w.BaneDmgRaceAmt = race_amt;
            n.equipment[13] = Some(Arc::new(w));
        }
        a
    };
    let base = |s: &mut Server, a: u16| {
        s.single_swing(a, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    let plain = attacker(&mut s, "", None);
    assert_eq!(base(&mut s, plain), -1, "no weapon");
    let wrong = attacker(&mut s, "", Some((3, 6, 7, 6)));
    assert_eq!(
        base(&mut s, wrong),
        -1,
        "bane against other bodies and races"
    );
    let race = attacker(&mut s, "", Some((0, 0, 236, 6)));
    assert!(base(&mut s, race) > 0, "bane against his race");
    let body = attacker(&mut s, "", Some((16, 6, 0, 0)));
    assert!(base(&mut s, body) > 0, "bane against his body type");
    let special = attacker(&mut s, "9,1", None);
    assert!(base(&mut s, special) > 0, "the BaneAttack special ability");
}

/// `Client::GetSkill`: a worn item's skill modifier raises the skill by its percent (combat reads it through
/// the fighter's skills; fishing, forage and a tradeskill combine through `modded_skill`); a modifier below
/// zero changes nothing. Before, the modifiers were collected and read by nothing.
#[test]
fn a_worn_skill_modifier_raises_the_skill() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 9;
    c.pp.race = 1;
    c.pp.skills[8] = 200;
    c.pp.skills[60] = 100;
    let me = s.entity.add_client(c);
    let wear = |s: &mut Server, skill: u8, pct: i32| {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000;
        d.ItemType = 2;
        d.Damage = 10;
        d.Delay = 20;
        d.SkillModType = skill.into();
        d.SkillModValue = pct;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let inst =
            crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
        let inv = &mut s.entity.clients.get_mut(&me).unwrap().items.inv;
        inv.pop_item(13);
        inv.put_item(13, inst);
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.calc_bonuses(&s.combat_data, &s.rules);
    };
    let skill = |s: &Server, id: usize| s.fighter(me).unwrap().get_skill(id);
    assert_eq!((skill(&s, 8), skill(&s, 60)), (200, 100));
    wear(&mut s, 8, 25);
    assert_eq!((skill(&s, 8), skill(&s, 60)), (250, 100), "backstab +25%");
    wear(&mut s, 8, -25);
    assert_eq!(skill(&s, 8), 200, "a cut changes nothing");
    wear(&mut s, 60, 15);
    let b = crate::bonuses::ItemBonuses::calc(&s.entity.clients[&me], &s.rules);
    assert_eq!(b.modded_skill(60, 100), 115, "a baking trophy");
    assert_eq!(b.modded_skill(61, 100), 100);
}

/// `Aggro:NPCAggroMaxDistanceEnabled` and `Aggro:AllowTickPulling`: an NPC forgets a hater that stays out of
/// range for two checks (every 6 s); when the list empties the NPC's assist cap resets unless tick pulling
/// is allowed; with the rule off nobody is forgotten.
#[test]
fn hate_list_ageing_and_the_assist_cap_follow_the_rules() {
    use crate::client::{Client, ClientState, ConnState};
    let run = |ageing: bool, tick_pulling: bool| -> (bool, i32) {
        let mut s = fixture();
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 100;
        s.rules.set(
            "Aggro:NPCAggroMaxDistanceEnabled",
            if ageing { "true" } else { "false" },
        );
        s.rules.set(
            "Aggro:AllowTickPulling",
            if tick_pulling { "true" } else { "false" },
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1000.0, 0.0, 0.0, 0.0];
        let hater = s.entity.add_client(c);
        let id = npc(&mut s, 20, "");
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.combat.hate.add(hater, 100, 0);
            n.ai.assist_cap = 3;
        }
        for t in [6001, 12002] {
            crate::timer::set_for_test(t);
            s.npc_engaged_upkeep(id);
        }
        let n = &s.entity.npcs[&id];
        (n.combat.hate.is_empty(), n.ai.assist_cap)
    };
    assert_eq!(run(true, false), (true, 0));
    assert_eq!(run(true, true), (true, 3));
    assert_eq!(run(false, false), (false, 3));
}

/// `NPC:ExcludedFaceTargetRaces` and `NPC:SayPauseTimeInSec`: a walking NPC stops for the rule's seconds
/// when spoken to (not when it hates the speaker); an excluded race never turns.
#[test]
fn quest_pause_and_the_faces_target_races() {
    use crate::quest_mob_ops::faces_target;
    assert!(faces_target("", 52));
    assert!(!faces_target("52,72", 72));
    assert!(faces_target("52,72", 1));
    let mut s = fixture();
    let id = npc(&mut s, 20, "");
    let speaker = 9;
    {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.wp.grid = 5;
        n.moving = true;
    }
    s.rules.set("NPC:SayPauseTimeInSec", "7");
    s.npc_do_quest_pause(id, speaker);
    let n = &s.entity.npcs[&id];
    assert!(n.wp.distracted_from_grid && !n.moving, "it stopped");
    // one that hates the speaker keeps walking
    let n = s.entity.npcs.get_mut(&id).unwrap();
    n.wp.distracted_from_grid = false;
    n.moving = true;
    n.combat.hate.add(speaker, 1, 0);
    s.npc_do_quest_pause(id, speaker);
    assert!(!s.entity.npcs[&id].wp.distracted_from_grid);
}

/// `Chat:KarmaUpdateIntervalMS`: the account karma grows by one every interval (a rule change takes
/// effect from the next run).
#[tokio::test]
async fn karma_grows_every_interval() {
    use crate::client::{Client, ClientState, ConnState};
    crate::timer::set_for_test(0);
    let mut s = fixture();
    s.rules.set("Chat:KarmaUpdateIntervalMS", "1000");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.total_karma = 5;
    let id = s.entity.add_client(c);
    s.karma_tick(id).await;
    assert_eq!(s.entity.clients[&id].total_karma, 5, "not yet");
    crate::timer::set_for_test(1001);
    s.karma_tick(id).await;
    assert_eq!(s.entity.clients[&id].total_karma, 6);
    s.karma_tick(id).await;
    assert_eq!(s.entity.clients[&id].total_karma, 6, "once per interval");
    crate::timer::set_for_test(2003);
    s.karma_tick(id).await;
    assert_eq!(s.entity.clients[&id].total_karma, 7);
}

/// `TaskSystem:RequestCooldownTimerSeconds`: a task request starts the cooldown (and tells the client),
/// a new task selector is refused while it runs unless the script ignores the cooldown.
#[test]
fn the_task_request_cooldown_follows_the_rule() {
    use crate::client::{Client, ClientState, ConnState};
    crate::timer::set_for_test(0);
    let mut s = fixture();
    s.rules.set("TaskSystem:EnableTaskSystem", "true");
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    assert!(!s.has_task_request_cooldown(id));
    s.rules.set("TaskSystem:RequestCooldownTimerSeconds", "20");
    s.start_task_request_cooldown(id);
    let timer = s.entity.clients[&id]
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_TaskRequestTimer)
        .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()));
    assert_eq!(timer, Some(20_000));
    assert!(s.has_task_request_cooldown(id));
    // the selector says no (the 6011 string) while it runs, and goes on when told to ignore it
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.handle_task_quest_set_selector(id, 1, &[], false);
    let refused = s.entity.clients[&id]
        .outbox
        .iter()
        .any(|(o, b)| *o == eq_rof2::ops::OP_FormattedMessage && b[4..8] == 6011u32.to_le_bytes());
    assert!(refused);
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.handle_task_quest_set_selector(id, 1, &[], true);
    assert!(
        !s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(o, b)| *o == eq_rof2::ops::OP_FormattedMessage
                && b[4..8] == 6011u32.to_le_bytes())
    );
    crate::timer::set_for_test(20_001);
    assert!(!s.has_task_request_cooldown(id));
}

/// `NPC:NewLevelScaling` (`NPC::LevelScale`): a spawn that rolled a higher level gets hit points and
/// damage per level (a low max level or a scale rate of 0), else its stats scale with the level ratio;
/// with the rule off the old scaling softens the stats at low levels.
#[test]
fn level_scaling_follows_the_new_level_scaling_rule() {
    let mut t = crate::npc_types::NpcType {
        level: 10,
        maxlevel: 20,
        scalerate: 100,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    t.combat.min_damage = 10;
    t.combat.max_damage = 50;
    t.combat.strength = 100;
    t.combat.ac = 80;
    // new scaling, max level 25 or less: 20 hp and 2 damage per level
    let a = t.level_scaled(15, true, 100);
    assert_eq!(
        (a.max_hp, a.combat.max_damage, a.combat.strength),
        (1100, 60, 100)
    );
    // a higher max level scales by the ratio: roll 20 of level 10 doubles it
    t.maxlevel = 40;
    let b = t.level_scaled(20, true, 100);
    assert_eq!(
        (b.max_hp, b.combat.max_damage, b.combat.strength),
        (2000, 100, 200)
    );
    assert_eq!(b.combat.ac, 80, "AC is not scaled by the new scaling");
    // the old scaling: stats softened for level 10 (/5), AC and hit points in full
    let c = t.level_scaled(20, false, 100);
    assert_eq!((c.max_hp, c.combat.strength, c.combat.ac), (2000, 120, 160));
}

/// `NPC:SmartLastFightingDelayMoving`: an NPC that starts to go home while it still has feigned death hate
/// on it does not wait the last fighting delay again when it next loses its aggro.
#[test]
fn smart_last_fighting_delay_moving_skips_the_second_wait() {
    let mut s = fixture();
    s.rules.set("NPC:LastFightingDelayMovingMin", "10000");
    s.rules.set("NPC:LastFightingDelayMovingMax", "10000");
    let id = npc(&mut s, 20, "");
    crate::timer::set_for_test(1000);
    s.ai_event_no_longer_engaged(id);
    assert_eq!(s.entity.npcs[&id].time_until_can_move, 11_000);
    s.entity.npcs.get_mut(&id).unwrap().last_fighting_delay_zero = true;
    s.ai_event_no_longer_engaged(id);
    assert_eq!(s.entity.npcs[&id].time_until_can_move, 1_000);
}

/// `Mob::ResistElementalWeaponDmg`: each elemental amount rolls 0..=200 against the resist.
#[test]
fn elemental_weapon_damage_rolls_against_the_resists() {
    use crate::special_attacks::{ElemResists, resist_elemental_weapon_dmg};
    let none = ElemResists::default();
    // fire 100: roll 150 against no resist: full; roll 40: 40 percent; roll 30 against 50: nothing
    let fire = [0, 100, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(resist_elemental_weapon_dmg(fire, none, &mut || 150), 100);
    assert_eq!(resist_elemental_weapon_dmg(fire, none, &mut || 40), 40);
    let r = ElemResists { fr: 50, ..none };
    assert_eq!(resist_elemental_weapon_dmg(fire, r, &mut || 30), 0);
    let r = ElemResists { fr: 201, ..none };
    assert_eq!(resist_elemental_weapon_dmg(fire, r, &mut || 200), 0);
    // chromatic uses the lowest resist, prismatic the average
    let r = ElemResists {
        mr: 10,
        fr: 100,
        cr: 100,
        pr: 100,
        dr: 100,
        ..none
    };
    let chromatic = [0, 0, 0, 0, 0, 80, 0, 0, 0];
    assert_eq!(resist_elemental_weapon_dmg(chromatic, r, &mut || 60), 40);
    let prismatic = [0, 0, 0, 0, 0, 0, 80, 0, 0];
    assert_eq!(resist_elemental_weapon_dmg(prismatic, r, &mut || 130), 38);
}

/// The getters of the scripts (`Client:GetLearnableDisciplines` / `GetScribeableSpells`) go through the same
/// globals and buckets gates as the GM commands: nothing is asked with both rules off, and a failed query
/// denies with the globals rule on.
#[test]
fn the_script_getters_use_the_same_gates() {
    use crate::quest_instances::{InstanceBackend, InstanceCfg};
    use std::sync::Mutex;
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let slot = Arc::new(Mutex::new(Some(InstanceCfg {
        db: s.db.clone(),
        rules: s.rules.clone(),
        zones: Default::default(),
    })));
    let b = InstanceBackend::new(slot.clone());
    assert!(!b.learn_gates_active());
    assert_eq!(b.filter_learnable(vec![1, 2, 3], 7), vec![1, 2, 3]);
    slot.lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .rules
        .set("Spells:EnableSpellGlobals", "true");
    assert!(b.learn_gates_active());
    assert!(b.filter_learnable(vec![1, 2, 3], 7).is_empty());
}

/// `NPC::GetNPCHPRegen` adds the `HPRegen` of what the NPC wears.
#[test]
fn npc_item_hp_regen_counts_in_the_tick() {
    let mut s = fixture();
    let id = npc(&mut s, 20, "");
    {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.max_hp = 100;
        n.current_hp = 50;
        let b = eq_formulas::StatBonuses {
            hp_regen: 5,
            ..Default::default()
        };
        n.item_bonuses = Some(Box::new(b));
    }
    crate::timer::set_for_test(6001);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&id].current_hp, 55);
}

/// `NPC::Process` mana: the sitting bonus of 3, or with `NPC:UseMeditateBasedManaRegen` 2 (engaged, or
/// no meditate skill) instead.
#[test]
fn npc_mana_regen_follows_the_meditate_rule_and_the_sitting_bonus() {
    let mut s = fixture();
    let id = npc(&mut s, 20, "");
    let mana = |s: &Server| s.entity.npcs[&id].mob.mana;
    {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.mob.max_mana = 100;
        n.mob.mana = 10;
        n.appearance = 1;
    }
    s.npc_mana_regen(id);
    assert_eq!(mana(&s), 13, "sitting");
    s.rules.set("NPC:UseMeditateBasedManaRegen", "true");
    s.npc_mana_regen(id);
    assert_eq!(mana(&s), 15, "no meditate skill in the test data: 2");
}

/// `NPC::Attack`'s `ElemDmgAmt * ResistSpell(ElemDmgType) / 100`: an NPC wielding an elemental weapon (a
/// pet, or `NPC:UseItemBonusesForNonPets`) adds it to its base damage; a magic immune target takes none.
#[test]
fn npc_elemental_weapon_damage_adds_to_the_base_damage() {
    let mut s = fixture();
    let a = npc(&mut s, 20, "");
    let t = npc(&mut s, 20, "");
    let mut w: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    w.ID = 8001;
    w.ElemDmgAmt = 100;
    w.ElemDmgType = 1;
    {
        let n = s.entity.npcs.get_mut(&a).unwrap();
        let ty = Arc::make_mut(&mut n.npc_type);
        ty.combat.min_damage = 10;
        ty.combat.max_damage = 10;
        n.equipment[13] = Some(Arc::new(w));
    }
    let base = |s: &mut Server| {
        s.single_swing(a, t, 13, false)
            .map_or(-1, |(h, _)| h.base_damage)
    };
    // a plain non-pet NPC does not use its items
    s.rules.set("NPC:UseItemBonusesForNonPets", "false");
    let plain = base(&mut s);
    s.rules.set("NPC:UseItemBonusesForNonPets", "true");
    // the bonus is scaled by a resist roll (a full resist adds 0): one unresisted swing shows it
    assert!(
        (0..50).any(|_| base(&mut s) == plain + 100),
        "the weapon's elemental damage is added"
    );
    s.entity.npcs.get_mut(&t).unwrap().npc_type = Arc::new(NpcType {
        class_: 1,
        level: 20,
        max_hp: 100,
        current_hp: 100,
        special_abilities: "20,1".into(),
        ..Default::default()
    });
    assert!((0..40).all(|_| base(&mut s) == plain), "magic immune");
}

/// `NPC::Attack`'s elemental damage asks `ResistSpell(ElemDmgType, 0, this)`, whose CastingFromRangeImmunity test reads the
/// attacker's `CombatRange` to the target: a range immune target in reach resists by the roll, out of reach it resists all.
#[test]
fn npc_elemental_weapon_damage_meets_range_immunity_only_out_of_reach() {
    let mut s = fixture();
    let a = npc(&mut s, 20, "");
    let t = npc(&mut s, 20, "");
    let mut w: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    w.ID = 8001;
    w.ElemDmgAmt = 100;
    w.ElemDmgType = 1;
    {
        let n = s.entity.npcs.get_mut(&a).unwrap();
        let ty = Arc::make_mut(&mut n.npc_type);
        ty.combat.min_damage = 10;
        ty.combat.max_damage = 10;
        n.equipment[13] = Some(Arc::new(w));
    }
    let base = |s: &mut Server| {
        s.single_swing(a, t, 13, false)
            .map_or(-1, |(h, _)| h.base_damage)
    };
    s.rules.set("NPC:UseItemBonusesForNonPets", "false");
    let plain = base(&mut s);
    s.rules.set("NPC:UseItemBonusesForNonPets", "true");
    s.entity.npcs.get_mut(&t).unwrap().npc_type = Arc::new(NpcType {
        class_: 1,
        level: 20,
        max_hp: 100,
        current_hp: 100,
        special_abilities: "26,1".into(),
        ..Default::default()
    });
    s.entity.npcs.get_mut(&a).unwrap().position = [0.0; 4];
    s.entity.npcs.get_mut(&t).unwrap().position = [0.0; 4];
    assert!(
        (0..50).any(|_| base(&mut s) == plain + 100),
        "in reach: the elemental damage is added"
    );
    s.entity.npcs.get_mut(&t).unwrap().position = [1000.0, 0.0, 0.0, 0.0];
    assert!((0..40).all(|_| base(&mut s) == plain), "out of reach");
}

/// `handle_npc_event_say`: a say to a walking NPC stops it only when a script handles the say (here the
/// global NPC script); without one it keeps walking.
#[tokio::test]
async fn a_say_pauses_an_npc_only_when_a_script_handles_it() {
    use crate::client::{Client, ClientState, ConnState};
    for scripted in [false, true] {
        let mut s = fixture();
        let id = npc(&mut s, 20, "");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.combat.target = Some(id);
        c.position = s.entity.npcs[&id].position;
        let speaker = s.entity.add_client(c);
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.wp.grid = 5;
            n.moving = true;
        }
        let dir =
            std::env::temp_dir().join(format!("zz_say_pause_{}_{scripted}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        if scripted {
            std::fs::write(
                dir.join("global/global_npc.lua"),
                "function event_say(e) end",
            )
            .unwrap();
        }
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.quest_say(speaker, b"hail", 0);
        assert_eq!(
            s.entity.npcs[&id].wp.distracted_from_grid, scripted,
            "scripted {scripted}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The an_ancient_sentry of the Sleeper's Tomb (level 66, bodytype 5, no melee immunity): a player's plain
/// weapon and bare fists both give a swing with damage, not an invulnerable one.
#[test]
fn a_player_can_hurt_the_ancient_sentry() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 1;
    c.pp.race = 1;
    let me = s.entity.add_client(c);
    let foe = s.add_npc(Npc::new(
        Arc::new(NpcType {
            class_: 1,
            level: 66,
            bodytype: 5,
            max_hp: 100,
            current_hp: 100,
            special_abilities: "1,1^2,1^5,1,10^6,1^7,1^10,1^13,1^14,1^15,1^17,1^31,1^37,1,5".into(),
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    ));
    let base = |s: &mut Server| {
        s.single_swing(me, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    assert!(base(&mut s) > 0, "fists");
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9000;
    d.ItemType = 0;
    d.Damage = 10;
    d.Delay = 20;
    d.Slots = 0xffff_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    let inst =
        crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials);
    s.entity
        .clients
        .get_mut(&me)
        .unwrap()
        .items
        .inv
        .put_item(13, inst);
    assert!(base(&mut s) > 0, "a plain weapon");
}

/// `GetItemMagical(true)`: a plain weapon with a magic augment hurts a target that only magic weapons hurt.
#[test]
fn a_magic_augment_makes_the_weapon_magical() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 1;
    c.pp.race = 1;
    let me = s.entity.add_client(c);
    let foe = npc(&mut s, 66, "23,1");
    let item = |id: u32, magic: u8| {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.ItemType = 0;
        d.Damage = 10;
        d.Delay = 20;
        d.Magic = magic;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d
    };
    let mut w = crate::item_instance::ItemInstance::create_base(
        Arc::new(item(9000, 0)),
        1,
        &mut s.items.serials,
    );
    let base = |s: &mut Server| {
        s.single_swing(me, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    s.entity
        .clients
        .get_mut(&me)
        .unwrap()
        .items
        .inv
        .put_item(13, w.clone());
    assert_eq!(base(&mut s), -1, "a plain weapon");
    let aug = crate::item_instance::ItemInstance::create_base(
        Arc::new(item(9001, 1)),
        1,
        &mut s.items.serials,
    );
    w.put_augment(0, aug);
    let inv = &mut s.entity.clients.get_mut(&me).unwrap().items.inv;
    inv.pop_item(13);
    inv.put_item(13, w);
    assert!(base(&mut s) > 0, "a magic augment");
}

/// SPA 349 (SE_ShieldEquipDmgMod) from an AA rank (`ApplyAABonuses` into `aabonuses`): the primary hand's base
/// damage (and so the hate) rises by that percent while a shield is worn, and not without one or from the
/// secondary hand. This is the C++ `Mob::Attack` line `base_damage * (100 + shield_inc) / 100`; a value of 100
/// doubles the weapon's damage. Before, nothing pinned that an AA rank's 349 reached a swing.
#[test]
fn an_aa_shield_equip_damage_mod_raises_the_primary_hands_base_damage() {
    use crate::client::{Client, ClientState, ConnState};
    let mut s = fixture();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 50;
    c.class_ = 1;
    c.pp.race = 1;
    c.aa.bonuses.more.shield_equip_dmg_mod = 100;
    let me = s.entity.add_client(c);
    let foe = npc(&mut s, 50, "");
    let item = |s: &mut Server, id: u32, kind: u8, damage: i32| {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.ItemType = kind;
        d.Damage = damage as u32;
        d.Delay = 20;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut s.items.serials)
    };
    let sword = item(&mut s, 9000, 0, 10);
    let shield = item(&mut s, 9001, 8, 0);
    let inv = &mut s.entity.clients.get_mut(&me).unwrap().items.inv;
    inv.put_item(13, sword);
    let base = |s: &mut Server| {
        s.single_swing(me, foe, 13, false)
            .map_or(-99, |(h, _)| h.base_damage)
    };
    assert_eq!(base(&mut s), 10, "no shield");
    s.entity
        .clients
        .get_mut(&me)
        .unwrap()
        .items
        .inv
        .put_item(14, shield);
    assert_eq!(base(&mut s), 20, "a shield: +100 percent");
}

/// `Mob::AddToHateList`: ClientAggroImmunity keeps only clients off the hate list, NPCAggroImmunity only NPCs.
/// Before, an NPC's swing at an NPC with ClientAggroImmunity put no hate on it, and one at an NPC with
/// NPCAggroImmunity did.
#[test]
fn an_npcs_swing_obeys_npc_aggro_immunity_not_client_aggro_immunity() {
    let mut s = fixture();
    let a = npc(&mut s, 50, "");
    let client_immune = npc(&mut s, 50, "49,1");
    let npc_immune = npc(&mut s, 50, "50,1");
    let hate = |s: &mut Server, d: u16| loop {
        if let Some((_, h)) = s.single_swing(a, d, 13, false) {
            return h;
        }
    };
    assert!(hate(&mut s, client_immune).is_some());
    assert!(hate(&mut s, npc_immune).is_none());
}

/// `Client::AddEXP`: at or above `AA:UnusedAAPointCap` the player hears AA_CAP (1000), and a
/// level 50 or lower character with an AA percent is told it is set to 0%. Before, the same changes were made
/// without a word.
#[test]
fn the_aa_cap_and_the_low_level_aa_percent_tell_the_player() {
    use crate::client::{Client, ClientState, ConnState};
    let s = fixture();
    let sent = |c: &Client, id: u32| {
        c.outbox
            .iter()
            .any(|(_, d)| d.windows(4).any(|w| w == id.to_le_bytes()))
    };
    let run = |points: u32, level: u8, per_aa: u32| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = level;
        c.pp.level = u32::from(level);
        c.class_ = 1;
        c.pp.race = 1;
        c.pp.aapoints = points;
        c.epp.perAA = per_aa;
        let mut rules = crate::rules::Rules::default();
        rules.set("AA:UnusedAAPointCap", "10");
        crate::death::apply_exp(
            &mut c,
            &s.combat_data,
            &rules,
            &Default::default(),
            1000,
            (crate::death::EXP_SOURCE_QUEST, 0xFF),
            0,
            Default::default(),
        );
        c
    };
    assert!(sent(&run(10, 60, 50), 1000), "at the cap");
    let over = run(12, 60, 50);
    assert!(sent(&over, 1000) && !sent(&over, 3374), "over the cap");
    let low = run(0, 40, 50);
    let per_aa = low.epp.perAA;
    assert_eq!(per_aa, 0);
    assert!(
        low.outbox
            .iter()
            .any(|(_, d)| d.windows(5).any(|w| w == b"below")),
        "below the AA level"
    );
}

/// `Client::AddEXP` at or above `AA:UnusedAAPointCap`: the experience banked toward the next point stays, as
/// do points past the cap, a guard the C++ lacks. Before, a kill set the bank to 0 and cut the points to the cap.
#[test]
fn experience_at_the_aa_cap_keeps_the_banked_aa_experience() {
    use crate::client::Client;
    let s = fixture();
    let mut rules = crate::rules::Rules::default();
    rules.set("AA:UnusedAAPointCap", "10");
    for points in [10, 12] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        (c.level, c.pp.level, c.class_, c.pp.race) = (60, 60, 1, 1);
        (c.pp.aapoints, c.pp.expAA, c.epp.perAA) = (points, 500, 50);
        assert!(crate::death::apply_exp(
            &mut c,
            &s.combat_data,
            &rules,
            &Default::default(),
            1000,
            (crate::death::EXP_SOURCE_QUEST, 0xFF),
            0,
            Default::default(),
        ));
        assert_eq!((c.pp.aapoints, c.pp.expAA, c.epp.perAA), (points, 500, 0));
    }
}

/// `Client::SetEXP`: gaining one level says GAIN_LEVEL (447, "Welcome to level N"), several levels at once the
/// yellow "Welcome to level N!" line. Before, a level gained from experience was silent.
#[test]
fn gaining_levels_from_experience_welcomes_the_player() {
    use crate::client::{Client, ClientState, ConnState};
    let s = fixture();
    let run = |gain: u16| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 10;
        c.pp.level = 10;
        c.class_ = 1;
        c.pp.race = 1;
        let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
        let xp = u64::from(s.rules.f().exp_for_level(&m, &s.rules.formula, 10 + gain));
        crate::death::set_exp(&mut c, &s.combat_data, &s.rules, xp, 2);
        c
    };
    let one = run(1);
    assert_eq!(one.level, 11);
    assert!(
        one.outbox
            .iter()
            .any(|(_, d)| d.windows(4).any(|w| w == 447u32.to_le_bytes())),
        "GAIN_LEVEL"
    );
    let two = run(2);
    assert_eq!(two.level, 12);
    assert!(
        two.outbox
            .iter()
            .any(|(_, d)| d.windows(20).any(|w| w == b"Welcome to level 12!")),
        "several levels"
    );
}

/// bonuses.cpp:347-359: one item with 100 of each capped stat, each held to its own Character: cap.
#[test]
fn item_bonuses_are_held_to_their_cap_rules() {
    use crate::bonuses::ItemBonuses;
    use crate::item_data::ItemData;
    let mut d: ItemData = eq_rof2::pod::zeroed();
    (d.DamageShield, d.SpellShield, d.Shielding, d.StunResist) = (100, 100, 100, 100);
    (d.StrikeThrough, d.Avoidance, d.Accuracy, d.CombatEffects) = (100, 100, 100, 100);
    (
        d.DotShielding,
        d.HealAmt,
        d.SpellDmg,
        d.Clairvoyance,
        d.DSMitigation,
    ) = (100, 100, 100, 100, 100);
    let worn = [Some(Arc::new(d))];
    type Stat = fn(&ItemBonuses) -> i32;
    let cases: [(&str, Stat); 13] = [
        ("Character:ItemDamageShieldCap", |b| b.damage_shield),
        ("Character:ItemSpellShieldingCap", |b| b.spell_shield),
        ("Character:ItemShieldingCap", |b| b.melee_mitigation),
        ("Character:ItemStunResistCap", |b| b.stun_resist),
        ("Character:ItemStrikethroughCap", |b| b.strike_through),
        ("Character:ItemAvoidanceCap", |b| b.avoid_melee_chance),
        ("Character:ItemAccuracyCap", |b| b.hit_chance),
        ("Character:ItemCombatEffectsCap", |b| b.proc_chance),
        ("Character:ItemDoTShieldingCap", |b| b.dot_shielding),
        ("Character:ItemHealAmtCap", |b| b.heal_amt),
        ("Character:ItemSpellDmgCap", |b| b.spell_dmg),
        ("Character:ItemClairvoyanceCap", |b| b.clairvoyance),
        ("Character:ItemDSMitigationCap", |b| b.ds_mitigation),
    ];
    for (rule, stat) in cases {
        let mut rules = crate::rules::Rules::default();
        rules.set(rule, "7");
        assert_eq!(
            stat(&ItemBonuses::calc_merc(60, &worn, &rules)),
            7,
            "{rule}"
        );
    }
}

/// common/skills.cpp:126-156 through `Mob::GetBaseSkillDamage`: each special attack starts from its
/// own Combat:*BaseDamage rule (Archery's and Throwing's are read but not used there).
#[test]
fn special_attacks_start_from_their_base_damage_rules() {
    use crate::special_attacks::{DamageSource, base_skill_damage, sk};
    let d = DamageSource {
        level: 1,
        bash_ac: Some(0),
        npc_damage: Some((0, 0)),
        ..Default::default()
    };
    for (skill, name) in [
        (sk::BASH, "Combat:BashBaseDamage"),
        (sk::DRAGON_PUNCH, "Combat:DragonPunchBaseDamage"),
        (sk::EAGLE_STRIKE, "Combat:EagleStrikeBaseDamage"),
        (sk::FLYING_KICK, "Combat:FlyingKickBaseDamage"),
        (sk::FRENZY, "Combat:FrenzyBaseDamage"),
        (sk::KICK, "Combat:KickBaseDamage"),
        (sk::ROUND_KICK, "Combat:RoundKickBaseDamage"),
        (sk::TIGER_CLAW, "Combat:TigerClawBaseDamage"),
    ] {
        let mut rules = crate::rules::Rules::default();
        rules.set(name, "1000");
        assert_eq!(base_skill_damage(&rules, skill, &d), 1000, "{name}");
    }
}

/// client.cpp:11693-11733: the tracking range is the skill times the class's rule; 0 is no tracking
/// (stock: rangers, druids and bards track).
#[tokio::test]
async fn tracking_range_is_the_skill_times_the_class_rule() {
    let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
    for (class, rule, range) in [
        (8, None, 700.0),
        (1, None, 0.0),
        (
            1,
            Some("Character:WarriorTrackingDistanceMultiplier"),
            300.0,
        ),
        (9, Some("Character:RogueTrackingDistanceMultiplier"), 300.0),
    ] {
        if let Some(name) = rule {
            s.rules.set(name, "3");
        }
        let client = s.entity.clients.get_mut(&c).unwrap();
        client.class_ = class;
        client.pp.skills[53] = 100;
        assert_eq!(s.tracking_distance(c), range, "class {class}");
    }
}
