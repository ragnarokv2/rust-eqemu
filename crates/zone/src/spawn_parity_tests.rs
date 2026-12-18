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
