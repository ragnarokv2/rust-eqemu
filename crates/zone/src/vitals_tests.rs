//! Tests of vitals.rs and bonuses.rs. The expected numbers are worked out from the C++ formulas
//! (zone/client_mods.cpp, bonuses.cpp, mob.cpp, exp.cpp), each test says which.

use std::sync::Arc;

use eq_formulas::stats::BaseData;
use eq_rof2::ops::{OP_EnduranceUpdate, OP_HPUpdate, OP_LevelUpdate, OP_ManaChange};

use crate::bonuses::ItemBonuses;
use crate::client::{Client, ClientState, ConnState};
use crate::item_instance::{ItemInstance, Serials};
use crate::vitals::current_weight;

fn client(level: u8, class: u8) -> (Client, crate::Server) {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    (c.level, c.class_, c.id) = (level, class, 7);
    c.pp.race = 1;
    c.race = 1;
    c.pp.InnateSkills = [255; 25];
    (c, s)
}

fn row(level: u8, class: u8, hp_regen: f64, end_regen: f64) -> BaseData {
    BaseData {
        level,
        class,
        hp_regen,
        end_regen,
        ..Default::default()
    }
}

fn item(f: impl FnOnce(&mut eq_rof2::structs::emu::ItemData)) -> ItemInstance {
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 1;
    d.ItemClass = 0;
    d.Slots = 0x7f_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    f(&mut d);
    ItemInstance::new(Arc::new(d), 0, &mut Serials::default())
}

#[test]
fn hp_regen_follows_client_mods_cpp() {
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 2.0, 4.0));
    let (d, r) = (&s.combat_data, &s.rules);
    // standing: the base_data hp_regen; items and heroic stamina add on
    assert_eq!(c.calc_hp_regen(d, r, true), 2);
    c.vitals.item.hp_regen = 3;
    c.vitals.item.heroic_hp_regen = 1;
    assert_eq!(c.calc_hp_regen(d, r, true), 6);
    // innate regen (a troll) doubles the base only
    c.vitals.item = Default::default();
    c.pp.InnateSkills[10] = 0;
    assert_eq!(c.calc_hp_regen(d, r, true), 4);
    // out of combat and sitting in the rest state: at least 6 * (max HP / 180)
    c.pp.InnateSkills[10] = 255;
    c.combat.client_action(crate::npc::EA_SITTING);
    c.vitals.ooc_regen = true;
    c.max_hp = 1800;
    assert_eq!(c.calc_hp_regen(d, r, false), 60);
    assert_eq!(c.calc_hp_regen(d, r, true), 2);
}

/// `Client::CalcHPRegen`, `CalcManaRegen` and `CalcEnduranceRegen`: the sitting regen floor is 6 * (max / the zone's
/// fast_regen_hp, _mana or _endurance), not always 180. Before, every zone used 180.
#[test]
fn the_fast_regen_floor_follows_the_zone() {
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 0.0, 0.0));
    let (d, r) = (&s.combat_data, &s.rules);
    c.combat.client_action(crate::npc::EA_SITTING);
    c.vitals.ooc_regen = true;
    (c.max_hp, c.max_mana, c.max_end) = (18_000, 18_000, 18_000);
    // 180 everywhere: 6 * (18000 / 180) = 600
    assert_eq!(c.calc_hp_regen(d, r, false), 600);
    assert_eq!(c.calc_mana_regen(r, false), 600);
    assert_eq!(c.calc_end_regen(d, r, false), 600);
    // a zone with 5000 for HP (two of the PEQ zones), 360 for mana and 900 for endurance
    c.vitals.fast_regen = [5000, 360, 900];
    assert_eq!(c.calc_hp_regen(d, r, false), 6 * (18_000 / 5000));
    assert_eq!(c.calc_mana_regen(r, false), 6 * (18_000 / 360));
    assert_eq!(c.calc_end_regen(d, r, false), 6 * (18_000 / 900));
}

#[test]
fn mana_and_endurance_regen() {
    let (mut c, mut s) = client(10, 12);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(10, 12, 0.0, 4.0));
    let (d, r) = (&s.combat_data, &s.rules);
    c.combat.client_action(crate::npc::EA_SITTING);
    c.pp.skills[31] = 30; // meditate: 1 + 1 + 30 / 15
    assert_eq!(c.calc_mana_regen(r, true), 4);
    c.vitals.item.mana_regen = 2;
    assert_eq!(c.calc_mana_regen(r, true), 6);
    c.class_ = 8; // bards do not meditate
    assert_eq!(c.calc_mana_regen(r, true), 2);
    // endurance: base_data end_regen, half again when not auto attacking
    c.class_ = 12;
    assert_eq!(c.calc_end_regen(d, r, true), 6);
    c.combat.auto_attack = true;
    assert_eq!(c.calc_end_regen(d, r, true), 4);
}

// Mob::SendHPUpdate takes `itembonuses.HP` as it is now off both numbers. Reported from a live server:
// with gear put on during the session the client's HP numbers stayed full while it was being hit (the
// maximum followed the new gear at the next tic, the number taken off did not until the next zone).
#[test]
fn hp_update_takes_off_the_hp_of_what_is_worn_now() {
    let (mut c, s) = client(10, 1);
    let (d, r) = (&s.combat_data, &s.rules);
    c.calc_bonuses(d, r);
    let bare = c.max_hp;
    c.items.inv.put_item(17, item(|i| i.HP = 100));
    // the equip: CalcBonuses sees the new item
    c.calc_bonuses(d, r);
    assert_eq!(c.max_hp, bare + 100);
    c.set_hp(c.max_hp - 30);
    c.send_hp_update(true);
    let (_, hp) = c.outbox.iter().rfind(|(op, _)| *op == OP_HPUpdate).unwrap();
    assert_eq!(
        hp[..4],
        ((bare - 30) as u32).to_le_bytes(),
        "current HP without the item's"
    );
    assert_eq!(
        hp[4..8],
        (bare as i32).to_le_bytes(),
        "maximum HP without the item's"
    );
}

// `Client::Consume` deletes the food without a `CalcBonuses`; the next one (every buff change is one,
// and it sums the items again) no longer finds it.
#[test]
fn a_buff_change_drops_the_bonus_of_eaten_food() {
    let (mut c, mut s) = client(10, 1);
    let (d, r) = (&s.combat_data.clone(), &s.rules.clone());
    c.calc_bonuses(d, r);
    let bare = c.max_hp;
    let food = item(|i| {
        i.ItemType = 14;
        i.HP = 100;
    });
    c.items.inv.put_item(23, food);
    c.calc_bonuses(d, r);
    assert_eq!(c.max_hp, bare + 100);
    c.items.inv.delete_item(23, 1);
    s.entity.clients.insert(7, c);
    s.recalculate_buffs(7);
    assert_eq!(s.entity.clients[&7].max_hp, bare);
}

/// The zone-in's first maximum has the worn items: upstream loads the inventory (client_packet.cpp:1360) before its one
/// `CalcBonuses` (:1655-1656), so the maximum is the final one at once and the saved HP stays.
#[test]
fn the_zone_in_maximum_is_not_calculated_from_a_partial_sum() {
    let (mut c, mut s) = client(10, 1);
    c.items.inv.put_item(17, item(|i| i.HP = 9000));
    c.current_hp = 5000;
    s.entity.clients.insert(7, c);
    let (d, r) = (&s.combat_data.clone(), &s.rules.clone());
    // what a full recalculation gives
    let mut full = s.entity.clients.remove(&7).unwrap();
    full.calc_bonuses(d, r);
    let bare = full.max_hp - 9000;
    full.current_hp = 5000;
    s.entity.clients.insert(7, full);
    // a zone-in that starts from nothing: no item bonuses yet
    let c = s.entity.clients.get_mut(&7).unwrap();
    c.vitals.item = Default::default();
    c.vitals.item_hp = 0;
    c.max_hp = 0;
    s.prime_zone_in_vitals(7);
    s.recalculate_buffs(7);
    let c = &s.entity.clients[&7];
    assert_eq!(c.max_hp, bare + 9000, "the maximum has the gear's HP");
    assert_eq!(c.hp(), 5000, "the saved HP is neither clamped nor raised");
}

#[test]
fn hp_update_packets_and_percent_gate() {
    let (mut c, _s) = client(1, 1);
    c.vitals.item_hp = 100;
    c.max_hp = 200;
    c.set_hp(150);
    let health = c.send_hp_update(false).expect("75 percent is news");
    assert_eq!(health, vec![7, 0, 75]);
    let (_, hp) = c.outbox.iter().find(|(op, _)| *op == OP_HPUpdate).unwrap();
    // emu SpawnHPUpdate_Struct: cur_hp and max_hp without the item HP, then the spawn id
    assert_eq!(hp[..4], 50u32.to_le_bytes());
    assert_eq!(hp[4..8], 100i32.to_le_bytes());
    assert_eq!(hp[8..10], 7i16.to_le_bytes());
    c.outbox.clear();
    assert_eq!(c.send_hp_update(false), None);
    assert!(c.outbox.is_empty());
    // SetHP never goes above the maximum
    c.set_hp(999);
    assert_eq!(c.hp(), 200);
}

#[test]
fn mana_endurance_updates_follow_the_last_report() {
    let (mut c, _s) = client(1, 1);
    c.max_mana = 100;
    c.max_end = 50;
    c.set_mana(40);
    let ops: Vec<_> = c.outbox.iter().map(|(op, _)| *op).collect();
    assert!(ops.contains(&OP_ManaChange) && ops.contains(&OP_EnduranceUpdate));
    c.outbox.clear();
    c.set_mana(40); // nothing changed: nothing sent
    assert!(c.outbox.is_empty());
    c.set_endurance(500); // clamped to the maximum
    assert_eq!(c.endurance, 50);
}

#[test]
fn rest_state_packets_and_timer() {
    let (mut c, s) = client(1, 1);
    c.increment_aggro(&s.rules);
    assert_eq!({ c.pp.RestTimer }, 30);
    assert_eq!(c.outbox.last().unwrap().1, vec![1]);
    c.increment_aggro(&s.rules); // already in combat: no second packet
    assert_eq!(c.outbox.len(), 1);
    c.decrement_aggro(&s.rules);
    c.decrement_aggro(&s.rules);
    let (_, b) = c.outbox.last().unwrap();
    assert_eq!(b[..], [0, 30, 0, 0, 0]);
    assert_eq!(c.vitals.rest_timer.duration(), 30000);
}

/// client.cpp:5417 with hate_list.cpp:250: a raid target on whose hate list a client is asks for
/// Character:RestRegenRaidTimeToActivate (300 s), another NPC for RestRegenTimeToActivate (30 s).
/// Before, a raid target's hate left the 30 s timer.
#[tokio::test]
async fn a_raid_target_asks_for_the_longer_rest_timer() {
    for (raid_target, secs) in [(false, 30), (true, 300)] {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let mut t = (*n.npc_type).clone();
        t.raid_target = raid_target;
        n.npc_type = std::sync::Arc::new(t);
        s.add_to_hate_list_ex(owner, npc, 10, 0, false, false);
        s.sync_aggro();
        let timer = s.entity.clients[&owner].pp.RestTimer;
        assert_eq!({ timer }, secs, "raid target {raid_target}");
    }
}

/// Client::UpdateRestTimer: healing someone whose rest timer is longer takes it on (in combat
/// only the saved value, out of combat the running timer and an OP_RestState). Before, a
/// healer kept resting while the one it healed could not.
#[test]
fn a_longer_rest_timer_is_taken_on() {
    let (mut c, s) = client(1, 1);
    c.vitals.rest_timer.start(1000);
    c.update_rest_timer(&s.rules, 20);
    assert_eq!(c.vitals.rest_timer.duration(), 20_000);
    assert_eq!(c.outbox.last().unwrap().1[..], [0, 20, 0, 0, 0]);
    c.outbox.clear();
    c.update_rest_timer(&s.rules, 5); // shorter: nothing
    assert!(c.outbox.is_empty());
    c.increment_aggro(&s.rules);
    c.outbox.clear();
    c.update_rest_timer(&s.rules, 90);
    assert_eq!({ c.pp.RestTimer }, 90);
    assert!(c.outbox.is_empty(), "in combat the client is not told");
}

#[test]
fn set_level_applies_points_packet_and_hp() {
    let (mut c, s) = client(1, 1);
    c.pp.level = 1;
    c.max_hp = 100;
    c.set_combat_hp(100);
    let out = c.set_level(2, false, |l| u32::from(l) * 1000, &s.combat_data, &s.rules);
    assert_eq!(
        (c.level, c.pp.level, c.pp.level2, c.pp.points),
        (2, 2, 2, 5)
    );
    assert_eq!(out, vec![(1, 2u32.to_le_bytes().to_vec())]);
    let (_, lu) = c
        .outbox
        .iter()
        .find(|(op, _)| *op == OP_LevelUpdate)
        .unwrap();
    assert_eq!(lu[..8], [2, 0, 0, 0, 1, 0, 0, 0]);
    // HealOnLevel is off: HP only drops to the new maximum
    assert!(c.hp() <= 100);
    // levelling again from level2 = 2 adds 5 points per level gained
    c.set_level(4, false, |l| u32::from(l) * 1000, &s.combat_data, &s.rules);
    assert_eq!({ c.pp.points }, 15);
    // a level with no experience value changes nothing
    assert!(
        c.set_level(5, false, |_| u32::MAX, &s.combat_data, &s.rules)
            .is_empty()
    );
    assert_eq!(c.level, 4);
}

#[test]
fn weight_counts_possessions_and_bag_reduction() {
    let (mut c, _s) = client(1, 1);
    c.items.inv.put_item(13, item(|d| d.Weight = 30));
    c.items.inv.put_item(
        23,
        item(|d| {
            d.ItemClass = 1;
            d.BagSlots = 4;
            d.BagSize = 4;
            d.BagWR = 50;
            d.Weight = 10;
        }),
    );
    assert_eq!(current_weight(&c), 40);
    // Packrat (SPA 221), 10 percent from the AAs: 40 * 0.9
    c.aa.bonuses.more.packrat = 10;
    assert_eq!(current_weight(&c), 36);
}

#[test]
fn item_bonuses_respect_level_requirements_and_recommended_levels() {
    let (mut c, s) = client(10, 1);
    c.items.inv.put_item(
        13,
        item(|d| {
            d.HP = 100;
            d.Mana = 20;
            d.AStr = 10;
            d.HeroicSta = 5;
            d.ReqLevel = 5;
            d.RecLevel = 20;
        }),
    );
    // too high a required level: nothing
    c.items.inv.put_item(
        2,
        item(|d| {
            d.HP = 500;
            d.ReqLevel = 11;
        }),
    );
    let b = ItemBonuses::calc(&c, &s.rules);
    // recommended level 20 at level 10: half of every stat (CalcRecommendedLevelBonus)
    assert_eq!((b.hp, b.mana, b.stat[0], b.stat[1]), (50, 10, 5, 3));
    assert_eq!(b.heroic[1], 3);
    assert_eq!(b.stat_cap_mod[1], 5);
}

#[test]
fn bonus_items_count_only_while_their_slot_is_empty() {
    let (mut c, s) = client(10, 1);
    c.bonus_items.push((
        14,
        item(|d| {
            d.HP = 40;
        }),
    ));
    assert_eq!(ItemBonuses::calc(&c, &s.rules).hp, 40);
    c.items.inv.put_item(14, item(|d| d.HP = 1));
    assert_eq!(ItemBonuses::calc(&c, &s.rules).hp, 1);
}

/// A fork's formulas: overrides of the vitals, the regen, the item bonuses and the skill cap; the
/// rest is upstream's.
struct Fork;

impl eq_formulas::Formulas for Fork {
    type M = eq_formulas::Mob;
    type R = eq_formulas::Rules;

    fn calc_max_hp(
        &self,
        _m: &eq_formulas::Mob,
        _r: &eq_formulas::Rules,
        _rows: &[BaseData],
    ) -> eq_formulas::stats::Pool {
        eq_formulas::stats::Pool {
            max: 13_030,
            current: 13_030,
        }
    }

    fn calc_max_endurance(
        &self,
        _m: &eq_formulas::Mob,
        _r: &eq_formulas::Rules,
        _rows: &[BaseData],
    ) -> eq_formulas::stats::Pool {
        eq_formulas::stats::Pool {
            max: 11_117,
            current: 11_117,
        }
    }

    fn adjust_hp_regen(
        &self,
        _m: &eq_formulas::Mob,
        _r: &eq_formulas::Rules,
        regen: i64,
        _in_combat: bool,
    ) -> i64 {
        regen + 100
    }

    fn adjust_item_bonuses(
        &self,
        _m: &eq_formulas::Mob,
        _r: &eq_formulas::Rules,
        b: &mut eq_formulas::StatBonuses,
    ) {
        b.ac += 7;
    }

    fn skill_cap(&self, _class_id: u8, _level: u8, skill: usize, db_cap: u16) -> u16 {
        if skill == 5 { 250 } else { db_cap }
    }
}

#[test]
fn a_forks_formulas_decide_the_vitals_the_regen_the_bonuses_and_the_skill_caps() {
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 2.0, 4.0));
    s.rules.formulas = crate::rules::FormulaHandle(Arc::new(Fork));
    std::sync::Arc::make_mut(&mut s.combat_data).formulas = s.rules.formulas.clone();
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!((c.max_hp, c.max_end), (13_030, 11_117));
    // upstream's regen plus the fork's 100
    let fork = c.calc_hp_regen(&s.combat_data, &s.rules, true);
    s.rules.formulas = Default::default();
    let stock = c.calc_hp_regen(&s.combat_data, &s.rules, true);
    assert_eq!(fork, stock + 100);
    // the item bonus adjustment reaches the mob the formulas see
    s.rules.formulas = crate::rules::FormulaHandle(Arc::new(Fork));
    let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert_eq!(m.itembonuses.ac, 7);
    // the skill cap
    assert_eq!(s.combat_data.cap(1, 20, 5), 250);
    assert_eq!(s.combat_data.cap(1, 20, 6), 0);
}

/// A `calc_max_hp` formula that raises the hit points with a higher maximum, at the ratio they had.
struct RaisesWithMax;

impl eq_formulas::Formulas for RaisesWithMax {
    type M = eq_formulas::Mob;
    type R = eq_formulas::Rules;

    fn calc_max_hp(
        &self,
        m: &eq_formulas::Mob,
        _r: &eq_formulas::Rules,
        _rows: &[BaseData],
    ) -> eq_formulas::stats::Pool {
        let max = 20_000;
        let current = if m.max_hp > 0 && max > m.max_hp {
            (max as f64 * m.current_hp as f64 / m.max_hp as f64) as i64
        } else {
            m.current_hp.min(max)
        };
        eq_formulas::stats::Pool { max, current }
    }
}

/// `Client::CalcMaxHP` takes the hit points the `calc_max_hp` formula returns (`Pool::current`): a formula that raises them
/// with a maximum that rises (a buff, an item, a level) moves them, and a lower maximum still takes them down to it.
#[test]
fn the_hit_points_follow_what_the_max_hp_formula_returns() {
    let (mut c, mut s) = client(20, 1);
    s.rules.formulas = crate::rules::FormulaHandle(Arc::new(RaisesWithMax));
    std::sync::Arc::make_mut(&mut s.combat_data).formulas = s.rules.formulas.clone();
    (c.max_hp, c.current_hp) = (10_000, 5_000);
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!(
        (c.max_hp, c.combat_hp()),
        (20_000, 10_000),
        "half of 10 000 is half of 20 000"
    );
    // the same maximum again: nothing moves
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!(c.combat_hp(), 10_000);
    // a lower maximum still caps the hit points
    c.current_hp = 25_000;
    c.max_hp = 30_000;
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!((c.max_hp, c.combat_hp()), (20_000, 20_000));
}

/// `Client::CalcMaxHP` (upstream client_mods.cpp:327-335) sets `current_hp` to the percent cap of SE 408 when the hit points
/// are above the amount cap, which raises them when the cap is above the amount: a level 20 warrior at 20 hit points with a
/// cap of 50 % and 10 hit points is at 50 % of its maximum.
#[test]
fn an_amount_cap_of_the_hit_point_limit_effect_raises_the_hit_points_to_the_percent_cap() {
    let (mut c, s) = client(20, 1);
    c.calc_max_values(&s.combat_data, &s.rules);
    let max = c.max_hp;
    assert!(max > 100, "{max}");
    c.set_hp(20);
    c.mob.buffs.stats.hp_perc_cap = [50, 10];
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!(c.combat_hp(), max * 50 / 100);
    // at or below the amount cap nothing moves
    c.set_hp(10);
    c.calc_max_values(&s.combat_data, &s.rules);
    assert_eq!(c.combat_hp(), 10);
}

/// Spell value formula 138 (`Mob::CalcSpellEffectValue_formula`, upstream spell_effects.cpp:3748-3755) reads the hit points and
/// the maximum of the mob it is calculated for: a client target at 250 of 1000 is at half of the half it needs for the full value.
#[test]
fn spell_value_formula_138_reads_the_maximum_hit_points_of_a_client_target() {
    let (mut c, s) = client(20, 1);
    c.max_hp = 1000;
    let spell = eq_formulas::spells::Spell::default();
    let mut random = crate::random::Scripted::new(&[]);
    let mut rng = crate::combat::FormulaRandom(&mut random);
    let mut value = |c: &Client| {
        let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
        s.rules
            .f()
            .calc_spell_effect_value_formula(&m, 138, 100, 0, 20, &spell, 0, &mut rng)
            .value
    };
    c.set_hp(250);
    assert_eq!(value(&c), -50, "250 of the 500 it counts from");
    c.set_hp(800);
    assert_eq!(value(&c), -100);
}

#[test]
fn the_own_spawn_shows_the_worn_items_and_the_brightest_light() {
    let (mut c, _s) = client(10, 1);
    // head: an armor material with a tint; primary: a weapon model by IDFile; a brighter light on the wrist
    c.items.inv.put_item(
        2,
        item(|d| {
            d.Material = 5;
            d.Color = 0x00ff_0000;
            d.EliteMaterial = 2;
            d.Light = 3;
        }),
    );
    c.items.inv.put_item(
        13,
        item(|d| {
            d.IDFile[..2].copy_from_slice(&[b'I' as i8, b'T' as i8]);
            d.IDFile[2..5].copy_from_slice(&[b'1' as i8, b'0' as i8, b'7' as i8]);
        }),
    );
    c.items.inv.put_item(10, item(|d| d.Light = 6));
    let s = c.fill_spawn_struct(true).spawn;
    let (head, primary) = (s.equipment.Slot[0], s.equipment.Slot[7]);
    assert_eq!(({ head.Material }, { head.EliteModel }), (5, 2));
    assert_eq!({ s.equipment_tint.Slot[0].Color }, 0x00ff_0000);
    assert_eq!({ primary.Material }, 107);
    assert_eq!({ s.light }, 6);
}

#[test]
fn the_first_food_and_drink_in_the_general_slots_count_as_worn_bonuses() {
    let (mut c, s) = client(10, 1);
    let edible = |t: u8, hp: i32| {
        item(move |d| {
            d.ItemType = t;
            d.HP = hp;
            d.HeroicSta = 7;
        })
    };
    c.items.inv.put_item(23, edible(14, 100));
    c.items.inv.put_item(24, edible(14, 900)); // the second food does not count
    c.items.inv.put_item(25, edible(15, 50));
    let b = ItemBonuses::calc(&c, &s.rules);
    assert_eq!((b.hp, b.heroic[1]), (150, 14));
}

#[test]
fn item_extra_damage_heroic_resists_and_shielding_reach_the_stat_bonuses() {
    let (mut c, s) = client(50, 1);
    c.items.inv.put_item(
        13,
        item(|d| {
            d.ExtraDmgSkill = 30;
            d.ExtraDmgAmt = 400;
            d.HeroicMR = 7;
            d.Shielding = 4;
            d.DamageShield = 9;
        }),
    );
    c.items.inv.put_item(
        14,
        item(|d| {
            d.ID = 2;
            d.ExtraDmgSkill = 30;
            d.ExtraDmgAmt = 100;
        }),
    );
    let b = crate::bonuses::ItemBonuses::calc(&c, &s.rules).to_stat_bonuses();
    // ItemExtraDmgCap (150) holds the sum of both items
    assert_eq!(b.skill_damage_amount[30], 150);
    assert_eq!((b.mr_cap_mod, b.more.heroic_mr), (7, 7));
    assert_eq!((b.more.melee_mitigation, b.more.damage_shield), (4, 9));
}

#[test]
fn shield_in_secondary_adds_shield_ac_cpp() {
    // Mob::ACSum: HasShieldEquipped() adds the shield's AC; regression for a flag that was never set
    let (mut c, s) = client(60, 1);
    let bare = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert!(!bare.shield && !bare.has_shield_item);
    let shield = item(|d| {
        d.ItemType = 8;
        d.AC = 40;
        d.RecLevel = 0;
    });
    c.items.inv.put_item(14, shield);
    let mut m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert!(m.shield && m.has_shield_item);
    // the shield AC raises the soft cap, so only a mob over its cap sees it
    m.itembonuses.ac = 3000;
    assert_eq!(m.shield_item.ac, 40);
    let f = |m: &eq_formulas::Mob| s.rules.f().ac_sum(m, &s.rules.formula, false);
    let mut off = m.clone();
    off.has_shield_item = false;
    off.shield = false;
    // the shield AC is part of the sum: strictly more than without it
    assert!(f(&m) > f(&off));
}

/// `Mob::ACSum` takes the shield's `GetItemArmorClass(true)`: the augments' armor class counts. Before, only the
/// shield's own.
#[test]
fn a_shields_augments_add_to_its_armor_class() {
    let (mut c, s) = client(60, 1);
    let mut shield = item(|d| {
        d.ItemType = 8;
        d.AC = 40;
    });
    shield.put_augment(
        0,
        item(|d| {
            d.ID = 77;
            d.AC = 5;
            d.RecLevel = 30;
        }),
    );
    c.items.inv.put_item(14, shield);
    let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert_eq!((m.shield_item.ac, m.shield_item.rec_level), (45, 30));
}

#[test]
fn a_virtual_shield_sets_the_shield_flag_but_not_the_shield_item() {
    // a fork's stand-in shield for the empty secondary slot (SetShieldEquipped)
    let (mut c, s) = client(60, 1);
    c.bonus_items.push((
        14,
        item(|d| {
            d.ItemType = 8;
            d.AC = 40;
        }),
    ));
    let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert!(m.shield && !m.has_shield_item);
    // a weapon in the secondary slot hides it
    c.items.inv.put_item(14, item(|d| d.ItemType = 0));
    assert!(!crate::combat::client_mob(&c, &s.combat_data, &s.rules).shield);
}

#[test]
fn item_regen_is_capped_and_the_aa_cap_raises_it() {
    // Mob::ProcessItemCaps: itembonuses.HPRegen <= CalcHPRegenCap (rule 30 + SE 317 of AA, buffs, worn effects)
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 0.0, 0.0));
    let (d, r) = (&s.combat_data, &s.rules);
    c.vitals.item.hp_regen = 100;
    assert_eq!(c.calc_hp_regen(d, r, true), 30);
    c.aa.bonuses.more.item_hp_regen_cap = 20;
    assert_eq!(c.calc_hp_regen(d, r, true), 50);
    // the mana and endurance caps: rule 15 (+ SE 318 / 489)
    c.vitals.item.mana_regen = 100;
    assert_eq!(c.calc_mana_regen_cap(r), 15);
    c.aa.bonuses.more.item_mana_regen_cap = 5;
    assert_eq!(c.calc_mana_regen_cap(r), 20);
    c.mob.buffs.stats.more.item_endurance_regen_cap = 3;
    assert_eq!(c.calc_end_regen_cap(r), 18);
}

#[test]
fn item_skill_mod_keeps_the_strongest_per_skill() {
    // AddItemBonuses: SkillModValue per SkillModType, the largest raise and the largest cut
    let (mut c, s) = client(60, 1);
    for (id, slot, v) in [(1, 2i16, 5), (2, 3, 9), (3, 4, -4), (4, 6, -7)] {
        c.items.inv.put_item(
            slot,
            item(|d| {
                d.ID = id;
                d.SkillModType = if id == 3 || id == 4 { 8 } else { 7 };
                d.SkillModValue = v;
            }),
        );
    }
    let b = crate::bonuses::ItemBonuses::calc(&c, &s.rules).to_stat_bonuses();
    assert_eq!((b.more.skillmod[7], b.more.skillmod[8]), (9, -7));
}

#[test]
fn own_hp_update_flags_the_stat_hook() {
    let (mut c, _s) = client(1, 1);
    c.max_hp = 200;
    c.set_hp(150);
    assert_eq!(c.vitals.stats_sent, 0);
    c.send_hp_update(false);
    assert_eq!(c.vitals.stats_sent, crate::vitals::STATS_HP);
}

/// Experience that takes a client to a new level, here from a script (Client::AddEXP; the same step
/// follows a kill alone, in a group or in a raid, a death and a resurrection): the scripts hear
/// EVENT_LEVEL_UP and EVENT_EXP_GAIN, the zone gets the who-level appearance (the client too), the guild
/// its member's level, world the who list entry with the new level. A guild member in the zone is shown
/// the level world passes on.
#[tokio::test]
async fn a_level_gained_by_experience_reaches_the_scripts_the_guild_and_world() {
    use crate::servertalk::{LinkEvent, OP_CLIENT_LIST, OP_GUILD_MEMBER_LEVEL_UPDATE};
    use eq_rof2::ops::{OP_GuildMemberLevel, OP_SpawnAppearance};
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
    for (n, name) in ["Leveler", "Guildmate"].iter().enumerate() {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.account_id = 7 + n as u32;
        c.character_id = 9 + n as u32;
        c.guild_id = 5;
        c.class_ = 1;
        c.level = 1;
        c.pp.level = 1;
        c.exp_enabled = true;
        c.data_loaded = true;
        ids.push(s.entity.add_client(c));
    }
    let (id, mate) = (ids[0], ids[1]);
    let dir = std::env::temp_dir().join(format!("zz_level_events_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("global")).unwrap();
    std::fs::write(
        dir.join("global/global_player.lua"),
        "function event_level_up(e) e.self:Message(15, 'up ' .. e.levels_gained) end
         function event_exp_gain(e) e.self:Message(15, 'exp ' .. e.exp_gained) end",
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
    // the test zone row has no experience multiplier
    s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
    s.client_add_exp(id, 200_000).await;
    s.quest_flush().await;
    let level = s.entity.clients[&id].level;
    assert!(level > 1, "the experience was enough for a level");
    let exp = { s.entity.clients[&id].pp.exp };
    let text = |s: &crate::Server, who: u16, text: &str| {
        s.entity.clients[&who]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
    };
    assert!(text(&s, id, &format!("up {}", level - 1)), "EVENT_LEVEL_UP");
    // exp.cpp:989 `SetLevel` ends with DoTributeUpdate: the tribute window and its timer (differential run, DIFF_DEATH.md)
    let ops_of = |who: u16| -> Vec<_> {
        s.entity.clients[&who]
            .outbox
            .iter()
            .map(|(op, _)| *op)
            .collect()
    };
    assert!(ops_of(id).contains(&eq_rof2::ops::OP_TributeUpdate));
    assert!(ops_of(id).contains(&eq_rof2::ops::OP_TributeTimer));
    assert!(text(&s, id, &format!("exp {exp}")), "EVENT_EXP_GAIN");
    // SpawnAppearance_Struct {spawn_id, type 1 (who level), parameter}: to the zone and to the client
    let mut sa = id.to_le_bytes().to_vec();
    sa.extend(1u16.to_le_bytes());
    sa.extend(u32::from(level).to_le_bytes());
    for who in [id, mate] {
        assert!(
            s.entity.clients[&who]
                .outbox
                .iter()
                .any(|(op, b)| *op == OP_SpawnAppearance && *b == sa),
            "the who-level appearance"
        );
    }
    let mut sent = vec![];
    while let Ok(f) = rx.try_recv() {
        if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
            sent.push((op, d.to_vec()));
        }
    }
    let who: crate::structs::emu::ServerClientList_Struct = crate::pod::read(
        &sent
            .iter()
            .find(|(op, _)| *op == OP_CLIENT_LIST)
            .expect("the who list entry")
            .1,
    )
    .unwrap();
    assert_eq!((who.level, { who.guild_id }), (level, 5));
    let guild = &sent
        .iter()
        .find(|(op, _)| *op == OP_GUILD_MEMBER_LEVEL_UPDATE)
        .expect("the guild's member level")
        .1;
    assert_eq!(guild.len(), 4565);
    assert_eq!(&guild[..4], &5u32.to_le_bytes());
    assert_eq!(&guild[4..12], b"Leveler\0");
    assert_eq!(&guild[68..72], &u32::from(level).to_le_bytes());
    // world passes it to the zones with members of the guild: they are shown the level
    let guild = guild.clone();
    s.world_handle_guild_message(OP_GUILD_MEMBER_LEVEL_UPDATE, &guild)
        .await;
    let mut shown = 5u32.to_le_bytes().to_vec();
    shown.extend(b"Leveler");
    shown.resize(68, 0);
    shown.extend(u32::from(level).to_le_bytes());
    assert!(
        s.entity.clients[&mate]
            .outbox
            .iter()
            .any(|(op, b)| *op == OP_GuildMemberLevel && *b == shown)
    );
    s.quests = None;
    let _ = std::fs::remove_dir_all(dir);
}

/// `Client::CalcManaRegen` and `CalcBaseManaRegen` read `GetSkill(SkillMeditate)`: a worn modifier counts.
/// Before, it did not.
#[test]
fn a_meditate_modifier_raises_the_mana_regen() {
    let (mut c, mut s) = client(60, 11);
    let max = s.rules.i("Character:MaxLevel") as u8;
    std::sync::Arc::make_mut(&mut s.combat_data)
        .caps
        .insert((11, max, 31), 250);
    c.pp.skills[31] = 150;
    c.pp.hunger_level = 6000;
    c.pp.thirst_level = 6000;
    c.combat.client_action(crate::npc::EA_SITTING);
    let plain = (
        c.calc_mana_regen(&s.rules, false),
        c.calc_base_mana_regen(&s.combat_data, &s.rules),
    );
    c.vitals.item.skillmod.insert(31, 100);
    assert!(c.calc_mana_regen(&s.rules, false) > plain.0);
    assert!(c.calc_base_mana_regen(&s.combat_data, &s.rules) > plain.1);
}

/// `Client::CanMedOnHorse`: on a horse that stands still, and not attacking, the meditation regen is the
/// sitter's. Before, only sitting counted, so a rider never meditated.
#[test]
fn a_rider_on_a_standing_horse_meditates_like_a_sitter() {
    let (mut c, s) = client(30, 11);
    c.pp.skills[31] = 150;
    c.pp.hunger_level = 6000;
    c.pp.thirst_level = 6000;
    let standing = c.calc_mana_regen(&s.rules, false);
    c.combat.client_action(crate::npc::EA_SITTING);
    let sitting = c.calc_mana_regen(&s.rules, false);
    assert!(sitting > standing, "{sitting} > {standing}");
    c.combat.client_action(crate::npc::EA_STANDING);
    c.horse_id = 5;
    assert!(c.can_med_on_horse());
    assert_eq!(c.calc_mana_regen(&s.rules, false), sitting);
    // the horse walks, the rider attacks, the rider runs
    c.delta = [0.5, 0.0, 0.0, 0.0];
    assert_eq!(c.calc_mana_regen(&s.rules, false), standing);
    c.delta = [0.0; 4];
    c.combat.auto_attack = true;
    assert_eq!(c.calc_mana_regen(&s.rules, false), standing);
    c.combat.auto_attack = false;
    c.animation = 27;
    assert_eq!(c.calc_mana_regen(&s.rules, false), standing);
    // no horse: standing still is not meditating
    c.animation = 0;
    c.horse_id = 0;
    assert!(!c.is_medding());
}

/// `Client::DoManaRegen` returns early at full mana only when no buff drains mana
/// (`spellbonuses.ManaRegen >= 0`). Before, a mana drain did nothing to a client at full mana.
#[test]
fn a_mana_drain_works_at_full_mana() {
    let (mut c, s) = client(30, 11);
    c.max_hp = 100;
    c.set_combat_hp(100);
    c.vitals_tic(&s.combat_data, &s.rules, false);
    assert!(c.max_mana > 100, "the fixture has mana: {}", c.max_mana);
    c.mana = c.max_mana;
    c.vitals_tic(&s.combat_data, &s.rules, false);
    assert_eq!(c.mana, c.max_mana, "no drain: full stays full");
    c.buffs.mana_regen = -40;
    c.vitals_tic(&s.combat_data, &s.rules, false);
    assert!(c.mana < c.max_mana, "{} < {}", c.mana, c.max_mana);
}

/// Mob::FillSpawnStruct: a client's spawn shows its HP ratio (it showed 100% always)
#[test]
fn a_client_spawn_shows_its_hp_ratio() {
    let (mut c, _s) = client(10, 1);
    c.max_hp = 200;
    c.set_combat_hp(50);
    let hp = c.fill_spawn_struct(false).spawn.curHp;
    assert_eq!(hp, 25);
    c.max_hp = 0;
    let hp = c.fill_spawn_struct(false).spawn.curHp;
    assert_eq!(hp, 0);
}

/// Five minutes of sitting raise the regen (1.5 * base per minute sat); a buff of a Lich spell (GlobalGroup 46,
/// `Mob::IsAffectedByBuffByGlobalGroup`) takes that away. Before, a lich buff did not stop it.
#[test]
fn a_lich_buff_stops_the_long_sit_regen() {
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 2.0, 4.0));
    crate::timer::set_for_test(1_000_000);
    c.pp.InnateSkills[10] = 255;
    c.combat.client_action(crate::npc::EA_SITTING);
    c.vitals.tm_sitting = 1_000_000 - 300_000;
    let (d, r) = (&s.combat_data, &s.rules);
    assert_eq!(c.calc_hp_regen(d, r, true), 15);
    c.buffs.lich = true;
    assert_eq!(c.calc_hp_regen(d, r, true), 2);
}

/// `Client::CalcRestState`: a sitting client past its rest timer rests, unless a buff blocks it. Before, no
/// buff stopped rest regen.
#[test]
fn a_blocked_rest_gives_no_rest_regen() {
    crate::timer::set_for_test(0);
    let (mut c, s) = client(1, 1);
    crate::timer::set_for_test(10);
    c.combat.client_action(crate::npc::EA_SITTING);
    c.vitals_tic(&s.combat_data, &s.rules, false);
    assert!(c.vitals.ooc_regen, "sitting, timer done");
    c.vitals_tic(&s.combat_data, &s.rules, true);
    assert!(!c.vitals.ooc_regen, "a buff blocks it");
}

/// SPA 0 (HP regen), 15 (mana regen) and 189 (endurance regen) of AAs: `aabonuses.HPRegen`, `ManaRegen` and
/// `EnduranceRegen` add to `Client::CalcHPRegen`, `CalcManaRegen` and `CalcEnduranceRegen`. Before, the AA values
/// were folded (SPA 15 not even that) and never read, so those AAs gave no regen.
#[test]
fn aa_regen_adds_to_the_regen_of_the_client() {
    let (mut c, mut s) = client(20, 1);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .base
        .push(row(20, 1, 2.0, 4.0));
    let (d, r) = (&s.combat_data, &s.rules);
    let at = |c: &Client| {
        (
            c.calc_hp_regen(d, r, true),
            c.calc_mana_regen(r, true),
            c.calc_end_regen(d, r, true),
        )
    };
    let before = at(&c);
    c.aa.bonuses.hp_regen = 3;
    c.aa.bonuses.more.mana_regen = 2;
    c.aa.bonuses.endurance_regen = 4;
    let after = at(&c);
    let mult = |n: &str| i64::from(r.i(n));
    assert_eq!(
        after.0 - before.0,
        3 * mult("Character:HPRegenMultiplier") / 100
    );
    assert_eq!(
        after.1 - before.1,
        2 * mult("Character:ManaRegenMultiplier") / 100
    );
    assert_eq!(
        after.2 - before.2,
        4 * mult("Character:EnduranceRegenMultiplier") / 100
    );
    // the apply side: SPA 15 folds into the AA mana regen
    let mut b = eq_formulas::mob::StatBonuses::default();
    crate::aa_bonuses::apply_aa_bonus(&mut b, 15, 5, 0);
    assert_eq!(b.more.mana_regen, 5);
}

/// `Client::CalcMaxEndurance` and `CalcMaxHP` read the `itembonuses` of the last `CalcBonuses` (bonuses.cpp:63-98), not
/// the inventory: an item that leaves without one (`RemoveDuplicateLore` at zone-in, inventory.cpp:2795, runs after the
/// zone-in's `CalcBonuses`, client_packet.cpp:1656) still counts at the tic. Found by `sregen`: a dwarf warrior wearing two
/// copies of two lore items had 6891 endurance in C++, 6321 in Rust.
#[test]
fn an_item_gone_without_calc_bonuses_counts_until_the_next() {
    let (mut c, s) = client(10, 1);
    let (d, r) = (&s.combat_data, &s.rules);
    c.items
        .inv
        .put_item(15, item(|i| (i.Endur, i.HP) = (100, 50)));
    c.calc_bonuses(d, r);
    let (end, hp) = (c.max_end, c.max_hp);
    c.items.inv.pop_item(15);
    c.calc_max_values(d, r);
    assert_eq!((c.max_end, c.max_hp), (end, hp));
    c.calc_bonuses(d, r);
    assert_eq!((c.max_end, c.max_hp), (end - 100, hp - 50));
}

/// `Mob::ApplySpellsBonuses` adds a worn effect's CurrentHP, CurrentMana and CurrentEndurance to `itembonuses`, which the
/// regenerations read (client_mods.cpp:230, :694, :1721). Before, a Flowing Thought item regenerated nothing.
#[test]
fn a_worn_effects_regeneration_is_regenerated() {
    let (mut c, s) = client(20, 6);
    let (d, r) = (&s.combat_data, &s.rules);
    c.vitals.stats[0] = 100; // not encumbered
    let regen = |c: &Client| {
        (
            c.calc_hp_regen(d, r, true),
            c.calc_mana_regen(r, true),
            c.calc_end_regen(d, r, true),
        )
    };
    let (hp, mana, end) = regen(&c);
    c.vitals.worn_all = [(0, 5), (15, 3), (417, 1), (189, 2), (0, -4)]
        .into_iter()
        .map(|(id, value)| crate::spell_bonuses::Fx {
            id,
            value,
            limit: 0,
            base: 0,
            max: 0,
            spell: 1,
            slot: -1,
            additive: false,
        })
        .collect();
    assert_eq!(regen(&c), (hp + 5, mana + 4, end + 2));
}
