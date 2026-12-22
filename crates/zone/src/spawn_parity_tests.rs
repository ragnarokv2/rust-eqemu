//! Spawn paths that build an NPC the way its constructor does (`NPC::NPC`: LevelScale; `AI_Start`: its own spell list).

use std::sync::Arc;

use crate::Server;
use crate::npc_types::NpcType;

fn fixture() -> Server {
    crate::timer::set_for_test(1000);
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

/// A type that scales with the level a spawn rolls (10 to 30).
fn scaling_type(id: u32) -> Arc<NpcType> {
    let mut t = NpcType {
        npc_id: id,
        level: 10,
        maxlevel: 30,
        scalerate: 100,
        max_hp: 1000,
        current_hp: 1000,
        class_: 12,
        ..Default::default()
    };
    t.combat.max_damage = 50;
    Arc::new(t)
}

/// What `NPC::LevelScale` makes of the type for a spawn that rolled `level`: the hit points of the scaled stats.
fn scaled_hp(s: &Server, t: &NpcType, level: u8) -> i64 {
    t.level_scaled(
        level,
        s.rules.b("NPC:NewLevelScaling"),
        s.zone.as_ref().unwrap().zone_id,
    )
    .max_hp
}

/// Every NPC of the type: its level and hit points.
fn spawned(s: &Server, id: u32) -> Vec<(u8, i64)> {
    s.entity
        .npcs
        .values()
        .filter(|n| n.npc_type.npc_id == id)
        .map(|n| (n.level, n.max_hp))
        .collect()
}

/// The hit points of each spawn are those of the level it rolled, and the rolls are not all the type's own level.
fn assert_scaled(s: &Server, t: &NpcType, spawns: &[(u8, i64)]) {
    assert!(!spawns.is_empty(), "nothing spawned");
    for &(level, hp) in spawns {
        assert!((10..=30).contains(&level), "level {level}");
        assert_eq!(hp, scaled_hp(s, t, level), "level {level}");
    }
    assert!(spawns.iter().any(|&(l, _)| l > 10), "{spawns:?}");
}

/// `QuestManager::spawn2` makes its NPC with the constructor: a type with a max level rolls a level and has the stats of it.
#[tokio::test]
async fn a_script_spawned_npc_rolls_its_level_and_scales() {
    let mut s = fixture();
    let t = scaling_type(801);
    s.zone
        .as_mut()
        .unwrap()
        .spawns
        .npctable
        .insert(801, t.clone());
    for _ in 0..12 {
        assert!(s.quest_spawn_npc_as(801, [0.0; 4], None).await.is_some());
    }
    let spawns = spawned(&s, 801);
    assert_eq!(spawns.len(), 12);
    assert_scaled(&s, &t, &spawns);
}

/// A spawn trap's NPC is made by the constructor too: LevelScale, and its own spell list (`AI_Start`, mob_ai.cpp:494-495), whose
/// first step is the mana pool of a caster.
#[tokio::test]
async fn a_trap_spawned_npc_rolls_its_level_and_gets_its_spell_setup() {
    let mut s = fixture();
    let mut t = scaling_type(802);
    // a spell list of its own (the lists are the test's: there is no database)
    Arc::make_mut(&mut t).npc_spells_id = 4242;
    s.spells
        .insert_for_test(crate::spell_effects::tests::spell(900, 0, -30, 0, true));
    crate::npc_spells::TEST_SPELL_LISTS.with(|m| {
        m.borrow_mut().insert(
            4242,
            (
                eq_db_repos::tables::npc_spells::NpcSpells {
                    id: 4242,
                    ..Default::default()
                },
                vec![eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries {
                    npc_spells_id: 4242,
                    spellid: 900,
                    r#type: 1,
                    minlevel: 1,
                    maxlevel: 255,
                    manacost: -1,
                    recast_delay: -1,
                    priority: 1,
                    ..Default::default()
                }],
            ),
        );
    });
    s.zone
        .as_mut()
        .unwrap()
        .spawns
        .npctable
        .insert(802, t.clone());
    for _ in 0..12 {
        s.trap_spawn_npc([0.0; 3], 802, 1, 0).await;
    }
    let spawns = spawned(&s, 802);
    assert_eq!(spawns.len(), 12);
    assert_scaled(&s, &t, &spawns);
    assert!(
        s.entity
            .npcs
            .values()
            .filter(|n| n.npc_type.npc_id == 802)
            .all(|n| n.mob.max_mana > 0 && n.mob.mana == n.mob.max_mana),
        "a caster has its mana"
    );
    assert!(
        s.entity
            .npcs
            .values()
            .filter(|n| n.npc_type.npc_id == 802)
            .all(|n| n.spell_ai.as_ref().is_some_and(|a| a.spells.len() == 1)),
        "the spell list of its type"
    );
}

/// A spawn point's NPC (`quest_spawn_from_spawn2`) has the stats of the level it rolled, not those of its type.
#[tokio::test]
async fn a_spawn_point_npc_has_the_stats_of_its_rolled_level() {
    let mut s = fixture();
    let t = scaling_type(803);
    {
        let z = s.zone.as_mut().unwrap();
        z.spawns.npctable.insert(803, t.clone());
        z.spawns.spawn_group_list.insert(
            77,
            crate::spawngroup::SpawnGroup {
                id: 77,
                name: "g".into(),
                wp_spawns: false,
                roamdist: 0.0,
                roambox: [0.0; 4],
                min_delay: 0,
                delay: 0,
                despawn: 0,
                despawn_timer: 0,
                entries: vec![crate::spawngroup::SpawnEntry {
                    npc_type: 803,
                    chance: 100,
                    min_time: 0,
                    max_time: 0,
                    condition_value_filter: 1,
                    npc_spawn_limit: 0,
                }],
                group_spawn_limit: 0,
            },
        );
        for i in 0..12u32 {
            let sp = crate::spawn2::Spawn2::new(
                900 + i,
                77,
                [0.0; 4],
                100,
                0,
                0xFFFF_FFFF,
                0,
                false,
                0,
                0,
                true,
                0,
                z.spawns.random.as_mut(),
            );
            z.spawns.spawn2_list.push(sp);
        }
    }
    for i in 0..12u32 {
        assert!(s.quest_spawn_from_spawn2(900 + i).await.is_some());
    }
    let spawns = spawned(&s, 803);
    assert_eq!(spawns.len(), 12);
    assert_scaled(&s, &t, &spawns);
}

/// A random source that counts its draws (it gives the low end of every range).
struct Counting(Arc<std::sync::atomic::AtomicUsize>);

impl crate::random::ZoneRandom for Counting {
    fn int(&mut self, low: i32, high: i32) -> i32 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        low.min(high)
    }
    fn real(&mut self, low: f64, high: f64) -> f64 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        low.min(high)
    }
}

/// A saved corpse row builds its NPC like any other (`LoadZoneState`, zone_save_state.cpp:629): the constructor rolls the level
/// of a type with a max level, and the decay time is checked after it (`LoadNPCState`, :337-346): a row with none left rolled
/// too and then goes. The corpse of a row with time left has the stats of the level it rolled.
#[tokio::test]
async fn a_restored_corpse_row_rolls_its_level_before_the_decay_check() {
    let mut s = fixture();
    let t = scaling_type(810);
    let draws = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    {
        let z = s.zone.as_mut().unwrap();
        z.spawns.npctable.insert(810, t.clone());
        z.spawns.random = Box::new(Counting(draws.clone()));
    }
    let row = |decay: i32| eq_db_repos::tables::zone_state_spawns::ZoneStateSpawns {
        npc_id: 810,
        is_corpse: 1,
        decay_in_seconds: decay,
        ..Default::default()
    };
    // no time left: no corpse, and the level was rolled all the same
    s.restore_state_corpse(&row(0)).await;
    assert!(s.entity.corpses.is_empty(), "no corpse");
    assert_eq!(
        draws.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "one roll"
    );
    // time left: a corpse of an NPC of the rolled level (this source rolls the lowest, 10)
    s.restore_state_corpse(&row(100)).await;
    assert_eq!(s.entity.corpses.len(), 1);
    assert_eq!(draws.load(std::sync::atomic::Ordering::Relaxed), 2);
}

/// `lua_create_npc` builds the NPC with the constructor: LevelScale, and `AI_Start`'s spell list of its `npc_spells_id`
/// (npc.cpp:332, mob_ai.cpp:494-495).
#[tokio::test]
async fn a_created_npc_rolls_its_level_and_gets_its_spell_list() {
    let mut s = fixture();
    s.spells
        .insert_for_test(crate::spell_effects::tests::spell(900, 0, -30, 0, true));
    crate::npc_spells::TEST_SPELL_LISTS.with(|m| {
        m.borrow_mut().insert(
            4343,
            (
                eq_db_repos::tables::npc_spells::NpcSpells {
                    id: 4343,
                    ..Default::default()
                },
                vec![eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries {
                    npc_spells_id: 4343,
                    spellid: 900,
                    r#type: 1,
                    minlevel: 1,
                    maxlevel: 255,
                    manacost: -1,
                    recast_delay: -1,
                    priority: 1,
                    ..Default::default()
                }],
            ),
        );
    });
    let spec = eq_quest_lua::NpcSpec {
        numbers: vec![
            ("level", 10.0),
            ("maxlevel", 30.0),
            ("scalerate", 100.0),
            ("max_hp", 1000.0),
            ("current_hp", 1000.0),
            ("npc_spells_id", 4343.0),
        ],
        strings: vec![("name", "Bob".into())],
    };
    let base = NpcType::from_spec(&spec);
    let mut made = vec![];
    for _ in 0..12 {
        let id = s.quest_create_npc(&spec, [0.0; 4]).await.unwrap();
        let n = &s.entity.npcs[&id];
        assert!(
            n.spell_ai.as_ref().is_some_and(|a| a.spells.len() == 1),
            "its spell list"
        );
        made.push((n.level, n.max_hp));
    }
    assert_scaled(&s, &base, &made);
}

/// A swarm pet is an NPC made by the constructor too (aa.cpp:138, client.cpp:7247): its type with a max level rolls a level and
/// has the stats of it, and `AI_Start` gives it the spell list of its type (mob_ai.cpp:494-497).
#[tokio::test]
async fn a_swarm_pet_rolls_its_level_and_scales() {
    let mut s = fixture();
    let mut t = (*scaling_type(820)).clone();
    t.npc_spells_id = 4747;
    s.spells
        .insert_for_test(crate::spell_effects::tests::spell(900, 0, -30, 0, true));
    crate::npc_spells::TEST_SPELL_LISTS.with(|m| {
        m.borrow_mut().insert(
            4747,
            (
                eq_db_repos::tables::npc_spells::NpcSpells {
                    id: 4747,
                    ..Default::default()
                },
                vec![eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries {
                    npc_spells_id: 4747,
                    spellid: 900,
                    r#type: 1,
                    minlevel: 1,
                    maxlevel: 255,
                    manacost: -1,
                    recast_delay: -1,
                    priority: 1,
                    ..Default::default()
                }],
            ),
        );
    });
    let mut made = vec![];
    for _ in 0..12 {
        let npc = s.make_swarm_npc(&t, [0.0; 4], 0, 10, true).await;
        assert!(
            npc.spell_ai.as_ref().is_some_and(|a| a.spells.len() == 1),
            "its spell list"
        );
        made.push((npc.level, npc.max_hp));
    }
    assert_scaled(&s, &t, &made);
}

fn list_for(id: u32) {
    crate::npc_spells::TEST_SPELL_LISTS.with(|m| {
        m.borrow_mut().insert(
            id,
            (
                eq_db_repos::tables::npc_spells::NpcSpells {
                    id,
                    ..Default::default()
                },
                vec![eq_db_repos::tables::npc_spells_entries::NpcSpellsEntries {
                    npc_spells_id: id as i32,
                    spellid: 900,
                    r#type: 1,
                    minlevel: 1,
                    maxlevel: 255,
                    manacost: -1,
                    recast_delay: -1,
                    priority: 1,
                    ..Default::default()
                }],
            ),
        );
    });
}

/// `NPC::NPC` starts a type whose list is one of the bot lists (3001 to 3016, `BotSpellIDs::Warrior` to `Berserker`) with
/// `AI_Bot_Start` (npc.cpp:330): no `AI_AddNPCSpells` of the list (its spell effects and special abilities are still set up; the
/// spell effects have no seam without a database, so only the list is asserted).
#[tokio::test]
async fn a_type_with_a_bot_spell_list_id_gets_no_spell_list_from_the_constructor() {
    let mut s = fixture();
    s.spells
        .insert_for_test(crate::spell_effects::tests::spell(900, 0, -30, 0, true));
    for (id, has_list) in [
        (3000, true),
        (3001, false),
        (3009, false),
        (3016, false),
        (3017, true),
    ] {
        list_for(id);
        let t = NpcType {
            level: 10,
            max_hp: 100,
            current_hp: 100,
            npc_spells_id: id,
            ..Default::default()
        };
        let mut n = crate::npc::Npc::new(Arc::new(t), 0, [0.0; 4], None);
        s.npc_add_spells(&mut n).await;
        assert_eq!(n.spell_ai.is_some(), has_list, "npc_spells_id {id}");
    }
}

/// `Aura::Process` takes the place of `NPC::Process`, whose tic regenerates: an aura keeps the hit points it has.
#[tokio::test]
async fn an_aura_does_not_regenerate_hit_points() {
    for as_aura in [false, true] {
        let mut s = fixture();
        let mut t = NpcType {
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        t.combat.hp_regen = 5;
        let mut n = crate::npc::Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.current_hp = 50;
        if as_aura {
            n.aura = Some(Box::new(crate::aura::AuraState {
                owner: 0,
                aura_id: 1,
                spell_id: 900,
                distance: 100.0,
                remove_timer: crate::timer::Timer::new(60_000),
                process_timer: crate::timer::Timer::new(1000),
                cast_timer: crate::timer::Timer::new(0),
                movement_timer: crate::timer::Timer::new(1000),
                kind: 0,
                spawn_type: 0,
                movement: 0,
                trap: false,
                icon: -1,
                name: b"Test Aura".to_vec(),
                seq: crate::aura::next_seq(),
                released: false,
                casted_on: Default::default(),
                spawned_for: Default::default(),
            }));
        }
        let id = s.add_npc(n);
        s.entity.npcs.get_mut(&id).unwrap().regen_tic.trigger();
        s.npc_regen_tick();
        let hp = s.entity.npcs[&id].current_hp;
        assert_eq!(hp, if as_aura { 50 } else { 55 }, "aura {as_aura}");
    }
}

/// `Aura::Process` takes the place of `NPC::Process`, whose `BuffProcess` tics the buffs: an aura's buffs never tic.
#[tokio::test]
async fn an_aura_does_not_tic_its_buffs() {
    for as_aura in [false, true] {
        let mut s = fixture();
        let t = NpcType {
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        let mut n = crate::npc::Npc::new(Arc::new(t), 0, [0.0; 4], None);
        if as_aura {
            n.aura = Some(Box::new(crate::aura::AuraState {
                owner: 0,
                aura_id: 1,
                spell_id: 900,
                distance: 100.0,
                remove_timer: crate::timer::Timer::new(60_000),
                process_timer: crate::timer::Timer::new(1000),
                cast_timer: crate::timer::Timer::new(0),
                movement_timer: crate::timer::Timer::new(1000),
                kind: 0,
                spawn_type: 0,
                movement: 0,
                trap: false,
                icon: -1,
                name: b"Test Aura".to_vec(),
                seq: crate::aura::next_seq(),
                released: false,
                casted_on: Default::default(),
                spawned_for: Default::default(),
            }));
        }
        let id = s.add_npc(n);
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(900, 0, 1, 50, false));
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(1, || None);
        b.slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 900,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        b.tick.trigger();
        s.process_spell_ticks().await;
        let left = s.buffs_mut(id).unwrap().slots[0]
            .as_ref()
            .map(|b| b.row.ticsremaining);
        assert_eq!(left, Some(if as_aura { 50 } else { 49 }), "aura {as_aura}");
    }
}

/// `NPC::LevelScale` (npc.cpp:2558) with rows at the ends of their columns: `int32` stats and `int64` hit points wrap,
/// `uint32 scalerate` reads a negative column as a large rate, a reversed damage pair is swapped first (npc.cpp:201)
/// and a level 0 type counts from 0.
#[test]
fn level_scaling_of_extreme_rows_is_the_c_arithmetic() {
    let mut t = NpcType {
        level: 10,
        maxlevel: 40,
        scalerate: 100,
        max_hp: i64::MAX,
        ..Default::default()
    };
    t.combat.strength = i32::MAX;
    t.combat.ac = i32::MAX;
    t.combat.atk = i32::MAX;
    t.combat.resists[0] = i32::MAX;
    let s = t.level_scaled(20, true, 100);
    assert_eq!((s.max_hp, s.current_hp), (-2, -2));
    assert_eq!((s.combat.strength, s.combat.resists[0]), (-2, -2));
    // the old scaling: a level 10 type scales its stats by a fifth, AC and ATK in full
    let s = t.level_scaled(20, false, 100);
    let fifth = i32::MAX.wrapping_add((i32::MAX as f32 / 5.0) as i32);
    assert_eq!((s.max_hp, s.current_hp), (-2, -2));
    assert_eq!((s.combat.strength, s.combat.resists[0]), (fifth, fifth));
    assert_eq!((s.combat.ac, s.combat.atk), (-2, -2));

    t.scalerate = -100;
    t.max_hp = 1000;
    t.combat.strength = 100;
    let s = t.level_scaled(20, true, 100);
    assert_eq!(s.combat.strength, 100_i32.wrapping_add(i32::MAX));

    // max 10 below min 50: swapped, then 2 a level on the larger one
    t.scalerate = 0;
    (t.combat.min_damage, t.combat.max_damage) = (50, 10);
    let s = t.level_scaled(15, true, 100);
    assert_eq!((s.combat.min_damage, s.combat.max_damage), (10, 60));

    t.level = 0;
    let s = t.level_scaled(5, true, 100);
    assert_eq!((s.max_hp, s.combat.max_damage), (1100, 60));
}
