use super::*;
use crate::random::Scripted;
use std::sync::Arc;

/// `Client::ProcessMovePC` tells a summoned client so, in yellow (zoning.cpp:735-737), and `ZonePC` puts it
/// there (zoning.cpp:903-905). Before, a Call of the Hero or an NPC's summon said nothing in yellow.
#[tokio::test]
async fn a_summoned_client_is_told_and_placed() {
    let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
    s.cl(id).unwrap().outbox.clear();
    s.move_pc_mode(
        id,
        2,
        0,
        [100.0, 200.0, 5.0, 9.0],
        crate::client::ZoneMode::SummonPC,
    );
    let c = &s.entity.clients[&id];
    // SimpleMessage_Struct {string_id, color}
    let mut told = 1393u32.to_le_bytes().to_vec();
    told.extend(15u32.to_le_bytes());
    assert!(
        c.outbox
            .iter()
            .any(|(op, p)| *op == eq_rof2::ops::OP_SimpleMessage && p[..8] == told[..])
    );
    assert_eq!(c.position, [100.0, 200.0, 5.0, 9.0]);
}

/// ProcessMovePC for a move inside the zone (zoning.cpp:694-711): the pet goes along, 15 to the east and
/// following, unless the client was summoned or leaves the zone.
#[tokio::test]
async fn a_move_inside_the_zone_takes_the_pet() {
    use crate::client::ZoneMode::{EvacToSafeCoords, GMSummon, SummonPC, ZoneSolicited};
    let (mut s, id, pet) = crate::spell_effects::tests::zone_fixture();
    let mut state = PetState::new(id, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
    state.set_order(PetOrder::Guard);
    s.entity.npcs.get_mut(&pet).unwrap().pet = Some(state);
    let at = |s: &Server| s.entity.npcs[&pet].position;
    let home = at(&s);
    s.move_pc_mode(id, 2, 0, [100.0, 200.0, 5.0, 0.0], SummonPC);
    s.move_pc_mode(id, 9, 0, [100.0, 200.0, 5.0, 0.0], ZoneSolicited);
    assert_eq!(at(&s), home);

    // zone 0 is here, and the pet goes by the caller's point, not the safe point the mode asks for
    s.move_pc_mode(id, 0, 0, [100.0, 200.0, 5.0, 0.0], EvacToSafeCoords);
    assert_eq!(at(&s), [115.0, 200.0, 5.0, 0.01]);
    let p = s.entity.npcs[&pet].pet.as_ref().unwrap();
    assert!(p.order == PetOrder::Follow);

    s.zone_pc(id, 2, 0, [10.0, 20.0, 5.0, 0.0], 1, GMSummon);
    assert_eq!(at(&s), [25.0, 20.0, 5.0, 0.01]);

    // rewind stays in the zone's own instance
    s.zone.as_mut().unwrap().instance_id = 7;
    s.entity.clients.get_mut(&id).unwrap().rewind = [30.0, 40.0, 5.0];
    s.handle_rewind(id);
    assert_eq!(at(&s), [45.0, 40.0, 5.0, 0.01]);
    s.zone.as_mut().unwrap().instance_id = 0;

    // Mob::GMMove of a script places the client alone
    s.quest_do(eq_quest_lua::HostAction::Teleport {
        id: u32::from(id),
        pos: [70.0, 80.0, 5.0, 9.0],
    })
    .await;
    assert_eq!(at(&s), [45.0, 40.0, 5.0, 0.01]);
    assert_eq!(s.entity.clients[&id].position, [70.0, 80.0, 5.0, 9.0]);
    s.zone_pc(id, 2, 0, [10.0, 20.0, 5.0, 0.0], 1, GMSummon);

    // a client the zone drives (feared) is placed and nothing else: its pet stays
    let run = crate::npc::Npc::new(
        Arc::new(crate::npc_types::NpcType::default()),
        0,
        [0.0; 4],
        None,
    );
    s.entity.clients.get_mut(&id).unwrap().fear_run = Some(Box::new(run));
    s.move_pc_mode(id, 2, 0, [50.0, 60.0, 5.0, 0.0], ZoneSolicited);
    assert_eq!(at(&s), [25.0, 20.0, 5.0, 0.01]);
    assert_eq!(s.entity.clients[&id].position[..2], [50.0, 60.0]);

    // -1 (`#zoneshard <zone> -1`) is the public copy and not yet "here": a request goes out with instance 0
    // (zoning.cpp:694 compares before :841 turns it into 0) and the shard pick leaves it alone
    s.cl(id).unwrap().outbox.clear();
    s.move_pc_mode(id, 2, u32::MAX, [90.0, 90.0, 5.0, 0.0], ZoneSolicited);
    let c = &s.entity.clients[&id];
    let request = c
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_RequestClientZoneChange)
        .expect("a zone change request");
    assert_eq!(request.1[..4], [2, 0, 0, 0]);
    assert!(c.shard_skip);
    assert_eq!(c.position[..2], [50.0, 60.0]);
}

/// NPC::Death's SetPet(0): the pet of an NPC that is dead or gone depops, one of a live NPC stays, and a
/// pet of PetType::None is then a pet no more.
#[tokio::test]
async fn an_npcs_pet_leaves_when_its_owner_is_dead_or_gone() {
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let npc = |s: &mut crate::Server, hp: i64| {
        let mut n = crate::npc::Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        n.current_hp = hp;
        s.add_npc(n)
    };
    let alive = npc(&mut s, 10);
    let dead = npc(&mut s, 0);
    let cases = [
        (alive, pet_type::NORMAL),
        (dead, pet_type::NORMAL),
        (999, pet_type::NORMAL),
        (999, pet_type::NONE),
    ];
    let pets = cases.map(|(owner, t)| {
        let id = npc(&mut s, 10);
        s.entity.npcs.get_mut(&id).unwrap().pet =
            Some(PetState::new(owner, b"Owner".to_vec(), t, 1234, 0));
        id
    });
    s.pets_tick();
    let left = pets.map(|id| {
        let n = &s.entity.npcs[&id];
        (n.p_depop, n.pet.is_some())
    });
    assert_eq!(
        left,
        [(false, true), (true, true), (true, true), (false, false)]
    );
}

fn state(t: u8) -> PetState {
    PetState::new(7, b"Owner".to_vec(), t, 1234, 0)
}

fn cx<'a>(aa: &'a dyn Fn(u32) -> bool) -> CmdCtx<'a> {
    CmdCtx {
        feared: false,
        aa,
        feign_chance: 0,
        feign_roll: 0,
    }
}

#[test]
fn sit_toggles_and_remembers_the_previous_order() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    s.set_order(PetOrder::Guard);
    let e = s.command(cmd::SIT, &cx(&none));
    assert_eq!(s.order, PetOrder::Sit);
    assert_eq!(s.previous_order, PetOrder::Guard);
    assert_eq!(
        e,
        vec![
            Effect::Say(sid::PET_SIT_STRING, vec![]),
            Effect::Interrupt,
            Effect::Appearance(1)
        ]
    );
    let e = s.command(cmd::SIT, &cx(&none));
    assert_eq!(s.order, PetOrder::Guard);
    assert_eq!(e.last(), Some(&Effect::Appearance(EA_STANDING)));
    // sit twice more: previous order stays the standing one
    s.command(cmd::SITDOWN, &cx(&none));
    assert_eq!(s.previous_order, PetOrder::Guard);
    s.command(cmd::STANDUP, &cx(&none));
    assert_eq!(s.order, PetOrder::Guard);
}

#[test]
fn follow_and_guard_orders() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    let e = s.command(cmd::GUARDHERE, &cx(&none));
    assert_eq!(s.order, PetOrder::Guard);
    assert!(e.contains(&Effect::SaveGuardSpot));
    assert!(e.contains(&Effect::Say(sid::PET_GUARDINGLIFE, vec![])));
    let e = s.command(cmd::FOLLOWME, &cx(&none));
    assert_eq!(s.order, PetOrder::Follow);
    assert!(e.contains(&Effect::Say(sid::PET_FOLLOWING, vec![])));
    let e = s.command(cmd::GUARDME, &cx(&none));
    assert_eq!(s.order, PetOrder::Follow);
    assert!(e.contains(&Effect::Say(sid::PET_GUARDME_STRING, vec![])));
}

#[test]
fn taunt_toggles_and_updates_the_button() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    assert!(!s.taunting);
    let e = s.command(cmd::TAUNT, &cx(&none));
    assert!(s.taunting);
    assert_eq!(
        e,
        vec![
            Effect::Msg(sid::PET_DO_TAUNT),
            Effect::Button(button::TAUNT, 1)
        ]
    );
    let e = s.command(cmd::TAUNT, &cx(&none));
    assert!(!s.taunting);
    assert_eq!(e[0], Effect::Msg(sid::PET_NO_TAUNT));
    s.command(cmd::TAUNT_ON, &cx(&none));
    assert!(s.taunting);
    s.command(cmd::TAUNT_OFF, &cx(&none));
    assert!(!s.taunting);
}

#[test]
fn backoff_wipes_hate_and_clears_stop() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    s.stop = true;
    let e = s.command(cmd::BACKOFF, &cx(&none));
    assert!(!s.stop);
    assert_eq!(
        e,
        vec![
            Effect::Say(sid::PET_CALMING, vec![]),
            Effect::WipeHate,
            Effect::ClearTarget,
            Effect::Button(button::STOP, 0)
        ]
    );
}

#[test]
fn stop_toggles_and_regroup_needs_the_aa() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    s.regroup = true;
    s.command(cmd::STOP, &cx(&none));
    assert!(s.stop && !s.regroup);
    s.command(cmd::STOP, &cx(&none));
    assert!(!s.stop);
    // regroup, hold, spellhold, focus and feign need the AA bonus
    for c in [
        cmd::REGROUP,
        cmd::HOLD,
        cmd::GHOLD,
        cmd::SPELLHOLD,
        cmd::FOCUS,
        cmd::FEIGN,
    ] {
        assert!(s.command(c, &cx(&none)).is_empty());
    }
    let all = |_| true;
    s.command(cmd::HOLD, &cx(&all));
    assert!(s.held && !s.gheld);
    s.command(cmd::GHOLD, &cx(&all));
    assert!(s.gheld && !s.held);
    s.command(cmd::SPELLHOLD, &cx(&all));
    assert!(s.nocast);
    s.command(cmd::FOCUS, &cx(&all));
    assert!(s.focused);
    s.command(cmd::REGROUP, &cx(&all));
    assert!(s.regroup);
}

#[test]
fn feign_uses_the_roll_against_the_chance() {
    let all = |_| true;
    let mut s = state(pet_type::NORMAL);
    let mut c = cx(&all);
    c.feign_chance = 50;
    c.feign_roll = 60;
    assert_eq!(s.command(cmd::FEIGN, &c), vec![Effect::FeignFailed]);
    assert!(!s.feigned);
    c.feign_roll = 10;
    let e = s.command(cmd::FEIGN, &c);
    assert!(s.feigned && s.order == PetOrder::Feign);
    assert!(e.contains(&Effect::Appearance(3)));
}

#[test]
fn familiar_and_target_lock_pets_only_listen_to_a_few_commands() {
    let none = |_| false;
    let mut f = state(pet_type::FAMILIAR);
    assert!(f.command(cmd::SIT, &cx(&none)).is_empty());
    assert!(f.command(cmd::TAUNT, &cx(&none)).is_empty());
    assert_eq!(
        f.command(cmd::GETLOST, &cx(&none)),
        vec![
            Effect::Say(sid::PET_GETLOST_STRING, vec![]),
            Effect::GetLost
        ]
    );
    let mut t = state(pet_type::TARGET_LOCK);
    assert!(t.command(cmd::FOLLOWME, &cx(&none)).is_empty());
    assert_eq!(
        t.command(cmd::HEALTHREPORT, &cx(&none)),
        vec![Effect::Report]
    );
    assert_eq!(t.command(cmd::GETLOST, &cx(&none)).len(), 2);
    // an animation pet needs the AA for everything but get lost
    let mut a = state(pet_type::ANIMATION);
    assert!(a.command(cmd::FOLLOWME, &cx(&none)).is_empty());
    let all = |_| true;
    assert!(!a.command(cmd::FOLLOWME, &cx(&all)).is_empty());
}

#[test]
fn a_feared_pet_ignores_movement_commands() {
    let none = |_| false;
    let mut s = state(pet_type::NORMAL);
    let mut c = cx(&none);
    c.feared = true;
    for cm in [
        cmd::BACKOFF,
        cmd::GUARDHERE,
        cmd::FOLLOWME,
        cmd::SIT,
        cmd::STOP,
    ] {
        assert!(s.command(cm, &c).is_empty());
    }
    // but it still reports health and can be sent away
    assert!(!s.command(cmd::GETLOST, &c).is_empty());
}

/// PET_LEADER on the pet of an NPC: the pet names its NPC owner (before, only a player owner counted and the
/// pet said it follows no one), by its clean name (`_` as a space).
#[tokio::test]
async fn an_npcs_pet_names_its_npc_leader() {
    let (mut s, owner, _other, _pet) = fixture();
    s.entity.clients.get_mut(&owner).unwrap().position = [0.0; 4];
    let mut boss = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    boss.name = b"Lord_Bob".to_vec();
    let boss = s.add_npc(boss);
    let mut st = PetState::new(boss, b"Lord_Bob".to_vec(), pet_type::NORMAL, 5, 0);
    st.owner_npc = true;
    let mut minion = Npc::new(Arc::new(Default::default()), 0, [1.0, 0.0, 0.0, 0.0], None);
    minion.pet = Some(st);
    let minion = s.add_npc(minion);
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    let mut p = cmd::LEADER.to_le_bytes().to_vec();
    p.extend(u32::from(minion).to_le_bytes());
    s.handle_pet_commands(owner, &p).await;
    let said = s.entity.clients[&owner]
        .outbox
        .iter()
        .any(|(_, b)| b.windows(8).any(|w| w == b"Lord Bob"));
    assert!(said);
}

/// `zone->random.Int(0, 99)` belongs to PET_FEIGN alone (client_packet.cpp:11705); a back off, a health report and the
/// other commands draw nothing, so the seeded draws of the two stacks stay in step.
#[tokio::test]
async fn only_the_feign_command_draws() {
    let (mut s, owner, _other, _pet) = fixture();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let log = Arc::new(std::sync::Mutex::new(vec![]));
    s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
    for c in [cmd::BACKOFF, cmd::HEALTHREPORT, cmd::SITDOWN, cmd::STOP] {
        s.handle_pet_commands(owner, &[c.to_le_bytes(), [0; 4]].concat())
            .await;
    }
    assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
}

/// AI_Process: a pet whose target is mezzed tells its owner CANNOT_WAKE and drops the target from its hate.
#[tokio::test]
async fn a_pet_lets_its_mezzed_target_be() {
    let (mut s, owner, _other, pet) = fixture();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mob = s.add_npc(Npc::new(
        Arc::new(crate::npc_types::NpcType {
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        }),
        0,
        [5.0, 0.0, 0.0, 0.0],
        None,
    ));
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    n.combat.hate.add(mob, 10, 0);
    n.combat.target = Some(mob);
    s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    s.npc_melee_tick(pet).await;
    let n = &s.entity.npcs[&pet];
    assert!(!n.combat.hate.contains(mob) && n.combat.target.is_none());
    let told = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
        *o == OP_FormattedMessage
            && p.len() > 12
            && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
    });
    assert!(told);
}

/// PET_HEALTHREPORT: the owner hears the pet's ratio as "%0.2f" and gets the ShowBuffs popup.
/// Before, the ratio was a whole number and the pet buff window was sent instead of the popup.
#[tokio::test]
async fn a_health_report_gives_two_decimals_and_the_buff_popup() {
    let (mut s, owner, _other, pet) = fixture();
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    n.max_hp = 3;
    n.current_hp = 2;
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    s.handle_pet_commands(owner, &[cmd::HEALTHREPORT.to_le_bytes(), [0; 4]].concat())
        .await;
    let out = &s.entity.clients[&owner].outbox;
    assert!(out.iter().any(|(_, b)| b.windows(5).any(|w| w == b"66.67")));
    assert!(out.iter().any(|(o, _)| *o == OP_OnLevelMessage));
}

/// ZoneDatabase::LoadPetInfo (zonedb.cpp:3317) reads back the saved buff slots under Spells:MaxTotalSlotsPET only.
/// Before, every saved slot came back whatever the rule said.
#[tokio::test]
async fn saved_pet_buffs_past_the_slot_rule_are_not_restored() {
    for (rule, kept) in [("30", 2), ("3", 1)] {
        let (mut s, _owner, _other, pet) = fixture();
        s.rules.set("Spells:MaxTotalSlotsPET", rule);
        let buff = |id| crate::spell_effects::tests::spell(id, 0, 1, 6, false);
        s.spells.insert_for_test(buff(5));
        s.spells.insert_for_test(buff(6));
        let saved = SavedPet {
            buffs: vec![(0, 5, 1, 6, 0, 0), (3, 6, 1, 6, 0, 0)],
            ..Default::default()
        };
        s.set_pet_state(pet, &saved).await;
        let slots = &s.entity.npcs[&pet].buffs.slots;
        assert_eq!(slots.iter().flatten().count(), kept, "rule {rule}");
    }
}

/// A database-backed item source has no item before it is asked to load it (a zone that has not seen the pet's
/// equipment): the restored pet wears it, the next save keeps the rows, and an item that cannot be read stays in them.
#[tokio::test]
async fn a_restored_pet_keeps_items_the_zone_had_not_loaded() {
    let tables = [
        ("character_pet_info", ""),
        ("character_pet_buffs", ""),
        ("character_pet_inventory", ""),
        ("items", "id IN (1001, 5001)"),
    ];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, owner, _other, pet) = fixture_on(db.clone());
        s.items.source = Box::new(crate::item_data::DbItems::default());
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.character_id = 1;
        c.data_loaded = true;
        // two items the database has and one it does not (999999)
        db.raw(&format!(
            "INSERT INTO {} (char_id, pet, petname, spell_id) VALUES (1, 0, 'Pet', 5)",
            db.t("character_pet_info")
        ))
        .await;
        db.raw(&format!(
            "INSERT INTO {} (char_id, pet, slot, item_id) VALUES (1, 0, 13, 5001), (1, 0, 17, 1001), (1, 0, 20, 999999)",
            db.t("character_pet_inventory")
        ))
        .await;
        let rows = || async {
            let p = load_pet_row(&db, 1, 0).await.unwrap().unwrap();
            let mut ids: Vec<u32> = p.items.iter().map(|&(_, i)| i).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(rows().await, [1001, 5001, 999999]);
        let saved = load_pet_row(&db, 1, 0).await.unwrap().unwrap();
        s.set_pet_state(pet, &saved).await;
        assert_eq!(s.entity.npcs[&pet].equipment.iter().flatten().count(), 2);
        s.entity.clients.get_mut(&owner).unwrap().pet_unread = true;
        s.save_pet_info(owner).await;
        assert!(!s.entity.clients[&owner].pet_unread, "replaced by this pet's rows");
        assert_eq!(rows().await, [1001, 5001, 999999]);

        // rows that could not be read at zone entry are not deleted by a save without a pet
        s.entity.npcs.remove(&pet);
        s.entity.clients.get_mut(&owner).unwrap().pet_unread = true;
        s.save_pet_info(owner).await;
        assert_eq!(rows().await, [1001, 5001, 999999]);
        s.entity.clients.get_mut(&owner).unwrap().pet_unread = false;
        s.save_pet_info(owner).await;
        assert!(load_pet_row(&db, 1, 0).await.unwrap().is_none());
    })
    .await;
}

/// PET_SITDOWN: a sitting pet stops the spell it was casting (`InterruptSpell`). Before, it went on
/// casting while it sat.
#[tokio::test]
async fn a_pet_told_to_sit_stops_casting() {
    let (mut s, owner, _other, pet) = fixture();
    let sp = Arc::new(crate::spell_effects::tests::spell(5, 0, 1, 0, false));
    s.entity.npcs.get_mut(&pet).unwrap().mob.casting.active =
        Some(crate::spells::Cast::npc(sp, pet, 3000, 0, 0));
    s.handle_pet_commands(owner, &[cmd::SITDOWN.to_le_bytes(), [0; 4]].concat())
        .await;
    assert!(!s.entity.npcs[&pet].mob.casting.is_casting());
}

/// PET_GETLOST: a charmed pet (`Charmed()`) ignores it, so a charmed NPC is never depopped by it
#[test]
fn a_charmed_pet_ignores_get_lost() {
    let none = |_| false;
    let mut s = state(pet_type::CHARMED);
    assert!(s.command(cmd::GETLOST, &cx(&none)).is_empty());
}

/// PET_ATTACK on a mezzed target: the owner hears CANNOT_WAKE and the pet stays out of it; a feared
/// (or fleeing) pet attacks nothing.
#[tokio::test]
async fn a_pet_does_not_wake_a_mezzed_target_or_attack_while_feared() {
    let (mut s, owner, _other, pet) = fixture();
    let mob = s.add_npc(Npc::new(
        Arc::new(crate::npc_types::NpcType {
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        }),
        0,
        [5.0, 0.0, 0.0, 0.0],
        None,
    ));
    s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
    let cannot_wake = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
        *o == OP_FormattedMessage
            && p.len() > 12
            && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
    });
    assert!(cannot_wake);
    assert!(s.entity.npcs[&pet].combat.hate.is_empty());
    s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = false;
    s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = true;
    s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
    assert!(s.entity.npcs[&pet].combat.hate.is_empty(), "feared");
    s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = false;
    s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
    assert!(
        !s.entity.npcs[&pet].combat.hate.is_empty(),
        "attacks once neither"
    );
}

/// A focused pet does not ask ImprovedTaunt: it neither locks onto the caster of the taunt buff nor fades the buff when that
/// caster is gone, while an unfocused one does both (mob_ai.cpp:1075-1086).
#[tokio::test]
async fn a_focused_pet_ignores_an_improved_taunt() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    for (focused, caster_here) in [(false, true), (true, true), (false, false), (true, false)] {
        let (mut s, _client, pet) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let mk = |s: &mut Server| {
            s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [3.0, 0.0, 0.0, 0.0],
                None,
            ))
        };
        let (first, taunter) = (mk(&mut s), mk(&mut s));
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            let mut st = PetState::new(0, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
            st.focused = focused;
            n.pet = Some(st);
            n.combat.hate.add(first, 10, 0);
            n.combat.target = Some(first);
            // Improved Taunt: up to level 255, buff slot 0, cast by the taunter (or by nobody that is here)
            n.buffs.stats.more.improved_taunt = [255, 0, 0];
            n.buffs.slots.resize_with(4, || None);
            n.buffs.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: 900,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: if caster_here { taunter } else { 4000 },
            });
        }
        s.scan_npc_aggro();
        let n = &s.entity.npcs[&pet];
        if caster_here {
            assert_eq!(
                n.combat.target,
                Some(if focused { first } else { taunter }),
                "target, focused {focused}"
            );
        } else {
            assert_eq!(
                n.buffs.slots[0].is_some(),
                focused,
                "the buff of a caster that is gone, focused {focused}"
            );
        }
    }
}

/// `AddToHateList` runs AddRampage before its immunity returns: a hit that the target refuses the hate of (`hate` None) still
/// puts the attacker on its rampage list (attack.cpp:3087).
#[tokio::test]
async fn a_hit_the_target_refuses_the_hate_of_still_adds_rampage() {
    let (mut s, _owner, _other, pet) = fixture();
    let t = crate::npc_types::NpcType {
        max_hp: 100,
        current_hp: 100,
        special_abilities: format!("{},1", crate::special_attacks::spec::RAMPAGE),
        ..Default::default()
    };
    let target = s.add_npc(Npc::new(Arc::new(t), 0, [5.0, 0.0, 0.0, 0.0], None));
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 5,
        ..Default::default()
    };
    s.deliver_hit(pet, target, hit, None).await;
    let n = &s.entity.npcs[&target];
    assert!(n.combat.rampage.contains(&pet));
    assert!(!n.combat.hate.contains(pet));
}

/// A focused pet keeps the target it has when another mob climbs its hate list; an unfocused one takes the top
/// (mob_ai.cpp:1075-1086).
#[tokio::test]
async fn a_focused_pet_keeps_its_target() {
    for focused in [false, true] {
        let (mut s, _client, pet) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let mk = |s: &mut Server| {
            s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [3.0, 0.0, 0.0, 0.0],
                None,
            ))
        };
        let (first, second) = (mk(&mut s), mk(&mut s));
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        let mut st = PetState::new(0, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
        st.focused = focused;
        n.pet = Some(st);
        n.combat.hate.add(first, 10, 0);
        n.combat.hate.add(second, 5000, 0);
        n.combat.target = Some(first);
        s.scan_npc_aggro();
        assert_eq!(
            s.entity.npcs[&pet].combat.target,
            Some(if focused { first } else { second }),
            "focused {focused}"
        );
    }
}

/// PET_QATTACK asks `IsFeared()` before anything else (client_packet.cpp:11277): a feared pet stays silent for a mezzed target
/// (no CANNOT_WAKE); PET_ATTACK for the same target says it.
#[tokio::test]
async fn a_feared_pet_is_not_told_about_a_mezzed_target_by_qattack() {
    for (command, says) in [(cmd::QATTACK, false), (cmd::ATTACK, true)] {
        let (mut s, owner, _other, pet) = fixture();
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
        s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = true;
        s.entity.clients.get_mut(&owner).unwrap().combat.target = Some(mob);
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.pet_attack_command(owner, pet, command, mob).await;
        let cannot_wake = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage
                && p.len() > 12
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
        });
        assert_eq!(cannot_wake, says, "command {command}");
    }
}

/// `Mob::AddToHateList` for a pet that is told to hold (attack.cpp:3109-3118): a pet on ghold, or on hold and focus, takes nobody
/// new; a pet on hold, stop or regroup takes nobody while it is not engaged; AddRampage runs first. A pet on none of them does.
#[tokio::test]
async fn a_held_pet_takes_nobody_onto_its_hate_list() {
    // (gheld, held, focused, stop, engaged first, takes the stranger)
    for (gheld, held, focused, stop, engaged, takes) in [
        (false, false, false, false, false, true),
        (true, false, false, false, true, false),
        (false, true, true, false, true, false),
        (false, true, false, false, true, true),
        (false, true, false, false, false, false),
        (false, false, false, true, false, false),
        (false, false, false, true, true, true),
    ] {
        for via_hit in [false, true] {
            let (mut s, _owner, _other, pet) = fixture();
            let mut t = (*s.entity.npcs[&pet].npc_type).clone();
            t.special_abilities = format!("{},1", crate::special_attacks::spec::RAMPAGE);
            s.entity.npcs.get_mut(&pet).unwrap().npc_type = Arc::new(t);
            let mk = |s: &mut Server| {
                s.add_npc(Npc::new(
                    Arc::new(Default::default()),
                    0,
                    [5.0, 0.0, 0.0, 0.0],
                    None,
                ))
            };
            let (known, stranger) = (mk(&mut s), mk(&mut s));
            let p = s.entity.npcs.get_mut(&pet).unwrap();
            if engaged {
                p.combat.hate.add(known, 5, 0);
            }
            let ps = p.pet.as_mut().unwrap();
            (ps.gheld, ps.held, ps.focused, ps.stop) = (gheld, held, focused, stop);
            if via_hit {
                let hit = eq_formulas::combat::DamageHitInfo {
                    damage_done: 5,
                    ..Default::default()
                };
                s.deliver_hit(stranger, pet, hit, Some(10)).await;
            } else {
                s.npc_add_to_hate_list(pet, stranger, 10, true);
            }
            let n = &s.entity.npcs[&pet];
            let case = format!(
                "gheld {gheld} held {held} focused {focused} stop {stop} engaged {engaged} via_hit {via_hit}"
            );
            assert_eq!(n.combat.hate.contains(stranger), takes, "{case}");
            assert!(n.combat.rampage.contains(&stranger), "rampage, {case}");
        }
    }
}

/// PET_ATTACK asks `IsAttackAllowed`: a target with NPCDamageImmunity (48) is no legal target for an NPC's pet, and the zone
/// that does no combat allows none (aggro.cpp:721-960).
#[tokio::test]
async fn a_pet_is_not_sent_at_a_target_that_is_not_attackable() {
    for (ability, no_combat) in [(0, false), (48, false), (0, true)] {
        let (mut s, owner, _other, pet) = fixture();
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        if ability != 0 {
            s.entity.npcs.get_mut(&mob).unwrap().ai.special[ability] = 1;
        }
        if no_combat {
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.zone.as_mut().unwrap().can_combat = false;
        }
        s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
        assert_eq!(
            s.entity.npcs[&pet].combat.hate.contains(mob),
            ability == 0 && !no_combat,
            "ability {ability} no_combat {no_combat}"
        );
    }
}

/// PET_ATTACK at a target with BeingAggroImmunity: `AddToHateList` returns (attack.cpp:3150), so the pet says it attacks and hates nothing.
#[tokio::test]
async fn a_pet_does_not_hate_a_target_with_being_aggro_immunity() {
    for immune in [false, true] {
        let (mut s, owner, _other, pet) = fixture();
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&mob).unwrap().ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] =
            i32::from(immune);
        // a rampage pet: AddRampage runs before AddToHateList's refusals
        let mut t = (*s.entity.npcs[&pet].npc_type).clone();
        t.special_abilities = format!("{},1", crate::special_attacks::spec::RAMPAGE);
        s.entity.npcs.get_mut(&pet).unwrap().npc_type = Arc::new(t);
        s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
        assert_eq!(
            s.entity.npcs[&pet].combat.hate.contains(mob),
            !immune,
            "immune {immune}"
        );
        // the pet's target is whatever its hate list picks: a refused mob is not it
        assert_eq!(
            s.entity.npcs[&pet].combat.target == Some(mob),
            !immune,
            "target, immune {immune}"
        );
        assert!(
            s.entity.npcs[&pet].combat.rampage.contains(&mob),
            "rampage, immune {immune}"
        );
    }
}

/// A pet's owner joins the hate list of what the pet hit, unless that refuses clients (ClientAggroImmunity, attack.cpp:3238-3242).
#[tokio::test]
async fn a_pets_owner_joins_the_hate_list_unless_the_target_refuses_clients() {
    for immune in [false, true] {
        let (mut s, owner, _other, pet) = fixture();
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&mob).unwrap().ai.special[49] = i32::from(immune);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        s.pet_owner_joins_hate(pet, mob);
        assert_eq!(
            s.entity.npcs[&mob].combat.hate.contains(owner),
            !immune,
            "immune {immune}"
        );
    }
}

/// The pet of an NPC or a bot brings its owner onto the target's list too: unless the owner has AggroImmunity or the target
/// refuses the owner's kind (NPCAggroImmunity for an NPC, BotAggroImmunity for a bot).
#[tokio::test]
async fn the_pet_of_an_npc_or_a_bot_brings_its_owner_onto_the_hate_list() {
    for (bot, ability, owner_24, joins) in [
        (false, 50, false, false),
        (false, 56, false, true),
        (true, 56, false, false),
        (true, 50, false, true),
        (false, 0, true, false),
        (false, 0, false, true),
    ] {
        let (mut s, _owner, _other, _pet) = fixture();
        let o = if bot {
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 1,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 60,
                ..Default::default()
            };
            let mut b = crate::bot::spawn::bot_from_data(&row, None);
            b.max_hp = 100;
            b.current_hp = 100;
            s.add_bot(b)
        } else {
            let mut o = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            o.current_hp = 10;
            s.add_npc(o)
        };
        let on = s.entity.npcs.get_mut(&o).unwrap();
        on.ai.special[24] = i32::from(owner_24);
        let mut p = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        p.pet = Some(PetState::new(o, b"Owner".to_vec(), pet_type::NORMAL, 0, 0));
        let p = s.add_npc(p);
        let mob = s.add_npc(Npc::new(
            Arc::new(Default::default()),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&mob).unwrap().ai.special[ability] = 1;
        s.pet_owner_joins_hate(p, mob);
        assert_eq!(
            s.entity.npcs[&mob].combat.hate.contains(o),
            joins,
            "bot {bot}, ability {ability}, owner 24 {owner_24}"
        );
    }
}

#[test]
fn attack_wakes_a_sitting_pet_and_clears_stop_and_regroup() {
    let mut s = state(pet_type::NORMAL);
    s.set_order(PetOrder::Guard);
    s.set_order(PetOrder::Sit);
    s.stop = true;
    s.regroup = true;
    let e = s.attack_started();
    assert_eq!(s.order, PetOrder::Guard);
    assert!(!s.stop && !s.regroup);
    assert_eq!(
        e,
        vec![
            Effect::Button(button::STOP, 0),
            Effect::Button(button::REGROUP, 0),
            Effect::Button(button::SIT, 0),
            Effect::Appearance(EA_STANDING)
        ]
    );
}

#[test]
fn pet_names_follow_the_naming_column() {
    let mut rng = Scripted::default();
    let owner = b"Soandso";
    assert_eq!(
        pet_name(0, owner, owner, true, b"db", &mut rng),
        b"Soandso`s_pet"
    );
    assert_eq!(
        pet_name(1, owner, owner, true, b"db", &mut rng),
        b"Soandso`s_familiar"
    );
    assert_eq!(
        pet_name(2, owner, owner, true, b"db", &mut rng),
        b"Soandso`s_Warder"
    );
    assert_eq!(pet_name(4, owner, owner, true, b"db", &mut rng), b"db");
    assert_eq!(
        pet_name(5, owner, owner, true, b"db", &mut rng),
        b"Soandso`s_ward"
    );
    // 3 and 5 for a non-client fall back to `s pet
    assert_eq!(
        pet_name(3, owner, owner, false, b"db", &mut rng),
        b"Soandso`s_pet"
    );
    assert_eq!(
        pet_name(9, owner, owner, true, b"db", &mut rng),
        b"Soandso`s_pet"
    );
    // long names are cut like the C++ char arrays: 25 / 19 / 21 / 24 characters
    let long = b"Abcdefghijklmnopqrstuvwxyzabcdef";
    assert_eq!(pet_name(0, long, long, true, b"", &mut rng).len(), 25 + 6);
    assert_eq!(pet_name(1, long, long, true, b"", &mut rng).len(), 19 + 11);
    assert_eq!(pet_name(2, long, long, true, b"", &mut rng).len(), 21 + 9);
    assert_eq!(pet_name(5, long, long, true, b"", &mut rng).len(), 24 + 7);
    // an NPC owner: `s pet takes its clean name (GetCleanName), the familiar its whole name (GetName); naming 5
    // is for client owners only
    let (raw, clean) = (b"a_wolf001".as_slice(), b"a wolf".as_slice());
    assert_eq!(
        pet_name(0, raw, clean, false, b"", &mut rng),
        b"a wolf`s_pet"
    );
    assert_eq!(
        pet_name(1, raw, clean, false, b"", &mut rng),
        b"a_wolf001`s_familiar"
    );
    assert_eq!(
        pet_name(5, raw, clean, false, b"", &mut rng),
        b"a wolf`s_pet"
    );
}

#[test]
fn random_pet_names_use_the_syllable_tables() {
    // G + (no part 2) + (no part 3) -> forced "tik"... the all-empty case ends in "tik"
    let mut rng = Scripted::default();
    rng.values.extend([0.0, 0.0, 0.0, 0.0]);
    assert_eq!(rand_pet_name(&mut rng), "Gtik");
    // J + ab + an + er
    let mut rng = Scripted::default();
    rng.values.extend([1.0, 1.0, 1.0, 0.0]);
    assert_eq!(rand_pet_name(&mut rng), "Jabaner");
    // "ektik" is redrawn: Z + ob + ek + tik -> the redraw (0..=2) picks "er"
    let mut rng = Scripted::default();
    rng.values.extend([6.0, 7.0, 3.0, 3.0, 0.0]);
    assert_eq!(rand_pet_name(&mut rng), "Zobeker");
    // "Laser" is redrawn too: L + as + (none) + er -> redraw (1..=2)
    let mut rng = Scripted::default();
    rng.values.extend([3.0, 3.0, 0.0, 0.0, 1.0]);
    assert_eq!(rand_pet_name(&mut rng), "Lasab");
}

/// `Mob::MakePoweredPet` (pets.cpp:119) scales `-1` rows for a client owner only. Before, an NPC owner's
/// pet was scaled too.
/// PET_FEIGN (client_packet.cpp:11705) reads `has_aggro_immunity` off the client and then clears the pet's
/// AggroImmunity when the client has none. Before, the pet kept the one it had.
#[test]
fn a_pets_feign_clears_its_own_aggro_immunity_like_upstream() {
    let (mut s, owner, _other, pet) = fixture();
    let imm = crate::special_attacks::spec::AGGRO_IMMUNITY;
    s.entity.npcs.get_mut(&pet).unwrap().ai.special[imm] = 1;
    s.run_pet_effects(owner, pet, vec![Effect::FeignAggroImmunity]);
    assert_eq!(s.entity.npcs[&pet].ai.special[imm], 0);
    let mut st = PetState::new(owner, b"Owner".to_vec(), pet_type::NORMAL, 5, 0);
    let cx = CmdCtx {
        feared: false,
        aa: &|_| true,
        feign_chance: 100,
        feign_roll: 0,
    };
    assert!(
        st.command(cmd::FEIGN, &cx)
            .iter()
            .any(|e| matches!(e, Effect::FeignAggroImmunity))
    );
}

#[test]
fn an_npc_owners_pet_is_not_stat_scaled() {
    assert!(pet_stats_scale(true, -1));
    assert!(!pet_stats_scale(false, -1));
    assert!(!pet_stats_scale(true, 0));
}

#[test]
fn stat_scaling_follows_pet_power() {
    // no power: nothing changes
    assert_eq!(
        scale_pet_stats(0, 10.0, 1000, 100, 10, 10, 20, 5.0),
        (1000, 100, 10, 10, 20, 5.0)
    );
    // power 50: x1.5 hp / ac, +3 levels, damage x1.25, size x1.25
    let (hp, ac, level, min, max, size) = scale_pet_stats(50, 10.0, 1000, 100, 10, 10, 20, 4.0);
    assert_eq!((hp, ac, level, min, max), (1500, 150, 13, 12, 25));
    assert_eq!(size, 5.0);
    // the level gain is capped by Pets:PetPowerLevelCap, the size at 3x
    let (_, _, level, _, _, size) = scale_pet_stats(1000, 10.0, 100, 10, 10, 1, 1, 2.0);
    assert_eq!(level, 20);
    assert_eq!(size, 6.0);
}

fn fixture() -> (Server, u16, u16, u16) {
    fixture_on(crate::itest::dead_db())
}

fn fixture_on(db: crate::db::Db) -> (Server, u16, u16, u16) {
    use crate::client::Client;
    use crate::itest::server;
    let (mut s, _) = server(0, db, vec![]);
    let owner = s
        .entity
        .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
    let other = s
        .entity
        .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
    let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    // (a pet with no hit points is dead to `IsAttackAllowed`)
    pet.current_hp = 100;
    pet.max_hp = 100;
    pet.pet = Some(PetState::new(
        owner,
        b"Owner".to_vec(),
        pet_type::NORMAL,
        5,
        0,
    ));
    let pet = s.add_npc(pet);
    (s, owner, other, pet)
}

/// A suspended minion whose rows could not be read is not "no minion": the read is an error, the
/// client remembers it, and its saves leave those rows as they are.
#[tokio::test]
async fn a_suspended_minion_that_could_not_be_read_is_remembered() {
    let (mut s, owner, _other, _pet) = fixture();
    s.cl(owner).unwrap().character_id = 9;
    let fails = crate::db::query_fails();
    assert!(load_pet_row(&s.db, 9, 1).await.is_err());
    assert!(crate::db::query_fails() > fails, "the failure is counted");
    assert!(load_pet_row(&s.db, 9, 0).await.is_err());
    s.load_suspended_minion(owner, None).await;
    let c = s.cl(owner).unwrap();
    assert!(c.suspended_pet_unread && c.suspended_pet.is_none());
}

/// The rows the zone entry reads bring are taken as they are (no query on the zone thread): a failed
/// read is remembered, and a minion without SE_ZoneSuspendMinion on its owner is dropped.
#[tokio::test]
async fn the_suspended_minion_of_the_zone_entry_reads_is_used_without_a_query() {
    let (mut s, owner, _other, _pet) = fixture();
    s.cl(owner).unwrap().character_id = 9;
    let fails = crate::db::query_fails();
    s.load_suspended_minion(owner, Some(Err(()))).await;
    let c = s.cl(owner).unwrap();
    assert!(c.suspended_pet_unread && c.suspended_pet.is_none());
    let minion = SavedPet {
        name: "Jonartik".into(),
        spell_id: 5,
        ..Default::default()
    };
    s.load_suspended_minion(owner, Some(Ok(Some(minion)))).await;
    let c = s.cl(owner).unwrap();
    assert!(!c.suspended_pet_unread && c.suspended_pet.is_none());
    // (the fixture's database is dead: a query would have failed and been counted)
    assert_eq!(crate::db::query_fails(), fails);
}

/// SE_AddPetCommand (base nonzero, limit = the command) and SE_FeignedMinion (base = the chance)
/// ranks of a client's AAs give `aabonuses.PetCommands` / `FeignedMinionChance`.
#[test]
fn pet_aa_ranks_enable_commands_and_the_feign_chance() {
    use crate::aa::AaData;
    use eq_db_repos::tables::{
        aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
    };
    let (mut s, owner, _other, _pet) = fixture();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let ab = |id: u32, first: i32| AaAbility {
        id,
        first_rank_id: first,
        ..Default::default()
    };
    let rk = |id: u32| AaRanks {
        id,
        cost: 1,
        next_id: -1,
        ..Default::default()
    };
    let ef = |rank_id: u32, effect_id: i32, base1: i32, base2: i32| AaRankEffects {
        rank_id,
        slot: 1,
        effect_id,
        base1,
        base2,
    };
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![ab(10, 100), ab(20, 200), ab(30, 300)],
        vec![rk(100), rk(200), rk(300)],
        vec![
            ef(100, 267, 1, cmd::HOLD as i32),
            ef(200, 281, 60, 0),
            ef(300, 267, 0, cmd::GHOLD as i32),
        ],
        vec![],
    ));
    assert_eq!(s.aa_pet_bonuses(owner), (vec![], 0));
    let c = s.entity.clients.get_mut(&owner).unwrap();
    for aa in [10, 20, 30] {
        c.aa.ranks.insert(aa, (1, 0));
    }
    let (mut cmds, chance) = s.aa_pet_bonuses(owner);
    cmds.sort();
    // base 0 on the ghold row adds nothing; Feigned Minion adds Feign
    assert_eq!((cmds, chance), (vec![cmd::HOLD, cmd::FEIGN], 60));
}

/// SE_PC_Pet_Rampage on the pet's buffs: chance summed, damage modifier the highest; SE_PetFlurry
/// on the owner's buffs; a pet of a client is the bonus owner, a pet-less NPC is not.
#[test]
fn pet_rampage_and_flurry_bonuses_come_from_buffs() {
    use crate::buffs::Buff;
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::{character_buffs::CharacterBuffs, spells_new::SpellsNew};
    let (mut s, owner, other, pet) = fixture();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let put = |s: &mut Server, mob: u16, spell: u16, effect: i32, base: i32, limit: i32| {
        let mut d = SpellData::from_row(SpellsNew::default(), spell);
        d.formula.effect_id = [254; 12];
        d.formula.effect_id[0] = effect;
        d.formula.base_value[0] = base;
        d.limit_value[0] = limit;
        d.formula.formula[0] = 100;
        s.spells.insert_for_test(d);
        let b = s.buffs_mut(mob).unwrap();
        let slot = b
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or(b.slots.len());
        b.slots.resize_with(slot + 1, || None);
        b.slots[slot] = Some(Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    };
    assert_eq!(s.pet_bonus_owner(pet), Some(owner));
    assert_eq!(s.pet_bonus_owner(other), None);
    assert_eq!(s.pc_pet_rampage(pet), (0, 0));
    put(&mut s, pet, 7001, SE_PC_PET_RAMPAGE, 20, 150);
    put(&mut s, pet, 7002, SE_PC_PET_RAMPAGE, 10, 200);
    assert_eq!(s.pc_pet_rampage(pet), (30, 200));
    assert_eq!(s.pet_flurry_chance(owner), 0);
    put(&mut s, owner, 7003, SE_PET_FLURRY, 25, 0);
    assert_eq!(s.pet_flurry_chance(owner), 25);
    // SPA 465 (the AE rampage chance and damage modifier) and SPA 466 (flurry after a double attack) are the
    // pet's own buff effects
    assert_eq!(s.pc_pet_ae_rampage(pet), (0, 0));
    put(&mut s, pet, 7004, 465, 15, 120);
    assert_eq!(s.pc_pet_ae_rampage(pet), (15, 120));
    assert_eq!(s.pc_pet_rampage(pet), (30, 200));
    put(&mut s, pet, 7005, 466, 40, 0);
    assert_eq!(s.pc_pet_flurry_chance(pet), 40);
}

/// `Mob::DoOffHandAttackRounds` (attack.cpp:6956): after an off hand double attack a client's pet may flurry by SPA 466, on
/// its AI tick as well as in a flurry or rampage. Before, the tick's off hand never did.
#[tokio::test]
async fn a_pets_off_hand_double_attack_on_its_tick_may_flurry() {
    use crate::client::{ClientState, ConnState};
    use crate::spell_data::SpellData;
    let (mut s, owner, _other, pet) = fixture();
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    z.spawns.random = Box::new(crate::random::Scripted::new(&[]));
    s.zone = Some(z);
    let c = s.entity.clients.get_mut(&owner).unwrap();
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let mut d = SpellData::from_row(Default::default(), 7005);
    d.formula.effect_id = [254; 12];
    d.formula.effect_id[0] = 466;
    d.formula.base_value[0] = 100;
    d.formula.formula[0] = 100;
    s.spells.insert_for_test(d);
    let buff = crate::buffs::Buff {
        row: eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 7005,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    };
    s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
    let t = crate::npc_types::NpcType {
        max_hp: 100_000,
        current_hp: 100_000,
        ..Default::default()
    };
    let mob = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 0.0, 0.0, 0.0], None));
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    (n.level, n.class_) = (50, 1);
    n.equipment[14] = Some(crate::item_instance::test_item(1, |d| d.Damage = 1));
    n.combat.target = Some(mob);
    // (not a new target, which would time the swings anew)
    n.combat.timers.timed_for = Some(mob);
    // the main hand is not up: only the off hand swings
    n.combat.timers.primary.start(60_000);
    n.combat.timers.secondary.start(1);
    n.combat.timers.secondary.trigger();
    s.npc_melee_tick(pet).await;
    let flurried = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
        *o == OP_FormattedMessage && p.len() > 12 && p[4..8] == 1045u32.to_le_bytes()
    });
    assert!(flurried);
}

/// `Mob::AI_Process` (mob_ai.cpp:1218-1305) rolls a pet's SPA 464, then its Rampage, then SPA 465, then area rampage.
/// Before, SPA 465 was rolled before Rampage.
#[tokio::test]
async fn a_pet_rolls_its_rampage_before_the_spa_465_one() {
    use crate::spell_data::SpellData;
    let (mut s, owner, _other, pet) = fixture();
    let c = s.entity.clients.get_mut(&owner).unwrap();
    c.client_state = crate::client::ClientState::Connected;
    c.conn_state = crate::client::ConnState::ClientConnectFinished;
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    // the first roll passes Rampage's 80 and not the buff's 30; the second passes neither
    z.spawns.random = Box::new(crate::random::Scripted::new(&[50.0, 99.0]));
    s.zone = Some(z);
    let mut d = SpellData::from_row(Default::default(), 7004);
    d.formula.effect_id = [254; 12];
    d.formula.effect_id[0] = 465;
    d.formula.base_value[0] = 30;
    d.formula.formula[0] = 100;
    s.spells.insert_for_test(d);
    let buff = crate::buffs::Buff {
        row: eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 7004,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    };
    s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "3,1,80".into();
    s.npc_special_round(pet, pet).await;
    let rampaged = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
        *o == OP_FormattedMessage && p.len() > 12 && p[4..8] == 1044u32.to_le_bytes()
    });
    assert!(rampaged);
}

/// The flurry after a pet's off hand double attack is `Mob::Flurry`, which hits `GetTarget()` (mob_ai.cpp:1985) and not
/// the mob a rampage is swinging at. Before, it hit the latter.
#[tokio::test]
async fn a_pets_off_hand_flurry_hits_its_own_target() {
    use crate::client::{ClientState, ConnState};
    use crate::spell_data::SpellData;
    let (mut s, owner, _other, pet) = fixture();
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    z.spawns.random = Box::new(crate::random::Scripted::new(&[]));
    s.zone = Some(z);
    let c = s.entity.clients.get_mut(&owner).unwrap();
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let mut d = SpellData::from_row(Default::default(), 7005);
    d.formula.effect_id = [254; 12];
    d.formula.effect_id[0] = 466;
    d.formula.base_value[0] = 100;
    d.formula.formula[0] = 100;
    s.spells.insert_for_test(d);
    let buff = crate::buffs::Buff {
        row: eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 7005,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    };
    s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
    let mut mob = |name: &str, pos| {
        let t = crate::npc_types::NpcType {
            name: name.into(),
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        s.add_npc(Npc::new(Arc::new(t), 0, pos, None))
    };
    let tank = mob("Tank", [3.0, 0.0, 0.0, 0.0]);
    let near = mob("Near", [0.0, 3.0, 0.0, 0.0]);
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    (n.level, n.class_) = (50, 1);
    n.equipment[14] = Some(crate::item_instance::test_item(1, |d| d.Damage = 1));
    n.combat.target = Some(tank);
    s.npc_attack_rounds(pet, near, Default::default(), false)
        .await;
    // the flurry's line names who it swings at
    let named = |s: &Server, id: u16| {
        let name = s.clean_name(id);
        s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage
                && p.len() > 12
                && p[4..8] == 1045u32.to_le_bytes()
                && p.windows(name.len()).any(|w| w == name)
        })
    };
    assert!(named(&s, tank) && !named(&s, near));
}

/// Client::SuspendMinion / GetPetState: the pet's mana goes with it (`m_suspendedminion.Mana`).
/// Before, it was saved as 0, and a suspended or zoned pet came back with whatever it spawned with.
#[tokio::test]
async fn a_suspended_pet_keeps_its_mana() {
    let (mut s, owner, _other, pet) = fixture();
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    (n.mana, n.max_mana) = (9, 20);
    n.pet.as_mut().unwrap().spell_id = 5;
    s.suspend_minion(owner, 1).await;
    let saved = s.entity.clients[&owner].suspended_pet.clone().unwrap();
    assert_eq!(saved.mana, 9);
}

/// A target-lock pet with nothing to lock on unsummons itself: it casts SPELL_UNSUMMON_SELF and dies
/// (`Kill()`) when the spell did not kill it. Before, it was removed with no death.
#[tokio::test]
async fn an_unsummoned_target_lock_pet_dies() {
    let (mut s, _owner, _other, pet) = fixture();
    s.entity.npcs.get_mut(&pet).unwrap().max_hp = 50;
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 50;
    s.unsummon_self(pet).await;
    assert!(s.entity.npcs.get(&pet).is_none_or(|n| n.current_hp <= 0));
}

/// MakePoweredPet: SE_PetMaxHP of a worn item (`itembonuses.PetMaxHP`) raises the pet's HP like the
/// AA and the buff do. Before, the item bonus was not counted.
#[test]
fn a_worn_pet_max_hp_effect_counts() {
    let (mut s, owner, _other, _pet) = fixture();
    let fx = |id, value| crate::spell_bonuses::Fx {
        id,
        value,
        limit: 0,
        base: value,
        max: 0,
        spell: 0,
        slot: -1,
        additive: false,
    };
    s.entity.clients.get_mut(&owner).unwrap().vitals.worn_all =
        vec![fx(SE_PET_MAX_HP, 10), fx(0, 50), fx(SE_PET_MAX_HP, 5)];
    assert_eq!(s.item_pet_max_hp(owner), 15);
}

/// SE_SuspendPet with a pet: only a summoned pet, only one at a time, only at peace; the pet
/// leaves and its state waits in the client.
#[tokio::test]
async fn suspending_a_minion_keeps_its_state_and_has_rules() {
    let (mut s, owner, _other, pet) = fixture();
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 7;
    // not a summoned pet (no spell)
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .spell_id = 0;
    s.suspend_minion(owner, 0).await;
    assert!(s.entity.clients[&owner].suspended_pet.is_none());
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .spell_id = 5;
    // engaged: refused
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .combat
        .hate
        .add(owner, 1, 1);
    s.suspend_minion(owner, 0).await;
    assert!(s.entity.clients[&owner].suspended_pet.is_none());
    s.entity.npcs.get_mut(&pet).unwrap().combat.hate = Default::default();
    s.suspend_minion(owner, 1).await;
    let saved = s.entity.clients[&owner].suspended_pet.clone().unwrap();
    assert_eq!((saved.spell_id, saved.hp), (5, 7));
    let n = &s.entity.npcs[&pet];
    assert!(n.p_depop && n.pet.is_none());
    assert!(s.pet_of(owner).is_none());
}

/// `NPC::Process` ends its 6 s tic in `SendHPUpdate`, which says nothing when the whole percentage is the one sent last: whoever
/// targets a full health NPC hears of its health once, not at every tic. Before, at every tic.
#[test]
fn the_tic_sends_the_npcs_health_only_when_the_percentage_changed() {
    use crate::client::{ClientState, ConnState};
    crate::timer::set_for_test(0);
    let (mut s, owner, other, pet) = fixture();
    {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.combat.target = Some(pet);
    }
    {
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.max_hp = 100;
        n.current_hp = 100;
        n.combat.target = Some(other);
    }
    let health = |s: &Server| {
        s.entity.clients[&owner]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count()
    };
    for tic in 1..=3u32 {
        crate::timer::set_for_test(6001 * tic);
        s.npc_regen_tick();
    }
    // the owner targets its pet, so it hears of it twice, as in the C++ (QueueClientsByTarget, then the pet block of
    // `SendHPUpdate`, mob.cpp:1573 and :1603)
    assert_eq!(health(&s), 2, "three tics, one update");
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 50;
    crate::timer::set_for_test(6001 * 4);
    s.npc_regen_tick();
    assert_eq!(health(&s), 4, "the percentage changed");
}

/// The owner hears of its pet's new target (OP_PetHoTT, once per change); a hurt pet heals on
/// the 6 s tick: level / 5 out of combat, nothing extra while it fights.
#[test]
fn a_pet_tells_its_owner_its_target_and_regenerates() {
    use crate::client::{ClientState, ConnState};
    crate::timer::set_for_test(0);
    let (mut s, owner, other, pet) = fixture();
    {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
    }
    {
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.mob.level = 25;
        n.max_hp = 100;
        n.current_hp = 50;
        n.combat.target = Some(other);
    }
    let hott = |s: &Server| {
        s.entity.clients[&owner]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_PetHoTT)
            .count()
    };
    s.pets_tick();
    s.pets_tick();
    assert_eq!(hott(&s), 1);
    s.entity.npcs.get_mut(&pet).unwrap().combat.target = None;
    s.pets_tick();
    assert_eq!(hott(&s), 2);
    crate::timer::set_for_test(6001);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&pet].current_hp, 55);
    // engaged: no out-of-combat bonus
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .combat
        .hate
        .add(other, 1, 1);
    crate::timer::set_for_test(12002);
    s.npc_regen_tick();
    assert_eq!(s.entity.npcs[&pet].current_hp, 55);
}

/// NPC::Process's assist timer (npc.cpp:773-778): a stopped pet with a foe on its hate list and no target takes
/// the foe as its target again within 3 s, and the owner is told (OP_PetHoTT), though the pet does not fight.
#[test]
fn a_stopped_pet_takes_its_foe_as_target_again_on_the_assist_timer() {
    use crate::client::{ClientState, ConnState};
    crate::timer::set_for_test(0);
    let (mut s, owner, other, pet) = fixture();
    {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
    }
    {
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.combat.hate.add(other, 10, 0);
        n.pet.as_mut().unwrap().stop = true;
    }
    let hott = |s: &Server| {
        s.entity.clients[&owner]
            .outbox
            .iter()
            .filter(|(op, b)| *op == OP_PetHoTT && b[..2] == other.to_le_bytes())
            .count()
    };
    s.pets_tick();
    assert_eq!(s.entity.npcs[&pet].combat.target, None);
    crate::timer::set_for_test(3001);
    s.pets_tick();
    assert_eq!(s.entity.npcs[&pet].combat.target, Some(other));
    assert_eq!(hott(&s), 1);
}

/// An NPC caster's pet: the pet and its owner share their foes (each joins the other's top hate),
/// it fights as a plain NPC (IsPetOwnerClient false), and it depops when its owner dies. Before,
/// an NPC caster summoned no pet.
#[test]
fn an_npc_owned_pet_shares_hate_and_leaves_with_its_owner() {
    let (mut s, _owner, other, _pet) = fixture();
    let mut owner = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    owner.current_hp = 100;
    let owner = s.add_npc(owner);
    let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.current_hp = 100;
    pet.pet = Some(PetState {
        owner_npc: true,
        ..PetState::new(owner, vec![], pet_type::NORMAL, 5, 0)
    });
    let pet = s.add_npc(pet);
    s.entity
        .npcs
        .get_mut(&owner)
        .unwrap()
        .combat
        .hate
        .add(other, 10, 0);
    s.pets_tick();
    assert!(s.entity.npcs[&pet].combat.hate.contains(other));
    assert!(!s.entity.npcs[&pet].p_depop);
    let m = crate::combat::npc_mob(&s.entity.npcs[&pet], &s.combat_data, &s.rules);
    assert!(m.is_pet && !m.pet_owner_client);
    s.entity.npcs.get_mut(&owner).unwrap().current_hp = 0;
    s.pets_tick();
    assert!(s.entity.npcs[&pet].p_depop);
}

/// `Mob::SetPet` of an NPC that was no pet: it is a PetType::None pet, and when its owner goes it is no pet
/// any more but stays (Mob::SetOwnerID(0) depops only a real pet).
#[test]
fn a_scripted_pet_stays_when_its_owner_goes() {
    let (mut s, _client, owner) = crate::spell_effects::tests::zone_fixture();
    let n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    let pet = s.add_npc(n);
    s.quest_mob_set(owner, "SetPet", [f64::from(pet), 0.0, 0.0, 0.0]);
    assert_eq!(
        s.entity.npcs[&pet].pet.as_ref().map(|p| p.pet_type),
        Some(pet_type::NONE)
    );
    s.entity.npcs.get_mut(&owner).unwrap().current_hp = 0;
    s.pets_tick();
    let n = &s.entity.npcs[&pet];
    assert!(!n.p_depop, "it stays");
    assert!(n.pet.is_none(), "and is nobody's pet");
}

/// `EntityList::AddTempPetsToHateList`: a swarm pet hates whoever its NPC owner hates, unless immune to
/// that kind of aggro.
#[test]
fn an_npcs_swarm_pets_hate_its_haters() {
    let (mut s, client, owner) = crate::spell_effects::tests::zone_fixture();
    let mut add = |immune_to_clients: bool| {
        let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        n.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner_bonus: Default::default(),
            owner,
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        n.ai.special[49] = i32::from(immune_to_clients);
        s.add_npc(n)
    };
    let (pet, immune) = (add(false), add(true));
    s.entity
        .npcs
        .get_mut(&owner)
        .unwrap()
        .combat
        .hate
        .add(client, 100, 0);
    s.npc_swarm_pets_share_hate();
    assert!(s.entity.npcs[&pet].combat.hate.contains(client));
    assert!(!s.entity.npcs[&immune].combat.hate.contains(client));
}

/// NPC::TryDepopTargetLockedPets: a pet of type 5 and a swarm pet that was locked to a target leave
/// when that target is gone; a normal pet only loses the lock. Before, all three stayed.
#[test]
fn a_pet_locked_to_a_target_leaves_with_it() {
    let (mut s, owner, _other, _pet) = fixture();
    let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
    let mut add = |ty: u8, swarm: bool| {
        let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        if swarm {
            n.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner_bonus: Default::default(),
                owner,
                duration: crate::timer::Timer::new(60_000),
                target: foe,
            });
            n.swarm_target_lock = foe;
            n.combat.target = Some(foe);
        } else {
            let mut p = PetState::new(owner, vec![], ty, 5, 0);
            p.target_lock = foe;
            n.pet = Some(p);
        }
        s.add_npc(n)
    };
    let (locked, normal, swarm) = (
        add(pet_type::TARGET_LOCK, false),
        add(pet_type::NORMAL, false),
        add(0, true),
    );
    s.clear_combat_target(foe);
    assert!(s.entity.npcs[&locked].p_depop, "the pet of type 5");
    assert!(s.entity.npcs[&swarm].p_depop, "the locked swarm pet");
    let n = &s.entity.npcs[&normal];
    assert!(!n.p_depop);
    assert_eq!(n.pet.as_ref().unwrap().target_lock, 0);
}

/// `TryDepopTargetLockedPets` needs the pet's lock id (npc.cpp:537): a swarm pet that was only sent after a target
/// (`SetSwarmTarget`) stays when that target goes; one that is locked leaves with its locked target, whatever its swarm target says now.
#[test]
fn only_a_locked_swarm_pet_leaves_with_its_target() {
    let (mut s, owner, _other, _pet) = fixture();
    let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
    let other = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
    let mut add = |lock: u16, target: u16| {
        let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        n.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner_bonus: Default::default(),
            owner,
            duration: crate::timer::Timer::new(60_000),
            target,
        });
        n.swarm_target_lock = lock;
        // (both have `foe` as their target)
        n.combat.target = Some(foe);
        s.add_npc(n)
    };
    let (unlocked, retargeted) = (add(0, foe), add(foe, other));
    s.clear_combat_target(foe);
    assert!(!s.entity.npcs[&unlocked].p_depop, "no lock, no depop");
    assert!(
        s.entity.npcs[&retargeted].p_depop,
        "locked to the one that went"
    );
}

/// `NPC::Process`: the per second regen (`hp_regen_per_second`) heals without a health update (`SetHP` sends nothing); the
/// targeting client hears of the health at the 6 s tic's `SendHPUpdate`, hurt or not.
#[test]
fn the_per_second_regen_sends_no_health_update_and_the_tic_does() {
    use crate::client::{ClientState, ConnState};
    crate::timer::set_for_test(0);
    let (mut s, owner, _other, pet) = fixture();
    {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.combat.target = Some(pet);
        c.outbox.clear();
    }
    {
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.max_hp = 100;
        n.current_hp = 50;
        std::sync::Arc::make_mut(&mut n.npc_type)
            .combat
            .hp_regen_per_second = 4;
    }
    let health = |s: &Server| {
        s.entity.clients[&owner]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count()
    };
    crate::timer::set_for_test(1001);
    s.npc_regen_tick();
    assert_eq!(
        s.entity.npcs[&pet].current_hp, 54,
        "the per second regen healed"
    );
    assert_eq!(health(&s), 0, "and told nobody");
    crate::timer::set_for_test(6001);
    s.npc_regen_tick();
    assert_eq!(
        health(&s),
        2,
        "the tic's SendHPUpdate: the targeter and the owner"
    );
    // at full health the tic still sends it
    s.entity.npcs.get_mut(&pet).unwrap().current_hp = 100;
    crate::timer::set_for_test(12002);
    s.npc_regen_tick();
    assert_eq!(health(&s), 4);
}

#[tokio::test]
async fn a_removed_pet_is_scrubbed_from_hate_targets_and_reused_ids() {
    let (mut s, _owner, other, pet) = fixture();
    let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
    let mut pet2 = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    pet2.pet = Some(PetState::new(other, vec![], pet_type::NORMAL, 5, 0));
    pet2.combat.target = Some(pet);
    let pet2 = s.add_npc(pet2);
    s.entity
        .npcs
        .get_mut(&foe)
        .unwrap()
        .combat
        .hate
        .add(pet, 5, 1);
    s.entity.npcs.get_mut(&foe).unwrap().combat.target = Some(pet);
    s.entity.clients.get_mut(&other).unwrap().combat.target = Some(pet);
    s.entity
        .npcs
        .get_mut(&pet2)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .target_lock = pet;
    s.npc_death(pet, foe, &Default::default(), None, None).await;
    assert!(!s.entity.npcs.contains_key(&pet));
    assert!(!s.entity.npcs[&foe].combat.hate.contains(pet));
    assert_eq!(s.entity.npcs[&foe].combat.target, None);
    assert_eq!(s.entity.npcs[&pet2].combat.target, None);
    assert_eq!(s.entity.npcs[&pet2].pet.as_ref().unwrap().target_lock, 0);
    assert_eq!(s.entity.clients[&other].combat.target, None);
    // the id is released once, and its next user starts clean
    assert_eq!(s.entity.free_ids.iter().filter(|&&i| i == pet).count(), 1);
    // the pool is first-in first-out: put the freed id at the front so the next spawn reuses it
    s.entity.free_ids.retain(|&i| i != pet);
    s.entity.free_ids.push_front(pet);
    let reuse = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
    assert_eq!(reuse, pet);
    assert!(!s.entity.npcs[&foe].combat.hate.contains(reuse));
    assert_ne!(s.entity.npcs[&foe].combat.target, Some(reuse));
    assert_ne!(s.entity.clients[&other].combat.target, Some(reuse));
}

/// Found by the eq-bot soak: a pet dismissed (/pet get lost) while it had a target kept its
/// body, because the process loop took the "has a target" branch before it looked at p_depop.
#[tokio::test]
async fn a_depopped_pet_with_a_target_is_removed() {
    let (mut s, _owner, other, pet) = fixture();
    s.store.zones = vec![crate::itest::test_zone_row()];
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    {
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.combat.target = Some(other);
        n.p_depop = true;
        n.pet = None;
    }
    s.npc_process_all().await;
    assert!(
        !s.entity.npcs.contains_key(&pet),
        "the depopped pet is still in the zone"
    );
}

#[test]
fn a_removed_owner_depops_its_pet_before_the_id_is_reused() {
    let (mut s, owner, other, pet) = fixture();
    s.remove_entity(owner, Some(1));
    assert!(s.pet_of(owner).is_none());
    // a new client that reuses the owner's id does not inherit the pet
    let n = &s.entity.npcs[&pet];
    assert!(n.p_depop && n.pet.is_none());
    s.pets_tick();
    assert!(s.pet_of(other).is_none());
}
/// A client's pet is saved as before the owner was generalised: `pet_to_save` is `pet_state_of` plus the
/// owner-is-a-living-client check, and the pet is not a bot's.
#[test]
fn a_clients_pet_saves_as_before() {
    let (mut s, owner, other, pet) = fixture();
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .spell_id = 0;
    assert!(
        s.pet_to_save(owner).is_none(),
        "no spell: not a summoned pet"
    );
    let n = s.entity.npcs.get_mut(&pet).unwrap();
    n.pet.as_mut().unwrap().spell_id = 5;
    n.current_hp = 7;
    n.mana = 3;
    n.name = b"Gobbler".to_vec();
    let p = s.pet_to_save(owner).unwrap();
    assert_eq!(
        (p.spell_id, p.hp, p.mana, p.name.as_str()),
        (5, 7, 3, "Gobbler")
    );
    assert_eq!(
        format!("{p:?}"),
        format!("{:?}", s.pet_state_of(owner).unwrap())
    );
    // the pet is the client's own: not an NPC's, not a bot's
    let st = s.entity.npcs[&pet].pet.as_ref().unwrap();
    assert!(!st.owner_npc && !st.owner_bot);
    // another client has none
    assert!(s.pet_to_save(other).is_none());
    // a dead client saves no pet (Client::Save), the pet itself is still there
    s.entity.clients.get_mut(&owner).unwrap().combat.dead = true;
    assert!(s.pet_to_save(owner).is_none());
    assert!(s.pet_state_of(owner).is_some());
    // an entity that is no client has nothing to save through the client path
    assert!(s.pet_to_save(pet).is_none());
}

/// A bot owns a pet like any mob: `pet_of` finds it and `pet_state_of` reads its state (`NPC::GetPetState`),
/// while the client-only `pet_to_save` stays out of it.
#[tokio::test]
async fn a_bots_pet_is_found_and_its_state_read() {
    let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
    assert!(s.pet_of(bot).is_none() && s.pet_state_of(bot).is_none());
    let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
    st.owner_npc = true;
    st.owner_bot = true;
    let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.pet = Some(st);
    pet.current_hp = 9;
    let pet = s.add_npc(pet);
    // (a spawning NPC is given its full pool, NPC::NPC's RestoreMana: this one is set afterwards)
    s.entity.npcs.get_mut(&pet).unwrap().mana = 4;
    assert_eq!(s.pet_of(bot), Some(pet));
    // the bot's owner, a client, has no pet of its own
    assert!(s.pet_of(owner).is_none());
    let p = s.pet_state_of(bot).unwrap();
    assert_eq!((p.spell_id, p.hp, p.mana), (5, 9, 4));
    assert!(s.pet_to_save(bot).is_none());
}

/// attack.cpp:3255-3270: what a bot hates its pet hates too, unless the pet is a familiar or the bot has no control
/// of it (an enchanter's animation pet without the AA).
#[tokio::test]
async fn a_bots_pet_hates_what_its_bot_hates_when_it_listens() {
    let (mut s, bot, _npc, _owner) = crate::bot::spells::casting::tests::world().await;
    let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
    st.owner_npc = true;
    st.owner_bot = true;
    let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.pet = Some(st);
    let pet = s.add_npc(pet);
    s.entity
        .npcs
        .get_mut(&bot)
        .unwrap()
        .combat
        .hate
        .add(99, 5, 0);
    s.npc_owned_pets_share_hate();
    assert_eq!(s.entity.npcs[&pet].combat.hate.target(), Some(99));
    // a familiar does not
    s.entity.npcs.get_mut(&pet).unwrap().combat.hate.clear();
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .pet_type = pet_type::FAMILIAR;
    s.npc_owned_pets_share_hate();
    assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
    // nor an animation pet of an enchanter
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .pet_type = pet_type::ANIMATION;
    s.entity.npcs.get_mut(&bot).unwrap().class_ = 14;
    s.npc_owned_pets_share_hate();
    assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
}

/// bot.cpp:2258-3600: what the AI of a bot orders its pet. A pet that listens is told to attack, to stand back, to
/// guard where the bot pulls from and to follow again; an enchanter's animation pet (no Animation Empathy) is told
/// nothing of the fight but what `HasPet` alone allows.
#[tokio::test]
async fn the_ai_of_a_bot_orders_its_pet() {
    use crate::bot::process::PetAi;
    let (mut s, bot, _npc, _owner) = crate::bot::spells::casting::tests::world().await;
    let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
    st.owner_npc = true;
    st.owner_bot = true;
    let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.pet = Some(st);
    let pet = s.add_npc(pet);
    let bot_pos = s.entity.npcs[&bot].position;
    let hate = |s: &Server| s.entity.npcs[&pet].combat.hate.target();
    let target = |s: &Server| s.entity.npcs[&pet].combat.target;
    let order = |s: &Server| s.entity.npcs[&pet].pet.as_ref().unwrap().order;

    // the pet is sent after what the bot attacks (the pet's hate list is wiped first)
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .combat
        .hate
        .add(50, 1, 0);
    s.bot_pet_order(bot, PetAi::Attack(7));
    assert_eq!((hate(&s), target(&s)), (Some(7), Some(7)));
    assert!(!s.entity.npcs[&pet].combat.hate.contains(50));
    // assist adds, target only points
    s.bot_pet_order(bot, PetAi::Assist(8));
    assert!(
        s.entity.npcs[&pet].combat.hate.contains(7) && s.entity.npcs[&pet].combat.hate.contains(8)
    );
    assert_eq!(target(&s), Some(8));
    s.bot_pet_order(bot, PetAi::Target(7));
    assert_eq!(target(&s), Some(7));
    // an invalid target leaves the lists
    s.bot_pet_order(bot, PetAi::Drop(7));
    assert!(!s.entity.npcs[&pet].combat.hate.contains(7));
    assert_eq!(target(&s), None);
    // a pull: the pet forgets the fight and guards where the bot stands
    s.bot_pet_order(bot, PetAi::PullGuard);
    assert_eq!(hate(&s), None);
    assert_eq!(order(&s), crate::pets::PetOrder::Guard);
    assert_eq!(s.entity.npcs[&pet].guard_point[..3], bot_pos[..3]);
    // the pull worked: the pet that listens stands back
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .combat
        .hate
        .add(9, 1, 0);
    s.bot_pet_order(bot, PetAi::PullHated(9));
    assert_eq!(hate(&s), None);
    // and the flags end: it follows, the guard spot cleared
    s.bot_pet_order(bot, PetAi::FollowClearGuard);
    assert_eq!(order(&s), crate::pets::PetOrder::Follow);
    assert_eq!(s.entity.npcs[&pet].guard_point, [0.0; 4]);

    // an enchanter's animation pet is not controllable: it is not sent, held back or told to guard; it joins a
    // pull that worked
    s.entity.npcs.get_mut(&bot).unwrap().class_ = 14;
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .pet_type = pet_type::ANIMATION;
    s.bot_pet_order(bot, PetAi::Attack(7));
    assert_eq!(hate(&s), None);
    s.bot_pet_order(bot, PetAi::PullGuard);
    assert_eq!(order(&s), crate::pets::PetOrder::Follow);
    s.bot_pet_order(bot, PetAi::PullHated(9));
    assert_eq!((hate(&s), target(&s)), (Some(9), Some(9)));
    s.bot_pet_order(bot, PetAi::BackOff);
    assert_eq!(
        hate(&s),
        Some(9),
        "no back off for a pet that does not obey"
    );
    // stand down is the bot's own call (HasPet)
    s.bot_pet_order(bot, PetAi::StandDown);
    assert_eq!(hate(&s), None);
}
