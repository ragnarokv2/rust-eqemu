use super::*;

/// `Mob::GetSkillByItemType` (the skill limit of a spell proc): a bow is Archery, a thrown item Throwing,
/// martial and unknown types Hand to Hand. Before, a ranged weapon's proc was limited as Hand to Hand.
/// `Mob::DoOffHandAttackRounds` (attack.cpp:6945): an NPC with a weapon in its secondary slot dual wields without
/// the DualWield ability. Before, only the ability (or live quad) did.
#[test]
fn an_npc_with_a_secondary_weapon_dual_wields() {
    let mut n = Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
    let m = npc_mob(&n, &CombatData::default(), &Rules::default());
    assert!(!npc_dual_wields(&n, &m, true));
    n.equipment[SLOT_SECONDARY as usize] = Some(std::sync::Arc::new(eq_rof2::pod::zeroed()));
    assert!(npc_dual_wields(&n, &m, false));
}

/// A level 65 human warrior wearing an item that gives `agi` agility and `atk` attack in the ear slot.
pub(crate) fn warrior_with(agi: u32, atk: i32) -> (Client, Rules) {
    let rules = Rules::default();
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
    (c.level, c.class_, c.pp.race) = (65, 1, 1);
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9100;
    d.Slots = 0xffff_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    d.AAgi = agi as _;
    d.Attack = atk;
    let mut serials = crate::item_instance::Serials::default();
    let inst = ItemInstance::create_base(std::sync::Arc::new(d), 1, &mut serials);
    c.items.inv.put_item(1, inst);
    (c, rules)
}

/// `Client::HasSkill` is `GetSkill > 0 && CanHaveSkill` (client.cpp:3171-3187): a skill the class has no cap for at `Character:MaxLevel`
/// (set by `#setskill`, a script or old data) is not had, so `CanThisClassBlock` and its kin say no (mob.cpp:4694-4727); a
/// capped skill still at 0 is not had either.
#[test]
fn a_skill_the_class_cannot_have_does_not_avoid_hits() {
    // (the class, the skill the avoidance asks for): a warrior parries and blocks, a monk dodges, a rogue ripostes
    for (class, skill_id) in [
        (class::WARRIOR, skill::PARRY),
        (class::MONK, skill::DODGE),
        (class::ROGUE, skill::RIPOSTE),
        (class::PALADIN, skill::BLOCK),
    ] {
        let (mut c, rules) = warrior_with(0, 0);
        c.class_ = class;
        c.pp.skills[skill_id] = 50;
        let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        let can = |c: &Client, db: &CombatData| {
            let m = client_mob(c, db, &rules);
            let f = rules.f();
            match skill_id {
                skill::PARRY => f.can_this_class_parry(&m),
                skill::DODGE => f.can_this_class_dodge(&m),
                skill::RIPOSTE => f.can_this_class_riposte(&m),
                _ => f.can_this_class_block(&m),
            }
        };
        let mut db = CombatData::default();
        assert!(!can(&c, &db), "class {class} has no cap for {skill_id}");
        db.caps.insert((class, max, skill_id as u8), 200);
        assert!(can(&c, &db), "with a cap");
        c.pp.skills[skill_id] = 0;
        assert!(!can(&c, &db), "a capped skill still at 0");
    }
}

/// `CanHaveSkill` goes through every class of the character (`Client::MaxSkill`, `ZoneHooks::class_mask`): a skill another class of a
/// multiclass character has a cap for is had.
#[test]
fn a_multiclass_character_has_the_skills_of_its_other_classes() {
    let (mut c, rules) = warrior_with(0, 0);
    c.class_ = class::WARRIOR;
    c.pp.skills[skill::PARRY] = 50;
    let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    let mut db = CombatData::default();
    db.caps.insert((class::ROGUE, max, skill::PARRY as u8), 200);
    assert!(
        !client_mob(&c, &db, &rules).has_skill[skill::PARRY],
        "one class"
    );
    c.class_mask = (1 << class::WARRIOR) | (1 << class::ROGUE);
    assert!(
        client_mob(&c, &db, &rules).has_skill[skill::PARRY],
        "two classes"
    );
}

/// Mob::HasClass with a class mask: a class id of 32 and above (the bare-handed second swing asks for 34,
/// `MonkGM`) is in no mask. Before, asking for it panicked in debug and answered yes to any Cleric's mask
/// in release.
#[test]
fn a_class_past_the_mask_is_not_in_it() {
    let (mut c, _rules) = warrior_with(0, 0);
    c.class_mask = (1 << class::CLERIC) | (1 << class::WARRIOR);
    assert!(c.has_class(class::CLERIC));
    for k in [32, 34, 255] {
        assert!(!c.has_class(k), "{k}");
    }
}

/// `CanThisClassDualWield` asks `HasSkill(DualWield)` (mob.cpp:4636): a Dual Wield value on a class with no cap for it is not a
/// skill the client has, so it swings one hand.
#[test]
fn dual_wield_needs_a_cap_for_the_class_too() {
    let (mut c, rules) = warrior_with(0, 0);
    c.class_ = class::WARRIOR;
    c.pp.skills[skill::DUAL_WIELD] = 50;
    c.items.inv.put_item(
        SLOT_PRIMARY as i16,
        crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(eq_rof2::pod::zeroed()),
            0,
            &mut crate::item_instance::Serials::default(),
        ),
    );
    let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    let mut db = CombatData::default();
    assert!(!can_dual_wield(&c, &db, &rules), "no cap");
    db.caps
        .insert((class::WARRIOR, max, skill::DUAL_WIELD as u8), 200);
    assert!(can_dual_wield(&c, &db, &rules), "a cap");
    c.pp.skills[skill::DUAL_WIELD] = 0;
    assert!(!can_dual_wield(&c, &db, &rules), "a cap, not trained");
}

/// `Mob::GetATK()` is `ATK + itembonuses.ATK + spellbonuses.ATK`, and the client's `ATK` field already holds the item and
/// spell attack (`Client::CalcATK`): they count twice, which `Mob::offense` halves (attack.cpp:1015). A worn 50
/// attack gave the offense 25, not 50 (found by `diff_stats`: C++ 66, Rust 41).
#[test]
fn a_clients_atk_counts_the_item_attack_twice() {
    let (mut c, rules) = warrior_with(0, 50);
    c.calc_bonuses(&CombatData::default(), &rules);
    let m = client_mob(&c, &CombatData::default(), &rules);
    assert_eq!(m.itembonuses.atk, 50);
    assert_eq!(m.atk, 100);
}

/// `Client::CalcBonuses` calls `CalcAC()` before `CalcAGI()` (bonuses.cpp:77): an item that adds agility shows in the
/// mitigation AC (`GetAGI() / 20`) after the next calculation, not at once. Found by `diff_stats`: the stats window
/// said 30 where upstream said 29 right after the item was put on.
#[test]
fn the_mitigation_ac_reads_the_agility_of_the_calculation_before() {
    let (mut c, rules) = warrior_with(0, 0);
    let db = CombatData::default();
    for _ in 0..2 {
        c.calc_bonuses(&db, &rules);
    }
    let before = client_mob(&c, &db, &rules).mitigation_ac;
    let (worn, _) = warrior_with(120, 0);
    c.items = worn.items;
    c.calc_bonuses(&db, &rules);
    assert_eq!(
        client_mob(&c, &db, &rules).mitigation_ac,
        before,
        "the agility is not in the AC yet"
    );
    c.calc_bonuses(&db, &rules);
    assert!(
        client_mob(&c, &db, &rules).mitigation_ac > before,
        "the next calculation has it"
    );
}

#[test]
fn skill_by_item_type_knows_the_ranged_weapons() {
    assert_eq!(skill_by_item_type(5), skill::ARCHERY);
    assert_eq!(skill_by_item_type(7), skill::THROWING);
    assert_eq!(skill_by_item_type(19), skill::THROWING);
    assert_eq!(skill_by_item_type(0), skill::ONE_HAND_SLASHING);
    assert_eq!(skill_by_item_type(45), skill::HAND_TO_HAND);
}
use crate::random::Scripted;

/// `Mob::_appearance` of a client: all five states, from its own packet and from a script
/// (`SetAppearance`), and others see it when they zone in (FillSpawnStruct StandState).
#[tokio::test(flavor = "current_thread")]
async fn a_client_keeps_all_five_appearances() {
    use crate::client::{Client, ClientState};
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
    let id = s.entity.add_client(c);
    let seen = |s: &Server| {
        let c = &s.entity.clients[&id];
        (s.client_info(c).appearance, {
            c.fill_spawn_struct(false).spawn.StandState
        })
    };
    for (value, ea) in [(100u32, 0u8), (110, 1), (111, 2), (115, 3), (105, 4)] {
        let mut b = id.to_le_bytes().to_vec();
        b.extend(14u16.to_le_bytes());
        b.extend(value.to_le_bytes());
        s.animation_appearance(id, value, &b);
        assert_eq!(seen(&s), (ea, value as u8), "packet {value}");
        s.quest_set_appearance(id, 0, true);
        s.quest_set_appearance(id, u32::from(ea), true);
        assert_eq!(seen(&s), (ea, value as u8), "script {ea}");
    }
    // SetAppearance of the appearance it has says nothing (mob.cpp:4448)
    s.cl(id).unwrap().outbox.clear();
    s.quest_set_appearance(id, 4, false);
    assert!(s.entity.clients[&id].outbox.is_empty());
    // ignore_self: the client itself hears only of a change without it
    s.quest_set_appearance(id, 1, true);
    assert!(s.entity.clients[&id].outbox.is_empty());
    s.quest_set_appearance(id, 2, false);
    assert_eq!(s.entity.clients[&id].outbox.len(), 1);
}

/// What the client says of itself by OP_SpawnAppearance: an invisibility or a hide it dropped, /anon and
/// /roleplay (world's who list hears of it), /autosplit, the helm, the corpse consents, a sneak it ended,
/// and a cast that sitting down breaks. Before, all but stand, sit and /afk were dropped: a player who
/// came out of hiding stayed hidden for the NPCs.
#[tokio::test(flavor = "current_thread")]
async fn the_client_s_own_appearance_packets_reach_the_zone_state() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::servertalk::{LinkEvent, OP_CLIENT_LIST};
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    s.world.on_event(&LinkEvent::Connected(tx));
    let mut ids = vec![];
    for name in ["Hider", "Watcher"] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.class_ = 9;
        c.account_id = 7;
        c.data_loaded = true;
        ids.push(s.entity.add_client(c));
    }
    let (id, watcher) = (ids[0], ids[1]);
    let packet = |who: u16, ty: u16, parameter: u32| {
        let mut b = who.to_le_bytes().to_vec();
        b.extend(ty.to_le_bytes());
        b.extend(parameter.to_le_bytes());
        b
    };
    // what the watcher was sent of the hider, and nothing goes back to the hider
    let seen = |s: &mut Server| -> Vec<(u16, u32)> {
        assert!(
            !s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_SpawnAppearance),
            "the sender is not told its own appearance"
        );
        s.entity
            .clients
            .get_mut(&watcher)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, d)| *op == OP_SpawnAppearance && d[..2] == id.to_le_bytes())
            .map(|(_, d)| {
                (
                    u16::from_le_bytes([d[2], d[3]]),
                    u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                )
            })
            .collect()
    };
    let mut now = 0;
    let mut later = |ms: u32| {
        now += ms;
        crate::timer::set_for_test(now);
    };

    // hidden and invisible without a buff: parameter 1 is not the client's to say, 0 ends both
    let c = s.entity.clients.get_mut(&id).unwrap();
    (c.combat.hidden, c.combat.improved_hidden) = (true, true);
    (c.mob.invisible, c.mob.nobuff_invisible) = (1, 1);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_INVISIBILITY, 1));
    assert!(s.entity.clients[&id].combat.hidden);
    assert_eq!(seen(&mut s), []);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_INVISIBILITY, 0));
    let c = &s.entity.clients[&id];
    assert!(!c.combat.hidden && !c.combat.improved_hidden);
    assert_eq!((c.mob.invisible, c.mob.nobuff_invisible), (0, 0));
    assert_eq!(seen(&mut s), [(APPEARANCE_INVISIBILITY, 0)]);

    // /anon inside the 250 ms of the toggle timer is dropped; after it the flag, the relay and world
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, 1));
    assert_eq!({ s.entity.clients[&id].pp.anon }, 0);
    while rx.try_recv().is_ok() {}
    for (parameter, anon) in [(1, 1), (2, 2), (3, 2), (0, 0)] {
        later(300);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, parameter));
        assert_eq!({ s.entity.clients[&id].pp.anon }, anon);
        assert_eq!(seen(&mut s), [(APPEARANCE_ANONYMOUS, parameter)]);
        let mut told = 0;
        while let Ok(f) = rx.try_recv() {
            told += usize::from(
                eq_servertalk::parse_message(&f[5..]).is_some_and(|(op, _)| op == OP_CLIENT_LIST),
            );
        }
        assert_eq!(told, 1, "world's who list hears of /anon {parameter}");
    }
    later(300);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, 9));
    assert_eq!(seen(&mut s), []);

    // /autosplit is the client's own business
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SPLIT, 1));
    assert_eq!({ s.entity.clients[&id].pp.autosplit }, 1);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SPLIT, 0));
    assert_eq!({ s.entity.clients[&id].pp.autosplit }, 0);
    assert_eq!(seen(&mut s), []);

    // the helm
    later(300);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SHOW_HELM, 1));
    assert_eq!({ s.entity.clients[&id].pp.showhelm }, 1);
    assert_eq!(seen(&mut s), [(APPEARANCE_SHOW_HELM, 1)]);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SHOW_HELM, 0));
    assert_eq!(
        { s.entity.clients[&id].pp.showhelm },
        1,
        "a second toggle inside 250 ms is dropped"
    );

    // the three corpse consents
    for (ty, read) in [
        (APPEARANCE_GROUP_AUTO_CONSENT, 0),
        (APPEARANCE_RAID_AUTO_CONSENT, 1),
        (APPEARANCE_GUILD_AUTO_CONSENT, 2),
    ] {
        let flags = |s: &Server| {
            let pp = &s.entity.clients[&id].pp;
            [pp.groupAutoconsent, pp.raidAutoconsent, pp.guildAutoconsent][read]
        };
        s.handle_spawn_appearance(id, &packet(id, ty, 1));
        assert_eq!(flags(&s), 1);
        s.handle_spawn_appearance(id, &packet(id, ty, 0));
        assert_eq!(flags(&s), 0);
    }
    assert_eq!(seen(&mut s), []);

    // a sneak the client ends; a sneak it claims to start is not taken
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 0));
    assert_eq!(seen(&mut s), [], "not sneaking: nothing to end");
    s.entity.clients.get_mut(&id).unwrap().combat.sneaking = true;
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 1));
    assert!(s.entity.clients[&id].combat.sneaking);
    s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 0));
    assert!(!s.entity.clients[&id].combat.sneaking);
    assert_eq!(seen(&mut s), [(APPEARANCE_SNEAK, 0)]);

    // a packet about another spawn changes nothing
    later(300);
    s.handle_spawn_appearance(id, &packet(watcher, APPEARANCE_ANONYMOUS, 1));
    assert_eq!({ s.entity.clients[&watcher].pp.anon }, 0);
    assert_eq!({ s.entity.clients[&id].pp.anon }, 0);
}

/// Sinister Strikes (SE 249): the offhand bonus of a one hand weapon, both formulas.
#[test]
fn sinister_strikes_offhand_bonus() {
    let mut serials = crate::item_instance::Serials::default();
    let mut hand = |delay: u8| {
        ItemInstance::new(
            crate::item_instance::test_item(1, |d| {
                d.ItemType = 0;
                d.Delay = delay;
            }),
            0,
            &mut serials,
        )
    };
    // level 52: (52 - 40) / 3 = 4, delay 30 gives a factor of 1
    let w = hand(30);
    assert_eq!(weapon_damage_bonus_offhand(52, Some(&w), false), 5);
    assert_eq!(weapon_damage_bonus_offhand(52, Some(&w), true), 11);
    let slow = hand(20);
    assert_eq!(weapon_damage_bonus_offhand(52, Some(&slow), true), 6);
    // nothing in the hand: the main hand formula
    assert_eq!(
        weapon_damage_bonus_offhand(52, None, false),
        weapon_damage_bonus(52, None)
    );
}

#[test]
fn reach_uses_size_and_upstream_vertical_los_exception() {
    let a = Body {
        pos: [0.0; 4],
        size: 5.0,
        race: 1,
        flying: false,
        fleeing: false,
    };
    let mut b = Body {
        pos: [16.0, 0.0, 25.0, 0.0],
        ..a
    };
    assert!(!in_range(a, b, 1.0, false));
    assert!(in_range(a, b, 1.0, true));
    b.pos[0] = 16.01;
    assert!(!in_range(a, b, 1.0, true));
    b.race = 49;
    assert!(in_range(a, b, 1.0, true));
    // Mob::CombatRange: a fleeing (not blind) target triples the squared reach
    b.race = 1;
    b.pos = [20.0, 0.0, 0.0, 0.0];
    assert!(!in_range(a, b, 1.0, true));
    b.fleeing = true;
    assert!(in_range(a, b, 1.0, true));
}

#[test]
fn facing_preserves_client_heading_wrap() {
    let a = Body {
        pos: [0.0, 0.0, 0.0, 500.0],
        size: 6.0,
        race: 1,
        flying: false,
        fleeing: false,
    };
    let b = Body {
        pos: [0.1, 10.0, 0.0, 0.0],
        ..a
    };
    assert!(is_facing(a, b));
    assert!(!is_facing(
        Body {
            pos: [0.0, 0.0, 0.0, 256.0],
            ..a
        },
        b
    ));
}

#[test]
fn resolver_keeps_protocol_outcome_codes() {
    let mut a = Mob {
        is_npc: true,
        level: 1,
        ..Default::default()
    };
    let d = Mob {
        is_client: true,
        level: 1,
        sitting: true,
        ..Default::default()
    };
    let r = eq_formulas::Rules::default();
    let mut script = Scripted::default();
    let mut rng = FormulaRandom(&mut script);
    let hit = DamageHitInfo {
        base_damage: -1,
        skill: skill::HAND_TO_HAND,
        ..Default::default()
    };
    let (immune, _) = resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng);
    assert_eq!(immune.damage_done, DMG_INVULNERABLE);
    let hit = DamageHitInfo {
        base_damage: 5,
        skill: skill::HAND_TO_HAND,
        ..Default::default()
    };
    let (landed, _) = resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng);
    assert!(landed.damage_done > 0);
    assert_eq!(mob_health(0x1234, 2, 3), [0x34, 0x12, 66]);
}

/// NPC::Attack: a looted weapon decides the NPC's skill (a 2H slasher slashes, a bow shoots); the primary
/// hand falls back to the off hand's weapon, and an off hand item that is no one-handed weapon does not swing.
#[test]
fn an_npcs_equipped_weapon_sets_its_skill() {
    use std::sync::Arc;
    let item = |t: u8| {
        let mut w: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        w.ItemType = t;
        Some(Arc::new(w))
    };
    let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    assert_eq!(npc_swing_weapon_skill(&n, SLOT_PRIMARY), None);
    n.equipment[SLOT_PRIMARY as usize] = item(1);
    assert_eq!(
        npc_swing_weapon_skill(&n, SLOT_PRIMARY),
        Some(Some(skill::TWO_HAND_SLASHING))
    );
    n.equipment[SLOT_PRIMARY as usize] = None;
    n.equipment[SLOT_SECONDARY as usize] = item(5);
    assert_eq!(
        npc_swing_weapon_skill(&n, SLOT_PRIMARY),
        Some(Some(skill::ARCHERY))
    );
    assert_eq!(npc_swing_weapon_skill(&n, SLOT_SECONDARY), Some(None));
    n.equipment[SLOT_SECONDARY as usize] = item(2);
    assert_eq!(
        npc_swing_weapon_skill(&n, SLOT_SECONDARY),
        Some(Some(skill::ONE_HAND_PIERCING))
    );
}

/// DoAttack: a strike through bonus also saves an avoided special attack (not only the auto attack).
#[test]
fn a_special_attack_strikes_through_too() {
    let r = eq_formulas::Rules::default();
    // an enraged mob ripostes whatever comes from its front
    let d = Mob {
        is_npc: true,
        level: 50,
        enraged: true,
        ..Default::default()
    };
    let swing = |a: &mut Mob| {
        let mut script = Scripted::default();
        let mut rng = FormulaRandom(&mut script);
        let hit = DamageHitInfo {
            base_damage: 10,
            skill: 30, // kick
            ..Default::default()
        };
        resolve(&eq_formulas::Vanilla, a, &d, &r, hit, false, &mut rng).0
    };
    let mut a = Mob {
        is_npc: true,
        level: 50,
        ..Default::default()
    };
    assert_eq!(
        swing(&mut a).damage_done,
        DMG_RIPOSTED,
        "avoided without the bonus"
    );
    a.spellbonuses.strike_through = 100;
    assert!(swing(&mut a).strike_through);
}

/// SE 185 / 186 / 220 in the melee resolver: a damage modifier scales the hit, a minimum raises it, a
/// flat skill damage adds to it.
#[test]
fn hundred_hands_stretches_the_delay_by_its_tenth_percent_or_percent() {
    assert_eq!(hundred_hands_delay(3000, 3000, 0, false), 3000);
    // -50: half the raw delay is taken off the hasted one
    assert_eq!(hundred_hands_delay(3000, 3000, -50, false), 1500);
    assert_eq!(hundred_hands_delay(3000, 3000, -500, true), 1500);
    assert_eq!(hundred_hands_delay(3000, 2000, 100, false), 5000);
}

#[test]
fn spell_damage_effects_change_the_melee_hit() {
    let r = eq_formulas::Rules::default();
    let d = Mob {
        is_client: true,
        level: 1,
        sitting: true,
        ..Default::default()
    };
    let run = |mut a: Mob| {
        let mut script = Scripted::default();
        let mut rng = FormulaRandom(&mut script);
        let hit = DamageHitInfo {
            base_damage: 100,
            skill: skill::HAND_TO_HAND,
            ..Default::default()
        };
        resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng)
            .0
            .damage_done
    };
    let base = Mob {
        is_npc: true,
        level: 1,
        ..Default::default()
    };
    let plain = run(base.clone());
    let mut boosted = base.clone();
    boosted.spellbonuses.damage_modifier[eq_formulas::mob::ALL_SKILLS] = 100;
    assert!(run(boosted) > plain);
    let mut flat = base.clone();
    flat.spellbonuses.skill_damage_amount[skill::HAND_TO_HAND] = 40;
    assert_eq!(run(flat), plain + 40);
    let mut floor = base;
    floor.spellbonuses.min_damage_modifier[eq_formulas::mob::ALL_SKILLS] = 300;
    assert!(run(floor) >= 300);
}

// Upstream Client::Process (client_process.cpp:398-440): attack_timer.Check() resets the timer
// before the range/facing checks, so a failed check loses that round (only the primary hand
// prints the "too far" message) and the next swing comes on the next ready tick.
// Mob::AI_Process returns before the attack code while a mob runs from its fear point (reported
// from a live server: a fleeing monster kept hitting with its back turned). Rooted, it fights.
#[tokio::test]
async fn a_fleeing_npc_does_not_swing() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.0, 6.0, 3.0, 0.0];
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        // a mobile NPC: a run speed of 0 roots it for good and it fights where it stands
        runspeed: 1.25,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.combat.target = Some(id);
    n.ai.flee_mode = true;
    n.ai.currently_fleeing = true;
    // the first tick of a fight starts the attack timer and swings: neither happens on the run
    s.npc_melee_tick(npc).await;
    assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
    // rooted, the mob fights where it stands
    s.entity.npcs.get_mut(&npc).unwrap().buffs.rooted = true;
    s.npc_melee_tick(npc).await;
    assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
    // and with fear pathing off the flag stops nothing
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.buffs.rooted = false;
    n.combat.timers.primary.disable();
    s.rules.set("Combat:EnableFearPathing", "false");
    s.npc_melee_tick(npc).await;
    assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
}

/// NPC::SetAttackTimer (attack.cpp:6727) sets the timer of `attack_timer(2000)` (mob.cpp:105) with
/// `SetAtTrigger(speed, true, true)` (timer.cpp:147), which does not restart the clock: an NPC that has just
/// appeared swings once its delay has run since its making (a swing that shows in the timer's restart), an older
/// one at its first tick.
#[tokio::test]
async fn a_new_npcs_first_swing_waits_for_its_delay() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.0, 6.0, 3.0, 0.0];
    c.current_hp = 50_000;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        runspeed: 1.25,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(id);
    // 100 ms after its making: the delay (at least the 400 ms of Combat:MinHastedDelay) has not run
    crate::timer::set_for_test(1100);
    s.npc_melee_tick(npc).await;
    let t = &s.entity.npcs[&npc].combat.timers.primary;
    let delay = t.at_trigger();
    assert!(t.enabled() && delay >= 400);
    assert_eq!(
        t.remaining(),
        delay - 100,
        "no swing yet: the clock was not restarted"
    );
    // once the delay has run since its making it swings and the clock restarts
    crate::timer::set_for_test(1000 + delay + 1);
    s.npc_melee_tick(npc).await;
    assert_eq!(s.entity.npcs[&npc].combat.timers.primary.remaining(), delay);
}

/// NPC::SetAttackTimer from CalcBonuses (bonuses.cpp:37, attack.cpp:6727): a slow or a haste on an NPC that already
/// fights changes the round that is running and the next ones, both hands, and its end gives the old time back.
#[tokio::test]
async fn a_slow_on_a_fighting_npc_changes_its_swing_time_at_once() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, client, npc) = zone_fixture();
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    let mut t = (*n.npc_type).clone();
    t.combat.attack_delay = 3000;
    t.level = 60;
    n.npc_type = std::sync::Arc::new(t);
    n.level = 60;
    n.combat.target = Some(client);
    let at = n.position;
    s.entity.clients.get_mut(&client).unwrap().position = at;
    s.entity.clients.get_mut(&client).unwrap().current_hp = 50_000;
    s.npc_melee_tick(npc).await;
    let hands = |s: &Server| {
        let t = &s.entity.npcs[&npc].combat.timers;
        (t.primary.at_trigger(), t.secondary.at_trigger())
    };
    let normal = hands(&s);
    assert!(normal.0 > 0 && normal.1 == normal.0, "{normal:?}");

    // SE_AttackSpeed: 50 is a 50% slow, 150 a 50% haste
    let caster = s.spell_mob(client).unwrap();
    for (id, value) in [(900, 50), (901, 150)] {
        let sp = spell(id, 11, value, 10, value < 100);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(client, npc, &caster, &sp).await;
        let want = f64::from(normal.0) * 100.0 / f64::from(value);
        let now = hands(&s);
        assert!((f64::from(now.0) - want).abs() <= 2.0, "{value}: {now:?}");
        assert_eq!(now.0, now.1, "the off hand too");
        assert_eq!(
            s.entity.npcs[&npc].combat.timers.primary.duration(),
            now.0,
            "the running round too"
        );
        let slot = s.entity.npcs[&npc]
            .buffs
            .slots
            .iter()
            .position(Option::is_some)
            .unwrap();
        s.fade_spell_buff(npc, slot);
        assert_eq!(hands(&s), normal, "{value} has faded");
    }
}

/// The same call from a charm that starts and ends (ModifyStatsOnCharm, then CalcBonuses), `ModifyNPCStat` and a new
/// target (npc.cpp:541): the swing time is the new one before the next round.
#[tokio::test]
async fn a_charm_a_changed_stat_and_a_new_target_change_the_swing_time() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, client, npc) = zone_fixture();
    let at = s.entity.clients[&client].position;
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    let mut t = (*n.npc_type).clone();
    t.combat.attack_delay = 3000;
    t.combat.charm_attack_delay = 6000;
    n.spawn_type = std::sync::Arc::new(t.clone());
    n.npc_type = std::sync::Arc::new(t);
    n.position = at;
    n.combat.target = Some(client);
    let delay = |s: &Server| s.entity.npcs[&npc].combat.timers.primary.at_trigger();
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 3000);
    for (remove, want) in [(false, 6000), (true, 3000)] {
        s.modify_stats_on_charm(npc, remove);
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), want, "charm over: {remove}");
    }
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.modify_stat("attack_delay", "40");
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 4000);
    s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 100;
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 4000, "nothing asked for a new time");
    // the same target dropped and taken again
    for (target, want) in [(None, 4000), (Some(client), 2000)] {
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = target;
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), want);
    }
    // an item put on (or taken off) with other haste on the NPC
    s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 0;
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 2000);
    s.entity.npcs.get_mut(&npc).unwrap().equipment[SLOT_PRIMARY as usize] =
        Some(std::sync::Arc::new(eq_rof2::pod::zeroed()));
    s.refresh_npc_item_bonuses();
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 4000, "an item put on");
    s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 100;
    let mut other = s.entity.npcs[&npc].npc_type.as_ref().clone();
    other.npc_id += 1;
    let mut other = Npc::new(std::sync::Arc::new(other), 0, [0.0; 4], None);
    other.position = at;
    let other = s.add_npc(other);
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(other);
    s.npc_melee_tick(npc).await;
    assert_eq!(delay(&s), 2000);
}

/// A Hundred Hands bonus larger than the delay gives the least delay, not a wrapped one (`int speed`, attack.cpp:6727)
#[test]
fn hundred_hands_never_wraps() {
    assert_eq!(hundred_hands_delay(1000, 500, -200, false), 0);
    assert_eq!(hundred_hands_delay(1000, 500, -2000, true), 0);
}

/// Mob::GetHaste (mob.cpp:5463-5473): what a pet gains from haste is capped by its level and its owner's, not by
/// NPC:NPCHasteCap
#[tokio::test]
async fn a_pets_haste_is_capped_by_its_level_and_its_owners() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, client, npc) = zone_fixture();
    s.entity.clients.get_mut(&client).unwrap().level = 49;
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.level = 40;
    n.buffs.stats.haste = 90;
    let m = npc_mob(n, &s.combat_data, &s.rules);
    assert_eq!(s.haste_owner_level(npc), None);
    assert_eq!(s.hasted_delay(&m, None, 3800), 2000, "90% haste");
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.pet = Some(crate::pets::PetState::new(
        client,
        b"Owner".to_vec(),
        0,
        0,
        0,
    ));
    let owner = s.haste_owner_level(npc);
    assert_eq!(owner, Some(49));
    // 10 + 40 + (49 - 39) = 60%
    assert_eq!(s.hasted_delay(&m, owner, 3800), 2375);
}

/// A pass with no swing due draws nothing and sends nothing; a hand that is due swings (or is used up) even when
/// the other is not. The off hand comes with the level (over 3), or below that with the class's dual wield cap.
#[tokio::test]
async fn an_npc_between_swings_rolls_nothing_and_each_hand_comes_due_on_its_own() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Count(Arc<AtomicU32>);
    impl crate::random::ZoneRandom for Count {
        fn int(&mut self, low: i32, _: i32) -> i32 {
            self.0.fetch_add(1, Ordering::Relaxed);
            low
        }
        fn real(&mut self, low: f64, _: f64) -> f64 {
            self.0.fetch_add(1, Ordering::Relaxed);
            low
        }
    }
    for (level, cap, off_hand) in [(1u8, 0u16, false), (2, 10, true), (20, 0, true)] {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let rolls = Arc::new(AtomicU32::new(0));
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        z.spawns.random = Box::new(Count(rolls.clone()));
        s.zone = Some(z);
        Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, level, skill::DUAL_WIELD as u8), cap);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        c.current_hp = 50_000;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level,
            max_hp: 1000,
            current_hp: 1000,
            runspeed: 1.25,
            // SpecialAbility::DualWield: the off hand swings with nothing in it
            special_abilities: "8,1".into(),
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(id);
        // the first pass starts the timers
        crate::timer::set_for_test(1001);
        s.npc_melee_tick(npc).await;
        let n = &s.entity.npcs[&npc];
        assert_eq!(
            n.combat.timers.secondary.enabled(),
            off_hand,
            "level {level}"
        );

        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        rolls.store(0, Ordering::Relaxed);
        s.npc_melee_tick(npc).await;
        assert_eq!(rolls.load(Ordering::Relaxed), 0, "level {level}");
        assert!(s.entity.clients[&id].outbox.is_empty(), "level {level}");

        if off_hand {
            let t = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.timers;
            t.secondary.trigger();
            let primary = t.primary.remaining();
            s.npc_melee_tick(npc).await;
            let t = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.timers;
            assert!(t.secondary.waiting(), "level {level}: used up");
            assert_eq!(t.primary.remaining(), primary, "level {level}");
            assert!(rolls.load(Ordering::Relaxed) > 0, "level {level}");
        }
        rolls.store(0, Ordering::Relaxed);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .timers
            .primary
            .trigger();
        s.npc_melee_tick(npc).await;
        assert!(
            rolls.load(Ordering::Relaxed) > 0,
            "level {level}: main hand"
        );
    }
}

/// `Mob::CheckWillAggro`: an underwater-only NPC does not aggro a client out of the water; in the water it does.
#[tokio::test]
async fn an_underwater_only_npc_leaves_a_client_on_land_alone() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 10;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.0, 6.0, 3.0, 0.0];
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let mut t = NpcType {
        class_: 1,
        level: 10,
        max_hp: 1000,
        current_hp: 1000,
        underwater: true,
        aggroradius: 70,
        ..Default::default()
    };
    t.combat.faction = -4; // KOS
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
    s.entity.npcs.get_mut(&npc).unwrap().spawned = true;
    let mut t = 1000;
    let mut scan = |s: &mut Server| {
        t += 60_000;
        crate::timer::set_for_test(t);
        s.scan_npc_aggro();
    };
    scan(&mut s);
    assert!(!s.entity.npcs[&npc].combat.hate.contains(id), "on land");
    s.entity.clients.get_mut(&id).unwrap().last_region = eq_map::water::RegionType::WATER.0;
    scan(&mut s);
    assert!(s.entity.npcs[&npc].combat.hate.contains(id), "in the water");
}

/// client.cpp:12917 through `Mob::CheckWillAggro` (aggro.cpp:396-398): the player's scan finds no
/// hostile mob that has an owner. Before, a swarm pet of a bot or NPC, and a merc, attacked a player
/// on sight. An owner that left the zone is none (mob.cpp:4526-4539).
#[tokio::test]
async fn an_owned_mob_does_not_aggro_a_player_by_itself() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let cases = ["no owner", "swarm pet", "pet", "merc", "owner gone"];
    for who in cases {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        (c.class_, c.level, c.current_hp) = (1, 10, 50);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        let id = s.entity.add_client(c);
        let mut t = NpcType {
            class_: 1,
            level: 10,
            max_hp: 1000,
            current_hp: 1000,
            aggroradius: 70,
            ..Default::default()
        };
        t.combat.faction = -4; // KOS
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.spawned = true;
        // an owner that is no client: another NPC, or a bot
        let owner = s.add_npc(Npc::new(Default::default(), 0, [900.0; 4], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        match who {
            "swarm pet" => {
                n.swarm = Some(crate::pet_kinds::SwarmInfo {
                    owner,
                    owner_bonus: Default::default(),
                    duration: Timer::disabled(),
                    target: 0,
                })
            }
            "pet" => n.pet = Some(crate::pets::PetState::new(owner, vec![], 2, 0, 0)),
            "merc" => {
                n.merc = Some(Box::new(crate::merc::MercState {
                    owner,
                    ..Default::default()
                }))
            }
            "owner gone" => {
                n.merc = Some(Box::new(crate::merc::MercState {
                    owner: 4000,
                    ..Default::default()
                }))
            }
            _ => {}
        }
        // the first scan starts the player's scan timer
        for t in [61_000, 121_000] {
            crate::timer::set_for_test(t);
            s.scan_npc_aggro();
        }
        let hated = s.entity.npcs[&npc].combat.hate.contains(id);
        let free = who == "no owner" || who == "owner gone";
        assert_eq!(hated, free, "{who}");
    }
}

/// Client::Attack / NPC::Attack under Divine Aura: a player (not a GM) in reach of a target it faces is told DIVINE_AURA_NO_ATK (after
/// the range, sight and attack checks of the tick) and does not
/// swing, an NPC does not start to fight.
#[tokio::test]
async fn divine_aura_stops_melee() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.0, 6.0, 3.0, 0.0];
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 8.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    c.buffs.divine_aura = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    let out = &s.entity.clients[&id].outbox;
    assert!(!out.iter().any(|(op, _)| *op == OP_Damage));
    assert!(out.iter().any(|(op, p)| *op == OP_SimpleMessage
        && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 12695));
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.combat.target = Some(id);
    n.buffs.divine_aura = true;
    s.npc_melee_tick(npc).await;
    assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
    s.entity.npcs.get_mut(&npc).unwrap().buffs.divine_aura = false;
    s.npc_melee_tick(npc).await;
    assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
}

/// `Client::SetAttackTimer` (attack.cpp:6668-6680) times a common item with damage and delay only when it is of a weapon type
/// (up to large throwing, martial, 2H piercing); any other gives the hand to hand delay. Before, any item with a damage and a
/// delay gave its own.
#[test]
fn an_item_of_no_weapon_type_swings_at_the_fist_delay() {
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    c.combat.auto_attack = true;
    let id = s.entity.add_client(c);
    let mut serials = crate::item_instance::Serials::default();
    // 11: miscellaneous; a 1H slasher (0) for the control
    for (item_type, delay) in [(11, 3500), (45, 2000), (0, 2000)] {
        let item = crate::item_instance::test_item(1, |d| {
            (d.ItemType, d.Damage, d.Delay) = (item_type, 5, 20);
        });
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.items.inv.put_item(
            SLOT_PRIMARY as _,
            crate::item_instance::ItemInstance::new(item, 0, &mut serials),
        );
        s.refresh_client_attack_timers(id);
        let got = s.entity.clients[&id].combat.timers.primary.at_trigger();
        assert_eq!(got, delay, "type {item_type}");
    }
}

/// The off hand timer of a two handed NPC is never started, so it must not count as a swing that is due. Before, such an NPC
/// built the formula snapshot on every pass in reach.
#[test]
fn a_two_handed_npc_between_swings_needs_no_snapshot() {
    crate::timer::set_for_test(1000);
    let data = CombatData::default();
    let t = crate::npc_types::NpcType {
        level: 50,
        ..Default::default()
    };
    let mut n = Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
    n.level = 50;
    n.combat.timers.primary.start(5000);
    assert!(!npc_swings_nothing(&mut n, &data), "an off hand to start");
    n.equipment[13] = Some(crate::item_instance::test_item(1, |d| d.ItemType = 1));
    assert!(npc_swings_nothing(&mut n, &data));
}

/// `Client::Handle_OP_AutoAttack` + `Client::SetAttackTimer` (client_packet.cpp:3537, attack.cpp:6625): `Timer::SetAtTrigger`
/// switches the attack timer on without restarting it, so the first swing comes at once when /autoattack is turned
/// on in a zone the client has been in for more than the 2000 ms the timer was made with (a monk with a fist delay of
/// 3.5 s swings at once, not 3.5 s later), and turning it off and on again does not hurry the next swing: the
/// time left of the last one stays. Found by the combat statistics (the first swing of a fight: C++ 0.05 s,
/// Rust one full delay).
#[tokio::test]
async fn the_first_swing_after_auto_attack_comes_at_once() {
    use crate::client::{ClientState, ConnState};

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 7;
    c.level = 20;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    // ten seconds in the zone
    crate::timer::set_for_test(11_000);
    s.handle_auto_attack(id, &[1, 0, 0, 0]);
    let t = &s.entity.clients[&id].combat.timers.primary;
    assert!(t.enabled());
    assert_eq!(t.remaining(), 0, "due at once");
    // the swing: the next one is a delay away (a monk's fists, 3.5 s at level 20)
    let t = &mut s.entity.clients.get_mut(&id).unwrap().combat.timers.primary;
    assert!(t.check());
    assert!(t.remaining() > 3000, "{}", t.remaining());
    // off and on again 100 ms later: the rest of the delay, not a new one and not none
    crate::timer::set_for_test(11_100);
    s.handle_auto_attack(id, &[0, 0, 0, 0]);
    assert!(!s.entity.clients[&id].combat.timers.primary.enabled());
    s.handle_auto_attack(id, &[1, 0, 0, 0]);
    let left = s.entity.clients[&id].combat.timers.primary.remaining();
    assert!((3000..3500).contains(&left), "{left}");
}

/// `Mob::IsMeleeDisabled` (the flag of Lua `SetDisableMelee`): `Client::Process` does not swing and the NPC's
/// `AI_Process` does not fight while it is on. Before, only the special ability stopped an NPC and nothing
/// stopped a client.
#[tokio::test]
async fn disabled_melee_stops_clients_and_npcs() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.pp.gm = 1;
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    c.combat.melee_disabled = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    assert!(
        !s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_Damage),
        "no swing with melee disabled"
    );
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.melee_disabled = false;
    // client_process.cpp:337: nor while it lies
    c.combat.appearance = crate::npc::EA_DEAD;
    crate::timer::set_for_test(1000 + 2 * delay + 2);
    s.client_melee_tick(id).await;
    let c = s.entity.clients.get_mut(&id).unwrap();
    assert!(!c.outbox.iter().any(|(op, _)| *op == OP_Damage), "lying");
    c.combat.appearance = crate::npc::EA_STANDING;
    s.client_melee_tick(id).await;
    assert!(
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_Damage),
        "and a swing without"
    );
    // the NPC
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.combat.target = Some(id);
    n.combat.melee_disabled = true;
    s.npc_melee_tick(npc).await;
    assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
    s.entity.npcs.get_mut(&npc).unwrap().combat.melee_disabled = false;
    // an NPC a script laid down does not swing either
    s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_DEAD;
    s.npc_melee_tick(npc).await;
    assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
    s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_STANDING;
    s.npc_melee_tick(npc).await;
    assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
    // `Mob::Attack` does not ask (`Mob::DoRiposte` calls it, attack.cpp:5642-5655): a riposte of an NPC with the
    // special ability swings
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        special_abilities: "39,1".into(),
        ..Default::default()
    };
    let still = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    assert!(
        s.single_swing_ex(still, id, SLOT_PRIMARY, true, true)
            .is_some(),
        "a counter swing with melee disabled"
    );
}

/// `Client::Process`: while the ranged timer of a shot runs, `may_use_attacks` is false and the client does not
/// swing; when it has run out the melee goes on. Before, a ranger swung between arrows.
#[tokio::test]
async fn melee_waits_for_the_ranged_timer() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.pp.gm = 1;
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    crate::timer::set_for_test(1000 + delay + 1);
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .combat
        .ranged
        .start(60_000);
    s.client_melee_tick(id).await;
    let swings = |s: &crate::Server| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .count()
    };
    assert_eq!(swings(&s), 0, "the shot's timer is still running");
    s.entity.clients.get_mut(&id).unwrap().combat.ranged.stop();
    s.client_melee_tick(id).await;
    assert!(swings(&s) > 0, "and a swing once it is over");
}

/// `Client::Process`: auto attack with oneself as the target says TRY_ATTACKING_SOMEONE (Chat::TooFarAway) with
/// every primary tick and never swings. Before, it was silent.
#[tokio::test]
async fn auto_attack_on_oneself_says_try_attacking_someone() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.pp.gm = 1;
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    let _npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(id);
    c.combat.auto_attack = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    let out = &s.entity.clients[&id].outbox;
    assert!(out.iter().any(|(op, p)| *op == OP_SimpleMessage
        && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 12696));
    assert!(!out.iter().any(|(op, _)| *op == OP_Damage));
}

#[tokio::test]
async fn client_attack_timer_is_consumed_by_failed_range_check() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.pp.gm = 1;
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 1000,
        current_hp: 1000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [500.0, 500.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    let damage = |s: &mut crate::Server| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .count()
    };

    // Timer ready but target out of range: no swing, message once, timer consumed.
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    assert_eq!(damage(&mut s), 0);
    assert!(!s.entity.clients[&id].outbox.is_empty());
    assert!(s.entity.clients[&id].combat.timers.primary.remaining() > 0);

    // Target steps into range: nothing until the timer is ready again.
    s.entity.npcs.get_mut(&npc).unwrap().position = [1.0, 2.0, 3.0, 0.0];
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.client_melee_tick(id).await;
    assert_eq!(damage(&mut s), 0);

    // Next ready tick: the swing happens.
    crate::timer::set_for_test(1000 + 2 * delay + 2);
    s.client_melee_tick(id).await;
    assert!(damage(&mut s) > 0);
}

/// The Lua mods' melee hooks (LuaMod::CheckHitChance, AvoidDamage, MeleeMitigation, ApplyDamageTable,
/// TryCriticalHit, CommonOutgoingHitSuccess): with IgnoreDefault each swing hits for what the mods made of it.
#[tokio::test]
async fn lua_mods_take_the_melee_hit_over() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 7,
        max_hp: 100_000,
        current_hp: 100_000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    let dir = crate::quest::tests::mods_dir(
        "melee",
        "function CheckHitChance(e) return { IgnoreDefault = true, ReturnValue = true } end
             function AvoidDamage(e) return { IgnoreDefault = true, ReturnValue = false } end
             function MeleeMitigation(e)
               e.hit.damage_done = 50
               return { IgnoreDefault = true, hit = e.hit }
             end
             function ApplyDamageTable(e) return { IgnoreDefault = true } end
             function TryCriticalHit(e) return { IgnoreDefault = true } end
             function CommonOutgoingHitSuccess(e)
               e.hit.damage_done = e.hit.damage_done + e.other:GetLevel()
               return { IgnoreDefault = true, hit = e.hit }
             end",
    );
    crate::quest::tests::start_with_mods(&mut s, &dir);
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    let lost = 100_000 - s.entity.npcs[&npc].current_hp;
    assert!(lost > 0 && lost % 57 == 0, "lost {lost}");
}

/// TryDoubleMeleeRoundEffect (SE 471): at 100 percent the primary hand's rounds run twice a tick.
#[tokio::test]
async fn a_double_melee_round_swings_the_rounds_twice() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    let t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 100_000,
        current_hp: 100_000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.combat.target = Some(npc);
    c.combat.auto_attack = true;
    s.refresh_client_attack_timers(id);
    let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
    // the client's own swings: Damage_Struct source (offset 2) is the client
    let swings = |s: &mut crate::Server| {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, p)| *op == OP_Damage && u16::from_le_bytes([p[2], p[3]]) == id)
            .count();
        c.outbox.clear();
        n
    };
    crate::timer::set_for_test(1000 + delay + 1);
    s.client_melee_tick(id).await;
    let once = swings(&mut s);
    assert!(once > 0);
    assert!(!s.entity.clients[&id].combat.double_melee_round);

    let c = s.entity.clients.get_mut(&id).unwrap();
    c.aa.bonuses.more.double_melee_round = [100, 50];
    crate::timer::set_for_test(1000 + 2 * delay + 2);
    s.client_melee_tick(id).await;
    assert_eq!(swings(&mut s), 2 * once);
    assert!(s.entity.clients[&id].combat.double_melee_round);
}

/// DoubleRiposte (SE 223, 100 percent) on the riposting NPC: a second counter after the first.
#[tokio::test]
async fn a_double_riposte_adds_a_second_counter() {
    use crate::buffs::Buff;
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.rules.set("Combat:UseLiveRiposteMechanics", "true");
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.spawns.random = Box::new(Scripted::default());
    s.zone = Some(z);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.combat.client_action(crate::npc::EA_SITTING);
    c.pp.gm = 1;
    c.current_hp = 500;
    let id = s.entity.add_client(c);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .caps
        .insert((1, 1, skill::RIPOSTE as u8), 10);
    let mut t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    t.combat.min_damage = 1;
    t.combat.max_damage = 2;
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    s.spells.insert_for_test(crate::spell_effects::tests::spell(
        223, 223, 100, 100, false,
    ));
    let row = CharacterBuffs {
        spell_id: 223,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(npc).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(Buff { row, caster: 0 });
    s.melee_swing(id, npc, SLOT_PRIMARY).await;
    let counters = s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_Damage)
        .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
        .filter(|p| p.source == npc && p.target == id)
        .count();
    assert_eq!(counters, 2);
}

/// GiveDoubleRiposte with a skill (SE 224, limit value 30: the Return Kick line of AAs) on the riposting
/// client: a kick after the counter. Without the AA the counter alone.
#[tokio::test]
async fn a_riposte_adds_the_skill_attack_of_the_aa() {
    use crate::aa::AaData;
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::{
        aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
    };
    use std::sync::Arc;

    for with_aa in [false, true] {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.spawns.random = Box::new(Scripted::default());
        z.aa = Arc::new(AaData::from_rows(
            vec![AaAbility {
                id: 10,
                first_rank_id: 100,
                ..Default::default()
            }],
            vec![AaRanks {
                id: 100,
                cost: 1,
                next_id: -1,
                ..Default::default()
            }],
            vec![AaRankEffects {
                rank_id: 100,
                slot: 1,
                effect_id: 224,
                base1: 100,
                base2: crate::special_attacks::sk::KICK as i32,
            }],
            vec![],
        ));
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.current_hp = 500;
        if with_aa {
            c.aa.ranks.insert(10, (1, 0));
        }
        let id = s.entity.add_client(c);
        let max_level = s.rules.i("Character:MaxLevel") as u8;
        let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
        caps.insert((1, 1, skill::RIPOSTE as u8), 10);
        // (`CanHaveSkill` reads the cap at `Character:MaxLevel`)
        caps.insert((1, max_level, skill::RIPOSTE as u8), 10);
        caps.insert((1, 1, crate::special_attacks::sk::KICK as u8), 10);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.pp.skills[skill::RIPOSTE] = 10;
        c.pp.skills[crate::special_attacks::sk::KICK] = 10;
        let mut t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        t.combat.min_damage = 1;
        t.combat.max_damage = 2;
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        s.melee_swing(npc, id, SLOT_PRIMARY).await;
        let hits: Vec<u8> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
            .filter(|p| p.source == id && p.target == npc)
            .map(|p| p.r#type)
            .collect();
        assert_eq!(hits.len(), 1 + usize::from(with_aa), "{with_aa}: {hits:?}");
    }
}

#[tokio::test]
async fn npc_riposte_lands_before_riposted_swing_and_respects_invul_not_gm() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.rules.set("Combat:UseLiveRiposteMechanics", "true");
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.spawns.random = Box::new(Scripted::default());
    s.zone = Some(z);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 1;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = [1.1, 6.0, 3.0, 256.0];
    c.combat.client_action(crate::npc::EA_SITTING);
    c.pp.gm = 1;
    c.current_hp = 50;
    let id = s.entity.add_client(c);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .caps
        .insert((1, 1, skill::RIPOSTE as u8), 10);
    let mut t = NpcType {
        class_: 1,
        level: 1,
        max_hp: 10,
        current_hp: 10,
        ..Default::default()
    };
    t.combat.min_damage = 1;
    t.combat.max_damage = 2;
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
    s.melee_swing(id, npc, SLOT_PRIMARY).await;
    let c = &s.entity.clients[&id];
    assert!(c.combat_hp() < 50);
    let hits: Vec<_> = c
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_Damage)
        .map(|(_, packet)| {
            let packet = pod::read::<CombatDamage_Struct>(packet).unwrap();
            (
                packet.source,
                packet.target,
                i64::from(packet.damage as i32),
            )
        })
        .collect();
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].0, hits[0].1), (npc, id));
    assert!(hits[0].2 > 0);
    assert_eq!(hits[1], (id, npc, DMG_RIPOSTED));

    let c = s.entity.clients.get_mut(&id).unwrap();
    let hp = c.combat_hp();
    c.gminvul = true;
    c.outbox.clear();
    s.melee_swing(npc, id, SLOT_PRIMARY).await;
    let c = &s.entity.clients[&id];
    assert_eq!(c.combat_hp(), hp);
    let packet = &c.outbox.iter().find(|(op, _)| *op == OP_Damage).unwrap().1;
    let hit = pod::read::<CombatDamage_Struct>(packet).unwrap();
    assert_eq!(i64::from(hit.damage as i32), DMG_INVULNERABLE);
}

/// `Mob::DoRiposte`: a riposter that is not facing the attacker does not counter and is told "You cannot see your target."
/// (CANT_SEE_TARGET, attack.cpp:5650-5653); one that faces it counters and hears nothing.
#[tokio::test]
async fn a_riposter_that_does_not_face_the_attacker_is_told_it_cannot_see() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    let mut outcomes = vec![];
    for heading in [256.0_f32, 150.0, 180.0, 330.0, 360.0, 100.0, 400.0, 0.0] {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.spawns.random = Box::new(Scripted::default());
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, heading];
        c.combat.client_action(crate::npc::EA_STANDING);
        c.pp.skills[skill::RIPOSTE] = 250;
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 1, skill::RIPOSTE as u8), 10);
        // (`CanHaveSkill` reads the cap at `Character:MaxLevel`)
        let max_level = s.rules.i("Character:MaxLevel") as u8;
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, max_level, skill::RIPOSTE as u8), 10);
        let mut t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 10,
            current_hp: 10,
            ..Default::default()
        };
        t.combat.min_damage = 1;
        t.combat.max_damage = 2;
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        s.melee_swing(npc, id, SLOT_PRIMARY).await;
        let c = &s.entity.clients[&id];
        let countered = c.outbox.iter().any(|(op, p)| {
            *op == OP_Damage
                && pod::read::<CombatDamage_Struct>(p)
                    .is_ok_and(|d| d.source == id && i64::from(d.damage as i32) > 0)
        });
        let told = c.outbox.iter().any(|(op, p)| {
            *op == eq_rof2::ops::OP_SimpleMessage
                && p.len() >= 4
                && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 108
        });
        assert!(
            !(countered && told),
            "heading {heading}: countered and told"
        );
        outcomes.push((countered, told));
    }
    // facing: it counters and hears nothing; in front but not facing: no counter and the message
    assert!(outcomes.contains(&(true, false)), "{outcomes:?}");
    assert!(outcomes.contains(&(false, true)), "{outcomes:?}");
}

/// `Mob::AI_Process` ends at `if (IsCasting()) return;` (mob_ai.cpp:973): an NPC in the middle of a cast does not swing and does
/// not walk after its target; the same NPC with no cast does both.
#[tokio::test]
async fn an_npc_in_the_middle_of_a_cast_neither_swings_nor_pursues() {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    use std::sync::Arc;
    for casting in [false, true] {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 60.0, 3.0, 0.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            runspeed: 1.25,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 6.0, 3.0, 0.0], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(id, 10, 0);
        n.combat.target = Some(id);
        if casting {
            n.mob.casting.active = Some(crate::spells::Cast::npc(
                Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
                id,
                30_000,
                0,
                0,
            ));
        }
        for step in 0..4u32 {
            crate::timer::set_for_test(1000 + step * 1500);
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.ai_think_timer.trigger();
            n.ai_movement_timer.trigger();
            s.npc_process_all().await;
        }
        // (a walk toward the target is queued as movement commands)
        let pursued = !s.entity.npcs[&npc].mv.commands.is_empty();
        assert_eq!(pursued, !casting, "pursuit, casting {casting}");
        // next to the target: the swings
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.position = [1.0, 59.0, 3.0, 0.0];
        n.combat.timers.primary.disable();
        s.npc_melee_tick(npc).await;
        assert_eq!(
            s.entity.npcs[&npc].combat.timers.primary.enabled(),
            !casting,
            "the swings, casting {casting}"
        );
    }
}

/// `GetWeaponDamage(Mob*, const ItemData*)` against a mob that is melee immune except to magic (attack.cpp:1126-1160): an NPC
/// below `Combat:NPCAttackMagicLevel` does nothing to it, unless it has MagicalAttack or wields a magic weapon.
#[tokio::test]
async fn a_low_level_npc_does_nothing_to_a_mob_that_is_immune_except_to_magic() {
    // (level, MagicalAttack, a magic item as (slot, item type, damage), hurts): a magic weapon with damage, or a piece of armor,
    // counts; a magic item with no damage, or a magic shield in the off hand, does not (attack.cpp:1136-1146)
    for (level, ability, weapon, hurts) in [
        (5, false, None, false),
        (5, true, None, true),
        (5, false, Some((SLOT_PRIMARY, 0, 5)), true),
        (5, false, Some((SLOT_PRIMARY, 0, 0)), false),
        (5, false, Some((SLOT_SECONDARY, 8, 0)), false),
        (5, false, Some((SLOT_PRIMARY, 10, 0)), true),
        (10, false, None, true),
    ] {
        let (mut s, _client, victim) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let v = s.entity.npcs.get_mut(&victim).unwrap();
        v.ai.special[23] = 1;
        let mut vt = (*v.npc_type).clone();
        vt.special_abilities = "23,1".into();
        v.npc_type = std::sync::Arc::new(vt);
        let mut t = crate::npc_types::NpcType {
            level,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        t.combat.min_damage = 5;
        t.combat.max_damage = 10;
        let mut n = Npc::new(std::sync::Arc::new(t), 0, [1.0, 0.0, 0.0, 0.0], None);
        n.ai.special[crate::special_attacks::spec::MAGICAL_ATTACK] = i32::from(ability);
        if let Some((slot, item_type, damage)) = weapon {
            let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            item.ItemType = item_type;
            item.Magic = 1;
            item.Damage = damage;
            item.Delay = 30;
            n.equipment[slot as usize] = Some(std::sync::Arc::new(item));
        }
        let attacker = s.add_npc(n);
        // (a swing can miss: the best of many)
        let damage = (0..60)
            .filter_map(|_| s.single_swing(attacker, victim, SLOT_PRIMARY, false))
            .map(|(h, _)| h.damage_done)
            .max()
            .unwrap_or(0);
        assert_eq!(
            damage > 0,
            hurts,
            "level {level} MagicalAttack {ability} magic item {weapon:?}: {damage}"
        );
    }
}

/// Bare hands of a monk or beastlord of level 30 are magic (attack.cpp:1284), asked through `has_class` as
/// the other class gates are. Before, the swing read the stored class and did a magic-only target nothing.
#[tokio::test]
async fn a_client_of_level_30_with_the_monk_class_hurts_a_magic_only_target_bare_handed() {
    for (mask, level, hurts) in [
        (0, 30, false),
        (1 << class::WARRIOR | 1 << class::MONK, 29, false),
        (1 << class::WARRIOR | 1 << class::MONK, 30, true),
        (1 << class::WARRIOR | 1 << class::BEASTLORD, 30, true),
    ] {
        let (mut s, client, victim) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let v = s.entity.npcs.get_mut(&victim).unwrap();
        let mut vt = (*v.npc_type).clone();
        vt.special_abilities = "23,1".into();
        v.npc_type = std::sync::Arc::new(vt);
        let c = s.entity.clients.get_mut(&client).unwrap();
        (c.class_, c.class_mask, c.level) = (class::WARRIOR, mask, level);
        c.pp.skills[skill::HAND_TO_HAND] = 100;
        let full = s.entity.npcs[&victim].current_hp;
        // (a swing can miss: many of them)
        for _ in 0..60 {
            s.melee_swing(client, victim, SLOT_PRIMARY).await;
        }
        // (a dead one leaves the list)
        let hp = s.entity.npcs.get(&victim).map_or(0, |n| n.current_hp);
        assert_eq!(
            hp < full,
            hurts,
            "mask {mask:#x} level {level}: {hp}/{full}"
        );
    }
}

/// Empty fists dual wield for a client with the monk class (`CanThisClassDualWield`, mob.cpp:4653-4655).
/// Before, only the stored class counted.
#[test]
fn a_client_with_the_monk_class_dual_wields_empty_fists() {
    let (mut c, rules) = warrior_with(0, 0);
    c.class_ = class::WARRIOR;
    c.pp.skills[skill::DUAL_WIELD] = 50;
    let mut db = CombatData::default();
    let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    db.caps
        .insert((class::WARRIOR, max, skill::DUAL_WIELD as u8), 200);
    assert!(!can_dual_wield(&c, &db, &rules), "a warrior");
    c.class_mask = 1 << class::WARRIOR | 1 << class::MONK;
    assert!(can_dual_wield(&c, &db, &rules), "and a monk");
}

/// `Mob::Attack` for a bot (attack.cpp:1564-1700, bot.cpp:5800 `Bot::SetAttackTimer`): a bot swings with the
/// weapon in its hand, with its delay and damage, not with an NPC type's (a bot's has none); with nothing
/// that swings in the hand it does not swing. The other results of this module (clients and NPCs) are the
/// proof that the shared path is unchanged for them.
#[tokio::test]
async fn a_bot_swings_with_the_delay_and_damage_of_its_weapon() {
    use crate::bot::spawn::bot_from_data;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::bot_data::BotData;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let row = BotData {
        bot_id: 7,
        owner_id: 42,
        name: "Warbot".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 500,
        ..Default::default()
    };
    let mut bot = bot_from_data(&row, None);
    bot.position = [1.0, 2.0, 3.0, 0.0];
    let id = s.add_bot(bot);
    let t = NpcType {
        class_: 1,
        level: 20,
        max_hp: 100_000,
        current_hp: 100_000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.5, 2.0, 3.0, 0.0], None));
    // no weapon in the hand: hand to hand (a warrior's fists)
    // a long sword: delay 30 (3 s), damage 20
    let mut sword: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    sword.ID = 1001;
    sword.ItemClass = 0;
    sword.ItemType = 0;
    sword.Damage = 20;
    sword.Delay = 30;
    sword.Slots = 0xffff_ffff;
    sword.Classes = 0xffff;
    sword.Races = 0xffff;
    s.entity.npcs.get_mut(&id).unwrap().equipment[13] = Some(Arc::new(sword));
    {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.combat.target = Some(npc);
        n.combat.hate.add(npc, 1, 1);
        let b = n.bot.as_deref_mut().unwrap();
        b.owner = Some(1);
        // GetDefaultBotBaseSetting: a melee class never stops meleeing (255)
        b.base_settings.stop_melee_level = 255;
        // the AI step reached the swings
        b.process.melee_ok = true;
    }
    crate::timer::set_for_test(1001);
    s.npc_melee_tick(id).await;
    let n = &s.entity.npcs[&id];
    let delay = n.combat.timers.primary.duration();
    assert_eq!(delay, 3000, "the sword's delay of 30 tenths of a second");
    let hp0 = s.entity.npcs[&npc].current_hp;
    for i in 0..60 {
        crate::timer::set_for_test(10_000 + i);
        s.melee_swing(id, npc, SLOT_PRIMARY).await;
    }
    assert!(
        s.entity.npcs[&npc].current_hp < hp0,
        "the bot hurt its target with the sword (an NPC type with no damage deals none)"
    );
    // a hand that holds something that is no weapon (a shield) does not swing, and never with an NPC's damage
    let mut shield: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    shield.ID = 1002;
    shield.ItemType = 8;
    shield.Slots = 0xffff_ffff;
    s.entity.npcs.get_mut(&id).unwrap().equipment[14] = Some(Arc::new(shield));
    assert!(s.single_swing(id, npc, SLOT_SECONDARY, false).is_none());
}

/// bot.cpp:2455: a bot swings only where its AI step allowed it (`melee_ok`).
#[tokio::test]
async fn a_bot_swings_only_where_the_ai_step_allows() {
    use crate::bot::spawn::bot_from_data;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::bot_data::BotData;
    use std::sync::Arc;

    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    crate::timer::set_for_test(1000);
    let row = BotData {
        bot_id: 7,
        owner_id: 42,
        name: "Warbot".into(),
        race: 1,
        class_: 1,
        level: 20,
        hp: 500,
        ..Default::default()
    };
    let mut bot = bot_from_data(&row, None);
    bot.position = [1.0, 2.0, 3.0, 0.0];
    let id = s.add_bot(bot);
    let t = NpcType {
        class_: 1,
        level: 20,
        max_hp: 100_000,
        current_hp: 100_000,
        ..Default::default()
    };
    let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.5, 2.0, 3.0, 0.0], None));
    let set = |s: &mut crate::Server, ranged: bool, stop: u8| {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.combat.target = Some(npc);
        n.combat.hate.add(npc, 1, 1);
        let b = n.bot.as_deref_mut().unwrap();
        b.owner = Some(1);
        b.base_settings.ranged = ranged;
        b.base_settings.stop_melee_level = stop;
    };
    set(&mut s, false, 255);
    s.npc_melee_tick(id).await;
    assert!(
        !s.entity.npcs[&id].combat.timers.primary.enabled(),
        "the AI step has not allowed the swings"
    );
    s.entity
        .npcs
        .get_mut(&id)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .process
        .melee_ok = true;
    s.npc_melee_tick(id).await;
    assert!(s.entity.npcs[&id].combat.timers.primary.enabled());
}

/// attack.cpp:1265-1307: the recommended level penalty is a client's; bot.cpp:5808 and attack.cpp:1612: a bow in a
/// bot's hand swings on hand to hand (it is no cancelled swing); the monk epic and gloves count for clients only.
#[test]
fn the_client_only_weapon_rules_do_not_reach_a_bot() {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut it: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    it.ID = 3001;
    it.Damage = 40;
    it.Delay = 30;
    it.RecLevel = 40;
    let w = ItemInstance::new(
        std::sync::Arc::new(it),
        1,
        &mut crate::item_instance::Serials::default(),
    );
    assert_eq!(
        s.weapon_raw_damage(&w, 20, true, false),
        40,
        "a bot takes no penalty"
    );
    assert!(
        s.weapon_raw_damage(&w, 20, true, true) < 40,
        "a client does"
    );
    assert_eq!(weapon_skill(5), skill::HAND_TO_HAND);
}

/// `HateList::GetMobWithMostHateOnList` (hate_list.cpp:348-545), one rule at a time. `hate` is the list of the center
/// in order: (name of the entry, its hate, a buff of it: "mez", "sanctuary", "flee" (the flee at low HP; NPCs only) or none).
fn hate_top(smart: bool, hate: &[(&str, i64, &str)], npcs: &[(&str, i64, &str)]) -> Option<String> {
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.rules
        .set("Aggro:SmartAggroList", if smart { "true" } else { "false" });
    // (no melee range rule: every mob stands on the same spot here)
    s.rules.set("Aggro:MeleeRangeAggroMod", "0");
    let mut ids = HashMap::new();
    let mut center = Npc::new(std::sync::Arc::new(NpcType::default()), 0, [0.0; 4], None);
    center.max_hp = 100;
    center.current_hp = 100;
    let center = s.add_npc(center);
    let mut add = |s: &mut crate::Server, name: &str, client: bool, buff: &str| {
        let id = if client {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = if buff == "ld" {
                ClientState::LinkDead
            } else {
                ClientState::Connected
            };
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.current_hp = 100;
            c.max_hp = 100;
            c.buffs.mezzed = buff == "mez";
            c.buffs.stats.more.sanctuary = buff == "sanctuary";
            s.entity.add_client(c)
        } else {
            let mut n = Npc::new(std::sync::Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.max_hp = 100;
            n.current_hp = 100;
            n.spawned = true;
            n.buffs.mezzed = buff == "mez";
            n.buffs.stats.more.sanctuary = buff == "sanctuary";
            n.ai.flee_mode = buff == "flee";
            s.add_npc(n)
        };
        ids.insert(id, name.to_string());
        id
    };
    let mut entries = vec![];
    for (name, h, buff) in hate {
        entries.push((add(&mut s, name, true, buff), *h));
    }
    for (name, h, buff) in npcs {
        entries.push((add(&mut s, name, false, buff), *h));
    }
    let list = &mut s.entity.npcs.get_mut(&center).unwrap().combat.hate;
    for (id, h) in entries {
        list.add(id, h, 0);
    }
    s.mob_with_most_hate(center, HateFilter::All, true)
        .map(|id| ids[&id].clone())
}

/// A script's hate top takes a linkdead client: `GetMobWithMostHateOnList` does not ask. Before, it was passed
/// over.
#[test]
fn a_scripts_hate_top_may_be_linkdead() {
    for smart in [true, false] {
        assert_eq!(
            hate_top(smart, &[("Gone", 500, "ld"), ("Zed", 10, "")], &[]).as_deref(),
            Some("Gone")
        );
    }
}

/// Sanctuary, divine aura, mez and fear apply to every mob on the list, an NPC too (hate_list.cpp:405-425).
#[test]
fn a_mezzed_npc_on_the_hate_list_loses_to_an_ordinary_entry() {
    assert_eq!(
        hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "mez")]).as_deref(),
        Some("Zed")
    );
    assert_eq!(
        hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "")]).as_deref(),
        Some("Pet")
    );
    // the flee at low HP is `IsFeared()` too
    assert_eq!(
        hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "flee")]).as_deref(),
        Some("Zed")
    );
}

/// Without `Aggro:SmartAggroList` the plain top counts (hate_list.cpp:513-545): no weights, a mezzed entry is not passed over.
#[test]
fn without_the_smart_list_the_plain_hate_top_is_taken() {
    assert_eq!(
        hate_top(false, &[("Zed", 10, ""), ("Hero", 300, "mez")], &[]).as_deref(),
        Some("Hero")
    );
    assert_eq!(
        hate_top(true, &[("Zed", 10, ""), ("Hero", 300, "mez")], &[]).as_deref(),
        Some("Zed")
    );
}

/// Sanctuary, mez, fear and divine aura only take the top while nothing was taken yet (`hate == -1`): a sanctuary entry
/// that comes after a mezzed one does not replace it.
#[test]
fn sanctuary_only_takes_the_top_when_nothing_was_taken() {
    assert_eq!(
        hate_top(true, &[("Hero", 300, "mez"), ("Zed", 10, "sanctuary")], &[]).as_deref(),
        Some("Hero")
    );
    assert_eq!(
        hate_top(true, &[("Zed", 10, "sanctuary"), ("Hero", 300, "mez")], &[]).as_deref(),
        Some("Zed")
    );
}
