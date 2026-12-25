use super::*;

/// `Mob::AI_Process` returns before the tether and the leash while the NPC runs (mob_ai.cpp:992-1018), and
/// under divine aura (mob_ai.cpp:1115). Before, a fleeing leashed NPC snapped home and healed.
#[tokio::test]
async fn a_fleeing_or_divine_aura_npc_is_not_leashed() {
    let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "32,1,10".into();
    n.combat.hate.add(client, 10, 0);
    n.combat.target = Some(client);
    n.position = [100.0, 100.0, 1.0, 0.0];
    n.ai.currently_fleeing = true;
    let here = |s: &crate::Server| s.entity.npcs[&npc].position[0];
    s.npc_engaged_upkeep(npc);
    assert_eq!(here(&s), 100.0, "running");
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.ai.currently_fleeing = false;
    n.buffs.divine_aura = true;
    s.npc_engaged_upkeep(npc);
    assert_eq!(here(&s), 100.0, "divine aura");
    // a rooted runner is still in the engaged code
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    n.buffs.divine_aura = false;
    n.ai.currently_fleeing = true;
    n.buffs.rooted = true;
    s.npc_engaged_upkeep(npc);
    assert_eq!(here(&s), 1.0);
}

fn rules() -> Rules {
    Rules::default()
}

#[test]
fn base_damage_matches_the_cpp_formulas() {
    let r = rules();
    let mut d = DamageSource {
        level: 50,
        skill_level: 100,
        is_client: true,
        primary: true,
        feet_ac: 50,
        bash_ac: Some(100),
        backstab_base: Some(20),
        ..Default::default()
    };
    // kick: 3 + (skill 100 / 10 = 10 + boots 50 / 25 = 2) = 15, plus 1 at skill 75
    assert_eq!(base_skill_damage(&r, sk::KICK, &d), 3 + 1 + 12);
    // flying kick: 25 + int(min(50 / 25, 100 / 9) + 100 / 9)
    assert_eq!(
        base_skill_damage(&r, sk::FLYING_KICK, &d),
        25 + (2.0f32 + 100.0 / 9.0) as i64
    );
    // bash: 2 + int(min(100 / 25, 10) + 10); no shield or two-hander bashes for 0
    assert_eq!(base_skill_damage(&r, sk::BASH, &d), 2 + 14);
    d.bash_ac = None;
    assert_eq!(base_skill_damage(&r, sk::BASH, &d), 0);
    // tiger claw gets +1 at skill 25, 75 (not at 125)
    assert_eq!(base_skill_damage(&r, sk::TIGER_CLAW, &d), 4 + 2);
    // frenzy with a primary: 10 + (50 - 15) capped at 23 -> 23 (the cap is on the sum)
    assert_eq!(base_skill_damage(&r, sk::FRENZY, &d), 23);
    // backstab: int(20 * (100 * 0.02 + 2)) = 80; without a piercer the base is 3
    assert_eq!(base_skill_damage(&r, sk::BACKSTAB, &d), 80);
    d.backstab_base = None;
    assert_eq!(base_skill_damage(&r, sk::BACKSTAB, &d), 12);
    // an NPC backstabs for round((max - min) / 1.9) at a third of the skill bonus
    let n = DamageSource {
        level: 40,
        skill_level: 150,
        npc_damage: Some((10, 48)),
        ..Default::default()
    };
    assert_eq!(
        base_skill_damage(&r, sk::BACKSTAB, &n),
        (20.0f32 * (150.0 * 0.02 / 3.0 + 2.0)) as i64
    );
    assert_eq!(base_skill_damage(&r, 1, &n), 0);
}

#[test]
fn range_mod_steps_with_the_larger_size() {
    assert_eq!(range_size_mod(5.0, 6.0), 20.0);
    assert_eq!(range_size_mod(12.0, 3.0), 20.0 + 8.0 + 2.0);
    assert_eq!(range_size_mod(15.0, 9.0), 44.0);
    assert_eq!(range_size_mod(30.0, 9.0), 77.0);
}

#[test]
fn skill_up_chance_decays_with_skill_and_floors_at_the_minimum() {
    let r = rules();
    // (25 - 2 + 10) * 0.99^0 + 2 = 35 at skill 0, scaled by SkillUpModifier 100
    assert!((skill_up_chance(&r, 0, 10) - 35.0).abs() < 1e-9);
    assert!(skill_up_chance(&r, 200, 10) < skill_up_chance(&r, 50, 10));
    // a modifier low enough to sit at or under the minimum uses the minimum
    assert_eq!(skill_up_chance(&r, 100, -40), 2.0);
}

#[test]
fn damage_packet_types_follow_the_skill_damage_table() {
    use crate::combat::damage_type;
    assert_eq!(damage_type(skill::ONE_HAND_SLASHING), 1);
    assert_eq!(damage_type(sk::KICK), 30);
    assert_eq!(damage_type(sk::ROUND_KICK), 30);
    assert_eq!(damage_type(sk::BASH), 10);
    assert_eq!(damage_type(sk::BACKSTAB), 8);
    assert_eq!(damage_type(sk::ARCHERY), 7);
    assert_eq!(damage_type(sk::TIGER_CLAW), 23);
    assert_eq!(damage_type(skill::TWO_HAND_PIERCING), 36);
    assert_eq!(damage_type(skill::HAND_TO_HAND), 4);
    // outside 0..=77 the packet says hand to hand
    assert_eq!(damage_type(90), 4);
}

#[test]
fn rampage_params_become_attack_options() {
    let p = [20, 3, 150, 40, 0, 0, 0, 0, 0];
    let flurry = extra_options(&p, true, Special::None);
    assert_eq!(flurry.damage_percent, 1.5);
    assert_eq!(flurry.damage_flat, 40);
    assert_eq!(flurry.spec_mod, 0);
    let rampage = extra_options(&p, false, Special::Rampage);
    assert_eq!(rampage.damage_percent, 1.0);
    assert_eq!(rampage.spec_mod, 150);
    assert_eq!(rampage.packet_special(), 2);
    assert_eq!(
        extra_options(&p, false, Special::AreaRampage).packet_special(),
        1
    ); // no armor penetration: MeleeMitigation gets no options
    assert_eq!(flurry.armor_pen(), None);
    // parameters 4 and 5: the armor penetration MeleeMitigation reads
    let pen = extra_options(&[20, 3, 0, 0, 25, 10, 0, 0, 0], true, Special::None);
    assert_eq!(
        pen.armor_pen(),
        Some(eq_formulas::combat::ArmorPen {
            armor_pen_percent: 0.25,
            armor_pen_flat: 10
        })
    );
}

/// GetItemBaneDamageBody/Race(.., true) and GetItemRequired/RecommendedLevel(true): a weapon's augments add
/// their bane damage and raise its level requirements.
#[test]
fn augments_add_bane_damage_and_raise_the_weapon_levels() {
    let mut ids = Serials::default();
    let sword = test_item(1001, |d| {
        d.BaneDmgBody = 3;
        d.BaneDmgAmt = 10;
        d.ReqLevel = 20;
        d.RecLevel = 30;
    });
    let aug = test_item(1002, |d| {
        d.BaneDmgBody = 3;
        d.BaneDmgAmt = 5;
        d.BaneDmgRace = 7;
        d.BaneDmgRaceAmt = 4;
        d.ReqLevel = 40;
        d.RecLevel = 25;
    });
    let mut inst = ItemInstance::new(sword, 0, &mut ids);
    inst.put_augment(0, ItemInstance::new(aug, 0, &mut ids));
    let w = view_of(&inst, 1, 1, 0);
    assert_eq!((w.req_level, w.rec_level), (40, 30));
    let mut m = eq_formulas::Mob {
        bodytype: 3,
        race: 7,
        ..Default::default()
    };
    assert_eq!(Server::bane_damage(&w, &m), 19);
    m.race = 1;
    assert_eq!(Server::bane_damage(&w, &m), 15);
}

/// Lord Inquisitor Seru's second phase has "melee immune except bane" (special 22, race 236, bodytype 16). Against him
/// `GetWeaponDamage` (attack.cpp:1179) gives a plain bow and a plain arrow 0, so a shot with both is DMG_INVULNERABLE
/// (special_attacks.cpp:1091-1127), but the Yttrium-Imbued Oak Bow (item 9243: bane damage 10 against race 236) alone
/// is enough: the arrow's 0 changes nothing. A thrown item with bane damage hurts him, a plain one does not.
#[test]
fn a_yttrium_bow_and_a_thrown_bane_item_hurt_a_target_that_only_bane_hurts() {
    let mut s = server_with_zone(&[]);
    let me = add_client(&mut s, 1, 65, [0.0; 4]);
    let seru = add_npc(&mut s, 66, 1_000_000, "22,1", [5.0, 0.0, 0.0, 0.0]);
    {
        let n = s.entity.npcs.get_mut(&seru).unwrap();
        n.race = 236;
        n.bodytype = 16;
    }
    let d = s.fighter(seru).unwrap();
    let mut ids = Serials::default();
    let mut view = |s: &mut Server, id: u32, f: &dyn Fn(&mut crate::item_data::ItemData)| {
        let item = test_item(id, |d| {
            d.Damage = 30;
            d.Delay = 35;
            d.Magic = 1;
            d.Slots = 0xffff_ffff;
            d.Races = 0xffff;
            d.Classes = 0xffff;
            f(d);
        });
        let _ = &s;
        view_of(&ItemInstance::new(item, 0, &mut ids), 1, 1, 0)
    };
    let bow_plain = view(&mut s, 9000, &|d| d.ItemType = 5);
    let bow_yttrium = view(&mut s, 9243, &|d| {
        d.ItemType = 5;
        d.BaneDmgRace = 236;
        d.BaneDmgRaceAmt = 10;
    });
    let arrow = view(&mut s, 9001, &|d| {
        d.ItemType = 27;
        d.Damage = 8;
        d.Delay = 0;
    });
    let thrown_bane = view(&mut s, 9002, &|d| {
        d.ItemType = 11;
        d.BaneDmgRace = 236;
        d.BaneDmgRaceAmt = 7;
    });
    let thrown_plain = view(&mut s, 9003, &|d| d.ItemType = 11);
    let dmg = |s: &mut Server, w: &ItemView| s.weapon_damage_rolled(me, &d, Some(w), false);
    // plain bow and arrow: nothing from either, the shot is invulnerable
    assert_eq!(dmg(&mut s, &bow_plain), 0);
    assert_eq!(dmg(&mut s, &arrow), 0);
    // the Yttrium bow: its damage and its bane (30 + 10), whatever the arrow gives
    assert_eq!(dmg(&mut s, &bow_yttrium), 40);
    // thrown items
    assert_eq!(dmg(&mut s, &thrown_plain), 0);
    assert_eq!(dmg(&mut s, &thrown_bane), 37);
}

/// special_attacks.cpp:238: against a target that only bane hurts (special 22) a kick is DMG_INVULNERABLE whatever
/// the foot wears, but a backstab (`skill != SkillBackstab`) goes on: with a piercer that has bane damage against the
/// target it hurts, with a plain one it never starts (`GetWeaponDamage` is 0).
#[tokio::test]
async fn against_a_bane_only_target_a_kick_is_invulnerable_and_a_bane_backstab_hurts() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::ROGUE, 50, NEAR);
    let k = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, k, sk::KICK, 100, 200);
    give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
    let n = add_npc(&mut s, 50, 100_000, "22,1", npc_at(2.0, 0.0));
    s.entity.npcs.get_mut(&n).unwrap().race = 236;
    let from = Body::from(&s.entity.clients[&c]);
    let behind_heading = [0.0f32, 256.0]
        .into_iter()
        .find(|&h| {
            let mut to = Body::from(&s.entity.npcs[&n]);
            to.pos[3] = h;
            behind(from, to)
        })
        .expect("one of the two headings is behind");
    s.entity.npcs.get_mut(&n).unwrap().position[3] = behind_heading;
    target(&mut s, c, n);
    let wield = |s: &mut Server, bane: bool| {
        give_item(s, c, invslot::slotPrimary, 1, |d| {
            d.ItemType = ITEM_1H_PIERCING;
            d.Damage = 10;
            d.BackstabDmg = 20;
            d.Delay = 20;
            if bane {
                d.BaneDmgRace = 236;
                d.BaneDmgRaceAmt = 6;
            }
        });
    };
    // the kick: invulnerable
    target(&mut s, k, n);
    s.op_combat_ability(k, u32::from(n), 100, sk::KICK).await;
    let kick = damage_packets(&mut s, k)
        .into_iter()
        .find(|h| h.source == k)
        .expect("the kick");
    assert_eq!({ kick.damage } as i32, -5, "DMG_INVULNERABLE");
    // a plain piercer: no backstab at all
    clear(&mut s, c);
    crate::timer::set_for_test(20_000);
    wield(&mut s, false);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    assert!(
        damage_packets(&mut s, c)
            .iter()
            .all(|h| h.source != c || h.r#type != 8),
        "no backstab with a plain weapon"
    );
    // a bane piercer: the backstab hurts
    clear(&mut s, c);
    crate::timer::set_for_test(40_000);
    wield(&mut s, true);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    let stab = damage_packets(&mut s, c)
        .into_iter()
        .find(|h| h.source == c && h.r#type == 8)
        .expect("the backstab");
    assert!({ stab.damage } as i32 > 0, "the backstab hurts: {}", {
        stab.damage
    });
}

/// The whole shot (`DoArcheryAttackDmg`, special_attacks.cpp:1091-1127) at Seru: a plain bow and arrow is DMG_INVULNERABLE, the
/// Yttrium-Imbued Oak Bow (bane damage against race 236) hurts. Ranged hits go through `DoAttack`, not
/// `DoSpecialAttackDamage`, so special 22 does not make the shot invulnerable by itself.
#[tokio::test]
async fn a_shot_at_a_bane_only_target_hurts_only_with_a_bane_bow() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::RANGER, 65, NEAR);
    give_skill(&mut s, c, sk::ARCHERY, 200, 240);
    let n = add_npc(&mut s, 66, 1_000_000, "22,1", npc_at(5.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().race = 236;
    s.entity.npcs.get_mut(&n).unwrap().bodytype = 16;
    target(&mut s, c, n);
    let mut ids = Serials::default();
    let mut view = |id: u32, f: &dyn Fn(&mut crate::item_data::ItemData)| {
        let item = test_item(id, |d| {
            d.Magic = 1;
            d.Slots = 0xffff_ffff;
            d.Races = 0xffff;
            d.Classes = 0xffff;
            f(d);
        });
        view_of(&ItemInstance::new(item, 0, &mut ids), 1, class::RANGER, 0)
    };
    let plain = view(9000, &|d| {
        d.ItemType = 5;
        d.Damage = 30;
        d.Delay = 35;
    });
    let yttrium = view(9243, &|d| {
        d.ItemType = 5;
        d.Damage = 30;
        d.Delay = 35;
        d.BaneDmgRace = 236;
        d.BaneDmgRaceAmt = 10;
    });
    let arrow = view(9001, &|d| {
        d.ItemType = 27;
        d.Damage = 8;
    });
    async fn shot(s: &mut Server, c: u16, n: u16, bow: &ItemView, arrow: &ItemView) -> Vec<i32> {
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.do_archery_attack_damage(c, n, bow, arrow, 21).await;
        super::tests::damage_packets(s, c)
            .into_iter()
            .filter(|h| h.source == c)
            .map(|h| { h.damage } as i32)
            .collect()
    }
    let none = shot(&mut s, c, n, &plain, &arrow).await;
    assert!(
        none.iter().all(|&d| d == -5),
        "a plain shot is invulnerable: {none:?}"
    );
    let mut landed = false;
    for _ in 0..60 {
        crate::timer::set_for_test(10_000);
        if shot(&mut s, c, n, &yttrium, &arrow)
            .await
            .iter()
            .any(|&d| d > 0)
        {
            landed = true;
            break;
        }
    }
    assert!(landed, "the Yttrium bow hurts him");
}

// ---- fixtures -------------------------------------------------------------------------

use crate::client::{ClientState, ConnState};
use crate::item_instance::{Serials, test_item};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::random::Scripted;
use eq_rof2::structs::emu::CombatDamage_Struct;
use std::sync::Arc;

fn server_with_zone(values: &[f64]) -> Server {
    let (mut s, _rx) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    z.spawns.random = Box::new(Scripted::new(values));
    s.zone = Some(z);
    // the tests below see the damage at once; the shot that flies has its own test
    s.rules.set("Combat:ProjectileDmgOnImpact", "false");
    crate::timer::set_for_test(10_000);
    s
}

fn add_client(s: &mut Server, class_: u8, level: u8, pos: [f32; 4]) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = class_;
    c.level = level;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.position = pos;
    c.pp.gm = 1;
    c.current_hp = 5000;
    c.pp.race = 1;
    c.race = 1;
    s.entity.add_client(c)
}

fn add_npc(s: &mut Server, level: u8, hp: i64, special: &str, pos: [f32; 4]) -> u16 {
    let mut t = NpcType {
        class_: 1,
        level,
        max_hp: hp,
        current_hp: hp,
        special_abilities: special.into(),
        ..Default::default()
    };
    t.combat.min_damage = 5;
    t.combat.max_damage = 20;
    t.aggroradius = 70;
    s.add_npc(Npc::new(Arc::new(t), 0, pos, None))
}

fn give_skill(s: &mut Server, id: u16, skill: usize, value: u32, cap: u16) {
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.pp.skills[skill] = value;
    let (class_, level) = (c.class_, c.level);
    // (and at `Character:MaxLevel`, where `CanHaveSkill` reads it)
    let max_level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
    caps.insert((class_, level, skill as u8), cap);
    caps.insert((class_, max_level, skill as u8), cap);
}

fn give_item(
    s: &mut Server,
    id: u16,
    slot: i16,
    charges: i16,
    f: impl FnOnce(&mut crate::item_data::ItemData),
) {
    let item = test_item(1000 + slot as u32, |d| {
        d.Classes = 0xffff;
        d.Races = 0xffff;
        d.Slots = 0x7f_ffff;
        f(d)
    });
    let inst = ItemInstance::new(item, charges, &mut Serials::default());
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.items.inv.put_item(slot, inst);
}

fn damage_packets(s: &mut Server, id: u16) -> Vec<CombatDamage_Struct> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_Damage)
        .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
        .collect()
}

fn has_op(s: &Server, id: u16, op: eq_rof2::EmuOp) -> bool {
    s.entity.clients[&id].outbox.iter().any(|(o, _)| *o == op)
}

fn skill_of(s: &Server, id: u16, skill: usize) -> u32 {
    let skills = s.entity.clients[&id].pp.skills;
    skills[skill]
}

fn clear(s: &mut Server, id: u16) {
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
}

fn target(s: &mut Server, c: u16, n: u16) {
    s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
}

fn hate(s: &mut Server, n: u16, c: u16, amount: i64) {
    let npc = s.entity.npcs.get_mut(&n).unwrap();
    let rampage = npc.rampage_ability();
    npc.combat.add_hate(c, amount, 0, rampage);
}

// the client stands at the origin; an NPC two units away is in reach
const NEAR: [f32; 4] = [0.0, 0.0, 3.0, 0.0];
fn npc_at(y: f32, heading: f32) -> [f32; 4] {
    [0.0, y, 3.0, heading]
}
const RANGED: u32 = SLOT_RANGE as u32;

// ---- Mob::HateSummon ---------------------------------------------------------------------

#[test]
fn a_summon_in_an_instance_keeps_the_client_in_that_instance() {
    let mut s = server_with_zone(&[]);
    s.zone.as_mut().unwrap().instance_id = 7;
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 40.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "1,1", NEAR);
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 50_000;
    hate(&mut s, n, c, 100);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    clear(&mut s, c);
    assert!(s.hate_summon(n));
    let z = s.entity.clients[&c]
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_RequestClientZoneChange)
        .map(|(_, p)| p.clone())
        .expect("the summon moves the client");
    // RequestClientZoneChange_Struct {zone_id u16, instance_id u16, ..}: Mob::HateSummon
    // passes zone->GetZoneID(), zone->GetInstanceID(); instance 0 zoned the client out
    assert_eq!(u16::from_le_bytes([z[0], z[1]]), 2);
    assert_eq!(u16::from_le_bytes([z[2], z[3]]), 7);
}

// ---- Mob::DoMeleeSkillAttackDmg ---------------------------------------------------------

#[tokio::test]
async fn a_melee_skill_attack_from_a_script_hits_with_the_given_skill_and_raises_hate() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    // a chance modifier that makes the to-hit certain: the swing lands on some random-free path
    // or misses, but the target is on the hate list either way and no damage packet is skipped
    s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 1000, 0, false)
        .await;
    assert!(s.entity.npcs[&n].combat.hate.contains(c));
    // the C++ returns before anything when the target is immune to melee
    let n2 = add_npc(&mut s, 50, 100_000, "19,1", npc_at(2.0, 128.0));
    s.do_melee_skill_attack_dmg(c, n2, 100, sk::KICK, 1000, 0, false)
        .await;
    assert!(!s.entity.npcs[&n2].combat.hate.contains(c));
    // an invulnerable one too
    let n3 = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n3).unwrap().invulnerable = true;
    s.do_melee_skill_attack_dmg(c, n3, 100, sk::KICK, 1000, 0, false)
        .await;
    assert!(!s.entity.npcs[&n3].combat.hate.contains(c));
}

/// A crippling blow's stun is `defender->Stun()` here too: a longer stun is kept.
#[tokio::test]
async fn a_crippling_skill_attack_keeps_a_longer_stun() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    s.entity.clients.get_mut(&c).unwrap().combat.berserk = true;
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().combat.stun.start(60_000);
    s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 10_000, 0, false)
        .await;
    assert_eq!(s.entity.npcs[&n].combat.stun.remaining(), 60_000);
}

/// `DoMeleeSkillAttackDmg` (special_attacks.cpp:2598): the offense skill (the dummy skill 67 of a script or a spell) is shown as a Tiger
/// Claw, "strike": its damage packet has that skill's type.
#[tokio::test]
async fn an_offense_skill_attack_is_shown_as_a_tiger_claw() {
    let mut types = vec![];
    for skill in [67, sk::TIGER_CLAW] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.do_melee_skill_attack_dmg(c, n, 100, skill, 10_000, 0, false)
            .await;
        let t: Vec<u8> = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == c)
            .map(|h| h.r#type)
            .collect();
        assert_eq!(t.len(), 1, "skill {skill}");
        types.push(t[0]);
    }
    // the Tiger Claw's damage type (SkillDamageTypes[52])
    assert_eq!(types, [23, 23]);
}

/// `CanDoSpecialAttack` (special_attacks.cpp:2620): a caster with no target takes the victim as its target.
#[tokio::test]
async fn a_melee_skill_attack_targets_a_caster_without_a_target() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    assert_eq!(s.entity.clients[&c].combat.target, None);
    s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 10_000, 0, false)
        .await;
    assert_eq!(s.entity.clients[&c].combat.target, Some(n));
}

/// `Mob::DoSpecialAttackDamage` leaves the offense skill (33) as it is (255); only `DoMeleeSkillAttackDmg` switches it to a Tiger Claw.
#[tokio::test]
async fn a_special_attack_with_the_offense_skill_keeps_its_damage_type() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.do_special_attack_damage(c, n, 33, 100, 1, -1, 0).await;
    let t: Vec<u8> = damage_packets(&mut s, c)
        .iter()
        .filter(|h| h.source == c)
        .map(|h| h.r#type)
        .collect();
    assert_eq!(t, [255]);
}

/// SE_SkillAttack with the throwing or archery skill is `DoThrowingAttackDmg` / `DoArcheryAttackDmg` (spell_effects.cpp:2444): their hit has
/// no minimum damage (an NPC's own minimum is not part of it, as it is in `DoMeleeSkillAttackDmg`'s), so a one point shot of an NPC with a
/// minimum of 50 does not hit for 50.
#[tokio::test]
async fn a_ranged_skill_attack_spell_of_an_npc_has_no_minimum_damage() {
    for skill in [sk::ARCHERY, sk::THROWING] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 10_000_000, "", npc_at(2.0, 128.0));
        let mut t = (*s.entity.npcs[&n].npc_type).clone();
        t.combat.min_damage = 50;
        t.combat.max_damage = 100;
        s.entity.npcs.get_mut(&n).unwrap().npc_type = std::sync::Arc::new(t);
        s.rules.set("Combat:ProjectileDmgOnImpact", "false");
        let mut spell = crate::spell_effects::tests::spell(5300, 193, 1, 0, true);
        spell.formula.skill = skill as i32;
        s.spells.insert_for_test(spell.clone());
        let mob = s.spell_mob(n).unwrap();
        for _ in 0..20 {
            s.land_spell(n, c, &mob, &spell).await;
        }
        let hits: Vec<u32> = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == n && h.damage as i32 > 0)
            .map(|h| h.damage)
            .collect();
        assert!(!hits.is_empty(), "skill {skill}: it hit");
        assert!(hits.iter().all(|&d| d < 50), "skill {skill}: {hits:?}");
    }
}

// ---- class abilities ------------------------------------------------------------------

#[tokio::test]
async fn kick_damages_an_npc_with_the_kick_packet_type_and_honours_the_reuse_timer() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    give_skill(&mut s, c, sk::KICK, 100, 200);
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    let hits = damage_packets(&mut s, c);
    let kick = hits.iter().find(|h| h.source == c).expect("the kick");
    assert_eq!(kick.r#type, 30);
    assert_eq!({ kick.target }, n);
    assert!(s.entity.npcs[&n].combat.hate.contains(c));
    assert!(
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .combat
            .ability
            .active()
    );
    // a second kick inside the reuse time only prints the recovery message
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    assert!(damage_packets(&mut s, c).is_empty());
    assert!(has_op(&s, c, OP_SpecialMesg));
    // after the timer (5 s - 1, halved by the 100-based haste quirk = 2 s) it kicks again
    crate::timer::set_for_test(10_000 + 2_100);
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    assert!(!damage_packets(&mut s, c).is_empty());
}

#[tokio::test]
async fn an_ability_needs_the_skill_the_target_and_reach() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    target(&mut s, c, n);
    // no skill cap: nothing happens
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    assert!(damage_packets(&mut s, c).is_empty());
    give_skill(&mut s, c, sk::KICK, 100, 200);
    // the packet names another target
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    s.op_combat_ability(c, u32::from(n) + 1, 100, sk::KICK)
        .await;
    assert_eq!(
        damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == c)
            .count(),
        1
    );
    // out of reach
    clear(&mut s, c);
    crate::timer::set_for_test(20_000);
    s.entity.npcs.get_mut(&n).unwrap().position = npc_at(300.0, 0.0);
    s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
    assert!(damage_packets(&mut s, c).is_empty());
    // a class that cannot kick
    let w = add_client(&mut s, class::WIZARD, 50, NEAR);
    s.entity.npcs.get_mut(&n).unwrap().position = npc_at(2.0, 128.0);
    give_skill(&mut s, w, sk::KICK, 100, 200);
    target(&mut s, w, n);
    s.op_combat_ability(w, u32::from(n), 100, sk::KICK).await;
    assert!(damage_packets(&mut s, w).iter().all(|h| h.source != w));
}

#[tokio::test]
async fn bash_with_a_shield_and_frenzy_use_their_own_damage_and_timers() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    give_skill(&mut s, c, sk::BASH, 100, 200);
    give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
        d.ItemType = ITEM_SHIELD;
        d.AC = 50;
    });
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the bash")
            .r#type,
        10
    );
    // bash hate: base 2 + int(min(50 / 25, 10) + 10) = 14, plus the shield's 50 AC
    assert!(s.entity.npcs[&n].combat.hate.hate_of(c) >= 64);
    assert!(
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .combat
            .ability
            .active()
    );
    // a berserker's frenzy goes out as the frenzy damage type's table entry
    let b = add_client(&mut s, class::BERSERKER, 50, NEAR);
    give_skill(&mut s, b, sk::FRENZY, 100, 200);
    target(&mut s, b, n);
    s.op_combat_ability(b, u32::from(n), 100, sk::FRENZY).await;
    assert!(
        damage_packets(&mut s, b)
            .iter()
            .any(|h| h.source == b && h.r#type == 74)
    );
    assert!(
        s.entity
            .clients
            .get_mut(&b)
            .unwrap()
            .combat
            .ability
            .active()
    );
}

/// `GetSpellFuriousBash`: an off hand focus with SE_SpellHateMod and the 999 limit raises a bash's hate by
/// its percent, and the client hears "Your %1 glows red.".
#[tokio::test]
async fn a_furious_bash_focus_raises_the_bash_hate() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    give_skill(&mut s, c, sk::BASH, 100, 200);
    let mut focus = crate::spell_effects::tests::spell(4000, 130, 100, 0, false);
    focus.formula.effect_id[1] = 137;
    focus.formula.base_value[1] = 999;
    s.spells.insert_for_test(focus);
    give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
        d.ItemType = ITEM_SHIELD;
        d.AC = 50;
        d.Focus.Effect = 4000;
    });
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
    // (14 + 50) doubled
    assert!(s.entity.npcs[&n].combat.hate.hate_of(c) >= 128);
    assert!(
        s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(_, b)| b.len() > 8 && b[4..8] == 9075u32.to_le_bytes())
    );
}

/// `Mob::DoSpecialAttackDamage`: a bash adds the shield's own armor class to its hate (`item->GetItem()->AC`); the armor class of the
/// augments in the shield is not part of it.
#[tokio::test]
async fn the_armor_class_of_a_shields_augments_is_not_bash_hate() {
    let mut hate = vec![];
    for augmented in [false, true] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::BASH, 100, 200);
        give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
            d.ItemType = ITEM_SHIELD;
            d.AC = 50;
        });
        if augmented {
            let aug = ItemInstance::new(
                test_item(7777, |d| {
                    d.AC = 30;
                    d.Classes = 0xffff;
                    d.Races = 0xffff;
                }),
                0,
                &mut Serials::default(),
            );
            let shield = s
                .entity
                .clients
                .get_mut(&c)
                .unwrap()
                .items
                .inv
                .get_mut(invslot::slotSecondary)
                .unwrap();
            shield.put_augment(0, aug);
            assert_eq!(
                item_view(&s.entity.clients[&c], invslot::slotSecondary).map(|v| v.ac),
                Some(80),
                "the view of the shield counts the augment"
            );
        }
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
        hate.push(s.entity.npcs[&n].combat.hate.hate_of(c));
    }
    assert!(
        hate[0] > 50,
        "the shield's armor class is in the hate: {hate:?}"
    );
    // (the hit's own damage is in the hate too and is a point more with the augment worn: the augment's 30 would show)
    assert_eq!(
        hate[1] - hate[0],
        1,
        "the augment's armor class is not: {hate:?}"
    );
}

/// The hate a bot's bash puts on a target through `route` (0: the melee skill attack, a client's, as a script or a spell calls it; 1: the
/// `Mob` special attack, as a script calls it; 2: the bot's own special attack), with a shield of armor class 50 and a furious bash focus
/// worn in the off hand (`shield`), or with an empty one.
async fn bot_bash_hate(route: u8, shield: bool) -> i64 {
    let mut s = server_with_zone(&[]);
    let row = eq_db_repos::tables::bot_data::BotData {
        bot_id: 7,
        owner_id: 1,
        name: "Botty".into(),
        race: 1,
        class_: 1,
        level: 60,
        ..Default::default()
    };
    let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    let mut focus = crate::spell_effects::tests::spell(4000, 130, 100, 0, false);
    focus.formula.effect_id[1] = 137;
    focus.formula.base_value[1] = 999;
    s.spells.insert_for_test(focus);
    if shield {
        let item = test_item(8800, |d| {
            d.ItemType = ITEM_SHIELD;
            d.AC = 50;
            d.Focus.Effect = 4000;
            d.Classes = 0xffff;
            d.Races = 0xffff;
        });
        let bn = s.entity.npcs.get_mut(&bot).unwrap();
        bn.equipment[14] = Some(item.clone());
        bn.bot.as_mut().unwrap().worn.push(crate::bot::WornItem {
            slot: 14,
            item,
            color: 0,
            inst: None,
            charges: 1,
        });
    }
    {
        let b = s.entity.npcs.get_mut(&bot).unwrap();
        (b.max_hp, b.current_hp) = (5000, 5000);
        b.combat.target = Some(n);
    }
    match route {
        0 => {
            s.do_melee_skill_attack_dmg(bot, n, 10, sk::BASH, 0, 0, false)
                .await;
        }
        1 => {
            s.do_special_attack_damage(bot, n, sk::BASH, 10, 1, -1, 0)
                .await;
        }
        _ => {
            s.do_bot_special_attack_damage(bot, n, sk::BASH, 10, 1, -1, 0)
                .await;
        }
    }
    s.entity.npcs[&n].combat.hate.hate_of(bot)
}

/// `Mob::DoMeleeSkillAttackDmg` and `Mob::DoSpecialAttackDamage` add a shield's armor class and its furious bash focus to a bash's hate for
/// a client only (special_attacks.cpp:250, 2567); a bot has them only in its own `Bot::DoSpecialAttackDamage`. A bot with a shield bashes
/// for the hate of one without through the first two and for more through its own.
#[tokio::test]
async fn a_bots_shield_adds_bash_hate_only_to_the_bots_own_special_attack() {
    for route in [0, 1] {
        assert_eq!(
            bot_bash_hate(route, true).await,
            bot_bash_hate(route, false).await,
            "route {route}"
        );
    }
    // (10 + 50) * 2 against 10, both with the same initial aggro bonus: the shield's armor class, doubled by its furious bash focus
    let (with, without) = (bot_bash_hate(2, true).await, bot_bash_hate(2, false).await);
    assert_eq!(with - without, (10 + 50) * 2 - 10, "{with} {without}");
}

#[tokio::test]
async fn a_monk_special_attack_uses_the_monk_table_and_skill_ups() {
    // the first real draw is the skill-up roll (0 < chance), later draws are the swing's
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    give_skill(&mut s, c, sk::FLYING_KICK, 10, 200);
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), 100, sk::FLYING_KICK)
        .await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the flying kick")
            .r#type,
        30
    );
    assert_eq!(skill_of(&s, c, sk::FLYING_KICK), 11);
    assert!(has_op(&s, c, OP_SkillUpdate));
    // tiger claw has its own timer, so the flying kick's does not block it
    give_skill(&mut s, c, sk::TIGER_CLAW, 100, 200);
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(n), 100, sk::TIGER_CLAW)
        .await;
    assert!(damage_packets(&mut s, c).iter().any(|h| h.source == c));
}

/// SE 288 SkillAttackProc: a buff with the effect (1000 = always, limit value = the skill, max value = the
/// spell) casts its spell on the target after a kick.
#[tokio::test]
async fn a_skill_attack_proc_casts_after_the_skill() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    target(&mut s, c, n);
    // the proc spell: a snare of 35 %
    let mut snare = crate::spell_effects::tests::spell(981, 3, -35, 100, true);
    snare.formula.no_resist = 1;
    snare.formula.target_type = 5;
    snare.range = 200.0;
    s.spells.insert_for_test(snare);
    let mut proc = crate::spell_effects::tests::spell(980, 288, 1000, 100, false);
    proc.limit_value[0] = sk::KICK as i32;
    proc.formula.max_value[0] = 981;
    s.spells.insert_for_test(proc);
    crate::bonus_consumers::tests::put(&mut s, c, 0, 980);
    // a skill that is not the proc's does nothing
    s.do_special_attack_damage(c, n, sk::BASH, 10, 0, 0, 10)
        .await;
    assert_eq!(s.entity.npcs[&n].buffs.speed, 0);
    s.do_special_attack_damage(c, n, sk::KICK, 10, 0, 0, 10)
        .await;
    assert_eq!(s.entity.npcs[&n].buffs.speed, -35);
}

/// A miss on an NPC an EVENT_DEATH kept at 0 hit points does not kill it again: `SetHP`, `HasDied` and `Death` are inside
/// `if (damage > 0)` (attack.cpp:4086, 4265-4290), the damage before the runes; a hit does.
#[tokio::test]
async fn a_miss_does_not_kill_an_npc_at_0_hit_points() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
    assert!(
        s.attack_allowed(c, n),
        "IsAttackAllowed has no hit point check"
    );
    let miss = DamageHitInfo {
        damage_done: 0,
        ..Default::default()
    };
    s.apply_melee_damage(c, n, &miss).await;
    assert!(s.entity.npcs.contains_key(&n), "a miss");
    let hit = DamageHitInfo {
        damage_done: 5,
        ..Default::default()
    };
    s.apply_melee_damage(c, n, &hit).await;
    assert!(!s.entity.npcs.contains_key(&n), "a hit");
}

/// `AEAttack` runs `Client::DoAttackRounds(target, slot_id)` for a client that is no monk or ranger (effects.cpp:1327-1337): the rounds
/// are those of the hand the slot names. The off hand rounds try the Double Attack skill-up only with 150 skill (or a bonus): a
/// warrior at 100 raises it with the primary slot and not with the secondary one.
#[tokio::test]
async fn an_area_attack_runs_the_rounds_of_the_slot_it_was_given() {
    use eq_formulas::mob::skill::DOUBLE_ATTACK;
    for (slot, skill_value, raised) in [
        (SLOT_PRIMARY, 100, true),
        (eq_formulas::combat::SLOT_SECONDARY, 100, false),
        (eq_formulas::combat::SLOT_SECONDARY, 150, true),
    ] {
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, skill_value, 250);
        add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.ae_attack(c, 40.0, slot, 0, false, 1).await;
        assert_eq!(
            skill_of(&s, c, DOUBLE_ATTACK) > skill_value,
            raised,
            "slot {slot} at {skill_value}"
        );
    }
}

/// `Mob::Attack` refuses a swing while its attacker casts, unless that is a bard or the attack is a spell's own (`IsCasting() &&
/// GetClass() != Class::Bard && !IsFromSpell`, attack.cpp:1578-1587): an area attack of a quest does not swing, the one of a spell does
/// (Rampage), and a bard's does.
#[tokio::test]
async fn a_player_that_casts_swings_only_as_a_bard_or_from_a_spell() {
    // (the class, whether the attack is the spell's own) -> whether it swings
    for (class_, from_spell, swings) in [
        (class::WARRIOR, false, false),
        (class::WARRIOR, true, true),
        (class::BARD, false, true),
    ] {
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class_, 50, NEAR);
        add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.clients.get_mut(&c).unwrap().casting.active = Some(crate::spells::Cast::for_test(
            std::sync::Arc::new(crate::spell_effects::tests::spell(1, 0, 0, 0, false)),
        ));
        s.ae_attack(c, 40.0, SLOT_PRIMARY, 0, from_spell, 1).await;
        assert_eq!(
            has_op(&s, c, OP_Damage),
            swings,
            "class {class_}, from a spell {from_spell}"
        );
        // the flag is the attack's own: it is off again
        assert!(!s.entity.clients[&c].combat.attack_from_spell);
    }
}

/// The exemption of a spell's own attack is not the riposte's: a counter swing of a casting player inside a spell's area attack is
/// refused (`DoRiposte` calls `Attack` with `IsFromSpell` false), and the same player's own swing is not.
#[tokio::test]
async fn a_spells_attack_does_not_exempt_the_riposte_counter_swing() {
    let mut s = server_with_zone(&[0.0; 16]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.casting.active = Some(crate::spells::Cast::for_test(std::sync::Arc::new(
        crate::spell_effects::tests::spell(1, 0, 0, 0, false),
    )));
    cl.combat.attack_from_spell = true;
    let swing =
        |s: &mut Server, riposte, counter| s.single_swing_ex(c, n, SLOT_PRIMARY, riposte, counter);
    assert!(swing(&mut s, false, false).is_some(), "its own swing");
    assert!(
        swing(&mut s, true, false).is_some(),
        "a script's from_riposte swing"
    );
    assert!(swing(&mut s, true, true).is_none(), "the counter swing");
}

/// `Mob:Attack(.., is_from_spell)` of a script: a casting player swings only when the call says it is a spell's attack, and the
/// flag is what it was before the call (a nested one keeps the outer flag).
#[tokio::test]
async fn a_scripts_attack_from_a_spell_swings_while_the_player_casts() {
    use eq_quest_lua::ActOp;
    // (from_spell, the flag before the call) -> swings
    for (from_spell, outer) in [(false, false), (true, false), (false, true)] {
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.casting.active = Some(crate::spells::Cast::for_test(std::sync::Arc::new(
            crate::spell_effects::tests::spell(1, 0, 0, 0, false),
        )));
        cl.combat.attack_from_spell = outer;
        s.quest_act(
            c,
            ActOp::Attack {
                target: u32::from(n),
                hand: 13,
                from_riposte: false,
                from_spell,
                opts: None,
            },
        )
        .await;
        assert_eq!(
            has_op(&s, c, OP_Damage),
            from_spell,
            "from a spell {from_spell}"
        );
        assert_eq!(
            s.entity.clients[&c].combat.attack_from_spell, outer,
            "restored"
        );
    }
    // a spell's area attack inside another one: the outer flag is what is left
    let mut s = server_with_zone(&[0.0; 16]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .combat
        .attack_from_spell = true;
    s.ae_attack(c, 40.0, SLOT_PRIMARY, 0, false, 1).await;
    assert!(s.entity.clients[&c].combat.attack_from_spell);
}

/// `DoRiposte` rolls the skill riposte (the Return Kick AAs, SE 224 with a skill) after its counter swing, also when `Mob::Attack`
/// refused that swing (a casting player): the monk ripostes an NPC's swing, does not swing back while it casts, and still makes
/// its special attack (a monk's has no casting check, `Client::DoClassAttacks`'s `spellend_timer` is the other classes', attack.cpp:5655-5693).
#[tokio::test]
async fn a_casting_player_that_ripostes_still_makes_its_skill_riposte() {
    use crate::aa::AaData;
    use eq_db_repos::tables::{
        aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
    };
    use eq_formulas::mob::skill::RIPOSTE;
    // (casting, the AA) -> the packets of the player's own attacks (the counter swing and the special attack)
    let mut counts = std::collections::HashMap::new();
    for (casting, aa) in [(false, true), (true, true), (true, false)] {
        let mut s = server_with_zone(&[0.0; 64]);
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, RIPOSTE, 250, 250);
        give_skill(&mut s, c, sk::KICK, 100, 250);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        if aa {
            s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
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
                    base2: sk::KICK as i32,
                }],
                vec![],
            ));
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .aa
                .ranks
                .insert(10, (1, 0));
        }
        if casting {
            s.entity.clients.get_mut(&c).unwrap().casting.active =
                Some(crate::spells::Cast::for_test(std::sync::Arc::new(
                    crate::spell_effects::tests::spell(1, 0, 0, 0, false),
                )));
        }
        s.melee_swing(n, c, SLOT_PRIMARY).await;
        let riposted = damage_packets(&mut s, c)
            .iter()
            .any(|h| h.source == n && i64::from(h.damage as i32) == DMG_RIPOSTED);
        assert!(riposted, "casting {casting}: the warrior ripostes");
        let own = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == c)
            .count();
        counts.insert((casting, aa), own);
    }
    assert_eq!(counts[&(true, false)], 0, "no swing back while it casts");
    assert!(counts[&(true, true)] > 0, "the skill riposte is rolled");
    assert!(
        counts[&(false, true)] > counts[&(true, true)],
        "and the counter swing is made when it does not"
    );
}

/// The refused counter swing of `DoRiposte` rolls what it would (attack.cpp:5655-5693) and in its order: the double riposte (SE 223)
/// first, the skill riposte (the Return Kick AA) second. A casting monk with each at 50: the draws 99, 0 give the kick only if the
/// skill riposte is the second.
#[tokio::test]
async fn the_followups_of_a_riposte_roll_the_double_riposte_before_the_skill_attack() {
    use crate::aa::AaData;
    use eq_db_repos::tables::{
        aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
    };
    for (draws, kick) in [([99.0, 0.0], true), ([0.0, 99.0], false)] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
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
                base1: 50,
                base2: sk::KICK as i32,
            }],
            vec![],
        ));
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .aa
            .ranks
            .insert(10, (1, 0));
        let double = crate::spell_effects::tests::spell(5300, 223, 50, 100, false);
        s.spells.insert_for_test(double.clone());
        let mob = s.spell_mob(c).unwrap();
        s.land_spell(c, c, &mob, &double).await;
        s.entity.clients.get_mut(&c).unwrap().casting.active = Some(crate::spells::Cast::for_test(
            std::sync::Arc::new(crate::spell_effects::tests::spell(1, 0, 0, 0, false)),
        ));
        s.zone.as_mut().unwrap().spawns.random = Box::new(Scripted::new(&draws));
        let (swings, skill) = s.riposte_followups(c, n);
        assert!(
            swings.is_empty(),
            "the swings of a casting player are refused"
        );
        assert_eq!(skill.is_some(), kick, "draws {draws:?}");
    }
}

/// A special attack that is riposted gets the whole `DoRiposte` (attack.cpp:5655-5693): the double riposte gives a second counter
/// swing too.
#[tokio::test]
async fn a_riposted_special_attack_gets_the_double_riposte_too() {
    let double = crate::spell_effects::tests::spell(5300, 223, 100, 100, false);
    let mut counters = [0, 0];
    for (i, buffed) in [false, true].into_iter().enumerate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 256.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
        if buffed {
            s.spells.insert_for_test(double.clone());
            let mob = s.spell_mob(n).unwrap();
            s.land_spell(n, n, &mob, &double).await;
        }
        s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
            .await;
        counters[i] = damage_packets(&mut s, c)
            .iter()
            // (the packets of the NPC's counter swings at the player, not of the spell it was buffed with)
            .filter(|h| {
                h.source == n && h.target == c && i64::from(h.damage as i32) != DMG_RIPOSTED
            })
            .count();
    }
    assert!(counters[0] >= 1, "the counter swing");
    assert_eq!(counters[1], counters[0] + 1, "the double riposte's swing");
}

/// `DoRiposte` stops when the attacker dies (`HasDied()`, attack.cpp:5667, 5678): a player that its second counter swing (the double
/// riposte of SE 223) kills takes no third one (SE 224's), both at 100 %. The swing that did not happen draws nothing: the draws of
/// the riposted kick are the same with the second double riposte and without it.
#[tokio::test]
async fn the_riposte_of_a_special_attack_stops_when_its_attacker_dies() {
    let mut draws = [0, 0];
    for (i, effects) in [&[223][..], &[223, 224][..]].into_iter().enumerate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 256.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
        // (a counter swing of 11 leaves it at -1, and the second takes it to -12, where a player dies)
        s.entity.clients.get_mut(&c).unwrap().set_combat_hp(10);
        for (id, &effect) in (5300..).zip(effects) {
            let buff = crate::spell_effects::tests::spell(id, effect, 100, 100, false);
            s.spells.insert_for_test(buff.clone());
            let mob = s.spell_mob(n).unwrap();
            s.land_spell(n, n, &mob, &buff).await;
        }
        let log = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
            .await;
        assert!(
            s.entity.clients[&c].combat.dead,
            "the second counter swing killed it"
        );
        draws[i] = log.lock().unwrap().len();
    }
    assert!(draws[0] > 0);
    assert_eq!(draws[1], draws[0], "and no third counter swing was made");
}

/// Technique of Master Wu (SE 283): a monk special attack with the bonus at 100 % gains an extra attack.
#[tokio::test]
async fn master_wu_adds_extra_monk_attacks() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    give_skill(&mut s, c, sk::FLYING_KICK, 10, 200);
    target(&mut s, c, n);
    s.spells.insert_for_test(crate::spell_effects::tests::spell(
        950, 283, 100, 100, false,
    ));
    crate::bonus_consumers::tests::put(&mut s, c, 0, 950);
    s.op_combat_ability(c, u32::from(n), 100, sk::FLYING_KICK)
        .await;
    let said = s
        .cl(c)
        .unwrap()
        .outbox
        .iter()
        .any(|(_, b)| String::from_utf8_lossy(b).contains("spirit of Master Wu fills you"));
    assert!(said);
}

/// `Client::DoManaRegen`: below full mana, sitting or on a horse that stands still (not attacking)
/// trains Meditate. Before, nothing raised Meditate.
#[tokio::test]
async fn meditating_below_full_mana_trains_meditate() {
    const MEDITATE: usize = 31;
    let mut s = server_with_zone(&[0.0; 8]);
    let c = add_client(&mut s, class::WIZARD, 20, NEAR);
    give_skill(&mut s, c, MEDITATE, 5, 100);
    let set = |s: &mut Server, f: &dyn Fn(&mut Client)| f(s.cl(c).unwrap());
    set(&mut s, &|c| (c.max_mana, c.mana) = (500, 100));
    // standing
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 5);
    // sitting at full mana
    set(&mut s, &|c| {
        (c.combat.playeraction, c.mana) = (crate::npc::EA_SITTING, 500)
    });
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 5);
    // sitting below full mana
    set(&mut s, &|c| c.mana = 100);
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 6);
    // on a horse: standing still, then walking, then attacking
    set(&mut s, &|c| {
        (c.combat.playeraction, c.horse_id) = (crate::npc::EA_STANDING, 9)
    });
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 7);
    set(&mut s, &|c| c.delta = [1.0, 0.0, 0.0, 0.0]);
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 7);
    set(&mut s, &|c| {
        (c.delta, c.combat.auto_attack) = ([0.0; 4], true)
    });
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 7);
    // a class without the skill learns nothing
    set(&mut s, &|c| {
        (c.combat.auto_attack, c.combat.playeraction) = (false, crate::npc::EA_SITTING)
    });
    s.cl(c).unwrap().pp.skills[MEDITATE] = 0;
    s.meditate_skill_check(c);
    assert_eq!(skill_of(&s, c, MEDITATE), 0);
}

/// `Client::Process`: every off hand tick of a dual wielder tries to raise Dual Wield (`CheckIncreaseSkill(
/// SkillDualWield, target, -10)`) before the dual wield check. Before, nothing in a fight raised it.
#[tokio::test]
async fn an_off_hand_tick_raises_dual_wield() {
    // every roll is 0: the skill up and the checks pass
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
    let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.combat.target = Some(n);
    cl.combat.auto_attack = true;
    s.refresh_client_attack_timers(c);
    let delay = s.entity.clients[&c]
        .combat
        .timers
        .secondary
        .duration()
        .max(1);
    crate::timer::set_for_test(10_000 + 2 * delay + 2);
    s.client_melee_tick(c).await;
    assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
}

/// A melee tick of a client against a new NPC of `npc_hp` hit points: the primary hand is due or not, the off hand is.
async fn tick_with(s: &mut Server, c: u16, npc_hp: i64, main_due: bool) -> u16 {
    let n = add_npc(s, 50, npc_hp, "", npc_at(2.0, 0.0));
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.combat.target = Some(n);
    cl.combat.auto_attack = true;
    s.refresh_client_attack_timers(c);
    let cl = s.entity.clients.get_mut(&c).unwrap();
    if !main_due {
        cl.combat.timers.primary.start(1_000_000);
    }
    let delay = cl.combat.timers.secondary.duration().max(1);
    crate::timer::set_for_test(10_000 + 2 * delay + 2);
    s.client_melee_tick(c).await;
    n
}

/// An off hand tick of a client with the primary hand not due.
async fn off_hand_tick_only(s: &mut Server, c: u16) -> u16 {
    tick_with(s, c, 1_000_000, false).await
}

/// The Dual Wield raise of an off hand tick is seen by the dual wield check that follows it (`CheckDualWield` reads `GetSkill`,
/// client_process.cpp:485-486): a roll of 151 against 100 skill + 50 levels passes only with the raised 101. Before, the check
/// used the mob made before the raise.
#[tokio::test]
async fn the_dual_wield_check_of_an_off_hand_tick_uses_the_raised_skill() {
    // the raise's roll (0, a pass), then the dual wield roll of 151
    let mut s = server_with_zone(&[0.0, 151.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
    let n = off_hand_tick_only(&mut s, c).await;
    assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
    assert!(
        s.entity.npcs[&n].current_hp < 1_000_000,
        "the off hand swung"
    );
}

/// `Client::Process` asks `CombatRange` first and says TARGET_TOO_FAR (string 124) whatever the target is (client_process.cpp:430-439):
/// a target out of reach that `IsAttackAllowed` refuses (an NPC of the NoTarget body type, aggro.cpp:798-811), or a corpse
/// (`IsAttackAllowed` refuses it later, aggro.cpp:871-878), is still told, and one in reach is not.
#[tokio::test]
async fn the_too_far_message_comes_before_the_target_is_checked() {
    // (the target: an NPC of body type NoTarget, a corpse; where it is) -> told
    for (corpse, spot, said) in [
        (false, npc_at(900.0, 0.0), true),
        (false, npc_at(2.0, 0.0), false),
        (true, npc_at(900.0, 0.0), true),
        (true, npc_at(2.0, 0.0), false),
    ] {
        let mut s = server_with_zone(&[0.0; 8]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 1000, "", spot);
        if corpse {
            s.entity.npcs.remove(&n);
            s.entity.corpses.insert(
                n,
                crate::death::Corpse {
                    position: spot,
                    spawn: crate::pod::zeroed(),
                    decay: crate::timer::Timer::new(60_000),
                    loot: crate::corpse::CorpseLoot::empty(10, 0),
                    player: None,
                },
            );
        } else {
            s.entity.npcs.get_mut(&n).unwrap().bodytype = 11;
        }
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        crate::timer::set_for_test(20_000);
        s.client_melee_tick(c).await;
        let told = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .any(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()) == 124);
        assert_eq!(told, said, "corpse {corpse} at {spot:?}");
    }
}

/// `Client::Process` asks `CombatRange` (TARGET_TOO_FAR) before `Mob::Attack` says DIVINE_AURA_NO_ATK (client_process.cpp:430,
/// attack.cpp:1589-1592): a player under Divine Aura is told it is too far when out of reach, and told it cannot attack when in reach.
#[tokio::test]
async fn under_divine_aura_the_range_is_asked_before_the_aura() {
    let said = |s: &Server, c: u16, id: u32| {
        s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .any(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()) == id)
    };
    for (spot, far) in [(npc_at(900.0, 0.0), true), (npc_at(2.0, 0.0), false)] {
        let mut s = server_with_zone(&[0.0; 8]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 1000, "", spot);
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.pp.gm = 0;
        cl.buffs.divine_aura = true;
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        crate::timer::set_for_test(20_000);
        s.client_melee_tick(c).await;
        assert_eq!(said(&s, c, 124), far, "too far, at {spot:?}");
        assert_eq!(said(&s, c, 12695), !far, "divine aura, at {spot:?}");
    }
}

/// `Client::DoAttackRounds` triple attacks in the primary hand only (attack.cpp:6831): a round of the off hand neither rolls nor
/// raises Triple Attack, and a primary round does.
#[tokio::test]
async fn an_off_hand_round_does_not_triple_attack() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 250, 250);
    give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
    let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
    for (hand, raised) in [
        (eq_formulas::combat::SLOT_SECONDARY, 100),
        (SLOT_PRIMARY, 101),
    ] {
        let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        let against = s.skill_target(n);
        s.client_attack_rounds_hand(c, n, &mut m, &against, hand)
            .await;
        assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), raised, "hand {hand}");
    }
}

/// In the tick: the primary round's hit makes the target harm immune (its EVENT_ATTACK script says so), and the off hand block, which
/// asks `IsAttackAllowed` again (client_process.cpp:475-489), neither tries Dual Wield nor swings; the primary round's own tries went on.
#[tokio::test]
async fn the_off_hand_of_a_tick_asks_again_after_the_primary_round() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, DUAL_WIELD, 100, 200);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
    let dir = std::env::temp_dir().join(format!("zz_off_hand_again_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("global")).unwrap();
    std::fs::write(
        dir.join("global/player.lua"),
        "function event_use_skill(e) e.self:SetEntityVariable('s' .. e.skill_id, 'x') end\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("global/global_npc.lua"),
        "function event_damage_taken(e) e.self:SetSpecialAbility(35, 1) end\n",
    )
    .unwrap();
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
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.combat.target = Some(n);
    cl.combat.auto_attack = true;
    s.refresh_client_attack_timers(c);
    let delay = s.entity.clients[&c]
        .combat
        .timers
        .secondary
        .duration()
        .max(1);
    crate::timer::set_for_test(10_000 + 2 * delay + 2);
    s.client_melee_tick(c).await;
    s.quest_flush().await;
    let used = |s: &Server, skill: usize| {
        s.quest_prox
            .npc_vars
            .contains_key(&(c, format!("s{skill}")))
    };
    assert_eq!(s.entity.npcs[&n].ai.special[35], 1, "the script ran");
    assert!(used(&s, DOUBLE_ATTACK), "the primary round's try");
    assert!(!used(&s, DUAL_WIELD), "no try of the off hand");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The off hand block asks again after the primary rounds, with no message (client_process.cpp:475-489): the target out of reach,
/// out of sight or no longer attackable ends it; a target that is gone (an NPC the rounds killed) does not.
#[tokio::test]
async fn the_off_hand_asks_again_after_the_primary_rounds() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    let n = add_npc(&mut s, 50, 1000, "", npc_at(2.0, 0.0));
    assert!(s.melee_target_still_valid(c, n), "in reach");
    // an attacker that is gone has died, and the off hand's roll is still drawn
    let gone = c.wrapping_add(500);
    assert!(s.melee_target_still_valid(gone, n), "a gone attacker");
    // `IsAttackAllowed` has no check of either one's life (aggro.cpp:722-760): an attacker that has died with no corpse (`dead`),
    // or a target that is leaving, still draws the off hand's Dual Wield roll
    s.entity.clients.get_mut(&c).unwrap().combat.dead = true;
    assert!(s.melee_target_still_valid(c, n), "a dead attacker");
    s.entity.clients.get_mut(&c).unwrap().combat.dead = false;
    s.entity.npcs.get_mut(&n).unwrap().p_depop = true;
    assert!(s.melee_target_still_valid(c, n), "a target that is leaving");
    s.entity.npcs.get_mut(&n).unwrap().p_depop = false;
    s.entity.clients.get_mut(&c).unwrap().position[3] = 256.0;
    assert!(!s.melee_target_still_valid(c, n), "facing away");
    s.entity.clients.get_mut(&c).unwrap().position[3] = 0.0;
    s.entity.npcs.get_mut(&n).unwrap().ai.special[35] = 1;
    assert!(!s.melee_target_still_valid(c, n), "HarmFromClientImmunity");
    s.entity.npcs.get_mut(&n).unwrap().ai.special[35] = 0;
    // (beyond the reach, in sight)
    s.entity.npcs.get_mut(&n).unwrap().position = npc_at(40.0, 0.0);
    assert!(!s.melee_target_still_valid(c, n), "out of reach");
    s.entity.npcs.remove(&n);
    assert!(
        s.melee_target_still_valid(c, n),
        "gone: the C++ mob outlives its death"
    );
}

/// A PvP melee tick: a monk (both hands due, or the off hand only) against a flagged warrior with `victim_hp` hit points. A script
/// notes the skills EVENT_USE_SKILL is raised for.
async fn pvp_tick(victim_hp: i64, main_due: bool) -> (Server, u16, u16) {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
    static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, DUAL_WIELD, 100, 200);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    let victim = add_client(&mut s, class::WARRIOR, 50, npc_at(2.0, 0.0));
    for id in [c, victim] {
        s.entity.clients.get_mut(&id).unwrap().pp.pvp = 1;
    }
    s.entity
        .clients
        .get_mut(&victim)
        .unwrap()
        .set_combat_hp(victim_hp);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("zz_pvp_tick_{}_{run}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("global")).unwrap();
    std::fs::write(
        dir.join("global/player.lua"),
        "function event_use_skill(e) e.self:SetEntityVariable('s' .. e.skill_id, 'x') end\n",
    )
    .unwrap();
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
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.combat.target = Some(victim);
    cl.combat.auto_attack = true;
    s.refresh_client_attack_timers(c);
    let cl = s.entity.clients.get_mut(&c).unwrap();
    if !main_due {
        cl.combat.timers.primary.start(1_000_000);
    }
    let delay = cl.combat.timers.secondary.duration().max(1);
    crate::timer::set_for_test(10_000 + 2 * delay + 2);
    s.client_melee_tick(c).await;
    s.quest_flush().await;
    let _ = std::fs::remove_dir_all(&dir);
    (s, c, victim)
}

/// Whether EVENT_USE_SKILL was raised for `skill` in a [`pvp_tick`].
fn used_skill(s: &Server, c: u16, skill: usize) -> bool {
    s.quest_prox
        .npc_vars
        .contains_key(&(c, format!("s{skill}")))
}

/// The primary round of a tick kills a player: the off hand block does not run (`GetHP() > -10`, client_process.cpp:484; a dead player
/// sits at -500), so the Dual Wield try, EVENT_USE_SKILL of skill 22 and all, never happens. The Double Attack try of the round
/// itself still raises its event (the swing is over by the time it is tried, client.cpp:3047-3077).
#[tokio::test]
async fn the_off_hand_does_not_try_for_a_player_the_main_hand_killed() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
    let (s, c, victim) = pvp_tick(1, true).await;
    // (dead at -500, and the test makes no corpse: the victim keeps its id)
    assert!(
        s.entity
            .clients
            .get(&victim)
            .is_some_and(|v| v.combat.dead && v.combat_hp() <= -10),
        "the main hand killed the player"
    );
    assert!(used_skill(&s, c, DOUBLE_ATTACK), "the round's try");
    assert!(!used_skill(&s, c, DUAL_WIELD), "no try of the off hand");
    assert_eq!(skill_of(&s, c, DUAL_WIELD), 100);
}

/// `Mob::HasDied` is `GetHP() <= -GetDelayDeath()` (attack.cpp:5724-5733): 11 and the Delay Death bonuses for a player, 0 for an NPC;
/// what `IsAttackAllowed` asks of the target is that it is no corpse and no `dead` client, whatever its hit points.
#[tokio::test]
async fn a_player_has_died_at_minus_delay_death_and_is_attackable_until_dead() {
    let mut s = server_with_zone(&[0.0]);
    let p = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let hp = |s: &mut Server, hp: i64| s.entity.clients.get_mut(&p).unwrap().set_combat_hp(hp);
    for (at, died) in [(0, false), (-10, false), (-11, true), (-500, true)] {
        hp(&mut s, at);
        assert_eq!(s.has_died(p), died, "at {at}");
        assert!(s.attackable_target(p), "attackable at {at}");
    }
    // a Delay Death AA of 10 keeps it alive down to -20
    s.entity.clients.get_mut(&p).unwrap().aa.bonuses.delay_death = 10;
    hp(&mut s, -20);
    assert!(!s.has_died(p));
    hp(&mut s, -21);
    assert!(s.has_died(p));
    // dead is dead; the one that has `dead` set cannot be attacked
    hp(&mut s, 100);
    s.entity.clients.get_mut(&p).unwrap().combat.dead = true;
    assert!(s.has_died(p) && !s.attackable_target(p));
    // an NPC's delay is 0, and one that is gone has died
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    assert!(!s.has_died(n) && s.attackable_target(n) && !s.corpse_or_gone(n));
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
    // (`IsAttackAllowed` has no hit point check: an NPC at 0 is attackable, and has died)
    assert!(s.has_died(n) && s.attackable_target(n));
    s.entity.npcs.remove(&n);
    assert!(s.has_died(n) && s.corpse_or_gone(n) && !s.attackable_target(n));
}

/// A player a delayed death keeps at -5 is alive for the melee tick: the primary round and the off hand both try (`GetHP() > -10`,
/// client_process.cpp:439, :484), and one at -9 is hit by the main hand; the off hand alone raises its Dual Wield try.
#[tokio::test]
async fn a_player_at_minus_5_takes_both_hands() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
    let (s, c, _) = pvp_tick(-5, false).await;
    assert!(used_skill(&s, c, DUAL_WIELD), "the off hand alone, at -5");
    let (s, c, victim) = pvp_tick(-9, true).await;
    assert!(used_skill(&s, c, DOUBLE_ATTACK), "the primary round, at -9");
    assert!(
        s.entity
            .clients
            .get(&victim)
            .is_some_and(|v| v.combat_hp() < -9),
        "and it was hit"
    );
}

/// A player at -10 is no target of either hand.
#[tokio::test]
async fn a_player_at_minus_10_takes_no_swing_from_either_hand() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
    let (s, c, victim) = pvp_tick(-10, true).await;
    assert!(!used_skill(&s, c, DOUBLE_ATTACK), "primary");
    assert!(!used_skill(&s, c, DUAL_WIELD), "off hand");
    assert_eq!(s.entity.clients[&victim].combat_hp(), -10, "untouched");
}

/// The off hand gate of a player seen at the start of the tick: gone from the client list (its corpse has the id, the way a death
/// leaves it) is dead, as is a player at -10 or less; what is not a player passes.
#[tokio::test]
async fn the_off_hand_gate_reads_the_player_that_is_left() {
    let mut s = server_with_zone(&[0.0]);
    let victim = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let seen = s.skill_target(victim);
    let npc = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    let seen_npc = s.skill_target(npc);
    s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(-5);
    assert!(s.off_hand_target_alive(&seen, victim), "at -5");
    s.entity
        .clients
        .get_mut(&victim)
        .unwrap()
        .set_combat_hp(-10);
    assert!(!s.off_hand_target_alive(&seen, victim), "at -10");
    s.entity.clients.remove(&victim);
    s.entity.corpses.insert(
        victim,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(60_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    assert!(
        !s.off_hand_target_alive(&seen, victim),
        "its corpse has the id"
    );
    assert!(s.off_hand_target_alive(&seen_npc, npc), "an NPC passes");
}

/// The primary round takes a player as its target only above -10 (client_process.cpp:439): a delayed death (-9 to -1 still lives)
/// is a target, one at -10 or less is not, nor a dead one.
#[tokio::test]
async fn a_player_at_minus_10_is_no_target_of_the_primary_round() {
    let mut s = server_with_zone(&[0.0]);
    let victim = add_client(&mut s, class::WARRIOR, 50, NEAR);
    for (hp, ok) in [(-1, true), (-9, true), (-10, false), (-500, false)] {
        s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(hp);
        assert_eq!(
            Server::client_target_ok(&s.entity.clients[&victim]),
            ok,
            "at {hp}"
        );
    }
    s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(5);
    s.entity.clients.get_mut(&victim).unwrap().combat.dead = true;
    assert!(
        !Server::client_target_ok(&s.entity.clients[&victim]),
        "dead"
    );
}

/// The tick goes on after the main hand killed the NPC (client_process.cpp:441-489: the C++ mob outlives its death): the Dual Wield
/// try of the off hand and the Triple Attack try of the main hand's round still see it.
#[tokio::test]
async fn the_off_hand_and_the_triple_attack_still_try_to_raise_after_a_kill() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD, TRIPLE_ATTACK};
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, DUAL_WIELD, 100, 200);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
    let n = tick_with(&mut s, c, 1, true).await;
    assert!(!s.entity.npcs.contains_key(&n), "the main hand killed it");
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
    assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "triple attack");
    assert_eq!(skill_of(&s, c, DUAL_WIELD), 101, "dual wield");
}

/// `TryDoubleMeleeRoundEffect` (SE 471) gives a second `DoAttackRounds` whether or not the first killed the target
/// (client_process.cpp:447-448): its Double Attack try is made against the dead NPC. Before, the round was skipped.
#[tokio::test]
async fn the_second_round_of_se_471_comes_after_a_kill_too() {
    use eq_formulas::mob::skill::DOUBLE_ATTACK;
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .aa
        .bonuses
        .more
        .double_melee_round = [100, 0];
    let n = tick_with(&mut s, c, 1, true).await;
    assert!(!s.entity.npcs.contains_key(&n), "the first round killed it");
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 102, "two rounds tried");
}

/// A combat proc of the main hand that kills the target does not end the tick (client_process.cpp:441-444: `DoAttackRounds`
/// goes on with the target that is dead): the rounds' skill-up tries are made against it. Before, the tick returned.
#[tokio::test]
async fn a_proc_that_kills_the_target_does_not_end_the_tick() {
    use eq_formulas::mob::skill::DOUBLE_ATTACK;
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    // a nuke (SE_CurrentHPOnce)
    let mut nuke = crate::spell_data::SpellData::from_row(
        eq_db_repos::tables::spells_new::SpellsNew::default(),
        31_900,
    );
    nuke.formula.effect_id = [254; 12];
    nuke.formula.effect_id[0] = 79;
    nuke.formula.formula[0] = 100;
    nuke.formula.base_value[0] = -400;
    nuke.formula.target_type = 5;
    nuke.formula.detrimental = true;
    nuke.formula.classes = [255; 16];
    s.spells.insert_for_test(nuke);
    give_item(&mut s, c, SLOT_PRIMARY as i16, 1, |d| {
        d.ItemType = 0;
        d.Delay = 20;
        d.Proc.Effect = 31_900;
        d.Proc.Type = 0; // a combat proc
    });
    let n = tick_with(&mut s, c, 1, true).await;
    assert!(!s.entity.npcs.contains_key(&n), "dead");
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
}

/// The off hand's round tries to raise Double Attack at 150 skill (attack.cpp:6783-6790) in a tick, as the main hand's does.
#[tokio::test]
async fn an_off_hand_tick_raises_double_attack_at_150() {
    let mut s = server_with_zone(&[0.0; 32]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
    give_skill(&mut s, c, skill::DOUBLE_ATTACK, 150, 250);
    off_hand_tick_only(&mut s, c).await;
    assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
    assert_eq!(skill_of(&s, c, skill::DOUBLE_ATTACK), 151);
}

/// The rolls of a round still see the NPC the main hand's swing killed (the C++ mob outlives its death for the rest of the
/// round, client.cpp:3038-3090): the Double Attack raise is tried against it. Before, it was lost with the NPC.
#[tokio::test]
async fn the_rounds_after_a_kill_still_try_to_raise_double_attack() {
    use eq_formulas::mob::skill::DOUBLE_ATTACK;
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    let n = add_npc(&mut s, 50, 1, "", npc_at(2.0, 0.0));
    target(&mut s, c, n);
    let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
    let against = s.skill_target(n);
    s.client_attack_rounds(c, n, &mut m, &against).await;
    assert!(!s.entity.npcs.contains_key(&n), "the swing killed it");
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
}

/// `Mob::CanThisClassDualWield` is `Client::HasSkill(DualWield)`: a skill value above 0 (client.cpp:3171). A monk
/// whose class has the cap but who has not trained it (found by the melee differential scenarios: the Rust zone
/// raised the skill from 0 to 1 and could swing the off hand) neither tries to raise it nor swings.
#[tokio::test]
async fn an_untrained_dual_wield_is_not_had_whatever_the_class_cap() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::MONK, 50, NEAR);
    give_skill(&mut s, c, skill::DUAL_WIELD, 0, 200);
    let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.combat.target = Some(n);
    cl.combat.auto_attack = true;
    assert!(!crate::combat::can_dual_wield(
        &s.entity.clients[&c],
        &s.combat_data,
        &s.rules
    ));
    s.refresh_client_attack_timers(c);
    crate::timer::set_for_test(20_000);
    s.client_melee_tick(c).await;
    assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 0);
}

/// `Client::CheckIncreaseSkill`: "no skillups while charmed" (`IsAIControlled`). Before, a charmed client's
/// skills went up.
#[tokio::test]
async fn a_charmed_client_gets_no_skill_ups() {
    let mut s = server_with_zone(&[0.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, sk::KICK, 100, 150);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    s.entity.clients.get_mut(&c).unwrap().charmed_by = Some(n);
    assert!(!s.check_increase_skill(c, sk::KICK, Some(n), 10));
    assert_eq!(skill_of(&s, c, sk::KICK), 100);
}

/// `Client::DoAttackRounds` tries to raise Double Attack against the target (-10) before it rolls the double attack, and Triple
/// Attack before the triple one unless `Combat:ClassicTripleAttack` (attack.cpp:6789 and 6831); the off hand does so only with
/// 150 skill or a GiveDoubleAttack bonus. Before, the rounds never raised either skill.
#[tokio::test]
async fn the_attack_rounds_raise_double_and_triple_attack() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
    let mut s = server_with_zone(&[0.0; 16]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    let mob =
        |s: &Server| crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
    // the main hand
    let mut m = mob(&s);
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, false);
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101, "main hand");
    // the off hand: below 150 and without a bonus the class cannot double attack there: nothing is tried
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101, "off hand, 101 skill");
    // with a GiveDoubleAttack bonus it can
    let mut m = mob(&s);
    m.itembonuses.give_double_attack = 5;
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
    assert_eq!(
        skill_of(&s, c, DOUBLE_ATTACK),
        102,
        "off hand, with the bonus"
    );
    // or with 150 skill
    give_skill(&mut s, c, DOUBLE_ATTACK, 150, 250);
    let mut m = mob(&s);
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 151, "off hand, 150 skill");
    // triple attack by skill raises, the classic rule (a level 60 warrior has it) does not
    s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
    assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "triple attack");
    s.rules.set("Combat:ClassicTripleAttack", "true");
    s.entity.clients.get_mut(&c).unwrap().level = 60;
    let mut m = mob(&s);
    s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
    assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "classic triple attack");
}

/// `CheckDoubleAttack` and `CheckTripleAttack` read `GetSkill` right after `CheckIncreaseSkill` raised it (attack.cpp:3927, 6831-6834),
/// and the off hand's 150 skill gate (:6783) sees a main hand raise of the same tick: the rolls and the gate use the new value.
/// Before, the rounds kept the mob made before the raise.
#[tokio::test]
async fn the_rolls_after_a_skill_up_use_the_new_skill() {
    use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
    let mut s = server_with_zone(&[0.0; 16]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 149, 250);
    give_skill(&mut s, c, TRIPLE_ATTACK, 99, 250);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
    // the main hand raises 149 to 150: the mob the rounds hold has it
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, false);
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 150);
    assert_eq!(m.skill[DOUBLE_ATTACK], 150, "the mob after the raise");
    // so the off hand's gate (above 149) is open in the same tick, and raises it again
    s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
    assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 151, "the off hand");
    s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
    assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 100);
    assert_eq!(m.skill[TRIPLE_ATTACK], 100);
    // the classic rule: no raise for a warrior under 60, nor for a class that is not on its list
    s.rules.set("Combat:ClassicTripleAttack", "true");
    for (class_, level) in [(class::WARRIOR, 59), (class::ROGUE, 60)] {
        let r = add_client(&mut s, class_, level, NEAR);
        give_skill(&mut s, r, TRIPLE_ATTACK, 50, 250);
        let mut m = crate::combat::client_mob(&s.entity.clients[&r], &s.combat_data, &s.rules);
        assert!(
            !s.client_triple_attack_round(r, &s.skill_target(n), &mut m),
            "{class_} at {level}"
        );
        assert_eq!(skill_of(&s, r, TRIPLE_ATTACK), 50, "{class_} at {level}");
    }
}

/// The attack rounds themselves call the double attack helper: one pass of `client_attack_rounds` raises Double Attack.
#[tokio::test]
async fn a_pass_of_the_attack_rounds_tries_to_raise_double_attack() {
    use eq_formulas::mob::skill::DOUBLE_ATTACK;
    let mut s = server_with_zone(&[0.0; 64]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    target(&mut s, c, n);
    let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
    let against = s.skill_target(n);
    s.client_attack_rounds(c, n, &mut m, &against).await;
    assert!(skill_of(&s, c, DOUBLE_ATTACK) >= 101, "the pass raised it");
}

/// A target seen before a swing is read live while it lives (client.cpp:3067-3076, after EVENT_USE_SKILL): an ability set since
/// is honoured, and the snapshot only stands in once the NPC is gone.
#[tokio::test]
async fn a_target_seen_earlier_is_read_as_it_is_when_the_roll_comes() {
    let mut s = server_with_zone(&[0.0; 4]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, sk::KICK, 100, 150);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    let seen = s.skill_target(n);
    s.entity.npcs.get_mut(&n).unwrap().ai.special[spec::AGGRO_IMMUNITY] = 1;
    assert!(!s.check_increase_skill_target(c, sk::KICK, &seen, 10));
    assert_eq!(skill_of(&s, c, sk::KICK), 100, "aggro immune now");
    s.entity.npcs.remove(&n);
    assert!(s.check_increase_skill_target(c, sk::KICK, &seen, 10));
    assert_eq!(skill_of(&s, c, sk::KICK), 101, "the snapshot of the dead");
}

#[tokio::test]
async fn skill_ups_need_room_below_the_cap_and_a_target_that_is_not_gray() {
    let mut s = server_with_zone(&[0.0, 0.0, 0.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, sk::KICK, 100, 100);
    let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
    // at the cap: no
    assert!(!s.check_increase_skill(c, sk::KICK, Some(n), 10));
    give_skill(&mut s, c, sk::KICK, 100, 150);
    assert!(s.check_increase_skill(c, sk::KICK, Some(n), 10));
    assert_eq!(skill_of(&s, c, sk::KICK), 101);
    // a level 1 target is gray to level 50
    let gray = add_npc(&mut s, 1, 100, "", npc_at(5.0, 0.0));
    assert!(!s.check_increase_skill(c, sk::KICK, Some(gray), 10));
    // an aggro immune NPC never skills anyone up
    let imm = add_npc(&mut s, 50, 100, "24,1", npc_at(6.0, 0.0));
    assert!(!s.check_increase_skill(c, sk::KICK, Some(imm), 10));
    // a failed roll: the scripted real is above the chance
    let mut s = server_with_zone(&[99.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    give_skill(&mut s, c, sk::KICK, 100, 150);
    assert!(!s.check_increase_skill(c, sk::KICK, None, 10));
    assert_eq!(skill_of(&s, c, sk::KICK), 100);
}

#[tokio::test]
async fn a_rogue_backstabs_from_behind_with_a_piercer_and_swings_normally_from_the_front() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::ROGUE, 50, NEAR);
    give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
    give_item(&mut s, c, invslot::slotPrimary, 1, |d| {
        d.ItemType = ITEM_1H_PIERCING;
        d.Damage = 10;
        d.BackstabDmg = 20;
        d.Delay = 20;
    });
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    // the heading that puts the rogue behind the NPC
    let from = Body::from(&s.entity.clients[&c]);
    let behind_heading = [0.0f32, 256.0]
        .into_iter()
        .find(|&h| {
            let mut to = Body::from(&s.entity.npcs[&n]);
            to.pos[3] = h;
            behind(from, to)
        })
        .expect("one of the two headings is behind");
    s.entity.npcs.get_mut(&n).unwrap().position[3] = behind_heading;
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the backstab")
            .r#type,
        8
    );
    assert!(
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .combat
            .ability
            .active()
    );
    // from the front there is only an ordinary swing (the piercer's weapon skill)
    s.entity.npcs.get_mut(&n).unwrap().position[3] =
        if behind_heading == 0.0 { 256.0 } else { 0.0 };
    clear(&mut s, c);
    crate::timer::set_for_test(20_000);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the swing")
            .r#type,
        36
    );
    // Seized Opportunity (SE 252, 100 percent) turns the frontal swing into a backstab
    {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let sp = crate::spell_effects::tests::spell(252, 252, 100, 100, false);
        s.spells.insert_for_test(sp);
        let row = CharacterBuffs {
            spell_id: 252,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
    }
    clear(&mut s, c);
    crate::timer::set_for_test(40_000);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the frontal backstab")
            .r#type,
        8
    );
    // without a piercer: the message and nothing else
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .items
        .inv
        .delete_item(invslot::slotPrimary, 0);
    clear(&mut s, c);
    crate::timer::set_for_test(60_000);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    assert!(damage_packets(&mut s, c).is_empty());
    assert!(has_op(&s, c, OP_SimpleMessage));
}

#[tokio::test]
async fn a_chaotic_stab_backstabs_from_the_front_for_the_minimum_and_clears_its_flag() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::ROGUE, 60, NEAR);
    give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
    give_item(&mut s, c, invslot::slotPrimary, 1, |d| {
        d.ItemType = ITEM_1H_PIERCING;
        d.Damage = 1;
        d.Delay = 20;
    });
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    // face the rogue's back to the front: the heading that is NOT behind
    let from = Body::from(&s.entity.clients[&c]);
    let front = [0.0f32, 256.0]
        .into_iter()
        .find(|&h| {
            let mut to = Body::from(&s.entity.npcs[&n]);
            to.pos[3] = h;
            !behind(from, to)
        })
        .expect("one of the two headings is in front");
    s.entity.npcs.get_mut(&n).unwrap().position[3] = front;
    target(&mut s, c, n);
    // SE 253 (FrontalBackstabMinDmg)
    let sp = crate::spell_effects::tests::spell(253, 253, 1, 0, false);
    s.spells.insert_for_test(sp);
    let row = CharacterBuffs {
        spell_id: 253,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(c).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(Buff { row, caster: 0 });
    s.recalculate_buffs(c);
    s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
        .await;
    let hit = damage_packets(&mut s, c)
        .into_iter()
        .find(|h| h.source == c)
        .expect("the chaotic stab");
    assert_eq!(hit.r#type, 8);
    // level 60+: the minimum is level * 2
    let dmg = { hit.damage };
    assert!(dmg >= 120, "{dmg}");
    assert!(!s.chaotic_stab);
}

#[tokio::test]
async fn a_bash_stuns_unless_it_misses_the_roll_or_the_target_resists_or_is_immune() {
    let stunned = |s: &mut Server, n: u16| s.entity.npcs.get_mut(&n).unwrap().combat.stun.active();
    let scripts: [(&[f64], bool); 4] = [
        (&[99.0, 1.0, 0.0], true),  // roll over 98, frontal resist 0, stun resist 0
        (&[0.0], false),            // roll 0 (not over 55)
        (&[99.0, 1.0, 0.0], false), // StunResist 100 below
        (&[99.0, 1.0, 0.0], false), // StunImmunity below
    ];
    for (i, (vals, want)) in scripts.into_iter().enumerate() {
        let mut s = server_with_zone(vals);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let special = if i == 3 { "15,1" } else { "" };
        let n = add_npc(&mut s, 50, 100_000, special, npc_at(2.0, 0.0));
        if i == 2 {
            s.entity
                .npcs
                .get_mut(&n)
                .unwrap()
                .mob
                .buffs
                .stats
                .more
                .stun_resist = 100;
        }
        s.common_damage_bash_stun(c, n, sk::BASH);
        assert_eq!(stunned(&mut s, n), want, "case {i}");
    }
    // StunBashChance 10 lowers the bar from 55 to 45: a roll of 50 stuns
    let mut s = server_with_zone(&[50.0, 1.0, 0.0]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .mob
        .buffs
        .stats
        .more
        .stun_bash_chance = 10;
    s.common_damage_bash_stun(c, n, sk::BASH);
    assert!(stunned(&mut s, n));
    // a kick stuns only from a warrior of PCKickStunLevel (56)
    let mut s = server_with_zone(&[99.0, 1.0, 0.0]);
    let c = add_client(&mut s, class::WARRIOR, 55, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    s.common_damage_bash_stun(c, n, sk::KICK);
    assert!(!stunned(&mut s, n));
    s.entity.clients.get_mut(&c).unwrap().level = 56;
    s.zone.as_mut().unwrap().spawns.random =
        Box::new(crate::random::Scripted::new(&[99.0, 1.0, 0.0]));
    s.common_damage_bash_stun(c, n, sk::KICK);
    assert!(stunned(&mut s, n));
}

#[tokio::test]
async fn immune_fleeing_stops_a_flee_and_sanctuary_fades_on_a_detrimental_cast() {
    // AlwaysFlee 36, FleePercent 100: flees once hurt, unless SPA 342 is on it
    for immune in [false, true] {
        let mut s = server_with_zone(&[]);
        let n = add_npc(&mut s, 50, 100, "36,1^37,100", npc_at(2.0, 0.0));
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.current_hp = 50;
        npc.mob.buffs.stats.more.immune_to_flee = immune;
        s.check_flee(n);
        assert_eq!(s.entity.npcs[&n].ai.flee_mode, !immune, "immune {immune}");
    }
}

#[tokio::test]
async fn taunt_moves_the_taunter_to_the_top_of_the_hate_list() {
    let mut s = server_with_zone(&[]);
    let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let other = add_client(&mut s, class::WARRIOR, 50, [1.0, 0.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    hate(&mut s, n, other, 500);
    hate(&mut s, n, tank, 10);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(other);
    give_skill(&mut s, tank, sk::TAUNT, 100, 200);
    target(&mut s, tank, n);
    // the scripted roll draws the lowest value, so the 50 % modern taunt lands
    s.handle_taunt(tank, &u32::from(n).to_le_bytes()).await;
    assert_eq!(s.entity.npcs[&n].combat.hate.target(), Some(tank));
    // (500 - 10) + 0 + TauntOverAggro 0 + 1 on top of the 10 it had
    assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(tank), 10 + 491);
    // the timer blocks the next one
    clear(&mut s, tank);
    s.handle_taunt(tank, &u32::from(n).to_le_bytes()).await;
    assert!(has_op(&s, tank, OP_SpecialMesg));
    // taunt immune NPCs cannot be taunted
    let imm = add_npc(&mut s, 50, 100, "28,1", npc_at(2.5, 0.0));
    hate(&mut s, imm, other, 500);
    s.taunt(tank, imm, true, 0, false, 0).await;
    assert_eq!(s.entity.npcs[&imm].combat.hate.target(), Some(other));
}

/// `IsAttackAllowed`: "can't damage own pet" is `GetOwner()` of any kind, an NPC's pet included (aggro.cpp:763-770).
#[tokio::test]
async fn an_npc_cannot_attack_its_own_pet_nor_the_pet_its_owner() {
    let mut s = server_with_zone(&[]);
    let owner = add_npc(&mut s, 50, 100_000, "", NEAR);
    let mut pet = Npc::new(Arc::new(NpcType::default()), 0, [1.0, 1.0, 3.0, 0.0], None);
    pet.max_hp = 100;
    pet.current_hp = 100;
    pet.pet = Some(crate::pets::PetState::new(
        owner,
        b"Owner".to_vec(),
        crate::pets::pet_type::NORMAL,
        0,
        0,
    ));
    let pet = s.add_npc(pet);
    assert!(!s.attack_allowed(owner, pet));
    assert!(!s.attack_allowed(pet, owner));
    let stranger = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 2.0));
    assert!(s.attack_allowed(stranger, pet), "a stranger's NPC may");
    // a swarm pet has only the swarm owner (`GetOwner` falls back to it)
    let mut swarm = Npc::new(Arc::new(NpcType::default()), 0, [1.0, 1.0, 3.0, 0.0], None);
    swarm.max_hp = 100;
    swarm.current_hp = 100;
    swarm.swarm = Some(crate::pet_kinds::SwarmInfo {
        owner,
        owner_bonus: Default::default(),
        duration: crate::timer::Timer::new(60_000),
        target: 0,
    });
    let swarm = s.add_npc(swarm);
    assert!(!s.attack_allowed(owner, swarm));
    assert!(!s.attack_allowed(swarm, owner));
    assert!(s.attack_allowed(stranger, swarm));
}

/// `Mob::Taunt` returns at once for a taunter under Divine Aura and for a charmed NPC (special_attacks.cpp:2240).
#[tokio::test]
async fn a_divine_aura_taunter_and_a_charmed_npc_taunt_nothing() {
    for (aura, charmed, taunts) in [
        (false, false, true),
        (true, false, false),
        (false, true, false),
    ] {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let other = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        hate(&mut s, n, other, 500);
        let taunter = if charmed {
            let mut c = Npc::new(Arc::new(Default::default()), 0, [2.0, 0.0, 0.0, 0.0], None);
            c.level = 50;
            c.pet = Some(crate::pets::PetState::new(
                tank,
                b"Tank".to_vec(),
                crate::pets::pet_type::CHARMED,
                0,
                0,
            ));
            s.add_npc(c)
        } else {
            tank
        };
        if aura {
            s.entity.clients.get_mut(&tank).unwrap().buffs.divine_aura = true;
        }
        s.taunt(taunter, n, true, 0, true, 0).await;
        assert_eq!(
            s.entity.npcs[&n].combat.hate.contains(taunter),
            taunts,
            "aura {aura} charmed {charmed}"
        );
    }
}

/// A taunted NPC of a race that speaks answers SUCCESSFUL_TAUNT (1095, the GENERIC_STRINGID_SAY argument) to the
/// clients near
/// (`NPC::CanTalk`); one that does not (race 0) stays quiet. Before, no NPC said anything.
#[tokio::test]
async fn a_taunted_npc_that_can_talk_answers() {
    let mut s = server_with_zone(&[]);
    let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let said = |s: &mut Server| {
        let c = s.entity.clients.get_mut(&tank).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, d)| *op == OP_FormattedMessage && d.windows(5).any(|w| w == b"1095\0"))
            .count();
        c.outbox.clear();
        n
    };
    for (race, want) in [(1u16, 1), (0, 0)] {
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        s.entity.npcs.get_mut(&n).unwrap().race = race;
        said(&mut s);
        s.taunt(tank, n, true, 0, false, 0).await;
        assert_eq!(said(&mut s), want, "race {race}");
    }
}

// ---- ranged ---------------------------------------------------------------------------

fn archer(s: &mut Server) -> u16 {
    let c = add_client(s, class::RANGER, 50, NEAR);
    give_skill(s, c, sk::ARCHERY, 100, 200);
    give_item(s, c, invslot::slotRange, 1, |d| {
        d.ItemType = ITEM_BOW;
        d.Range = 100;
        d.Delay = 30;
        d.Damage = 20;
    });
    give_item(s, c, invslot::slotAmmo, 20, |d| {
        d.ItemType = ITEM_ARROW;
        d.Range = 100;
        d.Damage = 8;
    });
    c
}

/// `Client::Process`: `ranged_timer.Start()` after every look at the auto fire, the shot or not. A bow without arrows said
/// "you have no ammo" once per shot delay (C++: 24 times in 30 s); before, it said it on every tick (938 times).
#[tokio::test]
async fn auto_fire_without_ammo_complains_once_per_shot_delay() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::RANGER, 50, NEAR);
    give_skill(&mut s, c, sk::ARCHERY, 100, 200);
    give_item(&mut s, c, invslot::slotRange, 1, |d| {
        d.ItemType = ITEM_BOW;
        d.Range = 100;
        d.Delay = 30;
        d.Damage = 20;
    });
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.entity.clients.get_mut(&c).unwrap().combat.auto_fire = true;
    s.entity.clients.get_mut(&c).unwrap().outbox.clear();
    for _ in 0..5 {
        s.auto_fire_tick(c).await;
    }
    let said = s.entity.clients[&c]
        .outbox
        .iter()
        .filter(|(_, d)| d.windows(8).any(|w| w == b"no ammo!"))
        .count();
    assert_eq!(said, 1, "one complaint, then the ranged timer runs");
}

#[tokio::test]
async fn archery_shoots_in_range_consumes_an_arrow_and_obeys_the_ranged_timer() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    // Mob::SendItemAnimation: the arrow's picture flies with the hit
    let (_, b) = s.entity.clients[&c]
        .outbox
        .iter()
        .find(|(op, _)| *op == eq_rof2::ops::OP_SomeItemPacketMaybe)
        .expect("the arrow animation");
    let p: eq_rof2::structs::emu::Arrow_Struct = eq_rof2::pod::read(b).unwrap();
    assert_eq!(
        ({ p.skill }, { p.item_type }),
        (7, 27),
        "Archery on the wire"
    );
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the arrow")
            .r#type,
        7
    );
    assert!(s.entity.npcs[&n].combat.hate.contains(c));
    assert_eq!(
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges,
        19
    );
    // the shot delay (30 * 100 ms) blocks the next
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(damage_packets(&mut s, c).is_empty());
    crate::timer::set_for_test(10_000 + 3_100);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(!damage_packets(&mut s, c).is_empty());
    assert_eq!(
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges,
        18
    );
}

/// `Client::RangedAttack` returns for a feared player, one under Divine Aura (a GM may shoot) and one feigning death
/// (special_attacks.cpp:975-985): no arrow flies and none is used.
#[tokio::test]
async fn a_feared_or_divine_aura_archer_does_not_shoot() {
    // (feared, divine aura, gm, feigned, lies, shoots); lies: special_attacks.cpp:982, GetAppearance() == eaDead
    for (feared, aura, gm, feigned, lies, shoots) in [
        (false, false, false, false, false, true),
        (true, false, false, false, false, false),
        (false, true, false, false, false, false),
        (false, true, true, false, false, true),
        (false, false, false, true, false, false),
        (false, false, false, false, true, false),
    ] {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.buffs.feared = feared;
        cl.buffs.divine_aura = aura;
        cl.pp.gm = u8::from(gm);
        cl.combat.feigned = feigned;
        if lies {
            cl.combat.appearance = crate::npc::EA_DEAD;
        }
        // (the auto fire reaches it with no earlier fear test: client_process.cpp:363)
        s.ranged_volley(c, n).await;
        assert_eq!(
            !damage_packets(&mut s, c).is_empty(),
            shoots,
            "feared {feared} aura {aura} gm {gm} feigned {feigned} lies {lies}"
        );
    }
}

/// `Client::ThrowingAttack` lets a bard throw in the middle of a cast (`IsCasting() && GetClass() != Bard`), while a bard's arrow
/// and another class's throw are stopped by the cast (special_attacks.cpp:975-985, 1599-1605).
#[tokio::test]
async fn only_a_bard_throws_while_casting() {
    // (class, throws a thrown item, shoots)
    for (bard, thrown, shoots) in [
        (true, true, true),
        (false, true, false),
        (true, false, false),
    ] {
        let mut s = server_with_zone(&[]);
        s.rules.set("Combat:ProjectileDmgOnImpact", "false");
        let c = add_client(
            &mut s,
            if bard { class::BARD } else { class::RANGER },
            50,
            NEAR,
        );
        if thrown {
            give_skill(&mut s, c, sk::THROWING, 100, 200);
            give_item(&mut s, c, invslot::slotRange, 20, |d| {
                d.ItemType = ITEM_SMALL_THROWING;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = 20;
            });
        } else {
            give_skill(&mut s, c, sk::ARCHERY, 100, 200);
            give_item(&mut s, c, invslot::slotRange, 1, |d| {
                d.ItemType = ITEM_BOW;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = 20;
            });
            give_item(&mut s, c, invslot::slotAmmo, 20, |d| {
                d.ItemType = ITEM_ARROW;
                d.Range = 100;
                d.Damage = 8;
            });
        }
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.entity.clients.get_mut(&c).unwrap().casting.active = Some(crate::spells::Cast::npc(
            std::sync::Arc::new(crate::spell_effects::tests::spell(5301, 193, 1, 0, true)),
            n,
            3000,
            0,
            0,
        ));
        if thrown {
            s.throwing_volley(c, n).await;
        } else {
            s.ranged_volley(c, n).await;
        }
        assert_eq!(
            !damage_packets(&mut s, c).is_empty(),
            shoots,
            "bard {bard} thrown {thrown}"
        );
    }
}

/// A fork's ranged skill: its client's shots read, train and cap on that skill (id 78 here), the
/// stock archer next to it still trains Archery, and a skill id past the profile is refused.
struct Gun(u16);
impl crate::hooks::ZoneHooks for Gun {
    fn extra_skills(&self) -> &'static [(u8, &'static str)] {
        &[(78, "Fork Ranged")]
    }
    fn ranged_skill(&self, _: &Server, client: u16, item: u32) -> Option<usize> {
        (client == self.0 && item != 0).then_some(78)
    }
}

#[tokio::test]
async fn a_forks_ranged_skill_trains_on_its_own_slot_and_stock_archers_keep_archery() {
    let mut s = server_with_zone(&[]);
    let gun = archer(&mut s);
    let bow = archer(&mut s);
    s.hooks = std::sync::Arc::new(Gun(gun));
    for c in [gun, bow] {
        give_skill(&mut s, c, 78, 1, 200);
        give_skill(&mut s, c, sk::ARCHERY, 1, 200);
        give_item(&mut s, c, invslot::slotAmmo, 1000, |d| {
            d.ItemType = ITEM_ARROW;
            d.Range = 100;
            d.Damage = 8;
        });
    }
    assert_eq!(s.highest_skill(), 78);
    assert!(s.skill_names().contains(&(78, "Fork Ranged")));
    // the shot of the gun reads the skill's value as its Archery value, the bow's its own
    s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 150;
    let range = |s: &Server, c| {
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotRange)
            .unwrap()
            .id()
    };
    assert_eq!(
        s.shooter(gun, range(&s, gun)).unwrap().skill[sk::ARCHERY],
        150
    );
    assert_eq!(
        s.shooter(bow, range(&s, bow)).unwrap().skill[sk::ARCHERY],
        1
    );
    s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 1;
    // an unusable skill (0xFFFFFFFF) reads as no skill, a slot past the profile is never used
    s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = u32::MAX;
    assert_eq!(
        s.shooter(gun, range(&s, gun)).unwrap().skill[sk::ARCHERY],
        0
    );
    s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 1;
    assert!(!s.check_increase_skill(gun, crate::zonedb::MAX_PP_SKILL, None, 0));
    let n = add_npc(&mut s, 50, 10_000_000, "", npc_at(80.0, 0.0));
    for c in [gun, bow] {
        target(&mut s, c, n);
    }
    for i in 0..400u32 {
        crate::timer::set_for_test(10_000 + 3_100 * (i + 1));
        for c in [gun, bow] {
            s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
                .await;
        }
    }
    let skills = |c| {
        let p = s.entity.clients[&c].pp.skills;
        (p[sk::ARCHERY], p[78])
    };
    let (g, b) = (skills(gun), skills(bow));
    assert_eq!(g.0, 1, "the gun never trains Archery");
    assert!(g.1 > 1, "the gun trains its skill: {g:?}");
    assert!(b.0 > 1, "the stock archer trains Archery: {b:?}");
    assert_eq!(b.1, 1, "and not the fork's skill");
}

/// `Combat:ProjectileDmgOnImpact` (upstream's default): the arrow leaves at once (and is used up), the damage
/// comes when it arrives.
#[tokio::test]
async fn archery_with_projectile_damage_on_impact_hurts_when_the_arrow_arrives() {
    let mut s = server_with_zone(&[]);
    s.rules.set("Combat:ProjectileDmgOnImpact", "true");
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(damage_packets(&mut s, c).is_empty(), "nothing yet");
    assert_eq!(s.spell_projectiles[&c].len(), 1);
    let ammo = |s: &Server| {
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges
    };
    assert_eq!(ammo(&s), 19, "the arrow is spent when it leaves");
    s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
    s.process_spell_projectiles().await;
    s.process_spell_projectiles().await;
    assert!(s.spell_projectiles.is_empty());
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the arrow")
            .r#type,
        7
    );
    assert!(s.entity.npcs[&n].combat.hate.contains(c));
}

/// The combat proc of a bow fires when the arrow hits: at once, or when the arrow that flies arrives
/// (the tail of `Mob::DoArcheryAttackDmg`). A thrown item's proc fires too (`Mob::DoThrowingAttackDmg`).
#[tokio::test]
async fn a_bow_and_a_thrown_item_proc_when_the_shot_lands() {
    fn nuke(id: u16, damage: i32) -> crate::spell_data::SpellData {
        let mut n = crate::spell_data::SpellData::from_row(Default::default(), id);
        n.formula.effect_id = [254; 12];
        // SE_CurrentHPOnce: direct damage
        n.formula.effect_id[0] = 79;
        n.formula.formula[0] = 100;
        n.formula.base_value[0] = -damage;
        n.formula.target_type = 5;
        n.formula.detrimental = true;
        n.formula.classes = [255; 16];
        n
    }
    for (flies, thrown) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = server_with_zone(&[]);
        s.rules.set(
            "Combat:ProjectileDmgOnImpact",
            if flies { "true" } else { "false" },
        );
        s.spells.insert_for_test(nuke(800, 5000));
        let c = archer(&mut s);
        if thrown {
            give_skill(&mut s, c, sk::THROWING, 100, 200);
            give_item(&mut s, c, invslot::slotRange, 20, |d| {
                d.ItemType = ITEM_SMALL_THROWING;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = 20;
                d.Proc.Effect = 800;
            });
        } else {
            give_item(&mut s, c, invslot::slotRange, 1, |d| {
                d.ItemType = ITEM_BOW;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = 20;
                d.Proc.Effect = 800;
            });
        }
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        let skill = if thrown { sk::THROWING } else { sk::ARCHERY };
        s.op_combat_ability(c, u32::from(n), RANGED, skill).await;
        if flies {
            assert_eq!(s.entity.npcs[&n].current_hp, 100_000, "still in the air");
            s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
            s.process_spell_projectiles().await;
            s.process_spell_projectiles().await;
        }
        let hp = s.entity.npcs[&n].current_hp;
        assert!(
            hp <= 95_000,
            "the proc of 5000 hit (flies {flies}, thrown {thrown}): {hp}"
        );
    }
}

/// A server with a double ranged attack of 100 percent on a client with a thrown stack of 20 (or a bow and 20 arrows).
fn double_ranged_thrower(s: &mut Server, thrown: bool) -> (u16, u16) {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let c = archer(s);
    if thrown {
        give_skill(s, c, sk::THROWING, 100, 200);
        give_item(s, c, invslot::slotRange, 20, |d| {
            d.ItemType = ITEM_SMALL_THROWING;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = 20;
        });
    }
    let n = add_npc(s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(s, c, n);
    s.spells.insert_for_test(crate::spell_effects::tests::spell(
        347, 347, 100, 100, false,
    ));
    let row = CharacterBuffs {
        spell_id: 347,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(c).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(Buff { row, caster: 0 });
    (c, n)
}

/// The second throw of a double ranged attack waits for the ranged timer the first throw has just started: upstream
/// special_attacks.cpp:1537 reads `(!CanDoubleAttack && attack timer) || ranged timer`, so only the attack timer is skipped.
/// A double arrow is not held back, its check is `!CanDoubleAttack && (attack timer || ranged timer)` (:872).
#[tokio::test]
async fn a_double_throw_waits_for_the_ranged_timer_a_double_arrow_does_not() {
    for (thrown, left) in [(false, 18), (true, 19)] {
        let mut s = server_with_zone(&[]);
        let (c, n) = double_ranged_thrower(&mut s, thrown);
        if thrown {
            s.throwing_volley(c, n).await;
        } else {
            s.ranged_volley(c, n).await;
        }
        let slot = if thrown {
            invslot::slotRange
        } else {
            invslot::slotAmmo
        };
        let charges = s.entity.clients[&c].items.inv.get(slot).unwrap().charges;
        assert_eq!(charges, left, "thrown {thrown}");
    }
}

/// The extra shot of a double ranged attack is `RangedAttack(GetTarget(), true)`: a target the first shot killed is no longer
/// the client's (`NPC::Death`, attack.cpp:2973-2974), so the shot at nobody is silent. A bow whose last arrow killed its
/// target did not complain "you have no ammo!" about an arrow that was not meant to be shot.
#[tokio::test]
async fn the_extra_shot_after_a_kill_is_at_nobody_and_says_nothing() {
    let mut s = server_with_zone(&[]);
    let (c, n) = double_ranged_thrower(&mut s, false);
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .items
        .inv
        .get_mut(invslot::slotAmmo)
        .unwrap()
        .charges = 1;
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 1;
    s.entity.clients.get_mut(&c).unwrap().outbox.clear();
    s.ranged_volley(c, n).await;
    assert!(!s.entity.npcs.contains_key(&n), "the arrow killed it");
    let said = s.entity.clients[&c]
        .outbox
        .iter()
        .filter(|(_, d)| d.windows(8).any(|w| w == b"no ammo!"))
        .count();
    assert_eq!(said, 0, "no second shot, no complaint");
}

/// `Client::RangedAttack` and `ThrowingAttack` wait for the attack timer as well (upstream special_attacks.cpp:872, 1537): a
/// client whose auto attack timer is running and not up does not shoot or throw until it is.
#[tokio::test]
async fn the_first_shot_waits_for_the_attack_timer() {
    for thrown in [false, true] {
        let mut s = server_with_zone(&[]);
        let (c, n) = double_ranged_thrower(&mut s, thrown);
        let slot = if thrown {
            invslot::slotRange
        } else {
            invslot::slotAmmo
        };
        let charges = |s: &Server| s.entity.clients[&c].items.inv.get(slot).unwrap().charges;
        crate::timer::set_for_test(10_000);
        s.cl(c).unwrap().combat.timers.primary.start(4_000);
        if thrown {
            s.throwing_attack(c, n, false).await;
        } else {
            s.ranged_attack(c, n, false).await;
        }
        assert_eq!(
            charges(&s),
            20,
            "thrown {thrown}: the attack timer is running"
        );
        crate::timer::set_for_test(15_000);
        if thrown {
            s.throwing_attack(c, n, false).await;
        } else {
            s.ranged_attack(c, n, false).await;
        }
        assert_eq!(charges(&s), 19, "thrown {thrown}: the attack timer is up");
    }
}

/// `Handle_OP_AutoAttack(0)` disables the ranged timer without touching its clock (client_packet.cpp:3530), and
/// `SetAttackTimer()` (a `CalcBonuses`, the auto attack or fire starting, the ranged command) enables it again with the shot
/// delay: a timer whose time ran out is up at once, one still running keeps its clock. While it is off the auto fire does not
/// shoot (`ranged_timer.Check(false)`).
#[tokio::test]
async fn auto_attack_off_disables_the_ranged_timer_and_set_attack_timer_enables_it_with_its_clock()
{
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.cl(c).unwrap().combat.auto_fire = true;
    let ammo = |s: &Server| {
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges
    };
    // a ranged timer running for 5 s since t = 10 000, disabled at 11 000
    crate::timer::set_for_test(10_000);
    s.cl(c).unwrap().combat.ranged.start(5_000);
    crate::timer::set_for_test(11_000);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    assert!(s.entity.clients[&c].combat.ranged.is_off());
    assert!(
        !s.cl(c).unwrap().combat.ranged.active(),
        "off holds nothing back"
    );
    // the auto fire does not shoot while it is off, however long it waits
    crate::timer::set_for_test(30_000);
    s.auto_fire_tick(c).await;
    assert_eq!(ammo(&s), 20, "no shot with the timer off");
    // `CalcBonuses` ends in `SetAttackTimer()`: on again, its clock kept, so the time that ran out while it was off is up
    let (d, r) = (&s.combat_data.clone(), &s.rules.clone());
    s.cl(c).unwrap().calc_bonuses(d, r);
    let t = &mut s.cl(c).unwrap().combat.ranged;
    assert!(!t.is_off() && !t.active(), "up at once, not a new delay");
    s.auto_fire_tick(c).await;
    assert_eq!(ammo(&s), 19, "the next look shoots");
    // a timer still running when it is switched off and on again keeps its clock: the rest of the delay, not a new one
    crate::timer::set_for_test(40_000);
    s.cl(c).unwrap().combat.ranged.start(3_000);
    crate::timer::set_for_test(41_000);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    s.handle_auto_attack(c, &[1, 0, 0, 0]);
    let t = &mut s.cl(c).unwrap().combat.ranged;
    assert!(!t.is_off() && t.active(), "2 s of the 3 s are left");
    crate::timer::set_for_test(43_100);
    assert!(!s.cl(c).unwrap().combat.ranged.active());
}

/// The ranged command calls `SetAttackTimer()` before the shot (upstream special_attacks.cpp:381, 393): the timer a client
/// switched off with the auto attack is enabled again with its clock where it was, so the shot waits for what is left of the
/// delay (3 s of the bow, 1.5 s gone) and flies once it is up.
#[tokio::test]
async fn the_ranged_command_enables_the_ranged_timer_again_with_its_clock() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    crate::timer::set_for_test(10_000);
    s.cl(c).unwrap().combat.ranged.start(5_000);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    assert!(s.entity.clients[&c].combat.ranged.is_off());
    crate::timer::set_for_test(11_500);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(
        damage_packets(&mut s, c).is_empty(),
        "the delay is not over"
    );
    assert!(!s.entity.clients[&c].combat.ranged.is_off());
    crate::timer::set_for_test(13_100);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(!damage_packets(&mut s, c).is_empty(), "the arrow flew");
}

/// `/autofire` on runs `SetAttackTimer()`, which only sets the delay of an enabled ranged timer (`SetAtTrigger(speed, false,
/// false)`, upstream attack.cpp:6699-6700): it does not start it, so the first look shoots at once.
#[tokio::test]
async fn auto_fire_on_does_not_restart_the_ranged_timer() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    crate::timer::set_for_test(10_000);
    s.handle_auto_fire(c, &[1]);
    assert!(s.entity.clients[&c].combat.auto_fire);
    assert!(!s.cl(c).unwrap().combat.ranged.active(), "not started");
    s.auto_fire_tick(c).await;
    assert!(
        !damage_packets(&mut s, c).is_empty(),
        "the first look shoots"
    );
}

/// A client that never shot has a ranged timer whose last start is long past (`ranged_timer(2000)` starts in the `Mob`
/// constructor, mob.cpp:107): `/autoattack` off and on again does not hold the melee back for a shot delay, and the ranged
/// command after the off shoots at once.
#[tokio::test]
async fn auto_attack_off_does_not_make_a_timer_that_never_shot_wait() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    crate::timer::set_for_test(100_000);
    s.handle_auto_attack(c, &[1, 0, 0, 0]);
    crate::timer::set_for_test(100_500);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    crate::timer::set_for_test(101_000);
    s.handle_auto_attack(c, &[1, 0, 0, 0]);
    let t = &mut s.cl(c).unwrap().combat.ranged;
    assert!(!t.is_off() && !t.is_active(), "up: it never shot");

    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    crate::timer::set_for_test(200_000);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    crate::timer::set_for_test(200_500);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(!damage_packets(&mut s, c).is_empty(), "the arrow flew");
}

/// Lua `SetExtraHaste` leaves a disabled ranged timer off (upstream `Mob::SetExtraHaste`, mob.cpp:8521, calls no
/// `SetAttackTimer`), while `Client::AI_Start` calls it (mob_ai.cpp:477) and switches it on. An AI controlled client's
/// `/autoattack` on clears `auto_fire` too (client_packet.cpp:3536).
#[tokio::test]
async fn extra_haste_keeps_the_ranged_timer_off_and_ai_start_enables_it() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    s.handle_auto_attack(c, &[0, 0, 0, 0]);
    s.cl(c).unwrap().combat.ranged.start(3_000);
    s.cl(c).unwrap().combat.ranged.disable();
    s.quest_mob_more_set(c, "SetExtraHaste", [40.0, 0.0, 0.0, 0.0])
        .await;
    assert!(s.entity.clients[&c].combat.ranged.is_off());
    s.client_ai_start(c);
    assert!(!s.entity.clients[&c].combat.ranged.is_off());
    s.cl(c).unwrap().combat.auto_fire = true;
    s.handle_auto_attack(c, &[1, 0, 0, 0]);
    let cb = &s.entity.clients[&c].combat;
    assert!(cb.auto_attack && !cb.auto_fire);
}

/// `Handle_OP_AutoAttack(1)` has no check for the dead (client_packet.cpp:3535-3541).
#[tokio::test]
async fn auto_attack_on_sets_the_flag_of_a_dead_client_too() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    s.cl(c).unwrap().combat.dead = true;
    s.handle_auto_attack(c, &[1, 0, 0, 0]);
    assert!(s.entity.clients[&c].combat.auto_attack);
}

/// `Client::SetAttackTimer` of the range slot (upstream attack.cpp:6650-6705): an item it times gives its own delay, any other
/// the hand to hand delay (a small thrown item is of a type it does not swing, a bow with no damage is no weapon); the Hundred
/// Hands change goes to everything but a bow it times, which gets the quiver haste cap instead.
#[tokio::test]
async fn the_ranged_delay_is_the_range_items_or_the_fists_with_hundred_hands_for_all_but_a_bow() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .buffs
        .stats
        .hundred_hands = 100;
    let ms = |s: &Server| s.entity.clients[&c].combat.ranged_ms;
    // the fists (35): the revamp adds a tenth of the speed per 100, the old rule 100 % of the delay
    s.rules.set("Spells:Jun182014HundredHandsRevamp", "true");
    s.start_ranged_timer(c);
    assert_eq!(ms(&s), 3850);
    s.rules.set("Spells:Jun182014HundredHandsRevamp", "false");
    s.start_ranged_timer(c);
    assert_eq!(ms(&s), 7000);
    let range_item = |s: &mut Server, item_type: u8, damage: u32| {
        give_item(s, c, invslot::slotRange, 1, |d| {
            d.ItemType = item_type;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = damage;
        });
        s.start_ranged_timer(c);
        ms(s)
    };
    // a bow that is a weapon: its own delay, the quiver haste cap decides, Hundred Hands does not
    assert_eq!(range_item(&mut s, ITEM_BOW, 20), 3000);
    // a bow with no damage is no weapon to `SetAttackTimer`: the fists' delay and Hundred Hands
    assert_eq!(range_item(&mut s, ITEM_BOW, 0), 7000);
    // a small thrown item (type 19) is not a type it swings: the fists' delay too
    assert_eq!(range_item(&mut s, ITEM_SMALL_THROWING, 20), 7000);
    // a large thrown item (type 7) is: its own delay, with Hundred Hands
    assert_eq!(range_item(&mut s, ITEM_LARGE_THROWING, 20), 6000);
    // martial and two handed piercing items are types it swings too
    assert_eq!(range_item(&mut s, ITEM_MARTIAL, 20), 6000);
    assert_eq!(range_item(&mut s, ITEM_2H_PIERCING, 20), 6000);
    // an item that is not a common one (a bag) is none: the fists' delay
    give_item(&mut s, c, invslot::slotRange, 1, |d| {
        d.ItemClass = 1;
        d.ItemType = ITEM_LARGE_THROWING;
        d.Range = 100;
        d.Delay = 30;
        d.Damage = 20;
    });
    s.start_ranged_timer(c);
    assert_eq!(ms(&s), 7000);
}

/// The reuse factor of the combat ability command and the ReuseTime of `Client::DoClassAttacks` use the client's capped
/// `GetHaste()` (upstream special_attacks.cpp:412, 2057): a level 20 with 60 % spell haste is at 45 %, so the factor is 40
/// (the uncapped `Mob::GetHaste` gives 38) and a frenzy's reuse is 6 s (5 s).
#[tokio::test]
async fn the_ability_reuse_uses_the_clients_capped_haste() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 20, NEAR);
    s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 60;
    let m = s.fighter(c).unwrap();
    assert_eq!(s.ability_reuse_haste_modifier(&m), 40);
    assert_eq!(s.class_attack_reuses(c).1, 6);
    // no haste: the 100-based quirk halves the factor, and the class attack's reuse is the base minus one
    s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 0;
    let m = s.fighter(c).unwrap();
    assert_eq!(s.ability_reuse_haste_modifier(&m), 50);
    assert_eq!(s.class_attack_reuses(c).1, 9);
}

/// `Client::SetAttackTimer` divides by `GetHaste()` of the client, `Client::CalcHaste` (upstream client.h:600), which caps the
/// haste of the spells at the level plus 25: a level 20 with 60 % spell haste is at 45 %, a bow of delay 30 is 2068 ms (the
/// uncapped `Mob::GetHaste` would give 1875).
#[tokio::test]
async fn the_ranged_delay_uses_the_clients_capped_haste() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::RANGER, 20, NEAR);
    give_item(&mut s, c, invslot::slotRange, 1, |d| {
        d.ItemType = ITEM_BOW;
        d.Range = 100;
        d.Delay = 30;
        d.Damage = 20;
    });
    s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 60;
    s.start_ranged_timer(c);
    assert_eq!(s.entity.clients[&c].combat.ranged_ms, 2068);
}

/// The auto fire does not start the ranged timer after its volley (upstream client_process.cpp:358-373): the shot's own
/// `ranged_timer.Check()` does, past the attack timer. A shot the attack timer holds back leaves the ranged timer alone, so
/// the next look tries again.
#[tokio::test]
async fn the_auto_fire_tries_again_at_once_when_the_attack_timer_held_the_shot() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.cl(c).unwrap().combat.auto_fire = true;
    let ammo = |s: &Server| {
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges
    };
    crate::timer::set_for_test(10_000);
    s.cl(c).unwrap().combat.timers.primary.start(4_000);
    s.auto_fire_tick(c).await;
    assert_eq!(ammo(&s), 20, "held back by the attack timer");
    assert!(
        !s.entity.clients[&c].combat.ranged.is_active(),
        "the ranged timer was not started"
    );
    crate::timer::set_for_test(14_500);
    s.auto_fire_tick(c).await;
    assert_eq!(ammo(&s), 19, "the next look shoots");
    assert!(s.entity.clients[&c].combat.ranged.is_active());
}

/// A throw that fails late (out of range) has started the ranged timer with its own check, so the second throw of a double
/// ranged attack is held by it and the complaint comes once (upstream special_attacks.cpp:1537).
#[tokio::test]
async fn a_failed_throw_leaves_the_ranged_timer_running_and_complains_once() {
    let mut s = server_with_zone(&[]);
    let (c, _) = double_ranged_thrower(&mut s, true);
    let far = add_npc(&mut s, 50, 100_000, "", npc_at(900.0, 0.0));
    target(&mut s, c, far);
    crate::timer::set_for_test(10_000);
    clear(&mut s, c);
    s.throwing_volley(c, far).await;
    assert!(s.entity.clients[&c].combat.ranged.is_active());
    assert_eq!(
        s.entity.clients[&c].outbox.len(),
        1,
        "one complaint, not one per throw"
    );
}

/// Double Ranged Attack (SE 347, 100 percent): one command looses two arrows, the second one past the
/// ranged timer.
#[tokio::test]
async fn double_ranged_attack_looses_a_second_arrow() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.spells.insert_for_test(crate::spell_effects::tests::spell(
        347, 347, 100, 100, false,
    ));
    let row = CharacterBuffs {
        spell_id: 347,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    };
    let b = s.buffs_mut(c).unwrap();
    b.slots.resize_with(4, || None);
    b.slots[0] = Some(Buff { row, caster: 0 });
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    let arrows = damage_packets(&mut s, c)
        .iter()
        .filter(|h| h.source == c && h.r#type == 7)
        .count();
    assert_eq!(arrows, 2);
    assert_eq!(
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotAmmo)
            .unwrap()
            .charges,
        18
    );
}

#[tokio::test]
async fn archery_checks_range_too_close_and_ammo() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let far = add_npc(&mut s, 50, 100_000, "", npc_at(900.0, 0.0));
    target(&mut s, c, far);
    crate::timer::set_for_test(10_000);
    s.op_combat_ability(c, u32::from(far), RANGED, sk::ARCHERY)
        .await;
    assert!(damage_packets(&mut s, c).is_empty());
    assert!(has_op(&s, c, OP_SimpleMessage));
    // too close (under Combat:MinRangedAttackDist 25); every command starts the ranged timer with its own check, so a shot
    // delay passes between them
    crate::timer::set_for_test(20_000);
    let near = add_npc(&mut s, 50, 100_000, "", npc_at(10.0, 0.0));
    target(&mut s, c, near);
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(near), RANGED, sk::ARCHERY)
        .await;
    assert!(damage_packets(&mut s, c).is_empty());
    // no ammo
    crate::timer::set_for_test(30_000);
    let ok = add_npc(&mut s, 50, 100_000, "", npc_at(60.0, 0.0));
    target(&mut s, c, ok);
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .items
        .inv
        .delete_item(invslot::slotAmmo, 0);
    clear(&mut s, c);
    s.op_combat_ability(c, u32::from(ok), RANGED, sk::ARCHERY)
        .await;
    assert!(damage_packets(&mut s, c).is_empty());
    assert!(has_op(&s, c, OP_SpecialMesg));
}

#[tokio::test]
async fn the_last_arrow_comes_from_a_quiver_stack() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    // one arrow in the ammo slot, a quiver in the first general slot with a stack of the same
    s.entity
        .clients
        .get_mut(&c)
        .unwrap()
        .items
        .inv
        .delete_item(invslot::slotAmmo, 0);
    let arrow = test_item(5555, |d| {
        d.ItemType = ITEM_ARROW;
        d.Range = 100;
        d.Damage = 8;
        d.Classes = 0xffff;
        d.Races = 0xffff;
    });
    let mut ids = Serials::default();
    let inv = &mut s.entity.clients.get_mut(&c).unwrap().items.inv;
    inv.put_item(
        invslot::slotAmmo,
        ItemInstance::new(arrow.clone(), 1, &mut ids),
    );
    let mut quiver = ItemInstance::new(
        test_item(6000, |d| {
            d.ItemClass = 1;
            d.BagType = BAG_QUIVER;
            d.BagSlots = 8;
        }),
        0,
        &mut ids,
    );
    quiver.put(0, ItemInstance::new(arrow, 10, &mut ids));
    inv.put_item(invslot::GENERAL_BEGIN, quiver);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
        .await;
    assert!(!damage_packets(&mut s, c).is_empty());
    // the single arrow stayed in the ammo slot, the quiver stack paid
    let inv = &s.entity.clients[&c].items.inv;
    assert_eq!(inv.get(invslot::slotAmmo).unwrap().charges, 1);
    let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
    assert_eq!(inv.get(slot).unwrap().charges, 9);
}

#[tokio::test]
async fn throwing_spends_the_thrown_stack() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::ROGUE, 50, NEAR);
    give_skill(&mut s, c, sk::THROWING, 100, 200);
    give_item(&mut s, c, invslot::slotRange, 5, |d| {
        d.ItemType = ITEM_SMALL_THROWING;
        d.Range = 60;
        d.Damage = 9;
        d.Delay = 20;
    });
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(40.0, 0.0));
    target(&mut s, c, n);
    s.op_combat_ability(c, u32::from(n), RANGED, sk::THROWING)
        .await;
    let hits = damage_packets(&mut s, c);
    assert_eq!(
        hits.iter()
            .find(|h| h.source == c)
            .expect("the throw")
            .r#type,
        51
    );
    assert_eq!(
        s.entity.clients[&c]
            .items
            .inv
            .get(invslot::slotRange)
            .unwrap()
            .charges,
        4
    );
}

#[tokio::test]
async fn a_ranged_kill_ends_in_a_corpse() {
    let mut s = server_with_zone(&[]);
    let c = archer(&mut s);
    let n = add_npc(&mut s, 50, 1, "", npc_at(80.0, 0.0));
    target(&mut s, c, n);
    for i in 0..20 {
        crate::timer::set_for_test(10_000 + i * 4_000);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        if !s.entity.npcs.get(&n).is_some_and(|n| n.current_hp > 0) {
            break;
        }
    }
    assert!(
        !s.entity
            .npcs
            .get(&n)
            .is_some_and(|n| n.current_hp > 0 && !n.p_depop)
    );
    assert!(has_op(&s, c, OP_Death));
}

#[tokio::test]
async fn an_npc_with_the_ranged_attack_ability_shoots_from_out_of_reach() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
    // 2 attacks, max range 300
    let n = add_npc(&mut s, 50, 100_000, "11,1,2,300", NEAR);
    hate(&mut s, n, c, 100);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    s.npc_ranged_attack(n, c).await;
    let shots = damage_packets(&mut s, c)
        .into_iter()
        .filter(|h| h.source == n && h.r#type == 7)
        .count();
    assert_eq!(shots, 2);
    // the shot delay holds the next volley
    clear(&mut s, c);
    s.npc_ranged_attack(n, c).await;
    assert!(damage_packets(&mut s, c).is_empty());
}

/// With a bow and an arrow and no RangedAttack ability, the ability's attacks, range and minimum range are not read, whatever the
/// parameters hold (a quest can set them at level 0): one shot (special_attacks.cpp:1409-1423). The AI shoots such an NPC when
/// its target is out of melee reach, and a zone suspend's resumed NPC takes no loot (loot.cpp:296-299).
#[tokio::test]
async fn a_bow_and_arrow_npc_without_the_ability_shoots_once_from_the_ai() {
    for (ability, bow_and_arrow, shots) in [(false, true, 1), (true, true, 3), (false, false, 0)] {
        let mut s = server_with_zone(&[]);
        s.rules.set("Combat:ProjectileDmgOnImpact", "false");
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
        let n = add_npc(
            &mut s,
            50,
            100_000,
            // the parameters are there with the ability off (a quest set them at level 0)
            if ability { "11,1,3,300" } else { "11,0,3,300" },
            NEAR,
        );
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.has_bow = bow_and_arrow;
        npc.has_arrow = bow_and_arrow;
        hate(&mut s, n, c, 100);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        // the AI step of an engaged NPC whose target is out of reach
        s.npc_melee_tick(n).await;
        let fired = damage_packets(&mut s, c)
            .into_iter()
            .filter(|h| h.source == n && h.r#type == 7)
            .count();
        assert_eq!(
            fired, shots,
            "ability {ability} bow and arrow {bow_and_arrow}"
        );
    }
    // a resumed NPC takes no loot
    let mut s = server_with_zone(&[]);
    let n = add_npc(&mut s, 50, 100_000, "", NEAR);
    s.entity.npcs.get_mut(&n).unwrap().resumed_from_suspend = true;
    let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    item.ID = 9005;
    item.ItemType = 5;
    crate::loot::add_loot_drop(
        s.entity.npcs.get_mut(&n).unwrap(),
        &std::sync::Arc::new(item),
        &Default::default(),
    );
    assert!(!s.entity.npcs[&n].has_bow);
}

/// The RangedAttack accuracy parameter (param 2) is the chance modifier of the shot's to-hit; 10000 or more never misses
/// (`GetTotalToHit` answers -1, attack.cpp:172-173).
#[tokio::test]
async fn the_ranged_attack_accuracy_parameter_is_the_chance_modifier_of_the_shot() {
    for (ability, always_hits) in [("11,1,1,0,10000", true), ("11,1,1,0,0", false)] {
        let mut hits = 0;
        // the to-hit roll comes first and the avoidance roll after it: the shooter rolls low, the client high
        for first in [0.0, 1e9] {
            let script: Vec<f64> = (0..40)
                .map(|i| if i % 2 == 0 { first } else { 1e9 - first })
                .collect();
            let mut s = server_with_zone(&script);
            let c = add_client(&mut s, class::WARRIOR, 60, [0.0, 100.0, 3.0, 0.0]);
            let n = add_npc(&mut s, 1, 100_000, ability, NEAR);
            s.entity.clients.get_mut(&c).unwrap().current_hp = 100_000;
            s.npc_ranged_attack(n, c).await;
            hits += damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == n && h.damage as i32 > 0)
                .count();
        }
        if always_hits {
            assert_eq!(hits, 2, "never misses");
        } else {
            assert!(hits < 2, "a level 1 shooter misses a level 60 client");
        }
    }
}

/// The saved loot of a restored NPC loads with the resumed-from-suspend flag off, or the loot guards drop every saved item
/// (zone_save_state.cpp:335-337).
#[tokio::test]
async fn a_restored_npc_keeps_its_saved_loot() {
    let mut s = server_with_zone(&[]);
    let n = add_npc(&mut s, 50, 100, "", NEAR);
    let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    item.ID = 9100;
    let mut src = crate::item_data::DbItems::default();
    src.insert(item);
    s.items.source = Box::new(src);
    s.zone.as_mut().unwrap().spawns.loot.drop_entries.push(
        eq_db_repos::tables::lootdrop_entries::LootdropEntries {
            lootdrop_id: 7,
            item_id: 9100,
            ..Default::default()
        },
    );
    let mut npc = s.entity.npcs.remove(&n).unwrap();
    npc.resumed_from_suspend = true;
    let data = r#"{"copper":0,"silver":0,"gold":0,"platinum":0,"entries":[{"item_id":9100,"lootdrop_id":7,"charges":1}]}"#;
    s.load_loot_state(&mut npc, data).await;
    assert_eq!(npc.loot_items.len(), 1, "the saved item is kept");
    assert!(npc.resumed_from_suspend, "and the flag is as it was");
}

/// An NPC with a bow and an arrow among its loot shoots without the RangedAttack ability, one shot at a time (mob_ai.cpp:1331,
/// special_attacks.cpp:1403, loot.cpp:348-355); a bow alone does not.
#[tokio::test]
async fn an_npc_with_a_bow_and_an_arrow_in_its_loot_shoots() {
    for (bow, arrow, shoots) in [(true, true, 1), (true, false, 0), (false, true, 0)] {
        let mut s = server_with_zone(&[]);
        s.rules.set("Combat:ProjectileDmgOnImpact", "false");
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "", NEAR);
        hate(&mut s, n, c, 100);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        for (wanted, item_type) in [(bow, 5u8), (arrow, 27)] {
            if wanted {
                let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                item.ID = 9000 + u32::from(item_type);
                item.ItemType = item_type;
                crate::loot::add_loot_drop(
                    s.entity.npcs.get_mut(&n).unwrap(),
                    &std::sync::Arc::new(item),
                    &Default::default(),
                );
            }
        }
        s.npc_ranged_attack(n, c).await;
        let shots = damage_packets(&mut s, c)
            .into_iter()
            .filter(|h| h.source == n && h.r#type == 7)
            .count();
        assert_eq!(shots, shoots, "bow {bow} arrow {arrow}");
    }
}

/// NPC::DoRangedAttackDmg launches each shot (`ProjectileAnimation` with the ammo "IT10") showing the item type
/// of its skill (`GetItemTypeBySkill`): Archery, whatever npc_types.ranged_type says (the argument takes the skill over).
#[tokio::test]
async fn an_npc_ranged_shot_flies_with_its_ranged_skill() {
    assert_eq!(crate::combat::item_type_by_skill(sk::ARCHERY), 27);
    assert_eq!(crate::combat::item_type_by_skill(sk::THROWING), 19);
    assert_eq!(crate::combat::item_type_by_skill(28), 45);
    let mut s = server_with_zone(&[]);
    let mut src = crate::item_data::DbItems::default();
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 8005;
    src.insert(d);
    s.items.source = Box::new(src);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "11,1,1,300", NEAR);
    let npc = s.entity.npcs.get_mut(&n).unwrap();
    std::sync::Arc::make_mut(&mut npc.npc_type).ranged_type = Some(sk::THROWING as u8);
    npc.combat.target = Some(c);
    hate(&mut s, n, c, 100);
    s.npc_ranged_attack(n, c).await;
    let arrows: Vec<eq_rof2::structs::emu::Arrow_Struct> = s.entity.clients[&c]
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_SomeItemPacketMaybe)
        .map(|(_, b)| eq_rof2::pod::read(b).unwrap())
        .collect();
    assert_eq!(arrows.len(), 1);
    assert_eq!({ arrows[0].item_type }, 27);
    assert_eq!(crate::pod::cstr(&arrows[0].model_name), b"IT10");
    let shots = damage_packets(&mut s, c)
        .into_iter()
        .filter(|h| h.source == n && h.r#type == sk::ARCHERY as u8)
        .count();
    assert_eq!(shots, 1);
}

// ---- NPC special abilities ------------------------------------------------------------

#[tokio::test]
async fn flurry_makes_its_extra_attacks_on_the_target() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    // chance 100, 3 attacks
    let n = add_npc(&mut s, 50, 100_000, "5,1,100,3", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    hate(&mut s, n, c, 10);
    s.npc_special_round(n, c).await;
    let swings = damage_packets(&mut s, c)
        .into_iter()
        .filter(|h| h.source == n && h.target == c)
        .count();
    assert!(swings >= 3, "{swings} swings");
    // "executes a FLURRY of attacks" went to the client
    assert!(has_op(&s, c, OP_FormattedMessage));
}

#[tokio::test]
async fn rampage_hits_the_rampage_list_and_marks_its_damage_packets() {
    let mut s = server_with_zone(&[]);
    let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let other = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
    // chance 100, 2 targets
    let n = add_npc(&mut s, 50, 100_000, "3,1,100,2", npc_at(2.0, 128.0));
    assert!(s.entity.npcs[&n].rampage_ability());
    hate(&mut s, n, tank, 10);
    hate(&mut s, n, other, 10);
    // adding again keeps one entry
    hate(&mut s, n, tank, 1);
    assert_eq!(s.entity.npcs[&n].combat.rampage, vec![tank, other]);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
    s.npc_special_round(n, tank).await;
    let hits = damage_packets(&mut s, other);
    let hit = hits
        .iter()
        .find(|h| h.source == n && h.target == other)
        .expect("a rampage hit");
    assert_eq!({ hit.special }, 2);
    // the attack options are gone again
    assert_eq!(s.attack_ctx, AttackCtx::default());
}

#[tokio::test]
async fn area_rampage_hits_every_hated_mob_in_reach_but_not_the_tank() {
    let mut s = server_with_zone(&[]);
    let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let near = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
    let far = add_client(&mut s, class::WARRIOR, 50, [900.0, 0.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "4,1,100", npc_at(2.0, 128.0));
    for id in [tank, near, far] {
        hate(&mut s, n, id, 10);
    }
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
    s.npc_special_round(n, tank).await;
    let on = |s: &mut Server, id: u16| {
        damage_packets(s, id)
            .iter()
            .any(|h| h.source == n && h.target == id && h.special == 1)
    };
    assert!(on(&mut s, near));
    assert!(!on(&mut s, tank));
    assert!(!on(&mut s, far));
}

/// Rampage drops only a corpse from its list (`IsCorpse()`, mob_ai.cpp:2097-2099): a player a delayed death keeps at -5 is hit by
/// the rampage in reach, by the one out of reach on the second pass, and by the area rampage (a Delay Death keeps it through the hit), and it stays on the list.
#[tokio::test]
async fn rampage_hits_a_player_a_delayed_death_keeps_alive() {
    // (the abilities, where the second player stands, the pass)
    for (abilities, spot, area) in [
        ("3,1,100,2", [3.0, 0.0, 3.0, 0.0], false),
        ("3,1,100,2", [900.0, 0.0, 3.0, 0.0], false),
        ("4,1,100", [3.0, 0.0, 3.0, 0.0], true),
    ] {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let other = add_client(&mut s, class::WARRIOR, 50, spot);
        // (a Delay Death AA keeps it alive through the hit: -5 is above the -1011 it dies at)
        let o = s.entity.clients.get_mut(&other).unwrap();
        o.set_combat_hp(-5);
        o.aa.bonuses.delay_death = 1000;
        let n = add_npc(&mut s, 50, 100_000, abilities, npc_at(2.0, 128.0));
        hate(&mut s, n, tank, 10);
        hate(&mut s, n, other, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
        s.npc_special_round(n, tank).await;
        let hit = s.entity.clients[&other].combat_hp() < -5;
        assert!(hit, "{abilities} at {spot:?} (area {area})");
        if !area {
            assert!(
                s.entity.npcs[&n].combat.rampage.contains(&other),
                "{abilities} at {spot:?}: still on the list"
            );
        }
    }
}

#[tokio::test]
async fn the_rampage_list_is_scrubbed_when_an_entity_is_removed() {
    let mut s = server_with_zone(&[]);
    let a = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let b = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "3,1", npc_at(2.0, 128.0));
    hate(&mut s, n, a, 10);
    hate(&mut s, n, b, 10);
    assert_eq!(s.entity.npcs[&n].combat.rampage.len(), 2);
    s.remove_entity(b, None);
    assert_eq!(s.entity.npcs[&n].combat.rampage, vec![a]);
    // an NPC that rampages and is removed itself leaves nothing behind either
    let o = add_npc(&mut s, 50, 100, "3,1", npc_at(9.0, 0.0));
    s.entity
        .npcs
        .get_mut(&o)
        .unwrap()
        .combat
        .add_hate(n, 1, 0, true);
    s.remove_entity(n, None);
    assert!(s.entity.npcs[&o].combat.rampage.is_empty());
}

#[tokio::test]
async fn enrage_starts_under_the_hp_threshold_and_ends_with_a_cooldown() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    // enrage below 50 % for 5 s, then a 20 s cooldown
    let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
    hate(&mut s, n, c, 10);
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 80;
    s.npc_engaged_start(n);
    assert!(!s.entity.npcs[&n].combat.enraged);
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 40;
    s.npc_engaged_start(n);
    assert!(s.entity.npcs[&n].combat.enraged);
    assert!(s.fighter(n).unwrap().enraged);
    s.npc_engaged_upkeep(n);
    assert!(s.entity.npcs[&n].combat.enraged);
    crate::timer::set_for_test(10_000 + 5_100);
    // NPC::Process returns for a mezzed or stunned NPC before ProcessEnrage (npc.cpp)
    s.entity.npcs.get_mut(&n).unwrap().buffs.mezzed = true;
    s.npc_engaged_upkeep(n);
    assert!(s.entity.npcs[&n].combat.enraged, "mezzed");
    s.entity.npcs.get_mut(&n).unwrap().buffs.mezzed = false;
    s.entity.npcs.get_mut(&n).unwrap().combat.stun.start(1_000);
    s.npc_engaged_upkeep(n);
    assert!(s.entity.npcs[&n].combat.enraged, "stunned");
    crate::timer::set_for_test(10_000 + 5_100 + 1_100);
    s.npc_engaged_upkeep(n);
    assert!(!s.entity.npcs[&n].combat.enraged);
    // the cooldown blocks a new enrage until it has run out
    s.npc_engaged_start(n);
    assert!(!s.entity.npcs[&n].combat.enraged);
    crate::timer::set_for_test(10_000 + 5_100 + 1_100 + 20_100);
    s.npc_engaged_start(n);
    assert!(s.entity.npcs[&n].combat.enraged);
}

/// mob_ai.cpp:1146: `StartEnrage` runs before the combat range and melee checks. Before, an NPC
/// enraged only on a pass that reached its swings, so never while kited or with its melee disabled.
#[tokio::test]
async fn enrage_starts_without_a_target_in_reach_or_melee() {
    for (who, x, disabled, mezzed, hated) in [
        ("out of reach", 200.0, false, false, true),
        ("melee disabled", 2.0, true, false, true),
        // NPC::Process returns before AI_Process
        ("mezzed", 2.0, false, true, true),
        // AI_Process: `engaged` is a non-empty hate list, whatever the target
        ("a target without hate", 200.0, false, false, false),
    ] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(x, 128.0));
        if hated {
            hate(&mut s, n, c, 10);
        }
        let m = s.entity.npcs.get_mut(&n).unwrap();
        m.current_hp = 40;
        m.combat.target = Some(c);
        m.combat.melee_disabled = disabled;
        m.buffs.mezzed = mezzed;
        s.npc_melee_tick(n).await;
        assert_eq!(s.entity.npcs[&n].combat.enraged, !mezzed && hated, "{who}");
    }
}

/// `StartEnrage` is `Mob::AI_Process`'s, which `Bot::AI_Process` replaces: a bot under the threshold,
/// with hate and its target in reach, never enrages.
#[tokio::test]
async fn a_bot_never_enrages() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
    hate(&mut s, n, c, 10);
    let bot = crate::bot::spells::state::tests::bot(1, &s.rules);
    let m = s.entity.npcs.get_mut(&n).unwrap();
    m.bot = Some(Box::new(bot));
    m.current_hp = 40;
    m.combat.target = Some(c);
    s.npc_melee_tick(n).await;
    assert!(!s.entity.npcs[&n].combat.enraged);
}

/// mob_ai.cpp:1945: with NPC:LiveLikeEnrage only a client's or bot's pet (not a charmed one) or
/// swarm pet enrages. Before, a charmed pet and an NPC's pet enraged too and a swarm pet did not.
#[tokio::test]
async fn live_like_enrage_is_for_the_pets_of_players() {
    use crate::pets::pet_type;
    let cases = [
        ("no owner", false),
        ("client pet", true),
        ("charmed", false),
        ("npc pet", false),
        ("swarm", true),
        ("bot pet", true),
    ];
    for (who, enrages) in cases {
        let mut s = server_with_zone(&[]);
        s.rules.set("NPC:LiveLikeEnrage", "true");
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let other = add_npc(&mut s, 50, 100, "", npc_at(9.0, 0.0));
        let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
        hate(&mut s, n, c, 10);
        let m = s.entity.npcs.get_mut(&n).unwrap();
        m.current_hp = 40;
        let pet = |owner, kind| Some(crate::pets::PetState::new(owner, vec![], kind, 0, 0));
        match who {
            "client pet" => m.pet = pet(c, pet_type::NORMAL),
            "charmed" => m.pet = pet(c, pet_type::CHARMED),
            "npc pet" => m.pet = pet(other, pet_type::NORMAL),
            "bot pet" => {
                m.pet = pet(other, pet_type::NORMAL);
                let row = eq_db_repos::tables::bot_data::BotData::default();
                let bot = crate::bot::spawn::bot_from_data(&row, None).bot;
                s.entity.npcs.get_mut(&other).unwrap().bot = bot;
            }
            "swarm" => {
                m.swarm = Some(crate::pet_kinds::SwarmInfo {
                    owner: c,
                    owner_bonus: Default::default(),
                    duration: crate::timer::Timer::disabled(),
                    target: 0,
                })
            }
            _ => {}
        }
        s.npc_engaged_start(n);
        assert_eq!(s.entity.npcs[&n].combat.enraged, enrages, "{who}");
    }
}

#[tokio::test]
async fn an_enraged_npc_ripostes_every_frontal_attack() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
    s.rules.set("Combat:UseLiveRiposteMechanics", "true");
    s.melee_swing(c, n, eq_formulas::combat::SLOT_PRIMARY).await;
    let hits = damage_packets(&mut s, c);
    assert!(
        hits.iter()
            .any(|h| h.source == c && i64::from(h.damage as i32) == DMG_RIPOSTED)
    );
}

/// SE_SkillAttack is `DoMeleeSkillAttackDmg` with `can_riposte` false (spell_effects.cpp:2444): its hit is a ranged-hand one, which an enraged
/// NPC does not riposte; the same kick as a special attack (the primary hand) is riposted.
#[tokio::test]
async fn a_skill_attack_spell_is_not_riposted() {
    let kick_spell = {
        let mut k = crate::spell_effects::tests::spell(5200, 193, 30, 0, true);
        k.formula.skill = sk::KICK as i32;
        k
    };
    for as_spell in [false, true] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
        if as_spell {
            s.spells.insert_for_test(kick_spell.clone());
            let mob = s.spell_mob(c).unwrap();
            s.land_spell(c, n, &mob, &kick_spell).await;
        } else {
            s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
                .await;
        }
        let riposted = damage_packets(&mut s, c)
            .iter()
            .any(|h| h.source == c && i64::from(h.damage as i32) == DMG_RIPOSTED);
        assert_eq!(riposted, !as_spell, "as a spell {as_spell}");
    }
}

#[tokio::test]
async fn hate_ages_out_and_far_away_entries_go_after_two_checks() {
    let mut s = server_with_zone(&[]);
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 200;
    let near = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let far = add_client(&mut s, class::WARRIOR, 50, [900.0, 0.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    hate(&mut s, n, near, 10);
    hate(&mut s, n, far, 10);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(near);
    // the cleanup runs every 6 s: the first sighting out of range counts, the second removes
    crate::timer::set_for_test(10_000 + 6_100);
    s.npc_engaged_upkeep(n);
    assert!(s.entity.npcs[&n].combat.hate.contains(far));
    crate::timer::set_for_test(10_000 + 12_200);
    s.npc_engaged_upkeep(n);
    assert!(!s.entity.npcs[&n].combat.hate.contains(far));
    assert!(s.entity.npcs[&n].combat.hate.contains(near));
    // ten minutes of silence takes the rest and ends the fight
    crate::timer::set_for_test(10_000 + 700_000);
    s.npc_engaged_upkeep(n);
    assert!(s.entity.npcs[&n].combat.hate.is_empty());
    assert_eq!(s.entity.npcs[&n].combat.target, None);
}

#[tokio::test]
async fn leash_returns_to_the_spawn_point_and_wipes_the_fight_tether_only_moves() {
    let mut s = server_with_zone(&[]);
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 10_000;
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let leashed = add_npc(&mut s, 50, 100, "32,1,50", npc_at(2.0, 0.0));
    let tethered = add_npc(&mut s, 50, 100, "33,1,50", npc_at(2.0, 0.0));
    for n in [leashed, tethered] {
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.spawn_point = [0.0, 0.0, 3.0, 0.0];
        npc.position = [200.0, 0.0, 3.0, 0.0];
        npc.guard_point = [5.0, 5.0, 3.0, 0.0];
        npc.current_hp = 10;
        npc.combat.target = Some(c);
        hate(&mut s, n, c, 10);
    }
    // whoever targets it is told its health comes back (`RestoreHealth` sends the update)
    s.entity.clients.get_mut(&c).unwrap().combat.target = Some(leashed);
    clear(&mut s, c);
    s.npc_engaged_upkeep(leashed);
    assert!(has_op(&s, c, OP_MobHealth));
    let l = &s.entity.npcs[&leashed];
    assert_eq!(&l.position[..2], &[0.0, 0.0]);
    assert_eq!(l.guard_point[..2], [0.0, 0.0], "the guard spot too");
    assert_eq!(l.current_hp, 100);
    assert!(l.combat.hate.is_empty());
    assert_eq!(l.combat.target, None);
    s.npc_engaged_upkeep(tethered);
    let t = &s.entity.npcs[&tethered];
    assert_eq!(&t.position[..2], &[0.0, 0.0]);
    assert_eq!(t.guard_point[..2], [0.0, 0.0], "the guard spot too");
    assert_eq!(t.current_hp, 10);
    assert!(t.combat.hate.contains(c));
}

/// The leash and the tether come after `if (IsCasting()) return;` (mob_ai.cpp:973): a casting NPC past its leash does not reset
/// in the middle of the cast; and the think timer is asked (and restarted) before that return, so the NPC does not act on the
/// very next pass after its cast.
#[tokio::test]
async fn a_casting_npc_past_its_leash_waits_and_its_think_timer_runs() {
    let mut s = server_with_zone(&[]);
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 10_000;
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100, "32,1,50", npc_at(2.0, 0.0));
    let npc = s.entity.npcs.get_mut(&n).unwrap();
    npc.spawn_point = [0.0, 0.0, 3.0, 0.0];
    npc.position = [200.0, 0.0, 3.0, 0.0];
    npc.current_hp = 10;
    npc.combat.target = Some(c);
    npc.mob.casting.active = Some(crate::spells::Cast::npc(
        Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
        c,
        30_000,
        0,
        0,
    ));
    hate(&mut s, n, c, 10);
    s.npc_engaged_upkeep(n);
    let l = &s.entity.npcs[&n];
    assert_eq!(l.position[0], 200.0, "not leashed mid-cast");
    assert!(l.combat.hate.contains(c));
    // the think timer: due, asked by the pass, and running again after it
    crate::timer::set_for_test(crate::timer::current_time() + 10_000);
    assert!(s.entity.npcs[&n].ai_think_timer.enabled());
    s.npc_process_all().await;
    assert!(
        !s.entity.npcs.get_mut(&n).unwrap().ai_think_timer.check(),
        "the casting return came after the think timer was asked"
    );
}

#[tokio::test]
async fn summon_pulls_the_target_to_the_npc_or_the_npc_to_its_target() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
    // level 2 summon: the NPC goes to its target
    let n = add_npc(&mut s, 50, 100, "1,2", NEAR);
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
    hate(&mut s, n, c, 10);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    assert!(!s.hate_summon(n));
    assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 300.0]);
    // it said its line
    assert!(has_op(&s, c, OP_SpecialMesg));
    // the 6 s timer is running
    s.entity.npcs.get_mut(&n).unwrap().position = NEAR;
    assert!(!s.hate_summon(n));
    assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 0.0]);
    // level 1: the client is moved to the NPC (a same-zone move)
    let m = add_npc(&mut s, 50, 100, "1,1", NEAR);
    s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
    hate(&mut s, m, c, 10);
    s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(c);
    assert!(s.hate_summon(m));
    assert!(has_op(&s, c, OP_RequestClientZoneChange));
    // a healthy NPC does not summon
    let h = add_npc(&mut s, 50, 100, "1,2", NEAR);
    hate(&mut s, h, c, 10);
    s.entity.npcs.get_mut(&h).unwrap().combat.target = Some(c);
    assert!(!s.hate_summon(h));
    assert_eq!(&s.entity.npcs[&h].position[..2], &[0.0, 0.0]);
}

/// `EntityList::FleeAllyCount` leaves out a charmed pet only (`IsCharmedPet`, aggro.cpp:650-653): the pet of a player is an ally
/// of the same race.
#[tokio::test]
async fn only_a_charmed_pet_is_no_flee_ally() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
    let skipped = add_npc(&mut s, 50, 100, "", NEAR);
    let _plain = add_npc(&mut s, 50, 100, "", NEAR);
    assert_eq!(s.flee_ally_count(skipped), 1);
    for (pet_type, counted) in [
        (crate::pets::pet_type::NORMAL, 2),
        (crate::pets::pet_type::CHARMED, 1),
    ] {
        let mut s2 = server_with_zone(&[]);
        let _ = add_client(&mut s2, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        let skipped = add_npc(&mut s2, 50, 100, "", NEAR);
        let _plain = add_npc(&mut s2, 50, 100, "", NEAR);
        // a bot is no entry of the NPC list
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 50,
            ..Default::default()
        };
        let mut bot = crate::bot::spawn::bot_from_data(&row, None);
        bot.position = NEAR;
        // in reach and of the skipped NPC's race, so that only being a bot keeps it out of the count
        let skipped_race = s2.entity.npcs[&skipped].npc_type.race;
        let t = std::sync::Arc::make_mut(&mut bot.npc_type);
        (t.race, t.aggroradius) = (skipped_race, 70);
        s2.add_bot(bot);
        // and a merc that would count the same way
        let merc = add_npc(&mut s2, 50, 100, "", NEAR);
        s2.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::default());
        let pet = add_npc(&mut s2, 50, 100, "", NEAR);
        s2.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            c,
            b"Owner".to_vec(),
            pet_type,
            0,
            0,
        ));
        assert_eq!(s2.flee_ally_count(skipped), counted, "pet type {pet_type}");
    }
}

/// `Mob::HateSummon`: a charmed NPC does not summon (mob.cpp:4824); the level 1 line ends in a space and the level 2 line does
/// not; the NPC that walks to its target (level 2) saves the place as its guard spot, and so does the NPC target a level 1
/// summon pulls, unless it is a client's pet (mob.cpp:4888-4899).
#[tokio::test]
async fn hate_summon_is_off_for_a_charmed_npc_and_keeps_its_lines_and_guard_spots() {
    let line = |s: &Server, c: u16| {
        let out = &s.entity.clients[&c].outbox;
        let (_, p) = out.iter().find(|(op, _)| *op == OP_SpecialMesg).unwrap();
        let at = p
            .windows(10)
            .position(|w| w == b"You will n")
            .expect("the line");
        let end = p[at..].iter().position(|&b| b == 0).unwrap();
        String::from_utf8_lossy(&p[at..at + end]).into_owned()
    };
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
    let hurt = |s: &mut Server, abilities: &str| {
        let n = add_npc(s, 50, 100, abilities, NEAR);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
        hate(s, n, c, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        n
    };
    // charmed
    let n = hurt(&mut s, "1,2");
    s.entity.npcs.get_mut(&n).unwrap().pet = Some(crate::pets::PetState::new(
        c,
        b"Owner".to_vec(),
        crate::pets::pet_type::CHARMED,
        0,
        0,
    ));
    assert!(!s.hate_summon(n));
    assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 0.0], "it stays");
    assert!(!has_op(&s, c, OP_SpecialMesg));
    // level 2: the line, and the guard spot where it went
    let n = hurt(&mut s, "1,2");
    assert!(!s.hate_summon(n));
    assert!(line(&s, c).ends_with("!'"), "{:?}", line(&s, c));
    assert_eq!(s.entity.npcs[&n].guard_point[..3], [0.0, 300.0, 3.0]);
    clear(&mut s, c);
    // level 1: the line
    let m = hurt(&mut s, "1,1");
    assert!(s.hate_summon(m));
    assert!(line(&s, c).ends_with("!' "), "{:?}", line(&s, c));
    // level 1 on an NPC: its guard spot moves with it, but not a client's pet's
    for (pet, swarm, moved) in [
        (false, false, true),
        (true, false, false),
        (false, true, true),
    ] {
        let target = add_npc(&mut s, 50, 100, "", [100.0, 100.0, 3.0, 0.0]);
        if swarm {
            // a swarm pet is no `IsPet()`: its guard spot moves with it
            s.entity.npcs.get_mut(&target).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: c,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            s.entity.npcs.get_mut(&target).unwrap().pet = Some(crate::pets::PetState::new(
                c,
                b"Owner".to_vec(),
                crate::pets::pet_type::SWARM,
                0,
                0,
            ));
        }
        if pet {
            s.entity.npcs.get_mut(&target).unwrap().pet = Some(crate::pets::PetState::new(
                c,
                b"Owner".to_vec(),
                crate::pets::pet_type::NORMAL,
                0,
                0,
            ));
        }
        let m = add_npc(&mut s, 50, 100, "1,1", NEAR);
        s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
        hate(&mut s, m, target, 10);
        s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(target);
        assert!(s.hate_summon(m));
        let t = &s.entity.npcs[&target];
        assert!(t.position[..2] != [100.0, 100.0], "it was pulled");
        assert_eq!(
            t.guard_point[..2] == t.position[..2],
            moved,
            "pet {pet} swarm {swarm}"
        );
    }
}

/// `Combat:SummonImmunitySeconds` (hook): a pulled client cannot be pulled again until the window ends;
/// stock (hook 0) has no window.
#[tokio::test]
async fn a_summoned_client_is_immune_for_the_hook_seconds() {
    struct Ten;
    impl crate::hooks::ZoneHooks for Ten {
        fn summon_immunity_seconds(&self, _z: &Server) -> u32 {
            10
        }
    }
    let pull = |s: &mut Server, c: u16| {
        let m = add_npc(s, 50, 100, "1,1", NEAR);
        s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
        hate(s, m, c, 10);
        s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(c);
        s.hate_summon(m)
    };
    for (hook, second, third) in [(false, true, true), (true, false, true)] {
        let mut s = server_with_zone(&[]);
        let t0 = crate::timer::current_time();
        if hook {
            s.hooks = Arc::new(Ten);
        }
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        assert!(pull(&mut s, c), "the first summon works");
        crate::timer::set_for_test(t0 + 5000);
        assert_eq!(pull(&mut s, c), second, "5 s later (hook {hook})");
        crate::timer::set_for_test(t0 + 11_000);
        assert_eq!(pull(&mut s, c), third, "11 s later (hook {hook})");
    }
}

/// AI_Process: an NPC with DisableMelee still summons a target out of its reach (`HateSummon` is tried before
/// the ranged attack, melee or not).
#[tokio::test]
async fn a_summoner_that_does_not_melee_still_summons() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
    let n = add_npc(&mut s, 50, 100, "1,1^39,1", NEAR);
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
    hate(&mut s, n, c, 10);
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    s.npc_melee_tick(n).await;
    assert!(has_op(&s, c, OP_RequestClientZoneChange));
}

/// Lua `Mob:DoArcheryAttackDmg(other, nil, nil, 50)` / `DoThrowingAttackDmg(other, nil, nil, 50)`: a
/// ranged hit of that weapon damage lands (archery or throwing skill). Before, both calls were nil.
#[tokio::test]
async fn a_script_shoots_and_throws_with_a_weapon_damage() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    for throwing in [false, true] {
        let shot = ScriptShot {
            throwing,
            range_id: 0,
            ammo_id: 0,
            weapon_damage: 50,
            chance_mod: 10_000,
            focus: 0,
            disable_procs: false,
        };
        s.quest_ranged_attack_dmg(n, c, shot).await;
        let want = if throwing { sk::THROWING } else { sk::ARCHERY } as u8;
        assert!(
            damage_packets(&mut s, c)
                .iter()
                .any(|h| h.source == n && h.r#type == want),
            "throwing {throwing}"
        );
    }
}

/// `Mob::GetWeaponDamage` against a magic-only target (attack.cpp:1167): the bare hands of a monk of level 30
/// hit it, asked through `has_class` for a client. Before, a client whose class mask holds monk besides its
/// class did nothing.
#[test]
fn a_monk_in_the_class_mask_hits_a_magic_only_target() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 30, NEAR);
    let against = Mob {
        special: {
            let mut x = Mob::default().special;
            x[spec::MELEE_IMMUNITY_EXCEPT_MAGICAL] = 1;
            x
        },
        ..Mob::default()
    };
    assert_eq!(s.weapon_damage_against(c, &against, None, false), 0);
    s.entity.clients.get_mut(&c).unwrap().class_mask = (1 << class::WARRIOR) | (1 << class::MONK);
    assert!(s.weapon_damage_against(c, &against, None, false) > 0);
}

/// The shot of a script asks the target's `dead` flag, not its `HasDied()` (special_attacks.cpp:1020-1022, 1624-1626), for any shooter:
/// an NPC at 0 hit points is hit, and goes (it was attackable, and its death was kept by a script).
#[tokio::test]
async fn a_scripts_shot_at_an_npc_at_0_hit_points_kills_it() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
    let shot = ScriptShot {
        throwing: false,
        range_id: 0,
        ammo_id: 0,
        weapon_damage: 50,
        chance_mod: 10_000,
        focus: 0,
        disable_procs: false,
    };
    s.quest_ranged_attack_dmg(c, n, shot).await;
    assert!(!s.entity.npcs.contains_key(&n));
}

/// Lua `NPC:DoClassAttacks(target)`: the NPC kicks or bashes once the class attack timer is up. Before, the
/// call was nil.
#[tokio::test]
async fn a_script_makes_an_npc_do_its_class_attacks() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    crate::timer::set_for_test(10_000 + 1_100);
    s.quest_act_npc(n, eq_quest_lua::NpcOp::DoClassAttacks(u32::from(c)))
        .await;
    assert!(damage_packets(&mut s, c).iter().any(|h| h.source == n));
}

/// `NPC::SetAttackTimer` (attack.cpp:6727) disables the off hand timer of an NPC with a two hander (`HasTwoHanderEquipped`),
/// unless it has the quadruple attack. Before, the off hand ran with a two hander in the primary slot.
#[tokio::test]
async fn an_npc_with_a_two_hander_has_no_off_hand_timer() {
    for (item_type, special, off_hand) in [
        (0, "", true),
        (1, "", false),
        (4, "", false),
        (35, "", false),
        (1, "7,1", true),
    ] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, special, npc_at(2.0, 128.0));
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.combat.target = Some(c);
        npc.equipment[13] = Some(test_item(1, |d| d.ItemType = item_type));
        s.npc_melee_tick(n).await;
        assert_eq!(
            s.entity.npcs[&n].combat.timers.secondary.enabled(),
            off_hand,
            "type {item_type} '{special}'"
        );
    }
}

/// `ProcessAttackRounds` in a rampage reaches `Mob::DoOffHandAttackRounds` (attack.cpp:6946), where a weapon in the secondary
/// slot opens the off hand like the DualWield ability. Before, a rampage used the off hand only with the ability.
#[tokio::test]
async fn an_npcs_rampage_swings_its_off_hand_weapon() {
    let mut swings = [0; 2];
    for (i, armed) in [false, true].into_iter().enumerate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        if armed {
            s.entity.npcs.get_mut(&n).unwrap().equipment[14] = Some(test_item(1, |d| d.Damage = 1));
        }
        s.npc_attack_rounds(n, c, extra_options(&[0; 9], false, Special::Rampage), true)
            .await;
        swings[i] = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == n)
            .count();
    }
    assert_eq!(swings[1], swings[0] + 1, "{swings:?}");
}

/// `Class::WarriorGM` (20) shares the warrior's case in `NPC::DoClassAttacks` (special_attacks.cpp:1948). Before, a
/// guildmaster made no class attack.
#[tokio::test]
async fn a_guildmaster_warrior_kicks_or_bashes() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().class_ = 20;
    crate::timer::set_for_test(10_000 + 1_100);
    s.npc_class_attacks(n, c).await;
    assert!(damage_packets(&mut s, c).iter().any(|h| h.source == n));
}

/// `Class::BerserkerGM` (35) shares the berserker's case, but only `Class::Berserker` rolls for more rounds of
/// frenzy (special_attacks.cpp:1981-1988). Every scripted roll here passes.
#[tokio::test]
async fn a_guildmaster_berserker_makes_one_frenzy_round() {
    for (npc_class, rounds) in [(class::BERSERKER, 3), (35, 1)] {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.class_ = npc_class;
        npc.combat.target = Some(c);
        crate::timer::set_for_test(10_000 + 1_100);
        s.npc_class_attacks(n, c).await;
        let made = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == n)
            .count();
        assert_eq!(made, rounds, "class {npc_class}");
    }
}

/// `AreaRampage` reaches the off hand too (`ProcessAttackRounds`), where a secondary weapon opens it. Before, only the
/// DualWield ability did.
#[tokio::test]
async fn an_npcs_area_rampage_swings_its_off_hand_weapon() {
    let mut swings = [0; 2];
    for (i, armed) in [false, true].into_iter().enumerate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.combat.hate.add(c, 10, 0);
        npc.combat.target = Some(c);
        if armed {
            npc.equipment[14] = Some(test_item(1, |d| d.Damage = 1));
        }
        s.npc_area_rampage(n, [0; 9]).await;
        swings[i] = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == n)
            .count();
    }
    assert!(swings[1] > swings[0], "{swings:?}");
}

#[tokio::test]
async fn npc_class_attacks_kick_or_bash_on_their_own_timer() {
    let mut s = server_with_zone(&[]);
    let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
    s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
    // the class attack timer starts at one second
    s.npc_class_attacks(n, c).await;
    assert!(damage_packets(&mut s, c).is_empty());
    crate::timer::set_for_test(10_000 + 1_100);
    s.npc_class_attacks(n, c).await;
    let types: Vec<u8> = damage_packets(&mut s, c)
        .iter()
        .filter(|h| h.source == n)
        .map(|h| h.r#type)
        .collect();
    assert!(!types.is_empty());
    assert!(types.iter().all(|&t| t == 30 || t == 10), "{types:?}");
    // the next one waits for the reuse time
    clear(&mut s, c);
    s.npc_class_attacks(n, c).await;
    assert!(damage_packets(&mut s, c).is_empty());
}

/// A rogue who hides without attacking while an NPC hates them evades: the NPC keeps 40-70 percent of its
/// hate (at least 100). The scripted rolls draw the lowest values: 40 percent, and a roll under the skill.
#[tokio::test]
async fn a_rogue_evades_with_the_hide_key() {
    let mut s = server_with_zone(&[]);
    let rogue = add_client(&mut s, class::ROGUE, 50, NEAR);
    give_skill(&mut s, rogue, sk::HIDE, 100, 200);
    let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
    hate(&mut s, n, rogue, 1000);
    target(&mut s, rogue, n);
    s.handle_hide_sneak(rogue, false, &[]).await;
    assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 400);
    assert!(
        s.entity.clients[&rogue]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == EVADE_SUCCESS.to_le_bytes()))
    );
    // little hate: the floor of 100
    crate::timer::set_for_test(100_000);
    s.entity
        .npcs
        .get_mut(&n)
        .unwrap()
        .combat
        .hate
        .set_hate(rogue, 120);
    s.handle_hide_sneak(rogue, false, &[]).await;
    assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 100);
    // attacking: no evade
    crate::timer::set_for_test(200_000);
    s.entity
        .npcs
        .get_mut(&n)
        .unwrap()
        .combat
        .hate
        .set_hate(rogue, 1000);
    s.entity.clients.get_mut(&rogue).unwrap().combat.auto_attack = true;
    s.handle_hide_sneak(rogue, false, &[]).await;
    assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 1000);
}

/// `Handle_OP_Hide` and `Handle_OP_Sneak`: a skill of 0 does nothing, whatever the class cap. Before, a
/// class that could have the skill hid and sneaked untrained, and skilled up from 0.
#[tokio::test]
async fn an_untrained_rogue_cannot_hide_or_sneak() {
    let mut s = server_with_zone(&[]);
    let rogue = add_client(&mut s, class::ROGUE, 50, NEAR);
    give_skill(&mut s, rogue, sk::HIDE, 0, 200);
    give_skill(&mut s, rogue, sk::SNEAK, 0, 200);
    s.handle_hide_sneak(rogue, false, &[]).await;
    s.handle_hide_sneak(rogue, true, &[]).await;
    let c = &s.entity.clients[&rogue];
    assert!(!c.combat.hidden && !c.combat.sneaking);
    assert!(c.outbox.is_empty(), "{:?}", c.outbox);
}

#[test]
fn backstab_flow_fits_a_1mb_stack() {
    crate::itest::small_stack(
        1 << 20,
        a_rogue_backstabs_from_behind_with_a_piercer_and_swings_normally_from_the_front,
    );
}

#[test]
fn archery_flow_fits_a_1mb_stack() {
    crate::itest::small_stack(
        1 << 20,
        archery_shoots_in_range_consumes_an_arrow_and_obeys_the_ranged_timer,
    );
}
