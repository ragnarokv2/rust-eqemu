//! The smallest pool the config allows is one connection (`server.database.pool_min` = `pool_max` = 1),
//! and a pool that is used up is the same thing for a while. A path that takes a second connection while
//! it holds one then waits for ever: each test here runs such a path on a pool of one. (The parcel send
//! and the zone-in are run that way by `itest_parcels`.)

use std::sync::atomic::Ordering;
use std::time::Duration;

use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::raid_members::RaidMembers;
use eq_db_repos::tables::sharedbank::Sharedbank;

use eq_rof2::ops::{OP_GMKick, OP_SpecialMesg};

use crate::client::Client;
use crate::db::Db;
use crate::itest::{pool_of_one, server, with_scratch};

/// Longer than any of these takes; without the second connection they never end.
async fn in_time<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), f)
        .await
        .expect("waited for a second connection while holding one")
}

const INVENTORY_TABLES: &[(&str, &str)] = &[
    ("inventory", ""),
    ("sharedbank", ""),
    ("character_item_recast", ""),
    ("character_evolving_items", ""),
    ("character_data", ""),
    ("items", "id = 1001"),
];

async fn give_item(db: &Db, cid: u32) {
    let mut c = db.conn().await.unwrap();
    db.repo::<Inventory>()
        .insert_one(
            &mut c,
            Inventory {
                character_id: cid,
                slot_id: 23,
                item_id: 1001,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn the_zone_entry_inventory_read_needs_one_connection() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        give_item(&db, 7).await;
        let one = pool_of_one(&db);
        let (raw, items) = in_time(crate::zone_entry::read_inventory(&one, 7)).await;
        assert!(raw.is_ok());
        assert_eq!(items.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_raid_is_reloaded_on_one_connection() {
    let tables: &[(&str, &str)] = &[
        ("raid_members", ""),
        ("raid_details", ""),
        ("raid_leaders", ""),
    ];
    with_scratch(tables, |db| async move {
        let mut c = db.conn().await.unwrap();
        db.repo::<RaidMembers>()
            .insert_one(
                &mut c,
                RaidMembers {
                    raidid: 1,
                    charid: 7,
                    name: "Leader".into(),
                    israidleader: 1,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        drop(c);
        let (mut s, _rx) = server(0, pool_of_one(&db), vec![]);
        assert!(in_time(s.raid_reload(1)).await);
        assert_eq!(s.raids.raids[&1].leader, "Leader");
    })
    .await;
}

fn client(s: &mut crate::Server, cid: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.character_id = cid;
    s.entity.add_client(c)
}

async fn a_parcel(db: &Db) -> CharacterParcels {
    let p = CharacterParcels {
        id: 1,
        char_id: 7,
        item_id: 1001,
        quantity: 1,
        from_name: "Sender".into(),
        ..Default::default()
    };
    let mut c = db.conn().await.unwrap();
    db.repo::<CharacterParcels>()
        .insert_one(&mut c, p.clone())
        .await
        .unwrap();
    p
}

/// The claim is open while the retrieve saves what it paid and while the item is put away (an evolving
/// item reads its row there): the pool's connection must be free for that.
#[tokio::test]
async fn a_parcel_claim_holds_no_pooled_connection() {
    with_scratch(&[("character_parcels", "")], |db| async move {
        a_parcel(&db).await;
        let one = pool_of_one(&db);
        let (mut s, _rx) = server(0, one.clone(), vec![]);
        let id = client(&mut s, 7);
        let claim = in_time(s.claim_parcel(id, 1, [0, 0, 0, 1001])).await;
        assert!(claim.is_some());
        drop(in_time(one.conn()).await.unwrap());
    })
    .await;
}

/// The database goes away with the COMMIT: the save queue makes the delete when it is back, so the paid
/// parcel is not there to take again.
#[tokio::test]
async fn a_paid_parcel_whose_commit_fails_is_deleted_by_the_save_queue() {
    use mysql_async::prelude::Queryable;
    with_scratch(&[("character_parcels", "")], |db| async move {
        let p = a_parcel(&db).await;
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        let (mut s, _rx) = server(0, through, vec![]);
        s.writer.set_sync(false);
        let id = client(&mut s, 7);
        let claim = in_time(s.claim_parcel(id, 1, [0, 0, 0, 1001]))
            .await
            .unwrap();
        faults.down.store(true, Ordering::SeqCst);
        in_time(s.delete_claimed_parcel(claim, 7, &p, true)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        faults.down.store(false, Ordering::SeqCst);
        in_time(s.writer.hold_at(7, "test")).await.unwrap();
        let mut admin = db.conn().await.unwrap();
        let left: Option<u32> = admin
            .query_first(format!(
                "SELECT COUNT(*) FROM {}",
                db.t("character_parcels")
            ))
            .await
            .unwrap();
        assert_eq!(left, Some(0));
    })
    .await;
}

/// The shared bank's rows are the account's: a save that waited leaves them as they are when the account
/// has entered a zone since it was queued.
#[tokio::test]
async fn a_late_save_leaves_the_shared_bank_of_an_account_that_moved_on() {
    use mysql_async::prelude::Queryable;
    let tables: &[(&str, &str)] = &[("sharedbank", ""), ("character_data", "")];
    with_scratch(tables, |db| async move {
        let now = eq_db_repos::now();
        let (bank, chars) = (db.t("sharedbank"), db.t("character_data"));
        let mut c = db.conn().await.unwrap();
        for sql in [
            // 8, of the same account as 7, entered a zone 10 s ago
            format!(
                "INSERT INTO {chars} (id, account_id, name, last_login) VALUES (7, 1, 'a', {}), (8, 1, 'b', {})",
                now - 120,
                now - 10
            ),
        ] {
            c.query_drop(sql).await.unwrap();
        }
        db.repo::<Sharedbank>()
            .insert_one(
                &mut c,
                Sharedbank {
                    account_id: 1,
                    slot_id: 2500,
                    item_id: 1001,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let left = format!("SELECT COUNT(*) FROM {bank}");
        let late = crate::db::LATE_SINCE.scope(now - 60, db.save_inventory(&mut c, 7, None, 2500));
        assert!(late.await.unwrap());
        assert_eq!(c.query_first::<u32, _>(&left).await.unwrap(), Some(1));
        db.save_inventory(&mut c, 7, None, 2500).await.unwrap();
        assert_eq!(c.query_first::<u32, _>(&left).await.unwrap(), Some(0));
    })
    .await;
}

pub(crate) fn nowhere() -> Db {
    Db::connect(&crate::config::DbCfg {
        host: "127.0.0.1".into(),
        port: 1,
        user: "nobody".into(),
        name: "none".into(),
        ..Default::default()
    })
}

/// A save of character `cid` that waits for the database.
async fn a_held_save(s: &mut crate::Server, cid: u32) {
    s.writer.set_sync(false);
    s.writer
        .submit(cid, |_| async { crate::db::note_fail() })
        .await;
    in_time(async {
        while s.writer.outage().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

/// The players are told of an outage once, and let go once the held saves are too many.
#[tokio::test]
async fn players_are_told_of_an_outage_once_and_let_go_past_the_cap() {
    let (mut s, _rx) = server(1, nowhere(), vec![]);
    let id = client(&mut s, 7);
    let said = |s: &mut crate::Server, op| {
        let out = &s.cl(id).unwrap().outbox;
        out.iter().filter(|p| p.0 == op).count()
    };
    s.watch_database_outage().await;
    assert_eq!(said(&mut s, OP_SpecialMesg), 0);
    a_held_save(&mut s, 7).await;
    s.watch_database_outage().await;
    s.watch_database_outage().await;
    assert_eq!(said(&mut s, OP_SpecialMesg), 1);
    assert_eq!(said(&mut s, OP_GMKick), 0);
    for _ in 0..crate::writer::MAX_QUEUED {
        s.writer.submit(7, |_| async {}).await;
    }
    s.watch_database_outage().await;
    s.watch_database_outage().await;
    assert_eq!(said(&mut s, OP_GMKick), 1);
}

/// A parcel is not claimed while the character's saves wait for the database, and nobody waits for it.
#[tokio::test]
async fn a_parcel_claim_during_an_outage_is_refused_at_once() {
    let (mut s, _rx) = server(1, nowhere(), vec![]);
    let id = client(&mut s, 7);
    a_held_save(&mut s, 7).await;
    let claim = in_time(s.claim_parcel(id, 1, [0, 0, 0, 1001])).await;
    assert!(claim.is_none());
}

/// The bot tables are not in the PEQ dump: the test makes its own under the scratch prefix.
async fn bot_tables(db: &Db) {
    drop_bot_tables(db).await;
    for q in eq_db_repos::bot_scratch::statements(&db.bare("")) {
        assert!(db.raw_ok(&q).await.is_some(), "{q}");
    }
}

async fn drop_bot_tables(db: &Db) {
    for t in eq_db_repos::bot_scratch::tables() {
        db.raw(&format!("DROP TABLE IF EXISTS `{}`", db.bare(&t)))
            .await;
    }
}

#[tokio::test]
async fn a_bot_is_cloned_on_one_connection() {
    with_scratch(&[], |db| async move {
        bot_tables(&db).await;
        let one = pool_of_one(&db);
        let clone = in_time(crate::bot::commands::db::create_clone_bot(&one, 1, "Copy")).await;
        assert!(clone.is_some());
        drop_bot_tables(&db).await;
    })
    .await;
}

#[tokio::test]
async fn a_failed_bot_buff_save_deletes_again_on_one_connection() {
    with_scratch(&[], |db| async move {
        bot_tables(&db).await;
        let one = pool_of_one(&db);
        // an insert that fails: the save deletes the rows again
        db.raw(&format!(
            "ALTER TABLE `{}` DROP COLUMN spell_id",
            db.bare("bot_buffs")
        ))
        .await;
        let rows = vec![Default::default()];
        assert!(!in_time(crate::bot::buffs::save(&one, 1, rows)).await);
        drop_bot_tables(&db).await;
    })
    .await;
}
