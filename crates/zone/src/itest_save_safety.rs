//! Saves against a database that drops the connection at chosen points: whatever happens, an item or a
//! coin is in one place. The faults are [`crate::itest::Faults`].

use std::sync::atomic::Ordering;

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

async fn count(db: &Db, table: &str) -> i64 {
    let r = db
        .raw(&format!(
            "SELECT COUNT(*) FROM {} WHERE item_id = {SWORD}",
            db.t(table)
        ))
        .await;
    String::from_utf8_lossy(r[0][0].as_ref().unwrap())
        .parse()
        .unwrap()
}

fn holds(s: &mut Server, id: u16) -> bool {
    let c = s.cl(id).unwrap();
    c.items.inv.get(invslot::slotCursor).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// the COMMIT never reaches the server
    BeforeCommit,
    /// the server commits, the reply is lost
    CommitReply,
    /// as `CommitReply`, and the server cannot be reached to ask what happened
    CommitReplyAndGone,
}

fn arm(f: &Faults, cut: Cut) {
    match cut {
        Cut::BeforeCommit => *f.cut_before.lock().unwrap() = Some("COMMIT"),
        Cut::CommitReply => f.lose_commit_reply.store(true, Ordering::SeqCst),
        Cut::CommitReplyAndGone => {
            f.down_after_loss.store(true, Ordering::SeqCst);
            f.lose_commit_reply.store(true, Ordering::SeqCst);
        }
    }
}

/// One guild bank deposit or withdrawal of a sword with the connection cut as `cut`, then a later save of the
/// cursor from memory: (the sword in the bank, the sword on the saved cursor).
async fn guild_bank_cut(deposit: bool, cut: Cut) -> (i64, i64) {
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
            assert_eq!(holds(&mut s, id), count(&db, "inventory").await == 1);
        }
        s.inv_save(id, Save::Cursor).await;
        *out.lock().unwrap() = (count(&db, "guild_bank").await, count(&db, "inventory").await);
    })
    .await;
    let r = *seen.lock().unwrap();
    r
}

/// (bank, cursor) after the cut; (-1, -1) is "no database", as the other database tests skip.
#[tokio::test]
async fn a_guild_bank_deposit_cut_at_commit_keeps_one_sword() {
    for (cut, want) in [
        (Cut::BeforeCommit, (0, 1)),
        (Cut::CommitReply, (1, 0)),
        (Cut::CommitReplyAndGone, (1, 0)),
    ] {
        let got = guild_bank_cut(true, cut).await;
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
        let got = guild_bank_cut(false, cut).await;
        assert!(got == want || got == (-1, -1), "{cut:?}: {got:?}");
    }
}
