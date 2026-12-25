//! The smallest pool the config allows is one connection (`server.database.pool_min` = `pool_max` = 1),
//! and a pool that is used up is the same thing for a while. A path that takes a second connection while
//! it holds one then waits for ever: each test here runs such a path on a pool of one. (The parcel send
//! and the zone-in are run that way by `itest_parcels`.)

use std::sync::atomic::Ordering;
use std::time::Duration;

use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::raid_members::RaidMembers;

use eq_rof2::ops::{OP_GMKick, OP_SpecialMesg};

use crate::client::Client;
use crate::db::Db;
use crate::itest::{pool_of_one, server, with_scratch};

/// Longer than any of these takes; without the second connection they never end.
async fn in_time<T>(f: impl Future<Output = T>) -> T {
    eq_clock::real::timeout(Duration::from_secs(20), f)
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
        let mark = s.writer.mark(7);
        in_time(s.delete_claimed_parcel(claim, 7, &p, true, mark)).await;
        eq_clock::real::sleep(Duration::from_millis(500)).await;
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
            eq_clock::real::sleep(Duration::from_millis(5)).await;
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

/// Longer than the writer lets a job wait before it asks whether the character has moved on.
const LATE: Duration = Duration::from_secs(7);

async fn holding(s: &crate::Server, key: u32) {
    s.writer.submit(key, |_| eq_clock::real::sleep(LATE)).await;
}

async fn one_u32(db: &Db, sql: String) -> u32 {
    use mysql_async::prelude::Queryable;
    let mut c = db.conn().await.unwrap();
    c.query_first(sql).await.unwrap().unwrap_or(0)
}

async fn raw(db: &Db, sql: String) {
    assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
}

/// The queued delete of a paid parcel is made however late it runs, and only of the row that was paid.
#[tokio::test]
async fn a_late_delete_of_a_claimed_parcel_is_made_and_only_of_that_row() {
    let tables: &[(&str, &str)] = &[("character_parcels", ""), ("character_data", "")];
    with_scratch(tables, |db| async move {
        let p = a_parcel(&db).await;
        let t = db.t("character_parcels");
        raw(
            &db,
            format!(
                "INSERT INTO {} (id, account_id, name, last_login) VALUES (7, 1, 'a', {})",
                db.t("character_data"),
                eq_db_repos::now() + 600
            ),
        )
        .await;
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        let id = client(&mut s, 7);
        holding(&s, 7).await;
        let claim = db.own_conn().await.unwrap();
        let mark = s.writer.mark(7);
        s.delete_claimed_parcel(claim, 7, &p, false, mark).await;
        s.writer.hold_at(7, "test").await.unwrap();
        let count = format!("SELECT COUNT(*) FROM {t}");
        assert_eq!(one_u32(&db, count.clone()).await, 0, "made though late");
        // the id is another character's parcel by now
        raw(
            &db,
            format!("INSERT INTO {t} (id, char_id, item_id, quantity) VALUES (1, 8, 1001, 1)"),
        )
        .await;
        let claim = db.own_conn().await.unwrap();
        let mark = s.writer.mark(7);
        s.delete_claimed_parcel(claim, 7, &p, false, mark).await;
        s.writer.hold_at(7, "test").await.unwrap();
        assert_eq!(one_u32(&db, count).await, 1, "another's row stays");
        let _ = id;
    })
    .await;
}

/// A paid parcel's delete waits behind the payment; the payment is then refused: the parcel stays.
#[tokio::test]
async fn a_queued_parcel_delete_is_not_made_when_what_it_paid_is_lost() {
    with_scratch(&[("character_parcels", "")], |db| async move {
        let p = a_parcel(&db).await;
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        let mark = s.writer.mark(7);
        s.writer
            .submit(7, |_| async { crate::db::note_refused() })
            .await;
        let claim = db.own_conn().await.unwrap();
        s.delete_claimed_parcel(claim, 7, &p, false, mark).await;
        s.writer.hold_at(7, "test").await.unwrap();
        let count = format!("SELECT COUNT(*) FROM {}", db.t("character_parcels"));
        assert_eq!(one_u32(&db, count).await, 1);
    })
    .await;
}

/// Two characters mid-trade: 31 has a sword in the first trade slot, in memory and saved.
async fn a_trade(db: &Db) -> (crate::Server, u16, u16) {
    let (mut s, _rx) = server(0, db.clone(), vec![]);
    s.writer.set_sync(false);
    let (giver, taker) = (client(&mut s, 31), client(&mut s, 32));
    for id in [giver, taker] {
        s.cl(id).unwrap().items.loaded = true;
    }
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    (d.ID, d.NoDrop) = (1001, 1);
    let inst = crate::item_instance::ItemInstance::new(
        std::sync::Arc::new(d),
        1,
        &mut crate::item_instance::Serials::default(),
    );
    let slot = crate::inventory_profile::invslot::TRADE_BEGIN;
    s.cl(giver).unwrap().items.inv.put_item(slot, inst);
    let t = db.t("inventory");
    raw(
        db,
        format!("INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (31, {slot}, 1001, 1, '', 0)"),
    )
    .await;
    (s, giver, taker)
}

fn rows_of(db: &Db, cid: u32) -> String {
    format!(
        "SELECT COUNT(*) FROM {} WHERE character_id = {cid} AND item_id = 1001",
        db.t("inventory")
    )
}

/// The receiver's copy is refused: the giver's slot is not cleared, and the next flush says so.
#[tokio::test]
async fn a_trade_whose_receiver_is_not_saved_takes_nothing_from_the_giver() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        let t = db.t("inventory");
        raw(&db, format!("CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW IF NEW.character_id = 32 THEN SIGNAL SQLSTATE '45000'; END IF")).await;
        let (mut s, giver, taker) = a_trade(&db).await;
        s.finish_trade(giver, taker, [0; 4]).await;
        s.writer.hold_all().await.unwrap();
        assert_eq!(one_u32(&db, rows_of(&db, 32)).await, 0);
        assert_eq!(one_u32(&db, rows_of(&db, 31)).await, 1, "the giver keeps it");
        assert!(s.writer.flush(32).await.is_err(), "told once");
        assert!(s.writer.flush(32).await.is_ok());
    })
    .await;
}

/// Two part stacks in the window are merged before they change hands: a refused receiver leaves the
/// giver with every unit.
#[tokio::test]
async fn a_trade_of_two_part_stacks_whose_receiver_is_not_saved_loses_no_units() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        let t = db.t("inventory");
        raw(&db, format!("CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW IF NEW.character_id = 32 THEN SIGNAL SQLSTATE '45000'; END IF")).await;
        let (mut s, giver, taker) = a_trade(&db).await;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (d.ID, d.NoDrop, d.Stackable, d.StackSize) = (1001, 1, 1, 20);
        let d = std::sync::Arc::new(d);
        let mut serials = crate::item_instance::Serials::default();
        let first = crate::inventory_profile::invslot::TRADE_BEGIN;
        for slot in [first, first + 1] {
            let inst = crate::item_instance::ItemInstance::new(d.clone(), 5, &mut serials);
            s.cl(giver).unwrap().items.inv.put_item(slot, inst);
        }
        raw(&db, format!("DELETE FROM {t}")).await;
        raw(&db, format!("INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (31, {first}, 1001, 5, '', 0), (31, {first} + 1, 1001, 5, '', 0)")).await;
        s.finish_trade(giver, taker, [0; 4]).await;
        s.writer.hold_all().await.unwrap();
        let units = format!("SELECT CAST(COALESCE(SUM(charges), 0) AS UNSIGNED) FROM {t} WHERE character_id = 31");
        assert_eq!(one_u32(&db, units).await, 10);
    })
    .await;
}

/// The receiver's own part stack takes units first, so the giver's slot is short of them only in
/// memory: the merge that follows is not written when the receiver's write of them is not.
#[tokio::test]
async fn a_trade_into_a_part_stack_that_is_not_saved_loses_no_units() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        let t = db.t("inventory");
        let (mut s, giver, taker) = a_trade(&db).await;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (d.ID, d.NoDrop, d.Stackable, d.StackSize) = (1001, 1, 1, 20);
        let d = std::sync::Arc::new(d);
        let mut serials = crate::item_instance::Serials::default();
        let first = crate::inventory_profile::invslot::TRADE_BEGIN;
        let held = crate::inventory_profile::invslot::GENERAL_BEGIN;
        for (id, slot, n) in [(giver, first, 5), (giver, first + 1, 18), (taker, held, 18)] {
            let inst = crate::item_instance::ItemInstance::new(d.clone(), n, &mut serials);
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
        }
        raw(&db, format!("DELETE FROM {t}")).await;
        raw(&db, format!("INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (31, {first}, 1001, 5, '', 0), (31, {first} + 1, 1001, 18, '', 0), (32, {held}, 1001, 18, '', 0)")).await;
        raw(&db, format!("CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW IF NEW.character_id = 32 THEN SIGNAL SQLSTATE '45000'; END IF")).await;
        s.finish_trade(giver, taker, [0; 4]).await;
        s.writer.hold_all().await.unwrap();
        let units = format!("SELECT CAST(COALESCE(SUM(charges), 0) AS UNSIGNED) FROM {t} WHERE character_id = 31");
        assert_eq!(one_u32(&db, units).await, 23);
    })
    .await;
}

/// A refused save of something else of the receiver (the coin) does not leave the given item with
/// the giver as well.
#[tokio::test]
async fn an_unrelated_refused_save_of_the_receiver_does_not_keep_the_giver_the_item() {
    let tables = [INVENTORY_TABLES, &[("character_currency", "")]].concat();
    with_scratch(&tables, |db| async move {
        let t = db.t("character_currency");
        raw(&db, format!("CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW IF NEW.id = 32 THEN SIGNAL SQLSTATE '45000'; END IF")).await;
        let (mut s, giver, taker) = a_trade(&db).await;
        s.finish_trade(giver, taker, [1, 0, 0, 0]).await;
        s.writer.hold_all().await.unwrap();
        assert_eq!(one_u32(&db, rows_of(&db, 32)).await, 1);
        assert_eq!(one_u32(&db, rows_of(&db, 31)).await, 0);
        assert!(s.writer.flush(32).await.is_err(), "the coin was refused");
    })
    .await;
}

/// A save of the giver was dropped (as a late one is), and another flush has told of it since: what
/// is in the window may not be in the giver's rows as it is here, so the trade is not made.
#[tokio::test]
async fn a_trade_after_a_dropped_save_is_not_made() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        let (mut s, giver, taker) = a_trade(&db).await;
        s.writer
            .submit(31, |_| async { crate::db::note_dropped() })
            .await;
        assert!(s.writer.flush(31).await.is_err(), "told");
        for (id, with) in [(giver, taker), (taker, giver)] {
            let seen = s.trade_offer(id);
            let t = &mut s.cl(id).unwrap().trade;
            (t.with, t.seen) = (Some(with), seen);
        }
        s.cl(taker).unwrap().trade.phase = crate::trade::TradePhase::Accepted;
        s.trade_accept_clients(giver, taker, &[]).await;
        s.writer.hold_all().await.unwrap();
        assert_eq!(one_u32(&db, rows_of(&db, 32)).await, 0);
        assert_eq!(one_u32(&db, rows_of(&db, 31)).await, 1);
    })
    .await;
}

/// The giver's save waited and the character has entered a zone since: the receiver has the item, so
/// its removal is made all the same.
#[tokio::test]
async fn a_late_removal_of_a_traded_item_is_made() {
    with_scratch(INVENTORY_TABLES, |db| async move {
        raw(
            &db,
            format!(
                "INSERT INTO {} (id, account_id, name, last_login) VALUES (31, 1, 'a', {})",
                db.t("character_data"),
                eq_db_repos::now() + 600
            ),
        )
        .await;
        let (mut s, giver, taker) = a_trade(&db).await;
        holding(&s, 31).await;
        s.finish_trade(giver, taker, [0; 4]).await;
        s.writer.hold_all().await.unwrap();
        assert_eq!(one_u32(&db, rows_of(&db, 32)).await, 1);
        assert_eq!(one_u32(&db, rows_of(&db, 31)).await, 0);
    })
    .await;
}

/// A sale's writes (the coin, the slot cleared) with the database away and the full save queued behind
/// them: nothing lands while it is away, and then all of it in order.
#[tokio::test]
async fn a_sale_and_the_save_behind_it_land_in_order_after_an_outage() {
    let tables: &[(&str, &str)] = &[
        ("inventory", ""),
        ("character_currency", ""),
        ("character_data", ""),
    ];
    with_scratch(tables, |db| async move {
        give_item(&db, 7).await;
        let cur = db.t("character_currency");
        raw(
            &db,
            format!("INSERT INTO {cur} (id, platinum) VALUES (7, 1)"),
        )
        .await;
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        let (mut s, _rx) = server(0, through, vec![]);
        s.writer.set_sync(false);
        let id = client(&mut s, 7);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        let c = s.cl(id).unwrap();
        (c.items.loaded, c.data_loaded, c.currency_loaded) = (true, false, true);
        c.client_data_loaded = true;
        c.items.inv.put_item(23, inst);
        faults.down.store(true, Ordering::SeqCst);
        // as `handle_shop_player_sell`: the coin, then the slot
        s.cl(id).unwrap().pp.platinum = 5;
        let pp = s.cl(id).unwrap().pp.clone();
        crate::writer::save_currency(&s.writer, 7, &pp).await;
        s.delete_item_in_inventory(id, 23, 0, false, true).await;
        s.cl(id).unwrap().pp.platinum = 9;
        s.client_save(id, 0).await;
        // longer than all the tries of a job: an outage uses none of them
        eq_clock::real::sleep(Duration::from_secs(9)).await;
        let item = format!(
            "SELECT COUNT(*) FROM {} WHERE character_id = 7",
            db.t("inventory")
        );
        let plat = format!("SELECT platinum FROM {cur} WHERE id = 7");
        assert_eq!(one_u32(&db, item.clone()).await, 1, "held");
        assert_eq!(one_u32(&db, plat.clone()).await, 1, "held");
        faults.down.store(false, Ordering::SeqCst);
        in_time(s.writer.hold_at(7, "test")).await.unwrap();
        assert_eq!(one_u32(&db, item).await, 0);
        assert_eq!(one_u32(&db, plat).await, 9);
    })
    .await;
}

/// A respawn row that waited is written with the time it was queued at, not the time it ran.
#[tokio::test]
async fn a_held_respawn_time_starts_when_it_was_queued() {
    with_scratch(&[("respawn_times", "")], |db| async move {
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        s.writer
            .submit(0x2000_0000 | 5, |_| {
                eq_clock::real::sleep(Duration::from_secs(3))
            })
            .await;
        let queued = eq_db_repos::now() as u32;
        s.update_respawn_time(5, 600).await;
        s.writer.hold_all().await.unwrap();
        let sql = format!("SELECT `start` FROM {} WHERE id = 5", db.t("respawn_times"));
        let start = one_u32(&db, sql).await;
        assert!(start <= queued + 1, "{start} {queued}");
    })
    .await;
}

/// The hook of a shutdown that waits for a save and then never returns.
struct Stuck(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl crate::hooks::ZoneHooks for Stuck {
    fn shutdown<'a>(&'a self, s: &'a mut crate::Server) -> crate::hooks::Fut<'a, ()> {
        Box::pin(async move {
            let _ = s.writer.hold_at(7, "test").await;
            self.0.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
        })
    }
}

/// ServerOP_ShutdownAll with the database away: the limit of the saves runs from the start, and what
/// the zone asks the database itself is given up too.
#[tokio::test]
async fn a_shutdown_all_ends_when_the_database_never_answers() {
    let (mut s, _rx) = server(1, nowhere(), vec![]);
    a_held_save(&mut s, 7).await;
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let waited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    s.hooks = std::sync::Arc::new(Stuck(waited.clone()));
    in_time(s.shutdown_process()).await;
    assert!(waited.load(Ordering::SeqCst), "the queue was closed first");
    assert!(!s.running);
}

/// A looted item leaves the corpse's rows only when the looter's copy is written. The row of an item a script
/// took off the corpse goes with it: kept, the item would be back at the next boot.
#[tokio::test]
async fn a_corpse_keeps_the_row_of_an_item_whose_looted_copy_was_refused() {
    use eq_db_repos::tables::character_corpse_items::CharacterCorpseItems;
    use eq_db_repos::tables::character_corpses::CharacterCorpses;
    let mut tables = INVENTORY_TABLES.to_vec();
    tables.extend([("character_corpses", ""), ("character_corpse_items", "")]);
    for refused in [true, false] {
        with_scratch(&tables, |db| async move {
            let mut c = db.conn().await.unwrap();
            let row = CharacterCorpses {
                id: 5,
                charid: 31,
                ..Default::default()
            };
            let item = CharacterCorpseItems {
                corpse_id: 5,
                equip_slot: 23,
                item_id: 1001,
                ..Default::default()
            };
            db.repo::<CharacterCorpses>()
                .insert_one(&mut c, row)
                .await
                .unwrap();
            let removed = CharacterCorpseItems {
                equip_slot: 24,
                item_id: 1002,
                ..item.clone()
            };
            db.repo::<CharacterCorpseItems>()
                .insert_one(&mut c, item)
                .await
                .unwrap();
            db.repo::<CharacterCorpseItems>()
                .insert_one(&mut c, removed)
                .await
                .unwrap();
            if refused {
                let t = db.t("inventory");
                raw(&db, format!("CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW SIGNAL SQLSTATE '45000'")).await;
            }
            crate::timer::set_for_test(1_000);
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            s.load_items(vec![1001]).await;
            let looter = client(&mut s, 31);
            s.cl(looter).unwrap().items.loaded = true;
            let mut loot = crate::corpse::CorpseLoot::empty(0, 0);
            loot.being_looted_by = Some(looter);
            loot.request_type = crate::corpse::LootRequestType::SelfLoot;
            loot.items.push(crate::loot::LootItem {
                item_id: 1001,
                equip_slot: 23,
                lootslot: 23,
                charges: 1,
                ..Default::default()
            });
            let mut player = crate::player_corpse::PlayerCorpseData::for_test(31, b"Owner");
            player.db_id = 5;
            s.entity.corpses.insert(
                700,
                crate::death::Corpse {
                    position: [0.0; 4],
                    spawn: crate::pod::zeroed(),
                    decay: crate::timer::Timer::new(600_000),
                    loot,
                    player: Some(player),
                },
            );
            crate::timer::set_for_test(2_000);
            let mut p = [0u8; 16];
            p[0..2].copy_from_slice(&700u16.to_le_bytes());
            p[8..10].copy_from_slice(&23u16.to_le_bytes());
            s.handle_loot_item(looter, &p).await;
            s.handle_end_loot_request(looter, &700u32.to_le_bytes()).await;
            let _ = s.writer.flush(31).await;
            let rows = async |table: &str| {
                one_u32(&db, format!("SELECT COUNT(*) FROM {}", db.t(table))).await
            };
            let kept = u32::from(refused);
            assert_eq!(rows("character_corpse_items").await, 2 * kept, "refused={refused}");
            assert_eq!(rows("character_corpses").await, kept, "refused={refused}");
            assert!(s.entity.corpses[&700].loot.depop);
        })
        .await;
    }
}

/// A process for each zone, the character row refused for good: the reply does not save, lose and wait for
/// ever.
#[tokio::test]
async fn a_refused_save_at_the_yes_does_not_hold_the_client() {
    use eq_db_repos::tables::character_data::CharacterData;
    with_scratch(&[("character_data", "")], |db| async move {
        let mut c = db.conn().await.unwrap();
        let row = CharacterData {
            id: 31,
            ..Default::default()
        };
        db.repo::<CharacterData>()
            .insert_one(&mut c, row)
            .await
            .unwrap();
        let t = db.t("character_data");
        raw(
            &db,
            format!(
                "CREATE TRIGGER {t}_no BEFORE INSERT ON {t} FOR EACH ROW SIGNAL SQLSTATE '45000'"
            ),
        )
        .await;
        let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        let id = client(&mut s, 31);
        let c = s.cl(id).unwrap();
        c.data_loaded = true;
        c.account_id = 1;
        c.name = b"Tester".to_vec();
        c.zone_request = crate::client::ZoneRequest::Asked(eq_clock::real::now());
        let mut yes: crate::structs::emu::ZoneToZone_Struct = crate::pod::zeroed();
        crate::pod::strn0cpy(&mut yes.name, b"Tester");
        yes.requested_zone_id = 2;
        yes.response = 1;
        s.zone_to_zone_reply(&yes).await;
        assert!(matches!(
            s.entity.clients[&id].zone_request,
            crate::client::ZoneRequest::Granted(_)
        ));
    })
    .await;
}
