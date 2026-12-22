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

// Mob::CastSpell (spells.cpp:385): an item click's cast time goes through GetActSpellCasttime; a level 60 Paladin's
// detrimental clicky of 3000 ms (the hybrid reducer 15 * 3 + ... capped) runs shorter, an unslotted cast does not.
#[tokio::test]
async fn an_item_click_cast_time_is_reduced_like_a_gems() {
    let (mut s, id) = setup();
    {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 3;
        c.level = 60;
    }
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 1;
    let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .items
        .inv
        .put_item(23, inst);
    let mut sp = self_spell(6);
    sp.formula.good_effect = 0;
    s.cast_spell_from_item_slot(id, id, &Arc::new(sp.clone()), 23, 3000)
        .await;
    let run = s.entity.clients[&id]
        .casting
        .active
        .as_ref()
        .map(|a| a.timer.duration());
    assert!(run.is_some_and(|t| t < 3000), "{run:?}");
    s.entity.clients.get_mut(&id).unwrap().casting.active = None;
    s.cast_spell_from_item_slot(id, id, &Arc::new(sp), -1, 3000)
        .await;
    let run = s.entity.clients[&id]
        .casting
        .active
        .as_ref()
        .map(|a| a.timer.duration());
    assert_eq!(run, Some(3000));
}

// DoCastingChecksOnTarget (CastSpell): an item click obeys its spell's cast restriction (502: target below 10
// percent hit points), so a click at a healthy target is stopped.
#[tokio::test]
async fn an_item_click_obeys_the_cast_restriction_of_its_spell() {
    let (mut s, id) = setup();
    {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.max_hp = 1000;
        c.set_combat_hp(1000);
    }
    let mut sp = self_spell(6);
    s.cast_spell_from_item_slot(id, id, &Arc::new(sp.clone()), -1, 3000)
        .await;
    assert!(s.entity.clients[&id].casting.is_casting(), "control");
    s.entity.clients.get_mut(&id).unwrap().casting.active = None;
    sp.cast_restriction = 502;
    s.cast_spell_from_item_slot(id, id, &Arc::new(sp), -1, 3000)
        .await;
    assert!(!s.entity.clients[&id].casting.is_casting());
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
        crate::death::set_exp(&mut c, &s.combat_data, &s.rules, u64::MAX, 0);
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
            .filter(|(op, _)| *op == eq_rof2::ops::OP_TargetBuffs)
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

// Mob::MakeBuffsPacket(for_target = true), which Mob::SendBuffsToClient and Mob::AddBuff use for the target window: an
// OP_TargetBuffs (type 5 for a client, 7 for any other mob) of the buff slots only, no song window. Before, they
// sent the OP_BuffCreate of the mob's own list (type 0, every slot).
#[test]
fn the_buffs_of_a_target_are_an_op_target_buffs_without_the_songs() {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, c, npc) = zone_fixture();
    let long = spell(990, 1, 100, 100, false);
    let mut song = spell(991, 1, 100, 100, false);
    song.short_buff = true;
    for sp in [&long, &song] {
        s.spells.insert_for_test(sp.clone());
        let row = buff_row(sp.id);
        s.add_spell_buff(c, sp, Buff { row, caster: c }).unwrap();
    }
    let sp = spell(992, 1, 100, 100, false);
    s.spells.insert_for_test(sp.clone());
    s.add_spell_buff(
        npc,
        &sp,
        Buff {
            row: buff_row(992),
            caster: c,
        },
    )
    .unwrap();
    s.rules.set("Spells:AlwaysSendTargetsBuffs", "true");
    for (target, want_type) in [(c, 5u8), (npc, 7)] {
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.send_target_buffs(c, target);
        let sent: Vec<_> = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| {
                *op == eq_rof2::ops::OP_TargetBuffs || *op == eq_rof2::ops::OP_BuffCreate
            })
            .map(|(op, b)| (*op, b[7], u16::from_le_bytes([b[5], b[6]])))
            .collect();
        // the client's songs are left out: one buff of two
        assert_eq!(
            sent,
            [(eq_rof2::ops::OP_TargetBuffs, want_type, 1)],
            "target {target}"
        );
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
    let server = std::env::temp_dir().join("zz_nodes_server");
    let dir = server.join("maps");
    std::fs::create_dir_all(dir.join("nav")).unwrap();
    // an unreadable mesh file: the pathfinder is built (the limit is only used by its queries)
    std::fs::write(dir.join("nav").join("zzzone.nav"), b"x").unwrap();
    let limits = eq_map::ZoneLimits::default();
    let (_, _, mut p) = crate::zone_npcs::load_geometry(
        &server,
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

// Client::GetCharMaxLevelFromQGlobal / GetCharMaxLevelFromBucket (Character:PerCharacterQglobalMaxLevel and
// PerCharacterBucketMaxLevel): the number in the quest global or bucket `CharMaxLevel`, else 0.
#[tokio::test]
async fn char_max_level_from_a_quest_global_and_a_bucket() {
    use crate::zone_entry::{char_max_level_from_bucket, char_max_level_from_qglobal};
    crate::itest::with_scratch(
        &[("data_buckets", ""), ("quest_globals", "")],
        |db| async move {
            assert_eq!(char_max_level_from_qglobal(&db, 7, 2).await, 0);
            assert_eq!(char_max_level_from_bucket(&db, 7).await, 0);
            for sql in [
                // a global of another character, one of this character in another zone, the right one
                "(8, 0, 0, 'CharMaxLevel', '50', NULL)",
                "(7, 0, 9, 'CharMaxLevel', '55', NULL)",
                "(7, 0, 2, 'CharMaxLevel', '60', NULL)",
            ] {
                db.raw(&format!(
                    "INSERT INTO {} (charid, npcid, zoneid, name, value, expdate) VALUES {sql}",
                    db.t("quest_globals")
                ))
                .await;
            }
            assert_eq!(char_max_level_from_qglobal(&db, 7, 2).await, 60);
            assert_eq!(char_max_level_from_qglobal(&db, 8, 2).await, 50);
            // not a number
            db.raw(&format!(
                "UPDATE {} SET value = 'x' WHERE charid = 7 AND zoneid = 2",
                db.t("quest_globals")
            ))
            .await;
            assert_eq!(char_max_level_from_qglobal(&db, 7, 2).await, 0);
            db.raw(&format!(
                "INSERT INTO {} (`key`, `value`, expires, account_id, character_id, npc_id, bot_id) VALUES ('CharMaxLevel', '70', 0, 0, 7, 0, 0)",
                db.t("data_buckets")
            ))
            .await;
            assert_eq!(char_max_level_from_bucket(&db, 7).await, 70);
        },
    )
    .await;
}

struct NoRoll;
impl eq_formulas::rng::EqRandom for NoRoll {
    fn int_range(&mut self, low: i32, _: i32) -> i32 {
        low
    }
    fn real_range(&mut self, low: f64, _: f64) -> f64 {
        low
    }
}

// Mob::CheckStackConflict: every buff stacks with the resurrection sickness (IsResurrectionEffects returns 0 before
// any check, so GetSpellResurrectionSicknessCheck's Spells:ResurrectionEffectBlock never decides). Before, the rule
// refused a weaker buff or gave it a slot of its own.
#[test]
fn resurrection_effect_block() {
    use crate::buffs::{Buff, Stack, compare_res};
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (s, c, _) = zone_fixture();
    let mob = s.spell_mob(c).unwrap();
    let old = spell(756, 1, 100, 100, false);
    let new = spell(991, 1, 10, 100, false);
    let b = |id| Buff {
        row: buff_row(id),
        caster: c,
    };
    let run = |rule: Option<i32>| {
        compare_res(
            s.rules.f(),
            (&old, &b(756)),
            (&new, &b(991)),
            false,
            &mob,
            &[],
            rule,
            &mut NoRoll,
        )
    };
    assert_eq!(
        run(None),
        Stack::Reject,
        "a weaker buff is refused by any other buff"
    );
    assert_eq!(run(Some(1)), Stack::Coexist);
    assert_eq!(run(Some(2)), Stack::Coexist);
    // only the resurrection sickness is one (the rule is still read: the upstream default is 2)
    assert_eq!(s.res_block_rule(756), Some(2));
    assert_eq!(s.res_block_rule(991), None);
    let mut s = s;
    s.rules.set("Spells:ResurrectionEffectBlock", "1");
    assert_eq!(s.res_block_rule(756), Some(1));
}

// Client::SendHPUpdateMarquee: Character:MarqueeHPUpdates shows "Health: n%%" (the C++ leaves the "%%") on a change.
#[test]
fn marquee_hp_updates() {
    for on in [false, true] {
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.marquee_hp_updates = on;
        c.max_hp = 200;
        c.set_combat_hp(100);
        c.outbox.clear();
        let _ = c.send_hp_update(false);
        let marquee: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Marquee)
            .collect();
        assert_eq!(marquee.len(), usize::from(on), "{on}");
        if on {
            assert!(has(&marquee[0].1, b"Health: 50%%"));
        }
    }
}

// Client::XTargettingAvailable: Character:EnableXTargetting off hides the extended targets.
#[test]
fn enable_xtargetting() {
    for (value, expect) in [("true", true), ("false", false)] {
        let (mut s, id) = setup();
        s.rules.set("Character:EnableXTargetting", value);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.send_xtarget_slot(id, 0);
        let sent = !s.entity.clients[&id].outbox.is_empty();
        assert_eq!(sent, expect, "{value}");
    }
}

// Mob::DetermineSpellTargets, ST_TargetsTarget: Spells:TargetsTargetRequiresCombatRange wants the target's owner in
// combat range of the caster.
#[test]
fn targets_target_requires_combat_range() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, c, npc) = zone_fixture();
    // the NPC targets the caster; the caster aims at the NPC
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(c);
    let mut sp = spell(995, 1, 10, 0, false);
    sp.formula.target_type = 46;
    s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 900.0, 0.0, 0.0];
    s.entity.clients.get_mut(&c).unwrap().position = [0.0, 0.0, 0.0, 0.0];
    for (value, far, expect) in [("false", Some(c), true), ("true", None, false)] {
        s.rules
            .set("Spells:TargetsTargetRequiresCombatRange", value);
        assert_eq!(s.spell_aim(c, npc, &sp), far, "far {value}");
        let _ = expect;
    }
    s.entity.npcs.get_mut(&npc).unwrap().position = [1.0, 1.0, 0.0, 0.0];
    assert_eq!(s.spell_aim(c, npc, &sp), Some(c), "near, rule on");
}

// Mob::CastSpell: Spells:CazicTouchTargetsPetOwner sends the spells to the owner of a pet; no other spell, no other mob.
#[test]
fn cazic_touch_goes_to_the_pet_owner() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, npc) = zone_fixture();
    s.rules.set("Spells:CazicTouchTargetsPetOwner", "true");
    assert_eq!(s.cazic_touch_target(npc, 982), npc, "not a pet");
    s.rules.set("Spells:CazicTouchTargetsPetOwner", "false");
    assert_eq!(s.cazic_touch_target(c, 982), c);
}

// `SpellFinished` redirects Cazic Touch to the owner of a pet whoever casts it: an NPC's cast at a client's pet lands on the client,
// at once or when its cast time is over.
#[tokio::test]
async fn an_npcs_cazic_touch_at_a_pet_lands_on_its_owner() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    for timed in [false, true] {
        let (mut s, c, npc) = zone_fixture();
        s.rules.set("Spells:CazicTouchTargetsPetOwner", "true");
        let mut touch = spell(982, 79, -50, 0, true);
        touch.formula.target_type = 5;
        touch.formula.cast_time = 1000;
        s.spells.insert_for_test(touch.clone());
        s.entity.clients.get_mut(&c).unwrap().current_hp = 500;
        s.entity.clients.get_mut(&c).unwrap().max_hp = 500;
        let mut pet = crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(
            c,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let pet = s.add_npc(pet);
        // EVENT_CAST names the target the cast was given: the redirect is SpellFinished's own copy (spells.cpp:1468, :2407)
        let dir =
            std::env::temp_dir().join(format!("zz_cazic_event_{}_{timed}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_cast(e) e.self:SetEntityVariable('cast', tostring(e.target_id) .. ':' .. e.target:GetID()) end\n",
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
        if timed {
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(npc),
                target: u32::from(pet),
                spell: 982,
                cast_time: -1,
            })
            .await;
            assert!(s.entity.npcs[&npc].casting.is_casting());
            crate::timer::set_for_test(crate::timer::current_time() + 1001);
            s.process_npc_spells().await;
        } else {
            // a script's CastSpell with no cast time (a direct SpellFinished raises no EVENT_CAST)
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(npc),
                target: u32::from(pet),
                spell: 982,
                cast_time: 0,
            })
            .await;
        }
        assert!(
            s.entity.clients[&c].current_hp < 500,
            "the owner took it (timed {timed})"
        );
        assert_eq!(
            s.entity.npcs[&pet].current_hp, 100,
            "the pet did not (timed {timed})"
        );
        s.quest_flush().await;
        assert_eq!(
            s.quest_prox
                .npc_vars
                .get(&(npc, "cast".to_string()))
                .map(String::as_str),
            Some(format!("{pet}:{pet}").as_str()),
            "EVENT_CAST names the pet (timed {timed})"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// Client::AddLevelBasedExp: the zone's level_exp_mod applies with Zone:LevelBasedEXPMods unless the caller ignores it
// (TaskSystem:ExpRewardsIgnoreLevelBasedEXPMods for a task reward).
#[tokio::test]
async fn level_based_exp_mods_and_the_task_reward_rule() {
    use crate::spell_effects::tests::zone_fixture;
    let gained = |ignore: bool, rule: &'static str| async move {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Zone:LevelBasedEXPMods", rule);
        s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
        s.zone
            .as_mut()
            .unwrap()
            .level_exp_mod
            .insert(10, (0.5, 1.0));
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.exp_enabled = true;
            cl.data_loaded = true;
            cl.pp.race = 1;
        }
        let before = s.entity.clients[&c].pp.exp;
        s.client_add_level_based_exp(c, 50, 0, ignore, crate::death::EXP_SOURCE_QUEST)
            .await;
        let after = s.entity.clients[&c].pp.exp;
        after.wrapping_sub(before)
    };
    let full = gained(true, "true").await;
    let halved = gained(false, "true").await;
    let rule_off = gained(false, "false").await;
    assert!(full > 0);
    assert!(halved < full && halved > 0, "{halved} {full}");
    assert_eq!(rule_off, full);
}

// Client::AddLevelBasedExp is SetEXP(GetEXP() + award): over the maximum level of the rules the experience is the
// maximum level's, or with Character:KeepLevelOverMax within the level the character has.
#[tokio::test]
async fn level_based_exp_over_the_maximum_level() {
    use crate::spell_effects::tests::zone_fixture;
    let gained = |keep: &'static str| async move {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Character:KeepLevelOverMax", keep);
        s.rules.set("Character:MaxExpLevel", "40");
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.exp_enabled = true;
            cl.data_loaded = true;
            cl.pp.race = 1;
            cl.level = 60;
            cl.pp.level = 60;
            cl.pp.exp = 616_137_024;
        }
        s.client_add_level_based_exp(c, 50, 0, false, crate::death::EXP_SOURCE_QUEST)
            .await;
        let m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        let exp_for = |l: u16| s.rules.f().exp_for_level(&m, &s.rules.formula, l);
        (s.entity.clients[&c].pp.exp, exp_for(41), exp_for(61))
    };
    let (exp, at_max, _) = gained("false").await;
    assert_eq!(exp, at_max);
    let (exp, _, next) = gained("true").await;
    assert_eq!(exp, next);
}

// Mob::DoSpecialAttackDamage's backstab: Combat:RogueBackstabHasteCorrection scales the accuracy by the ratio of the
// button's cooldown (spell haste only) to the intended one (spell and worn haste).
#[test]
fn rogue_backstab_haste_correction() {
    let (s, c) = setup();
    let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
    let f = s.rules.f();
    let r = &s.rules.formula;
    // no haste: unchanged
    assert_eq!(crate::combat::backstab_haste_accuracy(f, &m, r, 1000), 1000);
    // 50 percent spell haste: intended 1000 - 50 = 950, actual 100000 / 150 = 666: 666000 / 950 = 701 -> 70.1 percent
    m.spellbonuses.haste = 50;
    let got = crate::combat::backstab_haste_accuracy(f, &m, r, 1000);
    assert_eq!(got, 701);
    // worn haste only: the button is not faster (actual 1000), intended 1000 - 2.5 * 30 = 925: 1081
    m.spellbonuses.haste = 0;
    m.itembonuses.haste = 30;
    let got = crate::combat::backstab_haste_accuracy(f, &m, r, 1000);
    assert_eq!(got, 1081);
}

// Mob::SpellOnTarget: with Spells:AllowDoubleInvis off an invisibility spell on a target that is invisible already is
// refused (ALREADY_INVIS to the target), except the pulse of the caster's own bard song.
#[test]
fn double_invisibility_is_refused_unless_allowed() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, c, npc) = zone_fixture();
    let invis = spell(993, 12, 1, 100, false);
    // not invisible: nothing to refuse
    assert!(!s.double_invis_refused(npc, c, &invis));
    s.entity.mob_mut(c).unwrap().invisible = 1;
    assert!(s.double_invis_refused(npc, c, &invis));
    assert!(
        !sent(&mut s, c).is_empty(),
        "the target hears ALREADY_INVIS"
    );
    // another kind is not blocked by this one
    let animals = spell(994, 29, 1, 100, false);
    assert!(!s.double_invis_refused(npc, c, &animals));
    // not an invisibility spell
    assert!(!s.double_invis_refused(npc, c, &spell(992, 1, 5, 100, false)));
}

// Mob::CastSpell: Spells:InvisRequiresGroup stops an invisibility spell aimed at a player outside the group.
#[test]
fn invisibility_requires_the_target_to_be_grouped() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, a, _) = zone_fixture();
    let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    other.client_state = ClientState::Connected;
    let b = s.entity.add_client(other);
    let mut invis = spell(993, 12, 1, 100, false);
    invis.formula.target_type = 5;
    for (value, stops) in [("false", false), ("true", true)] {
        s.rules.set("Spells:InvisRequiresGroup", value);
        assert_eq!(s.invis_requires_group_fails(a, b, &invis), stops, "{value}");
    }
    // the caster itself, a self spell and a spell that is not an invisibility are never stopped
    assert!(!s.invis_requires_group_fails(a, a, &invis));
    let mut own = invis.clone();
    own.formula.target_type = 6;
    assert!(!s.invis_requires_group_fails(a, b, &own));
    assert!(!s.invis_requires_group_fails(a, b, &spell(990, 1, 10, 100, false)));
}

// NPC::GetInnateProcSpellID (mob_ai.cpp): with Spells:NPCInnateProcOverride the melee proc of the NPC's spell list is
// its innate proc, which goes to the target even when beneficial.
#[test]
fn npc_innate_proc_override() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, npc) = zone_fixture();
    s.entity.npcs.get_mut(&npc).unwrap().innate_procs.melee = Some((900, 100));
    for (value, expect) in [("false", false), ("true", true)] {
        s.rules.set("Spells:NPCInnateProcOverride", value);
        assert_eq!(s.is_innate_proc_override(npc, 900), expect, "{value}");
        assert!(!s.is_innate_proc_override(npc, 901), "another spell");
        assert!(!s.is_innate_proc_override(c, 900), "a client has none");
    }
}

// `DetermineSpellTargets` makes an NPC's innate proc a single target spell (spells.cpp:1899-1904): a self buff of its melee proc lands
// on whoever it hit, with the rule on; with it off the proc is cast on the NPC.
#[tokio::test]
async fn an_innate_proc_is_cast_at_its_target_whatever_its_target_type() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    for (value, on_target) in [("true", true), ("false", false)] {
        let (mut s, c, npc) = zone_fixture();
        s.rules.set("Spells:NPCInnateProcOverride", value);
        let mut buff = spell(901, 1, 10, 50, false);
        buff.formula.target_type = 6; // ST_Self
        s.spells.insert_for_test(buff);
        s.buffs_mut(c).unwrap().slots.resize_with(25, || None);
        s.buffs_mut(npc).unwrap().slots.resize_with(25, || None);
        s.entity.npcs.get_mut(&npc).unwrap().innate_procs.melee = Some((901, 100));
        s.exec_weapon_proc(npc, 901, c).await;
        let has = |s: &crate::Server, who: u16| {
            s.entity
                .mob_ref(who)
                .unwrap()
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 901)
        };
        assert_eq!(has(&s, c), on_target, "rule {value}: the client");
        assert_eq!(has(&s, npc), !on_target, "rule {value}: the NPC");
    }
}

// An innate proc is cast as a single target spell by `DetermineSpellTargets` with its local variable only: `SpellOnTarget` still reads
// the data row's target type, so an undead area spell (ST_UndeadAE) touches no one who is not undead (spells.cpp:4297).
#[tokio::test]
async fn an_innate_proc_still_has_the_target_type_of_its_data_row_on_landing() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, c, npc) = zone_fixture();
    s.rules.set("Spells:NPCInnateProcOverride", "true");
    let mut bolt = spell(902, 0, -10, 0, true);
    bolt.formula.effect_id[0] = eq_formulas::spells::se::CURRENT_HP;
    bolt.formula.base_value[0] = -10;
    bolt.formula.target_type = crate::spell_targets::st::UNDEAD_AE;
    s.spells.insert_for_test(bolt);
    s.entity.npcs.get_mut(&npc).unwrap().innate_procs.melee = Some((902, 100));
    let hp = s.entity.clients[&c].current_hp;
    s.exec_weapon_proc(npc, 902, c).await;
    assert_eq!(
        s.entity.clients[&c].current_hp, hp,
        "a living player is no undead"
    );
    assert!(
        s.cast_proc_original_target.is_none(),
        "forgotten after the cast"
    );
}

// Mob::TryProjectileAttack / ProjectileAttack: with Combat:ProjectileDmgOnImpact a ranged shot flies and does its damage
// when it arrives, not when it is fired.
#[tokio::test]
async fn projectile_damage_on_impact() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, npc) = zone_fixture();
    s.entity.clients.get_mut(&c).unwrap().position = [0.0, 0.0, 0.0, 0.0];
    s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
    assert!(s.try_projectile_attack(c, npc, 7, 40, 0, 4.0).await);
    assert_eq!(s.spell_projectiles[&c].len(), 1, "in the air");
    assert_eq!(s.entity.npcs[&npc].current_hp, 100, "nothing yet");
    // the flight is over after a long frame: the shot is gone (and has hit or missed)
    s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
    s.process_spell_projectiles().await;
    s.process_spell_projectiles().await;
    assert!(s.spell_projectiles.is_empty());
    // a shooter with all its shots in the air shoots no more
    for _ in 0..10 {
        assert!(s.try_projectile_attack(c, npc, 7, 40, 0, 4.0).await);
    }
    assert!(!s.try_projectile_attack(c, npc, 7, 40, 0, 4.0).await);
}

// NPC::SpawnZoneController: Zone:UseZoneController (upstream default on) gives the zone an invisible NPC of type 10 that
// its zone_controller script runs on.
#[tokio::test]
async fn the_zone_controller_npc() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, npc) = zone_fixture();
    s.rules.set("Zone:UseZoneController", "false");
    assert!(!s.spawn_zone_controller());
    assert!(!s.entity.npcs.values().any(|n| n.npc_type.npc_id == 10));
    s.rules.set("Zone:UseZoneController", "true");
    assert!(s.spawn_zone_controller());
    let id = s
        .entity
        .npcs
        .iter()
        .find(|(_, n)| n.npc_type.npc_id == 10)
        .map(|(id, _)| *id)
        .expect("the controller");
    assert!(s.is_zone_controller(id));
    assert!(!s.is_zone_controller(npc) && !s.is_zone_controller(c));
    let spawn = s.entity.npcs[&id].create_spawn_packet(&s.rules);
    let invis = spawn.spawn.invis;
    assert_eq!(invis, 255, "gm invisible");
    let flymode = spawn.spawn.flymode;
    assert_eq!(flymode, 0, "ground, as the C++ sends it");
    // no script: its events return nothing, and its own are not dispatched to it
    assert_eq!(
        s.dispatch_zone_controller_event(
            crate::quest::Event::SpawnZone,
            Some(eq_quest_lua::EntRef::npc(u32::from(npc))),
            "",
            &[]
        ),
        0
    );
}

// Mob::SpellFinished: a beacon takes the heading of the caster only with Spells:FixBeaconHeading (live: north).
#[test]
fn fix_beacon_heading() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    for (value, heading) in [("false", 0.0), ("true", 77.0)] {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Spells:FixBeaconHeading", value);
        let mut sp = spell(900, 0, -10, 0, true);
        sp.extra.ints.ae_duration = 5000;
        s.add_beacon([1.0, 2.0, 3.0, 77.0], c, &std::sync::Arc::new(sp), 0);
        assert_eq!(s.beacons[0].pos[3], heading, "{value}");
    }
}

// Mob::DetermineSpellTargets, ST_Group: with the target group buff on (/tgb) a lasting beneficial group spell takes the
// target's group; from an item only with Spells:AllowItemTGB.
#[test]
fn target_group_buff_and_the_item_rule() {
    use crate::spell_effects::tests::{spell, zone_fixture};
    let (mut s, a, _) = zone_fixture();
    let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    other.client_state = ClientState::Connected;
    let b = s.entity.add_client(other);
    let mut sp = spell(995, 1, 10, 100, false);
    sp.formula.target_type = 3;
    s.rules.set("Character:EnableTGB", "true");
    s.entity.clients.get_mut(&a).unwrap().tgb = true;
    // from a gem: the target's group; from an item: the caster's, unless the rule lets the item through
    assert_eq!(s.spell_aim_slot(a, b, &sp, false), Some(b));
    assert_eq!(s.spell_aim_slot(a, b, &sp, true), Some(a));
    s.rules.set("Spells:AllowItemTGB", "true");
    assert_eq!(s.spell_aim_slot(a, b, &sp, true), Some(b));
    // no /tgb, or a detrimental spell: the caster's own group
    s.entity.clients.get_mut(&a).unwrap().tgb = false;
    assert_eq!(s.spell_aim_slot(a, b, &sp, false), Some(a));
}

// Mob::Say / Mob::Message: Chat:QuestDialogueUsesDialogueWindow turns what an NPC says to the clients that target it
// (and what is told to a client) into a dialogue window, not chat.
#[test]
fn quest_dialogue_uses_the_dialogue_window() {
    use crate::spell_effects::tests::zone_fixture;
    for (value, window) in [("false", false), ("true", true)] {
        let (mut s, c, npc) = zone_fixture();
        s.rules.set("Chat:QuestDialogueUsesDialogueWindow", value);
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.data_loaded = true;
            cl.combat.target = Some(npc);
            cl.position = [0.0; 4];
        }
        s.entity.npcs.get_mut(&npc).unwrap().position = [5.0, 5.0, 0.0, 0.0];
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.quest_apply(vec![crate::quest::Action::Say(
            u32::from(npc),
            "Hail".into(),
        )]);
        let outbox = &s.entity.clients[&c].outbox;
        let level_message = outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage);
        let chat = outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage);
        assert_eq!((level_message, chat), (window, !window), "{value}");
    }
}

// Mob::SetHeroicStrBonuses (and the other heroic stats): Character:HeroicStatsUseDataBucketsToScale adds the stat times
// the character's bucket (HSTR-ShieldAC ...) to what the rule's multiplier gives.
#[test]
fn heroic_stats_scale_with_data_buckets() {
    use crate::bonuses::ItemBonuses;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let buckets = std::collections::HashMap::from([
        ("HSTR-ShieldAC".to_string(), 20.0f32),
        ("HSTA-MaxHP".to_string(), 0.2),
        ("HSTR-MeleeDamage".to_string(), 5.0),
        ("HDEX-RangedDamage".to_string(), 3.0),
    ]);
    for (value, shield, hp, melee, ranged) in [("false", 1, 100, 1, 1), ("true", 21, 120, 6, 4)] {
        s.rules
            .set("Character:HeroicStatsUseDataBucketsToScale", value);
        let mut b = ItemBonuses::default();
        // heroic STR 10 and STA 10
        b.heroic[0] = 10;
        b.heroic[1] = 10;
        b.heroic[2] = 10;
        b.calc_heroic(1, &s.rules, &buckets);
        assert_eq!(
            (
                b.heroic_str_shield_ac,
                b.heroic_max_hp,
                b.heroic_str_melee_damage,
                b.heroic_dex_ranged_damage
            ),
            (shield, hp, melee, ranged),
            "{value}"
        );
    }
}

// Mob::ShowStats / SendStatsWindow: Character:UseNewStatsWindow shows a player's stats as a window (the stats
// button's popup), else as chat lines; Client::LevelRegen with Character:BaseHPRegenBonusRaces is its base regen.
#[test]
fn the_stats_window_or_its_chat_form() {
    use crate::spell_effects::tests::zone_fixture;
    for (value, window) in [("true", true), ("false", false)] {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Character:UseNewStatsWindow", value);
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.pp.race = 1;
            cl.outbox.clear();
        }
        s.show_client_stats(c, c);
        let outbox = &s.entity.clients[&c].outbox;
        let popup: Vec<_> = outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
            .collect();
        assert_eq!(popup.len(), usize::from(window), "{value}");
        if window {
            assert!(has(&popup[0].1, b"Race: HUM"));
            assert!(has(&popup[0].1, b"Mitigation AC"));
        }
        let chat = outbox
            .iter()
            .any(|(_, b)| has(b, b"Statistics Information for"));
        assert_eq!(chat, !window, "{value}");
        // both forms end with the base race line
        assert!(outbox.iter().any(|(_, b)| has(b, b"Base Race: Human")));
    }
}

#[test]
fn level_regen_and_the_bonus_races() {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.level = 10;
    // the default rule 4352: Troll (256) and Iksar (4096)
    let bonus = s.rules.i("Character:BaseHPRegenBonusRaces");
    c.pp.race = 1;
    assert_eq!(c.level_regen(bonus), 1, "a human standing");
    c.pp.race = 9;
    assert_eq!(c.level_regen(bonus), 2, "a troll standing");
    assert_eq!(c.level_regen(0), 1, "no bonus races");
    c.level = 60;
    assert_eq!(c.level_regen(bonus), 12, "a troll at 60: 4 * 3");
    c.pp.race = 1;
    assert_eq!(c.level_regen(bonus), 4);
}

/// `Mob::SendStatsWindow` sends the window with `Client::SendWindow(0, POPUPID_UPDATE_SHOWSTATSWINDOW, ...)`: the
/// first button id (`PopupID`) is 0 and the second (`NegativeID`) is the stats refresh id the Update button answers
/// with. Before, the two were swapped: the refresh id went out as `PopupID` and `NegativeID` was 0.
#[test]
fn the_stats_window_sends_the_refresh_id_as_the_second_button() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, _) = zone_fixture();
    s.rules.set("Character:UseNewStatsWindow", "true");
    s.entity.clients.get_mut(&c).unwrap().outbox.clear();
    s.show_client_stats(c, c);
    let outbox = &s.entity.clients[&c].outbox;
    let (_, b) = outbox
        .iter()
        .find(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        .expect("the window");
    let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    // OnLevelMessage_Struct: Buttons 4224, Duration 4228, PopupID 4232, NegativeID 4236
    assert_eq!(word(4224), 1, "Buttons");
    assert_eq!(word(4232), 0, "PopupID");
    assert_eq!(word(4236), 1_000_000, "NegativeID");
}

/// mob.cpp:2834: the base race line is the end of `SendStatsWindow` itself, so the stats button's update
/// (`OP_PopupResponse`, which calls `SendStatsWindow` and not `ShowStats`) gets it after the window too.
#[test]
fn the_stats_windows_own_update_ends_with_the_base_race_line() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, _) = zone_fixture();
    s.entity.clients.get_mut(&c).unwrap().outbox.clear();
    s.send_stats_window(c, c, true);
    let outbox = &s.entity.clients[&c].outbox;
    let has = |b: &[u8], n: &[u8]| b.windows(n.len()).any(|w| w == n);
    assert!(
        outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
    );
    assert_eq!(
        outbox
            .iter()
            .filter(|(_, b)| has(b, b"Base Race: "))
            .count(),
        1,
        "one base race line, after the window"
    );
}

/// `Mob::ProcessItemCaps` holds the item regens to their caps, so the window's item column is the capped value. Before,
/// it showed what the items add up to.
#[test]
fn the_stats_window_shows_the_capped_item_regen() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, _) = zone_fixture();
    let cl = s.entity.clients.get_mut(&c).unwrap();
    cl.vitals.item.hp_regen = 1000;
    let cap = cl.calc_hp_regen_cap(&s.rules);
    cl.outbox.clear();
    s.send_stats_window(c, c, true);
    let want = format!("{cap} ({cap})");
    assert!(
        s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains(&want)),
        "{want}"
    );
}

// SendStatsWindow's faction part (the best item faction bonus per faction, the sign printed twice for a cut: a kept
// C++ quirk) and the fly mode name.
#[test]
fn the_stats_window_shows_item_factions_and_the_fly_mode() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, _) = zone_fixture();
    s.rules.set("Character:UseNewStatsWindow", "true");
    std::sync::Arc::make_mut(&mut s.combat_data)
        .faction_names
        .insert(5, "Guards".into());
    let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    d.ID = 7;
    d.Slots = 0x7f_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    d.FactionMod1 = 5;
    d.FactionAmt1 = -3;
    d.FactionMod2 = 6;
    d.FactionAmt2 = 4;
    let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
    {
        let (data, rules) = (s.combat_data.clone(), s.rules.clone());
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.pp.race = 1;
        cl.items.inv.put_item(17, inst);
        cl.flymode = 2;
        cl.calc_bonuses(&data, &rules);
        cl.outbox.clear();
    }
    s.show_client_stats(c, c);
    let popup = s.entity.clients[&c]
        .outbox
        .iter()
        .find(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        .map(|(_, b)| b.clone())
        .expect("the window");
    assert!(has(&popup, b"Guards: --3"), "a cut keeps both signs");
    assert!(has(&popup, b"Unknown Faction: +4"));
    // the chat form names the fly mode
    s.rules.set("Character:UseNewStatsWindow", "false");
    s.entity.clients.get_mut(&c).unwrap().outbox.clear();
    s.show_client_stats(c, c);
    assert!(
        s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(_, b)| has(b, b"Fly Mode: Levitating (2)"))
    );
}

// A reused zone process starts with no zone controller of the old zone and spawns its own: the controllers of two zones
// have the same name but are not the same NPC.
#[tokio::test]
async fn a_reset_zone_does_not_keep_the_old_zone_controller() {
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let controllers = |s: &crate::Server| {
        s.entity
            .npcs
            .values()
            .filter(|n| n.npc_type.npc_id == 10)
            .count()
    };
    assert!(s.spawn_zone_controller());
    assert_eq!(controllers(&s), 1);
    s.reset_zone_state();
    assert_eq!(controllers(&s), 0, "nothing of the old zone is left");
    assert!(s.entity.npcs.is_empty());
    assert!(s.spawn_zone_controller());
    assert_eq!(controllers(&s), 1, "one controller for the new zone");
}

/// mob.cpp:2696: "Server Side Attack" is `GetATK()` alone. It was `ATK + spell ATK` before the client's `atk` held the whole
/// of `GetATK()`: a worn 50 attack shows 100 (the field and the bonus), and a spell's attack is not added a third time.
#[test]
fn the_server_side_attack_line_is_get_atk() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, c, _) = zone_fixture();
    s.rules.set("Character:UseNewStatsWindow", "false");
    s.rules.set("Character:ItemATKCap", "250");
    {
        let cl = s.entity.clients.get_mut(&c).unwrap();
        (cl.level, cl.class_, cl.pp.race) = (65, 1, 1);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9101;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.Attack = 50;
        let mut serials = crate::item_instance::Serials::default();
        let inst = crate::item_instance::ItemInstance::create_base(
            std::sync::Arc::new(d),
            1,
            &mut serials,
        );
        cl.items.inv.put_item(1, inst);
        cl.calc_bonuses(&s.combat_data, &s.rules);
        cl.outbox.clear();
    }
    s.show_client_stats(c, c);
    let text: String = s.entity.clients[&c]
        .outbox
        .iter()
        .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
        .collect();
    assert!(text.contains("Server Side Attack: 100"), "{text}");
}

// Mob::DoCastSpell (spells.cpp:446-478): an instant cast finishes before the message, a timed one says it after OP_BeginCast.
#[tokio::test]
async fn the_item_cast_message_is_for_a_timed_cast_after_its_begin() {
    for (cast_time, message) in [(0u32, false), (3000, true)] {
        let (mut s, id) = setup();
        s.rules.set("Spells:UseItemCastMessage", "true");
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
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.cast_spell_from_item_slot(id, id, &Arc::new(self_spell(6)), 23, cast_time)
            .await;
        let out = &s.entity.clients[&id].outbox;
        let at = |op| out.iter().position(|(o, _)| *o == op);
        let msg = out
            .iter()
            .position(|(o, b)| *o == OP_FormattedMessage && has(b, b"Glowstick"));
        assert_eq!(msg.is_some(), message, "cast time {cast_time}");
        if message {
            assert!(
                at(eq_rof2::ops::OP_BeginCast).unwrap() < msg.unwrap(),
                "after the begin"
            );
        }
    }
}

// Mob::CastSpell (spells.cpp:159-171): a refusal (here: already casting) enables the spell bar again, unless the cast is an instant
// item click; a bard's instant click does not call CastSpell and says nothing.
#[tokio::test]
async fn a_refused_cast_enables_the_spell_bar_except_for_an_instant_item_click() {
    for (item_slot, cast_time, bard, enabled) in [
        (-1i16, 0u32, false, true),
        (-1, 3000, false, true),
        (23, 3000, false, true),
        (23, 0, false, false),
        (23, 0, true, false),
    ] {
        let (mut s, id) = setup();
        let busy = Arc::new(self_spell(7));
        s.entity.clients.get_mut(&id).unwrap().casting.active =
            Some(crate::spells::Cast::npc(busy, id, 5000, usize::MAX, 0));
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.cast_item_slot(id, id, &Arc::new(self_spell(6)), item_slot, cast_time, bard)
            .await;
        let bar = s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange);
        assert_eq!(
            bar, enabled,
            "item slot {item_slot} cast time {cast_time} bard {bard}"
        );
    }
}

fn string_ids(s: &crate::Server, id: u16) -> Vec<u32> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
        .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()))
        .collect()
}

// Mob::CastSpell (spells.cpp:196-204): the checks on the caster, then on the target (the invisibility group check last of those,
// :888), each refusal enabling the spell bar again; only the first refusal speaks (the level restriction's string is filtered by
// default: it says nothing here, but the invisibility group string after it must not come out).
#[tokio::test]
async fn each_refusal_of_the_castspell_checks_enables_the_spell_bar_in_their_order() {
    // (the refusal, a spell failing the caster requirement, the level restriction, the invisibility group; the strings said)
    for (caster_fails, level_fails, invis_fails, said) in [
        (false, false, true, vec![196u32]),
        (false, true, false, vec![]),
        (false, true, true, vec![]),
        (true, false, false, vec![]),
        (true, true, true, vec![]),
    ] {
        let (mut s, id) = setup();
        s.rules.set("Spells:InvisRequiresGroup", "true");
        s.rules.set("Spells:BuffLevelRestrictions", "true");
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.level = 10;
        other.position = [10.0, 10.0, 10.0, 0.0];
        let b = s.entity.add_client(other);
        let mut sp = SpellData::from_row(SpellsNew::default(), 995);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = if invis_fails { 12 } else { 1 };
        sp.formula.detrimental = false;
        sp.formula.good_effect = 1;
        sp.formula.target_type = 5;
        sp.formula.buff_duration = 100;
        sp.formula.buff_duration_formula = 3;
        // a spell of level 70 does not take on a level 10 target
        sp.formula.classes = [if level_fails { 70 } else { 1 }; 16];
        if caster_fails {
            sp.caster_requirement = 264;
        }
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.cast_item_slot(id, b, &Arc::new(sp), -1, 3000, false)
            .await;
        let c = &s.entity.clients[&id];
        assert!(
            !c.casting.is_casting(),
            "no cast: {caster_fails} {level_fails} {invis_fails}"
        );
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange),
            "the spell bar: {caster_fails} {level_fails} {invis_fails}"
        );
        assert_eq!(
            string_ids(&s, id),
            said,
            "caster {caster_fails} level {level_fails} invis {invis_fails}"
        );
    }
}
