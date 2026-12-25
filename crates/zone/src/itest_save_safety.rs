//! Saves against a database that drops the connection at chosen points: whatever happens, an item or a
//! coin is in one place. The faults are [`crate::itest::Faults`].

use std::sync::atomic::Ordering;

use mysql_async::prelude::Queryable;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::db::Db;
use crate::inventory::Save;
use crate::inventory_profile::invslot;
use crate::item_data::DbItems;
use crate::itest::{Faults, db_through_proxy, with_scratch};

const CID: u32 = 7;
const GID: u32 = 5;
const SWORD: u32 = 9002;
const GUILDHALL: u32 = 345;

/// A guild leader in the guild hall with loaded items, whose database is `db`.
fn zone_on(db: &Db) -> (Server, u16) {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
    s.writer = crate::writer::DbWriter::new(db.clone());
    s.writer.set_sync(true);
    s.zone = Some(crate::zone::Zone::new(
        &s.store,
        &s.rules,
        GUILDHALL,
        0,
        0,
        "guildhall",
        0,
        0,
    ));
    let mut sword: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
    (sword.ID, sword.NoDrop, sword.NoRent) = (SWORD, 1, 1);
    let mut src = DbItems::default();
    src.insert(sword);
    s.items.source = Box::new(src);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    (c.guild_id, c.guildrank, c.character_id) = (GID, 1, CID);
    c.name = b"Banker".to_vec();
    c.items.loaded = true;
    let id = s.entity.add_client(c);
    let guild = crate::guilds::Guild {
        id: GID,
        leader: CID,
        ..Default::default()
    };
    s.guilds.guilds.insert(GID, guild);
    (s, id)
}

async fn count(db: &Db, held_in: &str) -> i64 {
    let held = db.t(held_in);
    let q = format!("SELECT COUNT(*) FROM {held} WHERE item_id = {SWORD}");
    let r = db.raw(&q).await;
    String::from_utf8_lossy(r[0][0].as_ref().unwrap())
        .parse()
        .unwrap()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// the COMMIT never reaches the server
    BeforeCommit,
    /// as `BeforeCommit`, and the server cannot be reached from then on
    BeforeCommitAndGone,
    /// the server commits, the reply is lost
    CommitReply,
    /// as `CommitReply`, and the server cannot be reached to ask what happened
    CommitReplyAndGone,
}

fn arm(f: &Faults, cut: Cut) {
    match cut {
        Cut::BeforeCommit => *f.cut_before.lock().unwrap() = Some("COMMIT"),
        Cut::BeforeCommitAndGone => {
            f.down_after_loss.store(true, Ordering::SeqCst);
            *f.cut_before.lock().unwrap() = Some("COMMIT");
        }
        Cut::CommitReply => f.lose_commit_reply.store(true, Ordering::SeqCst),
        Cut::CommitReplyAndGone => {
            f.down_after_loss.store(true, Ordering::SeqCst);
            f.lose_commit_reply.store(true, Ordering::SeqCst);
        }
    }
}

/// One guild bank deposit or withdrawal of a sword with the connection cut as `cut`, then a later save of the
/// cursor from memory: (swords in the bank, swords on the saved cursor). `behind` more swords wait on the cursor.
async fn guild_bank_cut(deposit: bool, behind: u32, cut: Cut) -> (i64, i64) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new((-1, -1)));
    let out = seen.clone();
    with_scratch(&[("guild_bank", ""), ("inventory", "")], |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        // action, slot, area, quantity
        let mut p = vec![0u8; 84];
        p[16] = 1;
        if deposit {
            p[0] = 5;
            let item = s.get_item(SWORD).unwrap();
            let inst = crate::item_instance::ItemInstance::create_base(item, 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(inst);
            for _ in 0..behind {
                let item = s.get_item(SWORD).unwrap();
                let inst =
                    crate::item_instance::ItemInstance::create_base(item, 1, &mut s.items.serials);
                s.cl(id).unwrap().items.inv.push_cursor(inst);
            }
            s.inv_save(id, Save::Cursor).await;
        } else {
            p[0] = 7;
            p[10] = 1;
            db.raw_ok(&format!(
                "INSERT INTO {} (guild_id, area, slot, item_id, quantity, donator, permissions, who_for) \
                 VALUES ({GID}, 1, 0, {SWORD}, 1, 'x', 3, '')",
                db.t("guild_bank")
            ))
            .await
            .unwrap();
        }
        s.send_guild_bank(id).await;
        arm(&faults, cut);
        s.handle_guild_bank(id, &p).await;
        faults.down.store(false, Ordering::SeqCst);
        if cut == Cut::CommitReplyAndGone {
            // the client is dropped and writes nothing more: the database is what it reloads
            assert_eq!(s.cl(id).unwrap().client_state, ClientState::Kicked);
        } else {
            let held = s.cl(id).unwrap().items.inv.cursor.len() as i64;
            assert_eq!(held, count(&db, "inventory").await);
        }
        s.inv_save(id, Save::Cursor).await;
        *out.lock().unwrap() = (count(&db, "guild_bank").await, count(&db, "inventory").await);
    })
    .await;
    *seen.lock().unwrap()
}

/// (bank, cursor) after the cut; (-1, -1) is "no database", as the other database tests skip.
#[tokio::test]
async fn a_guild_bank_deposit_cut_at_commit_keeps_one_sword() {
    for (cut, want) in [
        (Cut::BeforeCommit, (0, 1)),
        (Cut::CommitReply, (1, 0)),
        (Cut::CommitReplyAndGone, (1, 0)),
    ] {
        let got = guild_bank_cut(true, 0, cut).await;
        assert!(got == want || got == (-1, -1), "{cut:?}: {got:?}");
    }
}

#[tokio::test]
async fn a_guild_bank_withdrawal_cut_at_commit_keeps_one_sword() {
    for (cut, want) in [
        (Cut::BeforeCommit, (1, 0)),
        (Cut::CommitReply, (0, 1)),
        (Cut::CommitReplyAndGone, (0, 1)),
    ] {
        let got = guild_bank_cut(false, 0, cut).await;
        assert!(got == want || got == (-1, -1), "{cut:?}: {got:?}");
    }
}

/// A cursor long enough to fill the overflow slots is read back whole.
#[tokio::test]
async fn a_guild_bank_deposit_from_a_long_cursor_keeps_every_sword() {
    let got = guild_bank_cut(true, 210, Cut::CommitReply).await;
    assert!(got == (1, 210) || got == (-1, -1), "{got:?}");
}

/// What stands in the way of a claim.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    /// the tables take no sword
    ItemRefused,
    /// a save still queued takes the account's claims away
    ClaimsQueued,
    /// another session holds the row, takes the claim and commits after ours has asked
    TakenByAnother,
}

/// One of `amount` sword rewards claimed with `before` in the way and the connection cut as `arm`
/// says: (claims left on the account, swords saved). None without a database.
async fn claim_cut(amount: u32, before: Before, arm: fn(&Faults)) -> Option<(i64, i64)> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [("account_rewards", ""), ("inventory", "")];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        s.writer.set_sync(false);
        s.vet_rewards = Some(vec![crate::ops_items::VetReward {
            claim_id: 1,
            items: vec![(SWORD, 1, String::new())],
        }]);
        s.cl(id).unwrap().account_id = 1;
        let table = db.t("account_rewards");
        db.raw_ok(&format!(
            "INSERT INTO {table} (account_id, reward_id, amount) VALUES (1, 1, {amount})"
        ))
        .await
        .unwrap();
        // VeteranClaim: the claim id at 64
        let mut p = vec![0u8; 76];
        p[64] = 1;
        arm(&faults);
        match before {
            Before::Nothing => s.handle_vet_claim_request(id, &p).await,
            Before::ItemRefused => {
                let inventory = db.t("inventory");
                db.raw_ok(&format!(
                    "ALTER TABLE {inventory} ADD CONSTRAINT no_sword CHECK (item_id <> {SWORD})"
                ))
                .await
                .unwrap();
                s.handle_vet_claim_request(id, &p).await;
            }
            Before::ClaimsQueued => {
                let sql = format!("DELETE FROM {table}");
                s.writer
                    .submit(CID, move |db| {
                        let sql = sql.clone();
                        async move {
                            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                            db.raw_ok(&sql).await.unwrap();
                        }
                    })
                    .await;
                s.handle_vet_claim_request(id, &p).await;
            }
            Before::TakenByAnother => {
                let mut other = db.own_conn().await.unwrap();
                other.query_drop("START TRANSACTION").await.unwrap();
                other
                    .query_drop(format!("DELETE FROM {table}"))
                    .await
                    .unwrap();
                tokio::join!(s.handle_vet_claim_request(id, &p), async {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    other.query_drop("COMMIT").await.unwrap();
                });
            }
        }
        // a refused save is reported here
        let _flushed = s.writer.flush(CID).await;
        let left = db
            .raw(&format!("SELECT COALESCE(SUM(amount), 0) FROM {table}"))
            .await;
        let left = String::from_utf8_lossy(left[0][0].as_ref().unwrap())
            .parse()
            .unwrap();
        let held = s.cl(id).unwrap().items.inv.get(invslot::GENERAL_BEGIN);
        let swords = count(&db, "inventory").await;
        assert_eq!(i64::from(held.is_some()), swords, "in memory as saved");
        *out.lock().unwrap() = Some((left, swords));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_reward_claim_is_taken_and_given_together_or_not_at_all() {
    for (before, want) in [
        (Before::ItemRefused, (1, 0)),
        (Before::ClaimsQueued, (0, 0)),
        (Before::TakenByAnother, (0, 0)),
    ] {
        if let Some(r) = claim_cut(1, before, |_| {}).await {
            assert_eq!(r, want, "before {}", before as u8);
        }
    }
}

type Arm = fn(&Faults);

#[tokio::test]
async fn a_reward_claim_cut_anywhere_gives_one_item_for_one_claim() {
    // (claims on the account, the cut, what is left and saved)
    let cuts: [(u32, Arm, (i64, i64)); 4] = [
        // the claim itself never got through: nothing is given
        (
            1,
            |f| *f.cut_before.lock().unwrap() = Some("DELETE"),
            (1, 0),
        ),
        (1, |f| arm(f, Cut::BeforeCommit), (0, 1)),
        (1, |f| arm(f, Cut::CommitReply), (0, 1)),
        (2, |f| arm(f, Cut::CommitReply), (1, 1)),
    ];
    for (i, (amount, cut, want)) in cuts.into_iter().enumerate() {
        if let Some(r) = claim_cut(amount, Before::Nothing, cut).await {
            assert_eq!(r, want, "cut {i}");
        }
    }
}

/// A buried corpse summoned while the unbury write is cut as `arm` says: (corpses in the zone, rows
/// unburied). None without a database.
async fn summon_cut(arm: fn(&Faults)) -> Option<(usize, i64)> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [("character_corpses", ""), ("character_corpse_items", "")];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, _) = zone_on(&through);
        let table = db.t("character_corpses");
        db.raw_ok(&format!(
            "INSERT INTO {table} (charid, charname, is_buried, time_of_death) VALUES ({CID}, 'Buried', 1, NOW())"
        ))
        .await
        .unwrap();
        arm(&faults);
        s.quest_summon_buried_corpse(CID, [0.0; 4]).await;
        let r = db
            .raw(&format!("SELECT COUNT(*) FROM {table} WHERE is_buried = 0"))
            .await;
        let unburied = String::from_utf8_lossy(r[0][0].as_ref().unwrap())
            .parse()
            .unwrap();
        *out.lock().unwrap() = Some((s.entity.corpses.len(), unburied));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_summoned_corpse_is_there_only_when_its_row_is_unburied() {
    // the name is a parameter of the unbury write alone
    let never_sent: fn(&Faults) = |f| *f.cut_before.lock().unwrap() = Some("Buried");
    if let Some(r) = summon_cut(never_sent).await {
        assert_eq!(r, (0, 0));
    }
    let reply_lost: fn(&Faults) = |f| *f.lose_reply_to.lock().unwrap() = Some("Buried");
    if let Some(r) = summon_cut(reply_lost).await {
        assert_eq!(r, (1, 1));
    }
}

/// A rank is bought and the server dies before the next character save: the points it cost are gone too.
#[tokio::test]
async fn a_bought_rank_is_stored_with_the_points_it_cost() {
    use crate::aa_tests::{BUYER_TABLES, a_buyer};
    with_scratch(BUYER_TABLES, |db| async move {
        let t = db.t("character_data");
        db.raw(&format!(
            "INSERT INTO {t} (id, name, aa_points) VALUES (16705, 'Buyer', 3)"
        ))
        .await;
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = a_buyer(through);
        faults.lose_commit_reply.store(true, Ordering::SeqCst);
        s.purchase_aa_rank(id, 500).await;
        let r = db
            .raw(&format!(
                "SELECT aa_points, aa_points_spent FROM {t} WHERE id = 16705"
            ))
            .await;
        let got: Vec<_> = r[0].iter().map(|v| v.as_deref().unwrap()).collect();
        assert_eq!(got, [&b"2"[..], &b"1"[..]]);
        assert!(!faults.lose_commit_reply.load(Ordering::SeqCst), "lost");
    })
    .await;
}

/// The database goes away at the rank's COMMIT, made or not: the points stay spent, and the rank and its
/// cost are both there when it is back. Given back, they would come on top of a rank that was stored.
#[tokio::test]
async fn a_bought_rank_without_an_answer_stays_bought() {
    use crate::aa_tests::{BUYER_TABLES, a_buyer};
    for cut in [Cut::CommitReplyAndGone, Cut::BeforeCommitAndGone] {
        with_scratch(BUYER_TABLES, move |db| async move {
            let t = db.t("character_data");
            db.raw(&format!(
                "INSERT INTO {t} (id, name, aa_points) VALUES (16705, 'Buyer', 3)"
            ))
            .await;
            let (through, faults) = db_through_proxy(&db).await;
            let (mut s, id) = a_buyer(through);
            arm(&faults, cut);
            s.purchase_aa_rank(id, 500).await;
            assert!(faults.down.load(Ordering::SeqCst), "{cut:?}: cut");
            let c = &s.entity.clients[&id];
            assert_eq!({ c.pp.aapoints }, 2, "{cut:?}: spent");
            assert!(c.aa.ranks.contains_key(&50), "{cut:?}: bought");
            faults.down.store(false, Ordering::SeqCst);
            s.writer.hold_at(0x4141, "test").await.unwrap();
            let r = db
                .raw(&format!(
                    "SELECT aa_points, aa_points_spent FROM {t} WHERE id = 16705"
                ))
                .await;
            let got: Vec<_> = r[0].iter().map(|v| v.as_deref().unwrap()).collect();
            assert_eq!(got, [&b"2"[..], &b"1"[..]], "{cut:?}");
            assert_eq!(
                crate::aa::load_aa_rows(&db, 0x4141).await.len(),
                1,
                "{cut:?}"
            );
        })
        .await;
    }
}

/// The database goes away at the points' write: the rank rows are not there without it.
#[tokio::test]
async fn a_bought_rank_is_not_stored_without_its_cost() {
    use crate::aa_tests::{BUYER_TABLES, a_buyer};
    with_scratch(BUYER_TABLES, |db| async move {
        let t = db.t("character_data");
        db.raw(&format!(
            "INSERT INTO {t} (id, name, aa_points) VALUES (16705, 'Buyer', 3)"
        ))
        .await;
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = a_buyer(through);
        faults.down_after_loss.store(true, Ordering::SeqCst);
        *faults.cut_before.lock().unwrap() = Some("aa_points_spent =");
        s.purchase_aa_rank(id, 500).await;
        assert!(faults.down.load(Ordering::SeqCst), "cut");
        let r = db
            .raw(&format!("SELECT aa_points FROM {t} WHERE id = 16705"))
            .await;
        assert_eq!(r[0][0].as_deref().unwrap(), b"3");
        assert_eq!(crate::aa::load_aa_rows(&db, 0x4141).await.len(), 0);
    })
    .await;
}

/// The looter zoned while their save waited: it is still made, so the coin does not leave both rows.
#[tokio::test]
async fn coin_looted_from_a_corpse_is_saved_after_the_looter_zoned() {
    for owner in [8, CID] {
        if let Some((_, after)) = corpse_coin_cut(owner, |_| {}, true).await {
            assert_eq!(after, (0, 5), "{owner}");
        }
    }
}

/// A looter and a corpse of 5 platinum, its owner the looter or another. The looter's queue is held,
/// then the database is cut as `arm` says: what the corpse's row and the looter's purse hold while the
/// queue is held, and after. None without a database.
async fn corpse_coin_cut(owner: u32, arm: Arm, late: bool) -> Option<((i64, i64), (i64, i64))> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [
        ("character_currency", ""),
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_data", "id = 0"),
        ("data_buckets", ""),
    ];
    with_scratch(&tables, move |db| async move {
        let (corpses, currency) = (db.t("character_corpses"), db.t("character_currency"));
        db.raw_ok(&format!(
            "INSERT INTO {corpses} (id, charid, charname, platinum, time_of_death) VALUES (1, {owner}, 'Dead', 5, NOW())"
        ))
        .await
        .unwrap();
        // late: the looter counts as having entered a zone since their queued saves were made
        if late {
            let (t, at) = (db.t("character_data"), eq_db_repos::now() + 600);
            db.raw_ok(&format!(
                "INSERT INTO {t} (id, name, last_login) VALUES ({CID}, 'Looter', {at})"
            ))
            .await
            .unwrap();
        }
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&db);
        s.db = through.clone();
        s.writer = crate::writer::DbWriter::new(through);
        s.cl(id).unwrap().currency_loaded = true;
        let row = {
            let mut conn = db.conn().await.unwrap();
            db.repo::<eq_db_repos::tables::character_corpses::CharacterCorpses>()
                .find_one(&mut conn, 1)
                .await
                .unwrap()
        };
        let mut corpse = s.corpse_from_row(&row).await.expect("the corpse");
        // a PVP kill: all of it may be looted
        corpse.loot.player_kill_item = -1;
        let corpse = s.add_player_corpse(corpse, None);
        // the looter's queue is held: the server could be killed now
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = open.clone();
        s.writer
            .submit_always(CID, move |_| {
                let gate = gate.clone();
                async move {
                    while !gate.load(Ordering::SeqCst) {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                }
            })
            .await;
        let platinum = async |sql: String| {
            let r = db.raw(&sql).await;
            r.first()
                .map_or(0, |r| String::from_utf8_lossy(r[0].as_ref().unwrap()).parse().unwrap())
        };
        let both = async || {
            (
                platinum(format!("SELECT platinum FROM {corpses} WHERE id = 1")).await,
                platinum(format!("SELECT platinum FROM {currency} WHERE id = {CID}")).await,
            )
        };
        let app = [corpse as u8, (corpse >> 8) as u8, 0, 0];
        let (_, held) = tokio::join!(s.make_loot_request_packets(id, corpse, &app), async {
            // past the age at which a queued save is asked whether it is out of date
            let wait = if late { 7000 } else { 500 };
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
            let held: (i64, i64) = both().await;
            arm(&faults);
            open.store(true, Ordering::SeqCst);
            held
        });
        // nothing more gets through once the database was cut
        for _ in 0..300 {
            if faults.down.load(Ordering::SeqCst) || s.writer.flush_at(CID, "test").await.is_ok() {
                break;
            }
        }
        *out.lock().unwrap() = Some((held, both().await));
    })
    .await;
    *seen.lock().unwrap()
}

/// Coin looted from a corpse is in its row or in the looter's purse, never in both or neither: a server
/// killed or a database cut at any point leaves it on one of them.
#[tokio::test]
async fn coin_looted_from_a_corpse_moves_whole_or_not_at_all() {
    let (not_done, done) = ((5, 0), (0, 5));
    let cuts: [(&str, Arm, _); 4] = [
        ("no cut", |_| {}, done),
        (
            "gone at the corpse's row",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("_character_corpses");
            },
            not_done,
        ),
        (
            "gone before the commit",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("COMMIT");
            },
            not_done,
        ),
        (
            "gone after the commit, its reply lost",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                f.lose_commit_reply.store(true, Ordering::SeqCst);
            },
            done,
        ),
    ];
    // another's corpse, and the looter's own
    for owner in [8, CID] {
        for (what, arm, want) in cuts {
            if let Some((held, after)) = corpse_coin_cut(owner, arm, false).await {
                assert_eq!(held, not_done, "{owner}, {what}: with the queue held");
                assert_eq!(after, want, "{owner}, {what}");
            }
        }
    }
}

/// The tribute rows are replaced whole: cut after the delete, the old ones stay.
#[tokio::test]
async fn a_tribute_save_cut_after_its_delete_keeps_the_rows() {
    with_scratch(&[("character_tribute", "")], |db| async move {
        let t = db.t("character_tribute");
        db.raw_ok(&format!(
            "INSERT INTO {t} (character_id, tier, tribute) VALUES ({CID}, 1, 100)"
        ))
        .await
        .unwrap();
        let (through, faults) = db_through_proxy(&db).await;
        let mut pp: Box<crate::structs::emu::PlayerProfile_Struct> = Box::new(crate::pod::zeroed());
        for i in &mut pp.tributes {
            i.tribute = u32::MAX;
        }
        pp.tributes[0].tribute = 7;
        *faults.cut_before.lock().unwrap() = Some("INSERT");
        through.save_character_tribute(CID, &pp).await;
        let r = db.raw(&format!("SELECT tribute FROM {t}")).await;
        assert_eq!(r.len(), 1, "the old row is kept");
        assert!(faults.cut_before.lock().unwrap().is_none(), "cut");
    })
    .await;
}

/// Crystals to items and back: the slots and the coin row that holds the counts are one transaction.
#[tokio::test]
async fn crystals_and_their_items_are_one_transaction() {
    use crate::augments::tests::{le, world};
    let (mut s, id) = world();
    s.cl(id).unwrap().currency_loaded = true;
    s.cl(id).unwrap().pp.currentEbonCrystals = 50;
    // ebon
    s.handle_crystal_create(id, &le(&[5, 20])).await;
    s.handle_crystal_reclaim(id).await;
    assert_eq!(s.items.batches.len(), 2, "{:?}", s.items.batches);
    for b in &s.items.batches {
        assert!(b.iter().any(|o| o == "coin"), "{b:?}");
        assert!(b.iter().any(|o| o == "cursor"), "{b:?}");
    }
}

/// Insert, remove and destroy each change several slots: one transaction per action.
#[tokio::test]
async fn an_augment_action_is_one_transaction() {
    use crate::augments::tests::{AUG, SWORD, act, put, world};
    let (mut s, id) = world();
    put(&mut s, id, 23, SWORD, 1);
    put(
        &mut s,
        id,
        crate::inventory_profile::invslot::slotCursor,
        AUG,
        1,
    );
    // insert, then destroy
    s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
    s.handle_augment_item(id, &act(23, 0, -1, 3)).await;
    assert_eq!(s.items.batches.len(), 2, "{:?}", s.items.batches);
    let insert = &s.items.batches[0];
    assert!(insert.iter().any(|o| o == "slot 23"), "{insert:?}");
    assert!(insert.iter().any(|o| o == "cursor"), "{insert:?}");
}

/// One augment insert or crystal creation with either of its two writes refused: neither is saved.
#[tokio::test]
async fn an_augment_or_crystal_action_with_a_refused_write_saves_nothing() {
    use crate::augments::tests::{AUG, SWORD, act, le, put, world};
    let tables = [
        ("inventory", ""),
        ("character_currency", ""),
        ("data_buckets", ""),
    ];
    // (the refused write, augment insert or else crystal creation)
    let refused = [
        ("INSERT", "inventory", "NEW.augment_one = 7002", true),
        ("DELETE", "inventory", "OLD.slot_id = 33", true),
        ("INSERT", "inventory", "NEW.item_id = 7100", false),
        ("INSERT", "character_currency", "NEW.id = 9", false),
        // nothing refused: both actions do change the rows
        ("INSERT", "inventory", "FALSE", true),
        ("INSERT", "inventory", "FALSE", false),
    ];
    for (event, table, when, augment) in refused {
        with_scratch(&tables, move |db| async move {
            let (inv, money) = (db.t("inventory"), db.t("character_currency"));
            let held = db.t(table);
            for q in [
                format!(
                    "INSERT INTO {inv} (character_id, slot_id, item_id, charges) \
                     VALUES (9, 23, {SWORD}, 1), (9, 33, {AUG}, 1)"
                ),
                format!("INSERT INTO {money} (id, ebon_crystals) VALUES (9, 50)"),
                format!(
                    "CREATE TRIGGER {held}_full BEFORE {event} ON {held} FOR EACH ROW BEGIN IF {when} \
                     THEN SIGNAL SQLSTATE '45000'; END IF; END"
                ),
            ] {
                db.raw_ok(&q).await.unwrap();
            }
            let (mut s, id) = world();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.writer.set_sync(true);
            put(&mut s, id, 23, SWORD, 1);
            put(&mut s, id, invslot::slotCursor, AUG, 1);
            let c = s.cl(id).unwrap();
            (c.currency_loaded, c.pp.currentEbonCrystals) = (true, 50);
            if augment {
                s.handle_augment_item(id, &act(23, 0, -1, 0)).await;
            } else {
                s.handle_crystal_create(id, &le(&[5, 20])).await;
            }
            let rows = db
                .raw(&format!(
                    "SELECT slot_id, item_id, augment_one, \
                     (SELECT ebon_crystals FROM {money} WHERE id = 9) FROM {inv} ORDER BY slot_id"
                ))
                .await;
            let rows: Vec<Vec<String>> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|v| String::from_utf8_lossy(v.as_deref().unwrap()).into_owned())
                        .collect()
                })
                .collect();
            let before = [["23", "7001", "0", "50"], ["33", "7002", "0", "50"]];
            assert_eq!(
                rows == before,
                when != "FALSE",
                "refusing {event} on {table} when {when}: {rows:?}"
            );
        })
        .await;
    }
}

/// A character with no `inventory` rows still has the account's shared bank: left unread, a put into its
/// slot replaced the item it hid.
#[tokio::test]
async fn a_character_with_no_inventory_rows_keeps_the_shared_bank() {
    const OTHER: u32 = 9003;
    let tables = [
        ("inventory", ""),
        ("sharedbank", ""),
        ("character_data", ""),
        ("character_evolving_items", ""),
        ("character_item_recast", ""),
    ];
    with_scratch(&tables, |db| async move {
        let slot = invslot::SHARED_BANK_BEGIN;
        db.raw(&format!(
            "INSERT INTO {} (id, account_id, name) VALUES ({CID}, 3, 'Banker')",
            db.t("character_data")
        ))
        .await;
        db.raw(&format!(
            "INSERT INTO {} (account_id, slot_id, item_id, charges, custom_data, ornament_icon, ornament_idfile, ornament_hero_model, guid) VALUES (3, {slot}, {SWORD}, 0, '', 0, 0, 0, 0)",
            db.t("sharedbank")
        ))
        .await;
        let (mut s, id) = zone_on(&db);
        let banker = crate::npc_types::NpcType {
            class_: 40,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.cl(id).unwrap().account_id = 3;
        let at = s.cl(id).unwrap().position;
        s.add_npc(crate::npc::Npc::new(std::sync::Arc::new(banker), 0, at, None));
        let mut src = DbItems::default();
        for i in [SWORD, OTHER] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.NoDrop, d.NoRent) = (i, 1, 1);
            src.insert(d);
        }
        s.items.source = Box::new(src);
        let mut c = db.conn().await.unwrap();
        let raw = db.read_inventory_raw(&mut c, CID).await;
        let send = s
            .apply_zone_in_inventory(id, raw.map_err(|e| e.to_string()), vec![])
            .await;
        assert!(send, "the inventory packets are sent");
        let seen = |s: &mut Server, at| s.cl(id).unwrap().items.inv.get(at).map(|i| i.id());
        assert_eq!(seen(&mut s, slot), Some(SWORD));
        assert!(
            s.summon_item(id, OTHER, 1, [0; 6], false, invslot::slotCursor as u16, (0, 0, 0))
                .await
        );
        let mv: Vec<u8> = [invslot::slotCursor as u32, slot as u32, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_move_item(id, &mv).await;
        assert_eq!(seen(&mut s, slot), Some(OTHER));
        for item in [SWORD, OTHER] {
            let q = format!(
                "SELECT (SELECT COUNT(*) FROM {} WHERE item_id = {item}) \
                 + (SELECT COUNT(*) FROM {} WHERE item_id = {item})",
                db.t("inventory"),
                db.t("sharedbank")
            );
            let r = db.raw(&q).await;
            let n: i64 = String::from_utf8_lossy(r[0][0].as_ref().unwrap())
                .parse()
                .unwrap();
            assert_eq!(n, 1, "item {item}");
        }
    })
    .await;
}

const REWARD: u32 = 9003;
type ArmAt = fn(&Faults, &str);

/// A sword handed to an NPC whose script takes it and pays an item and 5 platinum, with the database
/// cut as `arm` says: (swords saved, rewards saved, platinum saved). None without a database.
async fn hand_in_cut(cash: &'static str, arm: ArmAt) -> Option<(i64, i64, i64, i64)> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [("inventory", ""), ("character_currency", "")];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        let mut items = DbItems::default();
        for item_id in [SWORD, REWARD] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.NoDrop, d.NoRent) = (item_id, 1, 1);
            items.insert(d);
        }
        s.items.source = Box::new(items);
        let t = crate::npc_types::NpcType {
            npc_id: 100,
            name: "Taker".into(),
            max_hp: 100,
            current_hp: 100,
            level: 5,
            ..Default::default()
        };
        let mut npc = crate::npc::Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
        npc.id = 500;
        s.entity.npcs.insert(500, Box::new(npc));
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zz_handin_{}_{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("guildhall")).unwrap();
        std::fs::write(
            dir.join("guildhall").join("Taker.lua"),
            format!(
                "function event_trade(e)
                   e.self:CheckHandin(e.other, {{}}, {{platinum = 3, [{SWORD}] = 1}}, {{e.trade.item1}})
                   e.other:SummonItem({REWARD})
                   {cash}
                 end"
            ),
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir],
            vec![],
            "guildhall",
            0,
            vec![],
            Default::default(),
            (1, 0, "Test".into()),
            None,
        ));
        let c = s.cl(id).unwrap();
        (c.currency_loaded, c.level, c.pp.platinum) = (true, 5, 10);
        // not through the proxy: the statement would be prepared there, and its text not sent again
        db.save_character_currency(CID, &mut s.entity.clients[&id].pp.clone())
            .await;
        let mut req = 500u32.to_le_bytes().to_vec();
        req.extend(u32::from(id).to_le_bytes());
        s.handle_trade_request(id, &req).await;
        let item = s.get_item(SWORD).unwrap();
        let sword = crate::item_instance::ItemInstance::create_base(item, 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(3000, sword);
        s.inv_save(id, Save::Slot(3000)).await;
        // 3 platinum from the purse into the NPC's window
        let coin: Vec<u8> = [1i32, 3, 3, 3, 3]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_move_coin(id, &coin).await;

        let money = db.t("character_currency");
        arm(&faults, &money);
        s.handle_trade_accept_click(id, &[]).await;
        faults.down.store(false, Ordering::SeqCst);

        let n = async |q: String| -> i64 {
            let r = db.raw(&q).await;
            String::from_utf8_lossy(r[0][0].as_ref().unwrap())
                .parse()
                .unwrap()
        };
        let inv = db.t("inventory");
        *out.lock().unwrap() = Some((
            count(&db, "inventory").await,
            n(format!(
                "SELECT COUNT(*) FROM {inv} WHERE item_id = {REWARD}"
            ))
            .await,
            n(format!("SELECT platinum FROM {money} WHERE id = {CID}")).await,
            n(format!(
                "SELECT platinum_cursor FROM {money} WHERE id = {CID}"
            ))
            .await,
        ));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_hand_in_cut_anywhere_keeps_the_item_or_gives_the_reward() {
    let done = (0, 1, 12, 0);
    // the offered coin stays the player's, saved as coin on their cursor
    let not_done = (1, 0, 7, 3);
    let cuts: [(&str, ArmAt, _); 4] = [
        ("no cut", |_, _| {}, done),
        (
            "before the commit",
            |f, _| *f.cut_before.lock().unwrap() = Some("COMMIT"),
            not_done,
        ),
        (
            "the commit's reply",
            |f, _| f.lose_commit_reply.store(true, Ordering::SeqCst),
            done,
        ),
        (
            "the coin write",
            // the table's name is made at run time; "_currency" is in no other statement here
            |f, _| *f.cut_before.lock().unwrap() = Some("_currency"),
            not_done,
        ),
    ];
    for (what, arm, want) in cuts {
        if let Some(got) = hand_in_cut("e.other:GiveCash(0, 0, 0, 5)", arm).await {
            assert_eq!(got, want, "{what}");
        }
    }
    // a script that pays no coin: what it took still leaves the saved row
    if let Some(got) = hand_in_cut("", |_, _| {}).await {
        assert_eq!(got, (0, 1, 7, 0), "no coin in the reward");
    }
}

/// A script can cut another player's trade short while a hand-in's saves are held.
#[tokio::test]
async fn a_trade_return_leaves_the_held_saves_of_another_player() {
    let (mut s, id) = zone_on(&crate::itest::dead_db());
    let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    (other.character_id, other.items.loaded) = (CID + 1, true);
    let other = s.entity.add_client(other);
    let item = s.get_item(SWORD).unwrap();
    let sword = crate::item_instance::ItemInstance::create_base(item, 1, &mut s.items.serials);
    s.hold_pay(CID);
    s.inv_save(id, Save::Clear(3000)).await;
    s.return_trade_item(other, 3000, invslot::slotCursor, sword, false)
        .await;
    assert!(s.saves_held(CID));
    assert_eq!(s.take_held_saves(true).len(), 1);
}

/// One parcel to "Friend" (a sword, or the 5 platinum in the window) with the database cut as `arm` says:
/// (parcels written, what the sender still has saved: swords or platinum beyond the 10 never put in the
/// window, the sender was kicked). None without a database.
async fn parcel_send_cut(money: bool, arm: fn(&Faults), behind: bool) -> Option<(i64, i64, bool)> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [
        ("inventory", ""),
        ("character_currency", ""),
        ("character_data", ""),
        ("character_parcels", ""),
        ("character_parcels_containers", ""),
    ];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        // 99990: the item that stands for money in a parcel
        let mut items = DbItems::default();
        for item_id in [SWORD, 99990] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.NoDrop, d.NoRent) = (item_id, 1, 1);
            items.insert(d);
        }
        s.items.source = Box::new(items);
        db.raw_ok(&format!(
            "INSERT INTO {} (id, account_id, name) VALUES (8, 4, 'Friend')",
            db.t("character_data")
        ))
        .await
        .unwrap();
        let npc = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        // the purse as saved (10) and as in memory, 5 of it moved into the window: written directly, so
        // the statements are not prepared on the proxy's connections
        let sword = s.get_item(SWORD).unwrap();
        let sword = crate::item_instance::ItemInstance::create_base(sword, 1, &mut s.items.serials);
        let c = s.cl(id).unwrap();
        c.currency_loaded = true;
        c.pp.platinum = 10;
        let mut saved = c.pp.clone();
        db.save_character_currency(CID, &mut saved).await;
        if money {
            c.pp.platinum = 5;
            c.parcel.coin = [5, 0, 0, 0];
        } else {
            c.items.inv.put_item(invslot::GENERAL_BEGIN, sword.clone());
            let mut conn = db.conn().await.unwrap();
            db.save_inventory(&mut conn, CID, Some(&sword), invslot::GENERAL_BEGIN)
                .await
                .unwrap();
        }
        let mut p = vec![0u8; 220];
        p[0..4].copy_from_slice(&u32::from(npc).to_le_bytes());
        let (slot, quantity, flag) = if money {
            (u32::MAX, 5000u32, 1u32)
        } else {
            (invslot::GENERAL_BEGIN as u32, 1, 0)
        };
        p[4..8].copy_from_slice(&slot.to_le_bytes());
        p[8..12].copy_from_slice(&quantity.to_le_bytes());
        p[12..16].copy_from_slice(&flag.to_le_bytes());
        p[16..22].copy_from_slice(b"Friend");

        arm(&faults);
        if behind {
            // a save of the sender that is not done within the queue's patience
            s.writer = crate::writer::DbWriter::new(s.db.clone());
            s.writer
                .submit(CID, |_| {
                    tokio::time::sleep(std::time::Duration::from_secs(60))
                })
                .await;
        }
        s.handle_shop_send_parcel(id, &p).await;
        faults.down.store(false, Ordering::SeqCst);

        let parcels = db.t("character_parcels");
        let purse = db.t("character_currency");
        let n = async |q: String| -> i64 {
            let r = db.raw(&q).await;
            String::from_utf8_lossy(r[0][0].as_ref().unwrap())
                .parse()
                .unwrap()
        };
        let left = if money {
            n(format!("SELECT platinum FROM {purse} WHERE id = {CID}")).await - 5
        } else {
            count(&db, "inventory").await
        };
        *out.lock().unwrap() = Some((
            n(format!("SELECT COUNT(*) FROM {parcels} WHERE char_id = 8")).await,
            left,
            s.cl(id).unwrap().client_state == ClientState::Kicked,
        ));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_parcel_send_cut_anywhere_keeps_one_of_what_was_sent() {
    // what each save of the sender's side names
    let sender: [(bool, Arm); 2] = [
        (false, |f| *f.cut_before.lock().unwrap() = Some("inventory")),
        (true, |f| *f.cut_before.lock().unwrap() = Some("_currency")),
    ];
    for (money, cut_the_sender) in sender {
        let what = if money { 5 } else { 1 };
        // (parcels, what the sender keeps, kicked)
        let sent = (1, 0, false);
        let kept = (0, what, false);
        let cuts: [(&str, Arm, _); 5] = [
            ("no cut", |_| {}, sent),
            ("the sender's save", cut_the_sender, kept),
            ("before the commit", |f| arm(f, Cut::BeforeCommit), kept),
            ("the commit's reply", |f| arm(f, Cut::CommitReply), sent),
            (
                "the reply, and the database",
                |f| arm(f, Cut::CommitReplyAndGone),
                (1, 0, true),
            ),
        ];
        for (when, cut, want) in cuts {
            if let Some(got) = parcel_send_cut(money, cut, false).await {
                assert_eq!(got, want, "money {money}: {when}");
            }
        }
    }
}

#[tokio::test]
async fn a_parcel_is_not_sent_while_the_senders_saves_are_behind() {
    for (money, what) in [(false, 1), (true, 5)] {
        if let Some(got) = parcel_send_cut(money, |_| {}, true).await {
            assert_eq!(got, (0, what, false), "money {money}");
        }
    }
}

/// A parcel (a sword, or 5 platinum) retrieved with the database cut as `arm` says: (parcels still in the
/// mailbox, swords or platinum beyond the 10 the receiver has saved). A database that went away stays away,
/// so those are the rows a server killed then would leave. None without a database.
async fn parcel_retrieve_cut(money: bool, arm: fn(&Faults)) -> Option<(i64, i64)> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [
        ("inventory", ""),
        ("character_currency", ""),
        ("character_parcels", ""),
        ("character_parcels_containers", ""),
        ("character_evolving_items", ""),
    ];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        // the queue as a server runs it: it says what it could not save
        s.writer.set_sync(false);
        let mut items = DbItems::default();
        // 99990: the item that stands for money in a parcel
        for item_id in [SWORD, 99990] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.NoDrop, d.NoRent) = (item_id, 1, 1);
            items.insert(d);
        }
        s.items.source = Box::new(items);
        let npc = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        let parcel = eq_db_repos::tables::character_parcels::CharacterParcels {
            id: 1,
            char_id: CID,
            item_id: if money { 99990 } else { SWORD },
            quantity: if money { 5000 } else { 1 },
            ..Default::default()
        };
        // written directly, so the statements are not prepared on the proxy's connections
        let mut conn = db.conn().await.unwrap();
        db.repo::<eq_db_repos::tables::character_parcels::CharacterParcels>()
            .insert_one(&mut conn, parcel.clone())
            .await
            .unwrap();
        let c = s.cl(id).unwrap();
        c.currency_loaded = true;
        c.pp.platinum = 10;
        let mut saved = c.pp.clone();
        db.save_character_currency(CID, &mut saved).await;
        let mut p = Vec::new();
        for v in [u32::from(npc), 0, parcel.slot_id, parcel.item_id] {
            p.extend(v.to_le_bytes());
        }
        c.parcel.parcels.insert(parcel.slot_id, parcel);

        arm(&faults);
        s.handle_shop_retrieve_parcel(id, &p).await;
        if !faults.down.load(Ordering::SeqCst) {
            s.writer.hold_at(CID, "test").await.unwrap();
        }

        let n = async |q: String| -> i64 {
            let r = db.raw(&q).await;
            String::from_utf8_lossy(r[0][0].as_ref().unwrap())
                .parse()
                .unwrap()
        };
        let got = if money {
            let purse = db.t("character_currency");
            n(format!("SELECT platinum FROM {purse} WHERE id = {CID}")).await - 10
        } else {
            count(&db, "inventory").await
        };
        let parcels = db.t("character_parcels");
        *out.lock().unwrap() = Some((n(format!("SELECT COUNT(*) FROM {parcels}")).await, got));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_parcel_retrieve_cut_anywhere_keeps_one_of_what_was_in_it() {
    let receiver: [(bool, Arm); 2] = [
        (false, |f| *f.cut_before.lock().unwrap() = Some("inventory")),
        (true, |f| *f.cut_before.lock().unwrap() = Some("_currency")),
    ];
    for (money, cut_the_receiver) in receiver {
        let got = if money { 5 } else { 1 };
        let cuts: [(&str, Arm); 6] = [
            ("no cut", |_| {}),
            ("the receiver's save", cut_the_receiver),
            ("before the commit", |f| arm(f, Cut::BeforeCommit)),
            ("before the commit, and the database", |f| {
                arm(f, Cut::BeforeCommitAndGone)
            }),
            ("the commit's reply", |f| arm(f, Cut::CommitReply)),
            ("the reply, and the database", |f| {
                arm(f, Cut::CommitReplyAndGone)
            }),
        ];
        for (when, cut) in cuts {
            let Some((parcels, kept)) = parcel_retrieve_cut(money, cut).await else {
                return;
            };
            assert_eq!(parcels * got + kept, got, "money {money}: {when}");
            if when == "no cut" {
                assert_eq!(parcels, 0, "money {money}: {when}");
            }
        }
    }
}

/// A purchase the database refuses: neither the item nor the price is stored, also not by the saves that
/// follow, and the buyer is told and reads both anew; one who has left is not charged either.
#[tokio::test]
async fn a_refused_purchase_costs_nothing() {
    use crate::merchant::tests::{SELLER_TABLES, a_seller, coin_row, row};
    for leaves in [false, true] {
        with_scratch(SELLER_TABLES, move |db| async move {
            let (mut s, id, npc, _, _) = a_seller(&db, 1).await;
            s.merchants.permanent.insert(77, vec![row(1, |_| {})]);
            let t = db.t("inventory");
            db.raw_ok(&format!(
                "CREATE TRIGGER {t}_full BEFORE INSERT ON {t} FOR EACH ROW \
                 BEGIN IF NEW.character_id = 991003 THEN SIGNAL SQLSTATE '45000'; END IF; END"
            ))
            .await
            .unwrap();
            let buy = eq_rof2::structs::emu::Merchant_Sell_Struct {
                npcid: u32::from(npc),
                playerid: u32::from(id),
                itemslot: 1,
                unknown12: 0,
                quantity: 1,
                price: 0,
            };
            let purse = s.entity.clients[&id].get_carried_money();
            s.load_items(vec![1001]).await;
            s.handle_shop_player_buy(id, eq_rof2::pod::bytes(&buy))
                .await;
            assert!(s.entity.clients[&id].get_carried_money() < purse);
            s.client_save(id, if leaves { 2 } else { 1 }).await;
            if leaves {
                s.entity.clients.remove(&id);
            }
            s.finish_one().await;
            s.run_deferred().await;
            if !leaves {
                let c = &s.entity.clients[&id];
                assert_eq!(c.get_carried_money(), purse);
                assert_eq!(c.client_state, ClientState::Kicked);
                s.client_save(id, 2).await;
            }
            s.writer.hold_all().await.expect("the queue ran out");
            assert_eq!(coin_row(&db).await, 10_000, "charged for nothing");
            let items = db.raw(&format!("SELECT item_id FROM {t}")).await;
            assert_eq!(items.len(), 1, "only what the buyer had before");
        })
        .await;
    }
}

/// Two players swap a sword for a reward, and 3 platinum (of 10) for 5 (of 20), with the database cut
/// as `arm` says once the trade window is filled: what is saved then, and after both accepted. Each is
/// [platinum, swords, rewards] of the one player, then of the other. None without a database.
async fn player_trade_cut(arm: Arm) -> Option<([[i64; 3]; 2], [[i64; 3]; 2])> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [("inventory", ""), ("character_currency", "")];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, a) = zone_on(&db);
        let mut items = DbItems::default();
        for item_id in [SWORD, REWARD] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.NoDrop, d.NoRent, d.Size) = (item_id, 1, 1, 1);
            items.insert(d);
        }
        s.items.source = Box::new(items);
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.conn_state = ConnState::ClientConnectFinished;
        (other.character_id, other.items.loaded) = (CID + 1, true);
        other.name = b"Friend".to_vec();
        let b = s.entity.add_client(other);
        for (id, plat, item_id) in [(a, 10, SWORD), (b, 20, REWARD)] {
            let c = s.cl(id).unwrap();
            (c.currency_loaded, c.level, c.pp.platinum) = (true, 5, plat);
            let (cid, mut pp) = (c.character_id, c.pp.clone());
            db.save_character_currency(cid, &mut pp).await;
            let item = s.get_item(item_id).unwrap();
            let inst =
                crate::item_instance::ItemInstance::create_base(item, 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.put_item(23, inst);
            s.inv_save(id, Save::Slot(23)).await;
        }
        let pair = |x: u16, y: u16| [u32::from(x).to_le_bytes(), u32::from(y).to_le_bytes()].concat();
        s.handle_trade_request(a, &pair(b, a)).await;
        s.handle_trade_request_ack(b, &pair(a, b));
        for (id, plat) in [(a, 3), (b, 5)] {
            let cursor = u32::from(invslot::slotCursor as u16);
            for (from_slot, to_slot) in [(23, cursor), (cursor, 3000)] {
                let mut m = crate::inventory::MoveItem {
                    from_slot,
                    to_slot,
                    number_in_stack: 0,
                };
                assert!(s.swap_item(id, &mut m).await);
            }
            // from the purse to the trade window, platinum
            let coin: Vec<u8> = [1i32, 3, 3, 3, plat]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            s.handle_move_coin(id, &coin).await;
        }
        let saved = async || {
            let mut r = [[0; 3]; 2];
            for (i, cid) in [CID, CID + 1].into_iter().enumerate() {
                let (money, inv) = (db.t("character_currency"), db.t("inventory"));
                for (k, q) in [
                    format!("SELECT platinum + platinum_cursor FROM {money} WHERE id = {cid}"),
                    format!("SELECT COUNT(*) FROM {inv} WHERE character_id = {cid} AND item_id = {SWORD}"),
                    format!("SELECT COUNT(*) FROM {inv} WHERE character_id = {cid} AND item_id = {REWARD}"),
                ]
                .into_iter()
                .enumerate()
                {
                    let row = db.raw(&q).await;
                    r[i][k] = String::from_utf8_lossy(row[0][0].as_ref().unwrap())
                        .parse()
                        .unwrap();
                }
            }
            r
        };
        let open = saved().await;
        // from here the zone's connections are new ones: every statement is sent with its text
        s.db = through.clone();
        s.writer = crate::writer::DbWriter::new(through);
        s.writer.set_sync(true);
        arm(&faults);
        s.handle_trade_accept_click(a, &[]).await;
        s.handle_trade_accept_click(b, &[]).await;
        faults.down.store(false, Ordering::SeqCst);
        *out.lock().unwrap() = Some((open, saved().await));
    })
    .await;
    *seen.lock().unwrap()
}

#[tokio::test]
async fn a_player_trade_cut_anywhere_is_made_whole_or_not_at_all() {
    let not_done = [[10, 1, 0], [20, 0, 1]];
    let done = [[12, 0, 1], [18, 1, 0]];
    let cuts: [(&str, Arm, _); 5] = [
        ("no cut", |_| {}, done),
        (
            "gone at the first coin write",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("_currency");
            },
            not_done,
        ),
        (
            "gone at the first item write",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("_inventory");
            },
            not_done,
        ),
        (
            "gone before the commit",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("COMMIT");
            },
            not_done,
        ),
        (
            "gone after the commit, its reply lost",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                f.lose_commit_reply.store(true, Ordering::SeqCst);
            },
            done,
        ),
    ];
    for (what, arm, want) in cuts {
        if let Some((open, after)) = player_trade_cut(arm).await {
            assert_eq!(open, not_done, "{what}: with the window open");
            assert_eq!(after, want, "{what}");
        }
    }
}

/// One platinum paid to a character holding five, in a save that is never dropped as late, the purse row
/// saying `meanwhile` by the time it is written: the platinum on the row. None without a database.
async fn late_pay(meanwhile: u32, arm: fn(&Faults)) -> Option<i64> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [("character_currency", ""), ("data_buckets", "")];
    with_scratch(&tables, move |db| async move {
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&through);
        s.writer.set_sync(false);
        let table = db.t("character_currency");
        db.raw_ok(&format!(
            "INSERT INTO {table} (id, platinum) VALUES ({CID}, {meanwhile})"
        ))
        .await
        .unwrap();
        s.cl(id).unwrap().pp.platinum = 5;
        let before = s.cl(id).unwrap().purse();
        s.hold_pay(CID);
        s.cl(id).unwrap().pp.platinum += 1;
        s.hold_coin_change(id, before);
        s.items.moving = true;
        arm(&faults);
        s.commit_pay(CID).await;
        s.writer.flush(CID).await.unwrap();
        let q = format!("SELECT platinum FROM {table} WHERE id = {CID}");
        let row = db.raw(&q).await;
        let row = String::from_utf8_lossy(row[0][0].as_ref().unwrap())
            .parse()
            .unwrap();
        *out.lock().unwrap() = Some(row);
    })
    .await;
    *seen.lock().unwrap()
}

/// The row was spent from after the save was queued: the pay is added to what is there.
#[tokio::test]
async fn a_late_pay_does_not_bring_spent_coin_back() {
    if let Some(row) = late_pay(2, |_| {}).await {
        assert_eq!(row, 3);
    }
}

#[tokio::test]
async fn a_pay_whose_commit_reply_is_lost_is_paid_once() {
    if let Some(row) = late_pay(5, |f| arm(f, Cut::CommitReply)).await {
        assert_eq!(row, 6);
    }
}

/// An item looted from a player's corpse is in the corpse's row or in the looter's inventory, never in
/// both or neither: a server killed or a database cut at any point leaves it on one of them.
#[tokio::test]
async fn an_item_looted_from_a_corpse_moves_whole_or_not_at_all() {
    let (not_done, done) = ((1, 0), (0, 1));
    let cuts: [(&str, Arm, _); 4] = [
        ("no cut", |_| {}, done),
        (
            "gone at the corpse's row",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("_character_corpse_items");
            },
            not_done,
        ),
        (
            "gone before the commit",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                *f.cut_before.lock().unwrap() = Some("COMMIT");
            },
            not_done,
        ),
        (
            "gone after the commit, its reply lost",
            |f| {
                f.down_after_loss.store(true, Ordering::SeqCst);
                f.lose_commit_reply.store(true, Ordering::SeqCst);
            },
            done,
        ),
    ];
    // another's corpse, and the looter's own
    for owner in [8, CID] {
        for (what, arm, want) in cuts {
            if let Some((held, after)) = corpse_item_cut(owner, true, arm).await {
                assert_eq!(held, not_done, "{owner}, {what}: with the queue held");
                assert_eq!(after, want, "{owner}, {what}");
            }
        }
        // an inventory that never loaded is not saved: the item stays on the corpse
        if let Some((_, after)) = corpse_item_cut(owner, false, |_| {}).await {
            assert_eq!(after, not_done, "{owner}, inventory not loaded");
        }
    }
}

/// `corpse_coin_cut` for a sword on the corpse: how many the corpse's rows and the looter's inventory
/// hold while the looter's queue is held, and after. None without a database.
async fn corpse_item_cut(owner: u32, loaded: bool, arm: Arm) -> Option<((i64, i64), (i64, i64))> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let out = seen.clone();
    let tables = [
        ("character_corpses", ""),
        ("character_corpse_items", ""),
        ("character_data", "id = 0"),
        ("inventory", "character_id = 0"),
    ];
    with_scratch(&tables, move |db| async move {
        let (corpses, items) = (db.t("character_corpses"), db.t("character_corpse_items"));
        db.raw_ok(&format!(
            "INSERT INTO {corpses} (id, charid, charname, time_of_death) VALUES (1, {owner}, 'Dead', NOW())"
        ))
        .await
        .unwrap();
        db.raw_ok(&format!(
            "INSERT INTO {items} (corpse_id, equip_slot, item_id, charges) VALUES (1, 23, {SWORD}, 1)"
        ))
        .await
        .unwrap();
        let (through, faults) = db_through_proxy(&db).await;
        let (mut s, id) = zone_on(&db);
        s.db = through.clone();
        s.writer = crate::writer::DbWriter::new(through);
        let row = {
            let mut conn = db.conn().await.unwrap();
            db.repo::<eq_db_repos::tables::character_corpses::CharacterCorpses>()
                .find_one(&mut conn, 1)
                .await
                .unwrap()
        };
        let mut corpse = s.corpse_from_row(&row).await.expect("the corpse");
        // a PVP kill: all of it may be looted
        corpse.loot.player_kill_item = -1;
        let corpse = s.add_player_corpse(corpse, None);
        let app = [corpse as u8, (corpse >> 8) as u8, 0, 0];
        s.make_loot_request_packets(id, corpse, &app).await;
        let lootslot = s.entity.corpses[&corpse].loot.items[0].lootslot;
        // past the loot cooldown
        crate::timer::set_for_test(1000);
        s.cl(id).unwrap().items.loaded = loaded;
        // the looter's queue is held: the server could be killed now
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = open.clone();
        s.writer
            .submit_always(CID, move |_| {
                let gate = gate.clone();
                async move {
                    while !gate.load(Ordering::SeqCst) {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                }
            })
            .await;
        let mut p = [0u8; 16];
        p[..2].copy_from_slice(&corpse.to_le_bytes());
        p[8..10].copy_from_slice(&lootslot.to_le_bytes());
        s.handle_loot_item(id, &p).await;
        let both = async || (count(&db, "character_corpse_items").await, count(&db, "inventory").await);
        let held: (i64, i64) = both().await;
        arm(&faults);
        open.store(true, Ordering::SeqCst);
        // nothing more gets through once the database was cut
        for _ in 0..300 {
            if faults.down.load(Ordering::SeqCst) || s.writer.flush_at(CID, "test").await.is_ok() {
                break;
            }
        }
        *out.lock().unwrap() = Some((held, both().await));
    })
    .await;
    *seen.lock().unwrap()
}
