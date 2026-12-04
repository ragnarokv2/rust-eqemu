//! Tests of the rules a server commonly sets away from the default (each rule's test runs with the
//! default and with the other value; the C++ place is named in the comment).
use std::sync::Arc;

use crate::client::{Client, ClientState};
use crate::item_instance::{ItemInstance, Serials};
use crate::spell_data::SpellData;
use eq_db_repos::tables::spells_new::SpellsNew;
use eq_rof2::ops::OP_FormattedMessage;

fn setup() -> (crate::Server, u16) {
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
    c.client_state = ClientState::Connected;
    c.position = [10.0, 10.0, 10.0, 0.0];
    let id = s.entity.add_client(c);
    let z = s.zone.as_mut().unwrap();
    z.can_levitate = true;
    z.can_combat = true;
    z.can_castoutdoor = true;
    (s, id)
}

fn self_spell(id: u16) -> SpellData {
    let mut sp = SpellData::from_row(SpellsNew::default(), id);
    sp.formula.effect_id = [254; 12];
    sp.formula.detrimental = false;
    sp.formula.good_effect = 1;
    sp.formula.target_type = 6;
    sp
}

fn sent(s: &mut crate::Server, id: u16) -> Vec<u8> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.outbox
        .drain(..)
        .filter(|(op, _)| *op == OP_FormattedMessage)
        .flat_map(|(_, b)| b)
        .collect()
}

fn has(b: &[u8], what: &[u8]) -> bool {
    b.windows(what.len()).any(|w| w == what)
}

// Mob::DoCastSpell: Spells:UseItemCastMessage puts "Your %1 begins to glow." (422) on an item cast.
#[tokio::test]
async fn use_item_cast_message() {
    for (value, expect) in [("false", false), ("true", true)] {
        let (mut s, id) = setup();
        s.rules.set("Spells:UseItemCastMessage", value);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1;
        for (i, b) in b"Glowstick".iter().enumerate() {
            d.Name[i] = *b as i8;
        }
        let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(23, inst);
        s.cast_spell_from_item_slot(id, id, &Arc::new(self_spell(6)), 23, 3000)
            .await;
        assert_eq!(has(&sent(&mut s, id), b"Glowstick"), expect, "{value}");
        // an item cast without an item slot says nothing either way
        s.entity.clients.get_mut(&id).unwrap().casting.active = None;
        s.cast_spell_from_item_slot(id, id, &Arc::new(self_spell(6)), -1, 3000)
            .await;
        assert!(sent(&mut s, id).is_empty());
    }
}

fn told_all(s: &mut crate::Server, id: u16) -> String {
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.outbox
        .drain(..)
        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
        .collect::<Vec<_>>()
        .join("|")
}

fn buff_row(spell_id: u16) -> eq_db_repos::tables::character_buffs::CharacterBuffs {
    eq_db_repos::tables::character_buffs::CharacterBuffs {
        spell_id,
        caster_level: 30,
        ticsremaining: 50,
        ..Default::default()
    }
}

// Mob::AddBuff: Client:UseLiveBlockedMessage tells a client caster (not a bard) what blocked its buff.
#[test]
fn use_live_blocked_message() {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    for (value, class, expect) in [("false", 6, false), ("true", 6, true), ("true", 8, false)] {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Client:UseLiveBlockedMessage", value);
        s.entity.clients.get_mut(&c).unwrap().class_ = class;
        // a strong AC buff stands; a weaker one of the same effect is blocked
        let (strong, weak) = (
            spell(990, 1, 100, 100, false),
            spell(991, 1, 10, 100, false),
        );
        s.spells.insert_for_test(strong.clone());
        s.spells.insert_for_test(weak.clone());
        assert!(
            s.add_spell_buff(
                c,
                &strong,
                Buff {
                    row: buff_row(990),
                    caster: c
                }
            )
            .is_some()
        );
        told_all(&mut s, c);
        let got = s.add_spell_buff(
            c,
            &weak,
            Buff {
                row: buff_row(991),
                caster: c,
            },
        );
        assert!(got.is_none(), "the weaker buff must be blocked");
        let t = told_all(&mut s, c);
        assert_eq!(
            t.contains("did not take hold on"),
            expect,
            "{value} {class}: {t}"
        );
    }
}

// common/skill_caps.cpp: Character:SkillCapMaxLevel is read while a global is initialized, before the rules
// load, so the server's value (-1) changes nothing: a level above 75 takes the cap of the class's level 75 row.
#[test]
fn skill_cap_max_level_is_the_static_default() {
    use crate::combat_data::{CombatData, cap_max_levels};
    use eq_db_repos::tables::skill_caps::SkillCaps;
    let row = |level: u8, cap: u32| SkillCaps {
        class_id: 1,
        skill_id: 7,
        level,
        cap,
        ..Default::default()
    };
    let rows = vec![row(1, 5), row(75, 200), row(100, 230)];
    let mut d = CombatData {
        cap_max_level: cap_max_levels(&rows),
        ..Default::default()
    };
    for r in &rows {
        d.caps
            .insert((r.class_id, r.level, r.skill_id), r.cap as u16);
    }
    assert_eq!(d.cap(1, 75, 7), 200);
    assert_eq!(d.cap(1, 100, 7), 200, "held to 75, not 100");
    assert_eq!(d.cap(1, 1, 7), 5);
}

// Client::SetEXP: a character's own maximum level (Character:PerCharacterBucketMaxLevel, the bucket CharMaxLevel
// read at zone entry) replaces MaxLevel / MaxExpLevel as the cap of the experience.
#[test]
fn client_max_level_caps_the_experience() {
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    // the experience past the cap is set to the cap's own (Character:MaxLevel is 65 by default)
    s.rules.set("Character:KeepLevelOverMax", "false");
    // (own maximum level, the level whose experience the cap is)
    for (cml, capped_at) in [(0u8, 66u16), (20, 21)] {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        (c.level, c.class_) = (10, 1);
        c.pp.race = 1;
        c.race = 1;
        c.client_max_level = cml;
        let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
        crate::death::set_exp(&mut c, &s.combat_data, &s.rules, u64::MAX);
        let want = s.rules.f().exp_for_level(&m, &s.rules.formula, capped_at);
        let got = c.pp.exp;
        assert_eq!(got, want, "own maximum {cml}");
    }
}

// Handle_OP_TargetMouse / Mob::AddBuff: Spells:AlwaysSendTargetsBuffs shows the buffs of an NPC target to every
// client; without it only a GM or a group with the Inspect Buffs ability sees them.
#[test]
fn always_send_targets_buffs() {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    let buff_creates = |s: &mut crate::Server, id: u16| {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate)
            .count()
    };
    for (value, gm, expect) in [("false", 0, 0), ("true", 0, 1), ("false", 1, 1)] {
        let (mut s, c, npc) = zone_fixture();
        s.rules.set("Spells:AlwaysSendTargetsBuffs", value);
        s.entity.clients.get_mut(&c).unwrap().pp.gm = gm;
        let sp = spell(990, 1, 100, 100, false);
        s.spells.insert_for_test(sp.clone());
        let row = buff_row(990);
        s.add_spell_buff(npc, &sp, Buff { row, caster: c }).unwrap();
        // not targeted: nothing
        s.queue_buffs_to_targeters(npc);
        assert_eq!(buff_creates(&mut s, c), 0);
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(npc);
        // the change of a buff reaches the targeting client
        s.queue_buffs_to_targeters(npc);
        assert_eq!(buff_creates(&mut s, c), expect, "{value} gm {gm}: change");
        // targeting it: the list at once
        s.send_target_buffs(c, npc);
        assert_eq!(buff_creates(&mut s, c), expect, "{value} gm {gm}: target");
    }
}

// NPC::GetMaxSongSlots / GetMaxDiscSlots / GetMaxTotalSlots (npc.h): Spells:MaxSongSlotsNPC, MaxDiscSlotsNPC and
// MaxTotalSlotsNPC; the buff slots of an NPC are the first MaxBuffSlotsNPC of its MaxTotalSlotsNPC.
#[test]
fn npc_buff_slot_counts() {
    use crate::buffs::NpcSlots;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let d = NpcSlots::of(&s.rules);
    assert_eq!((d.song, d.disc, d.total), (0, 0, 60));
    for (k, v) in [
        ("Spells:MaxSongSlotsNPC", "10"),
        ("Spells:MaxDiscSlotsNPC", "1"),
        ("Spells:MaxTotalSlotsNPC", "85"),
    ] {
        s.rules.set(k, v);
    }
    let u = NpcSlots::of(&s.rules);
    assert_eq!((u.buff, u.song, u.disc, u.total), (d.buff, 10, 1, 85));
    // buff slots above the array are held to it
    s.rules.set("Spells:MaxBuffSlotsNPC", "200");
    assert_eq!(NpcSlots::of(&s.rules).buff, 85);
}

// IPathfinder (pathfinder_nav_mesh.cpp): dtNavMeshQuery::init(RuleI(Pathing, MaxNavmeshNodes)); the zone gives the
// rule's value to the navmesh pathfinder (the C++ default is 4092, a server may set 1024).
#[test]
fn navmesh_node_limit_follows_the_rule() {
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    assert_eq!(
        s.rules.i("Pathing:MaxNavmeshNodes"),
        eq_map::pathfinder::DEFAULT_MAX_NAVMESH_NODES
    );
    s.rules.set("Pathing:MaxNavmeshNodes", "1024");
    let dir = std::env::temp_dir().join("zz_nodes_maps");
    std::fs::create_dir_all(dir.join("nav")).unwrap();
    // an unreadable mesh file: the pathfinder is built (the limit is only used by its queries)
    std::fs::write(dir.join("nav").join("zzzone.nav"), b"x").unwrap();
    let limits = eq_map::ZoneLimits::default();
    let (_, _, mut p) = crate::zone_npcs::load_geometry(
        &dir,
        "zzzone",
        limits,
        s.rules.i("Pathing:MaxNavmeshNodes"),
    );
    let (mut partial, mut stuck) = (false, false);
    // no mesh: an empty path, no panic
    let _ = p.find_route(
        &Default::default(),
        &Default::default(),
        &mut partial,
        &mut stuck,
        0,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// Bazaar:UseAlternateBazaarSearch: a shard's traders are one pseudo trader (TRADER_CONVERT_ID + the shard's
// instance), in a search result and in the bulk list.
#[test]
fn alternate_bazaar_search_names_other_shards_by_a_pseudo_trader() {
    use crate::bazaar::{TRADER_CONVERT_ID, result_trader_id, shard_traders};
    let bazaar = crate::trader::BAZAAR_ZONE_ID;
    // (alt, convert, searcher's (zone, instance), (trader's char id, trader's instance))
    // the stock behavior: always the character
    assert_eq!(result_trader_id(false, false, (bazaar, 0), (77, 5)), 77);
    assert_eq!(result_trader_id(false, true, (1, 0), (77, 5)), 77);
    // alternate: a trader of the searcher's own shard stays a character
    assert_eq!(result_trader_id(true, false, (bazaar, 5), (77, 5)), 77);
    // another shard, a search from another zone, a search that named a shard
    assert_eq!(
        result_trader_id(true, false, (bazaar, 0), (77, 5)),
        TRADER_CONVERT_ID + 5
    );
    assert_eq!(
        result_trader_id(true, false, (2, 5), (77, 5)),
        TRADER_CONVERT_ID + 5
    );
    assert_eq!(
        result_trader_id(true, true, (bazaar, 5), (77, 5)),
        TRADER_CONVERT_ID + 5
    );
    // the bulk list: a pseudo trader for every shard but the one the client is in; all count in the numbering
    let shards = [0, 11, 12];
    let t = shard_traders(bazaar, 11, &shards);
    assert_eq!(
        t.iter()
            .map(|d| (d.trader_id - TRADER_CONVERT_ID, d.trader_name.as_str()))
            .collect::<Vec<_>>(),
        [(0, "Bazaar Shard 1"), (12, "Bazaar Shard 3")]
    );
    assert_eq!(
        shard_traders(2, 0, &shards).len(),
        3,
        "from another zone: every shard"
    );
}
