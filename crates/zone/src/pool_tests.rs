//! The smallest pool the config allows is one connection (`server.database.pool_min` = `pool_max` = 1),
//! and a pool that is used up is the same thing for a while. A path that takes a second connection while
//! it holds one then waits for ever: each test here runs such a path on a pool of one. (The parcel send
//! and the zone-in are run that way by `itest_parcels`.)

use std::time::Duration;

use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::raid_members::RaidMembers;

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
