//! Zone state saving (zone_save_state.cpp) against scratch copies of a real zone's spawn tables:
//! a damaged NPC with loot, variables and a moved position survives a zone sleep and boot, saved
//! corpses and dynamic NPCs come back, and a repop clears the saved state.

use eq_db_repos::tables::zone_state_spawns::ZoneStateSpawns;
use mysql_async::prelude::Queryable;

use crate::itest::{BOOT_TABLES, Scratch, db_pool, server, with_scratch_at};
use crate::loot::LootItem;
use crate::{Server, db::Db};

const ZONE: (u32, &str) = (4, "qeytoqrg");

async fn state_rows(db: &Db) -> Vec<ZoneStateSpawns> {
    let mut c = db.conn().await.unwrap();
    db.repo::<ZoneStateSpawns>()
        .get_where(&mut c, "TRUE")
        .await
        .unwrap()
}

async fn boot(db: &Db) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut s, _rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(s.startup().await);
    s.rules.set("Zone:StateSavingOnShutdown", "true");
    s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
    assert!(s.zone_bootup(ZONE.0, 0, false).await);
    s
}

fn spawned(s: &Server, spawn2_id: u32) -> Option<&crate::npc::Npc> {
    let mut npcs = s.entity.npcs.values().map(|n| &**n);
    npcs.find(|n| n.spawn2_id == spawn2_id)
}

/// The scratch copies of ZONE's spawn tables (and what a boot reads).
async fn with_zone_tables<F, Fut>(body: F)
where
    F: FnOnce(Db) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let zones = format!("zone = '{}'", ZONE.1);
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE {zones}");
    let groups_f = format!("id IN ({groups})");
    let entries_f = format!("spawngroupID IN ({groups})");
    let types_f = format!("id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))");
    let mut tables: Vec<(&str, &str)> = BOOT_TABLES
        .iter()
        .filter(|(t, _)| !["spawn2", "spawngroup", "spawnentry", "npc_types"].contains(t))
        .copied()
        .collect();
    tables.extend([
        ("spawn2", zones.as_str()),
        ("spawngroup", groups_f.as_str()),
        ("spawnentry", entries_f.as_str()),
        ("npc_types", types_f.as_str()),
        ("base_data", "level = 60 AND class = 1"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("skill_caps", ""),
        ("loottable", ""),
        ("loottable_entries", ""),
        ("lootdrop", ""),
        ("lootdrop_entries", ""),
        ("items", "id > 1000 ORDER BY id LIMIT 1"),
        ("zone_state_spawns", ""),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, body).await
}

/// ServerOP_ShutdownAll keeps the zone's state as `Shutdown()` does in the C++, and the rule switches it off.
#[tokio::test]
async fn a_shutdown_all_keeps_the_zone_state_unless_the_rule_says_no() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        for rule in [false, true] {
            let mut s = boot(&db).await;
            if !rule {
                s.rules.set("Zone:StateSavingOnShutdown", "false");
            }
            s.world_handle_message(crate::servertalk::OP_SHUTDOWN_ALL, &[0]);
            s.run_deferred().await;
            assert_eq!(!state_rows(&db).await.is_empty(), rule, "rule {rule}");
        }
    })
    .await;
}

/// The clear and the insert of a save are one transaction: a save that cannot insert leaves the saved rows.
#[tokio::test]
async fn a_save_that_fails_leaves_the_saved_rows() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut s = boot(&db).await;
        s.save_zone_state().await;
        let saved = state_rows(&db).await;
        assert!(!saved.is_empty());
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "CREATE TRIGGER {PREFIX_Z}no_insert BEFORE INSERT ON {PREFIX_Z}zone_state_spawns \
             FOR EACH ROW SIGNAL SQLSTATE '45000'"
        ))
        .await
        .unwrap();
        drop(c);
        let failed = crate::zone_state::replace_zone_state(&db, ZONE.0, 0, &saved, &mut None).await;
        assert!(failed.is_err());
        assert_eq!(state_rows(&db).await.len(), saved.len());
    })
    .await;
}

/// Every zone saves at once at a host stop: the transactions of 30 new instances must not deadlock each other.
#[tokio::test]
async fn many_zones_save_at_once_without_a_deadlock() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        for round in 0..10 {
            let saves: Vec<_> = (0..30)
                .map(|i| {
                    let db = db.clone();
                    let row = ZoneStateSpawns {
                        zone_id: ZONE.0,
                        instance_id: round * 30 + i + 1,
                        hp: 1,
                        ..Default::default()
                    };
                    tokio::spawn(async move {
                        let rows = vec![row.clone(); 100];
                        crate::zone_state::replace_zone_state(
                            &db,
                            row.zone_id,
                            row.instance_id,
                            &rows,
                            &mut None,
                        )
                        .await
                    })
                })
                .collect();
            for t in saves {
                t.await.unwrap().unwrap();
            }
        }
    })
    .await;
}

/// An idle zone (booted, no client) still respawns: `Zone::Process` runs the spawn points whatever the NPCs do, and
/// the NPC that comes back sleeps like the rest.
#[tokio::test]
async fn an_idle_zone_respawns_a_dead_npc_which_sleeps_too() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        crate::timer::set_for_test(1000);
        let mut s = boot(&db).await;
        s.process().await;
        let (id, spawn2_id) = s
            .entity
            .npcs
            .values()
            .find(|n| n.spawn2_id != 0 && n.asleep)
            .map(|n| (n.id, n.spawn2_id))
            .expect("a sleeping NPC with a spawn point");
        s.npc_depop(id, true).await;
        s.process().await;
        assert!(!s.entity.npcs.contains_key(&id), "removed while asleep");
        let mut now = 1000;
        // the spawn point's respawn time passes; it looks once a second
        for _ in 0..100 {
            now += 3_600_000;
            crate::timer::set_for_test(now);
            s.process().await;
            if spawned(&s, spawn2_id).is_some_and(|n| n.id != id) {
                break;
            }
        }
        assert!(spawned(&s, spawn2_id).is_some(), "respawned");
        s.process().await;
        assert!(spawned(&s, spawn2_id).unwrap().asleep);
    })
    .await;
}

/// `CheckToClearTraderAndBuyerTables`: a Bazaar that goes idle drops the trader and buyer rows of its instance and no
/// others, and keeps them when a client is back before the settle time ends.
#[tokio::test]
async fn a_bazaar_that_goes_idle_drops_its_traders_and_buyers() {
    if db_pool().await.is_none() {
        return;
    }
    let tables = [
        ("trader", ""),
        ("buyer", ""),
        ("buyer_buy_lines", ""),
        ("buyer_trade_items", ""),
    ];
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        let mut c = db.conn().await.unwrap();
        // (row id, character, zone, instance): character 1 has a buyer in another instance of the Bazaar too, and
        // row 4 is a stale one of no character
        for (id, char_id, zone, instance) in [(1, 1, 151, 0), (2, 2, 4, 0), (3, 1, 151, 1), (4, 0, 151, 0)] {
            for sql in [
                format!(
                    "INSERT INTO {} (char_id, item_id, char_zone_id, char_zone_instance_id, slot_id) VALUES ({char_id}, 1001, {zone}, {instance}, {id})",
                    db.t("trader")
                ),
                format!(
                    "INSERT INTO {} (id, char_id, char_zone_id, char_zone_instance_id) VALUES ({id}, {char_id}, {zone}, {instance})",
                    db.t("buyer")
                ),
                format!(
                    "INSERT INTO {} (id, buyer_id, char_id) VALUES ({id}, {id}, {char_id})",
                    db.t("buyer_buy_lines")
                ),
                format!(
                    "INSERT INTO {} (id, buyer_buy_lines_id) VALUES ({id}, {id})",
                    db.t("buyer_trade_items")
                ),
            ] {
                c.query_drop(sql).await.unwrap();
            }
        }
        let rows = [
            ("trader", "slot_id"),
            ("buyer", "id"),
            ("buyer_buy_lines", "id"),
            ("buyer_trade_items", "id"),
        ]
        .map(|(table, column)| (table, format!("SELECT {column} FROM {} ORDER BY 1", db.t(table))));
        crate::timer::set_for_test(1000);
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 151, 0, 0, "bazaar", 0, 0);
        z.seconds_before_idle = 60;
        z.spawns.old_client_count = 1;
        s.zone = Some(z);
        // the client leaves, and is back before the sixty seconds end
        for (now, numclients) in [(1000, 0), (30_000, 1), (62_000, 1)] {
            crate::timer::set_for_test(now);
            s.numclients = numclients;
            s.update_sleepers().await;
        }
        for (table, sql) in &rows {
            let left: Vec<u32> = c.query(sql).await.unwrap();
            assert_eq!(left, [1, 2, 3, 4], "{table}, client back");
        }
        // it leaves for good
        s.numclients = 0;
        for now in [63_000, 124_000] {
            crate::timer::set_for_test(now);
            s.update_sleepers().await;
        }
        for (table, sql) in &rows {
            let left: Vec<u32> = c.query(sql).await.unwrap();
            assert_eq!(left, [2, 3], "{table}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_saved_zone_state_is_restored_and_a_repop_clears_it() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut c = db.conn().await.unwrap();
        let item_id: u32 = c
            .query_first(format!("SELECT id FROM {PREFIX_Z}items LIMIT 1"))
            .await
            .unwrap()
            .expect("an item");
        drop(c);

        // ---- first life: damage one NPC, give it loot, variables, a new place; a zone variable
        let mut s = boot(&db).await;
        let nid = s
            .entity
            .npcs
            .values()
            .find(|n| n.spawn2_id != 0 && n.max_hp >= 10 && n.npc_type.npc_id >= 100)
            .map(|n| n.id)
            .expect("a spawned NPC");
        let (spawn2_id, npc_id, max_hp) = {
            let n = &s.entity.npcs[&nid];
            (n.spawn2_id, n.npc_type.npc_id, n.max_hp)
        };
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.current_hp = max_hp / 2;
            n.mana = 0;
            n.position[0] += 5.0;
            n.loot_coin.copper = 123;
            n.loot_items.clear();
            let mut li = LootItem::new(item_id);
            li.charges = 3;
            n.loot_items.push(li);
        }
        let want_hp = max_hp / 2;
        let want_x = s.entity.npcs[&nid].position[0];
        s.quest_prox
            .npc_vars
            .insert((nid, "boss".into()), "phase2".into());
        s.quest_prox.zone_vars.insert("zk".into(), "zv".into());
        let count = s.entity.npcs.len();
        s.zone_shutdown(false).await;
        let rows = state_rows(&db).await;
        assert!(
            rows.iter().any(|r| r.spawn2_id == spawn2_id && r.hp == want_hp),
            "the NPC's row is saved"
        );
        assert!(rows.iter().any(|r| r.is_zone == 1 && r.entity_variables.contains("zv")));

        // a saved corpse and a dynamic NPC, written the way the C++ writes them
        let mut c = db.conn().await.unwrap();
        let loot = format!(
            r#"{{"copper":0,"silver":0,"gold":0,"platinum":9,"entries":[{{"item_id":{item_id},"lootdrop_id":0,"charges":0}}]}}"#
        );
        let base = ZoneStateSpawns {
            zone_id: ZONE.0,
            npc_id,
            created_at: crate::unix_now(),
            ..Default::default()
        };
        let r = db.repo::<ZoneStateSpawns>();
        r.insert_one(
            &mut c,
            ZoneStateSpawns {
                is_corpse: 1,
                decay_in_seconds: 600,
                x: 10.0,
                y: 20.0,
                z: 30.0,
                loot_data: loot,
                ..base.clone()
            },
        )
        .await
        .unwrap();
        r.insert_one(
            &mut c,
            ZoneStateSpawns {
                x: 40.0,
                y: 50.0,
                z: 60.0,
                hp: 4,
                ..base
            },
        )
        .await
        .unwrap();
        drop(c);

        // ---- second life: the state comes back
        assert!(s.zone_bootup(ZONE.0, 0, false).await);
        let n = spawned(&s, spawn2_id).expect("the spawn point's NPC is back");
        assert_eq!(n.npc_type.npc_id, npc_id);
        assert_eq!(n.current_hp, want_hp, "damaged hp");
        assert_eq!(n.position[0], want_x, "where it stood");
        assert_eq!(n.mana, n.max_mana, "zero saved mana is restored to full");
        assert!(n.resumed_from_suspend, "protected for the first 10 s");
        assert_eq!((n.loot_coin.copper, n.loot_items.len()), (123, 1));
        assert_eq!((n.loot_items[0].item_id, n.loot_items[0].charges), (item_id, 3));
        let nid2 = n.id;
        assert_eq!(s.quest_prox.npc_vars[&(nid2, "boss".to_string())], "phase2");
        assert_eq!(s.quest_prox.zone_vars["zk"], "zv");
        let dynamic = s
            .entity
            .npcs
            .values()
            .find(|n| n.spawn2_id == 0 && n.position[0] == 40.0)
            .expect("the dynamic NPC");
        assert_eq!(dynamic.current_hp, 4.min(dynamic.max_hp));
        let corpse = s.entity.corpses.values().next().expect("the saved corpse");
        assert_eq!(corpse.loot.coin.platinum, 9);
        assert_eq!(corpse.loot.items.len(), 1);
        assert!(corpse.decay.remaining() > 590_000);
        assert!(
            s.entity.npcs.len() >= count,
            "every spawn point is populated again"
        );

        // ---- a repop clears the saved state
        s.zone_repop(true).await;
        assert!(state_rows(&db).await.is_empty(), "repop clears the state");
        s.zone_shutdown(true).await;
    })
    .await;
}

/// `Zone::SaveZoneState` replaces the zone's rows, and an all-zero state is not kept (nor restored).
#[test]
fn state_validity_and_loot_json() {
    use crate::zone_state::{is_zone_state_valid, loot_parse, loot_serialized};
    assert!(!is_zone_state_valid(&[]));
    let mut r = ZoneStateSpawns::default();
    assert!(!is_zone_state_valid(std::slice::from_ref(&r)));
    r.hp = 1;
    assert!(is_zone_state_valid(&[r]));
    let items = [LootItem::new(5)];
    let coin = crate::loot::Coin {
        copper: 1,
        silver: 2,
        gold: 3,
        platinum: 4,
    };
    let j = loot_serialized(coin, &items, true);
    let (c, e) = loot_parse(&j).unwrap();
    assert_eq!((c, e), (coin, vec![(5, 0, 0)]));
    assert!(loot_parse("{").is_none());
    assert!(loot_parse(r#"{"copper":1}"#).is_none());
}

const PREFIX_Z: Scratch = Scratch("zz_");

/// `rust-zone tests:zone-state` on a scratch copy of a zone with spawns.
#[tokio::test]
async fn the_zone_state_cli_passes() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut s = boot(&db).await;
        s.zone_shutdown(true).await;
        assert_eq!(s.cli_test_zone_state(ZONE.1).await, 0);
    })
    .await;
}

/// A spawn2 row added after the zone state was saved is read at the boot that restores it, and goes through
/// `NpcHooks::spawn2_row` as every other row does. Before, it did not: in a fork's non-respawning instance it respawned.
#[tokio::test]
async fn a_spawn_point_newer_than_the_saved_state_goes_through_the_spawn2_hook() {
    use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;
    struct NoRespawn;
    impl crate::npc_hooks::NpcHooks for NoRespawn {
        fn spawn2_row(&self, _: &crate::rules::Rules, _: u16, row: &mut Spawn2Row, _: &mut bool) {
            row.respawntime = 604_800_000;
        }
    }
    let tables = [("spawn2", ""), ("zone_state_spawns", "")];
    with_scratch_at(Scratch("zz_"), &tables, |db| async move {
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {} (id, spawngroupID, zone, respawntime, min_expansion, max_expansion) \
             VALUES (1, 1, 'qeynos2', 600, -1, -1), (2, 1, 'qeynos2', 600, -1, -1)",
            db.t("spawn2")
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {} (zone_id, instance_id, spawn2_id, spawngroup_id, x, y, z, heading, respawn_time, variance, hp) \
             VALUES (2, 0, 1, 1, 0, 0, 0, 0, 600, 0, 1)",
            db.t("zone_state_spawns")
        ))
        .await
        .unwrap();
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        s.npc_hooks = std::sync::Arc::new(NoRespawn);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        assert!(s.load_zone_state(&Default::default(), &[]).await);
        let points = &s.zone.as_ref().unwrap().spawns.spawn2_list;
        let newer = points.iter().find(|p| p.spawn2_id == 2).expect("added");
        assert_eq!(newer.respawn_time, 604_800_000);
    })
    .await;
}

async fn sql(db: &Db, q: String) {
    db.conn().await.unwrap().query_drop(q).await.unwrap();
}

/// A state that cannot be read is never restored in part and never keeps the zone down: the zone
/// populates without it and nothing writes over its rows. A save that fails for good removes the
/// old rows: restored and looted once, they must not be handed out again.
#[tokio::test]
async fn a_zone_state_that_cannot_be_read_or_saved_is_kept() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut c = db.conn().await.unwrap();
        let item_id: u32 = c
            .query_first(format!("SELECT id FROM {PREFIX_Z}items LIMIT 1"))
            .await
            .unwrap()
            .expect("an item");
        drop(c);
        let loot = |rows: &[ZoneStateSpawns]| {
            let mut l: Vec<_> = rows
                .iter()
                .map(|r| (r.spawn2_id, r.loot_data.clone()))
                .collect();
            l.sort();
            l
        };

        let mut s = boot(&db).await;
        let n = s
            .entity
            .npcs
            .values_mut()
            .find(|n| n.spawn2_id != 0 && n.npc_type.npc_id >= 100)
            .expect("a spawned NPC");
        let spawn2_id = n.spawn2_id;
        n.loot_items.clear();
        n.loot_items.push(LootItem::new(item_id));
        s.quest_prox.zone_vars.insert("zk".into(), "zv".into());
        s.zone_shutdown(false).await;
        let saved = loot(&state_rows(&db).await);
        assert!(!saved.is_empty());

        // a boot with `broken` in place, then a repop and a shutdown: the zone is populated and the
        // rows are as they were
        let through = async |broken: &str| {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (mut s, _rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
            assert!(s.startup().await);
            s.rules.set("Zone:StateSavingOnShutdown", "true");
            s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
            assert!(s.zone_bootup(ZONE.0, 0, false).await, "kept down by {broken}");
            assert!(spawned(&s, spawn2_id).is_some(), "not populated: {broken}");
            s.zone_repop(false).await;
            assert!(!s.zone.as_ref().unwrap().spawns.spawn2_list.is_empty());
            s.zone_shutdown(false).await;
        };

        // a passing failure: the server refuses every read of the items
        let t = format!("{PREFIX_Z}items");
        let f = format!("{PREFIX_Z}busy");
        for q in [
            format!("DROP FUNCTION IF EXISTS {f}"),
            format!(
                "CREATE FUNCTION {f}() RETURNS INT BEGIN SIGNAL SQLSTATE 'HY000' SET MYSQL_ERRNO = 1213; RETURN 1; END"
            ),
            format!("RENAME TABLE {t} TO {t}_t"),
            format!("CREATE VIEW {t} AS SELECT * FROM {t}_t WHERE {f}() = 1"),
        ] {
            sql(&db, q).await;
        }
        through("a busy server").await;
        for q in [
            format!("DROP VIEW {t}"),
            format!("RENAME TABLE {t}_t TO {t}"),
            format!("DROP FUNCTION {f}"),
        ] {
            sql(&db, q).await;
        }
        assert_eq!(loot(&state_rows(&db).await), saved, "the rows stay");

        // a column that is not there
        for (table, column) in [("items", "Name"), ("zone_state_spawns", "entity_variables")] {
            let t = format!("{PREFIX_Z}{table}");
            sql(&db, format!("ALTER TABLE {t} RENAME COLUMN `{column}` TO gone")).await;
            through(table).await;
            sql(&db, format!("ALTER TABLE {t} RENAME COLUMN gone TO `{column}`")).await;
            assert_eq!(loot(&state_rows(&db).await), saved, "the rows stay");
        }

        let mut s = boot(&db).await;
        let n = spawned(&s, spawn2_id).expect("restored");
        assert_eq!(n.loot_items[0].item_id, item_id);

        // the insert of a save fails every time: the rows of the state restored above go
        let t = format!("{PREFIX_Z}zone_state_spawns");
        sql(
            &db,
            format!("ALTER TABLE {t} ADD CONSTRAINT no_boom CHECK (entity_variables NOT LIKE '%boom%')"),
        )
        .await;
        s.quest_prox.zone_vars.insert("boom".into(), "1".into());
        s.zone_shutdown(false).await;
        assert!(state_rows(&db).await.is_empty());
    })
    .await;
}

/// The first try commits and its reply is lost, the next two are refused: what it wrote is not removed.
#[tokio::test]
async fn a_save_whose_commit_reply_was_lost_is_not_removed() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        let mut s = boot(&through).await;
        s.quest_prox.zone_vars.insert("k".into(), "old".into());
        s.save_zone_state().await;
        // inserts are refused from any connection but the first one's
        let (t, ran) = (
            format!("{PREFIX_Z}zone_state_spawns"),
            format!("{PREFIX_Z}ran"),
        );
        for q in [
            format!("DROP TABLE IF EXISTS {ran}"),
            format!("CREATE TABLE {ran} (c BIGINT)"),
            format!(
                "CREATE TRIGGER {PREFIX_Z}once BEFORE INSERT ON {t} FOR EACH ROW BEGIN \
                 IF EXISTS (SELECT 1 FROM {ran} WHERE c <> CONNECTION_ID()) THEN SIGNAL SQLSTATE '45000'; END IF; \
                 INSERT INTO {ran} VALUES (CONNECTION_ID()); END"
            ),
        ] {
            sql(&db, q).await;
        }
        s.quest_prox.zone_vars.insert("k".into(), "new".into());
        // the command byte: `READ COMMITTED` holds the word too
        *faults.lose_reply_to.lock().unwrap() = Some("\u{3}COMMIT");
        s.save_zone_state().await;
        let rows = state_rows(&db).await;
        sql(&db, format!("DROP TABLE {ran}")).await;
        assert!(faults.lose_reply_to.lock().unwrap().is_none(), "lost");
        assert!(
            rows.iter().any(|r| r.entity_variables.contains("new")),
            "{} rows",
            rows.len()
        );
    })
    .await;
}

/// Runs a statement as the spawn list is about to be populated (after the zone variables' read).
struct Repair(Db, String);

impl crate::npc_hooks::NpcHooks for Repair {
    fn before_populate<'a>(&'a self, _s: &'a mut Server) -> crate::npc_hooks::HookFuture<'a> {
        Box::pin(sql(&self.0, self.1.clone()))
    }
}

/// A state that could not be read stays unrestored for the whole run, also once the database
/// answers again: restored then, it would be neither cleared nor saved over, and the same loot
/// would be there at every repop and boot.
#[tokio::test]
async fn a_kept_zone_state_is_not_restored_once_it_can_be_read_again() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut c = db.conn().await.unwrap();
        let item_id: u32 = c
            .query_first(format!("SELECT id FROM {PREFIX_Z}items LIMIT 1"))
            .await
            .unwrap()
            .expect("an item");
        drop(c);
        let mut s = boot(&db).await;
        let n = s
            .entity
            .npcs
            .values_mut()
            .find(|n| n.spawn2_id != 0 && n.npc_type.npc_id >= 100)
            .expect("a spawned NPC");
        let spawn2_id = n.spawn2_id;
        n.loot_items.clear();
        n.loot_items.push(LootItem::new(item_id));
        s.zone_shutdown(false).await;

        let t = format!("{PREFIX_Z}zone_state_spawns");
        let broken = format!("ALTER TABLE {t} RENAME COLUMN entity_variables TO gone");
        let repair = format!("ALTER TABLE {t} RENAME COLUMN gone TO entity_variables");
        let restored = |s: &Server| {
            spawned(s, spawn2_id)
                .expect("populated")
                .loot_items
                .iter()
                .any(|i| i.item_id == item_id)
        };
        // readable again between the variables' read and the populate, and before a repop
        for between in [true, false] {
            sql(&db, broken.clone()).await;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (mut s, _rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
            assert!(s.startup().await);
            s.rules.set("Zone:StateSavingOnShutdown", "true");
            s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
            if between {
                s.npc_hooks = std::sync::Arc::new(Repair(db.clone(), repair.clone()));
            }
            assert!(s.zone_bootup(ZONE.0, 0, false).await);
            if !between {
                sql(&db, repair.clone()).await;
                s.zone_repop(false).await;
            }
            assert!(!restored(&s), "restored (between: {between})");
            s.zone_shutdown(false).await;
        }
        assert!(restored(&boot(&db).await), "the next boot reads it");
    })
    .await;
}

/// What script_init.lua spawns is there before the saved state is read (zone.cpp:1181, :1192). A saved
/// `unique_spawn` NPC is not restored on top of the new one, from script_init or from the zone controller during the
/// boot spawns; the other saved ones of its type are, and a plain `spawn2` adds up, as in the C++.
#[tokio::test]
async fn a_unique_spawn_in_script_init_is_one_copy_after_a_restart() {
    if db_pool().await.is_none() {
        return;
    }
    with_zone_tables(|db| async move {
        let mut c = db.conn().await.unwrap();
        let types: Vec<u32> = c
            .query(format!(
                "SELECT id FROM {PREFIX_Z}npc_types WHERE id >= 100 AND id <> 500 ORDER BY id LIMIT 3"
            ))
            .await
            .unwrap();
        drop(c);
        let (boss, add, ctl) = (types[0], types[1], types[2]);
        let dir = crate::quest_events_raised::write_files(&[
            (
                "quests/qeytoqrg/script_init.lua",
                &format!(
                    "eq.unique_spawn({boss}, 0, 0, 0, 0, 0, 0) eq.spawn2({add}, 0, 0, 10, 0, 0, 0)"
                ),
            ),
            (
                "quests/qeytoqrg/zone_controller.lua",
                &format!("function event_spawn(e) eq.unique_spawn({ctl}, 0, 0, 20, 0, 0, 0) end"),
            ),
        ]);
        // the NPCs of no spawn point
        let made = |s: &Server, npc_type| {
            let npcs = s.entity.npcs.values();
            npcs.filter(|n| n.spawn2_id == 0 && n.npc_type.npc_id == npc_type)
                .count()
        };
        for (boot, bosses, adds) in [(1, 1, 1), (2, 3, 2), (3, 3, 3)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (mut s, _rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
            s.cfg.dir = dir.clone();
            s.cfg.quest_dir = "quests".into();
            assert!(s.startup().await);
            s.rules.set("Zone:StateSavingOnShutdown", "true");
            s.rules.set("Zone:UseZoneController", "true");
            assert!(s.zone_bootup(ZONE.0, 0, false).await);
            s.quest_flush().await;
            let found = (made(&s, boss), made(&s, add), made(&s, ctl));
            assert_eq!(found, (bosses, adds, 1), "boot {boot}");
            // two more of the unique one's type, without a unique_spawn
            if boot == 1 {
                for x in [30.0, 40.0] {
                    s.quest_spawn_npc(boss, [x, 0.0, 0.0, 0.0]).await.unwrap();
                }
            }
            s.zone_shutdown(false).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}
