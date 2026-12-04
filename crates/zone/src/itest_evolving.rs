//! Evolving items on scratch `zz_rustevolve_*` tables: a worn item earns from a kill and evolves
//! into the next level (old row soft deleted, new row, the item on the cursor), the XP transfer
//! window answers and TRANSFER_XP swaps both items, an incompatible transfer changes nothing.

use eq_db_repos::tables::items_evolving_details::ItemsEvolvingDetails;
use eq_rof2::ops::OP_EvolveItem;
use mysql_async::prelude::Queryable;

use crate::Server;
use crate::db::Db;
use crate::evolving_items::{KillInfo, load_cache};
use crate::item_instance::ItemInstance;
use crate::itest::*;

const P: Scratch = Scratch("zz_rustevolve_");
const CID: u32 = 99;

/// (item id, evolving group, level)
const ITEMS: &[(u32, u32, u32)] = &[
    (9100001, 9100, 1),
    (9100002, 9100, 2),
    (9100101, 9101, 1),
    (9100102, 9101, 2),
    (9100201, 9102, 1),
];

fn det(item_id: u32, evo: u32, lvl: u32, ty: u32, req: i64) -> ItemsEvolvingDetails {
    ItemsEvolvingDetails {
        id: item_id,
        item_evo_id: evo,
        item_evolve_level: lvl,
        item_id,
        r#type: ty,
        sub_type: "0".into(),
        required_amount: req,
    }
}

fn cache() {
    load_cache(vec![
        det(9100001, 9100, 1, 1, 1000),
        det(9100002, 9100, 2, 1, 2000),
        det(9100101, 9101, 1, 1, 100),
        det(9100102, 9101, 2, 1, 200),
        det(9100201, 9102, 1, 2, 5),
    ]);
}

async fn fixture(db: &Db) -> (Server, u16) {
    {
        let mut c = db.conn().await.unwrap();
        for (id, evo, lvl) in ITEMS {
            c.query_drop(format!(
                "INSERT INTO {P}items (id, Name, idfile, evoitem, evoid, evolvinglevel, evomax) VALUES ({id}, 'Evolver {id}', 'IT63', 1, {evo}, {lvl}, 2)"
            ))
            .await
            .unwrap();
        }
    }
    crate::timer::set_for_test(0);
    cache();
    let (mut s, _rx) = server(0, db.clone(), vec![]);
    s.items.source = Box::new(crate::item_data::DbItems::default());
    let mut c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    c.character_id = CID;
    c.items.loaded = true;
    let id = s.entity.add_client(c);
    (s, id)
}

async fn put(s: &mut Server, id: u16, item: u32, slot: i16, amount: u64) {
    s.load_items(vec![item]).await;
    let d = s.get_item(item).unwrap();
    let mut inst = ItemInstance::create_base(d, 0, &mut s.items.serials);
    inst.evolving.current_amount = amount;
    assert!(s.put_item_in_inventory(id, slot, inst, false).await);
}

/// (item_id, deleted) of the character's rows
async fn evo_rows(db: &Db) -> Vec<(u32, bool)> {
    let mut c = db.conn().await.unwrap();
    c.query(format!(
        "SELECT item_id, deleted_at IS NOT NULL FROM {P}character_evolving_items ORDER BY id"
    ))
    .await
    .unwrap()
}

fn unique_ids(s: &mut Server, id: u16, slots: [i16; 2]) -> Vec<u8> {
    let inv = &s.cl(id).unwrap().items.inv;
    let mut d = vec![0u8; 24];
    d[8..16].copy_from_slice(&inv.get(slots[0]).unwrap().evolving.id.to_le_bytes());
    d[16..24].copy_from_slice(&inv.get(slots[1]).unwrap().evolving.id.to_le_bytes());
    d
}

const TABLES: [(&str, &str); 4] = [
    ("items", ""),
    ("inventory", ""),
    ("character_item_recast", ""),
    ("character_evolving_items", ""),
];

#[tokio::test]
async fn a_kill_evolves_a_worn_item() {
    with_scratch_at(P, &TABLES, |db| async move {
        let (mut s, id) = fixture(&db).await;
        put(&mut s, id, 9100001, 13, 0).await;
        assert_eq!(evo_rows(&db).await, vec![(9100001, false)]);
        {
            let i = s.cl(id).unwrap().items.inv.worn.get_mut(&13).unwrap();
            assert!(i.evolving.id != 0 && i.evolving.equipped);
            assert_eq!(i.evolving.final_item_id, 9100002);
            i.evolving.activated = true;
        }
        let kill = Some(KillInfo {
            race: 1,
            level: 10,
            zone_id: 2,
        });
        // the equip delay (30s) has not passed: nothing is earned
        s.process_evolving_item(id, 1_000_000, kill).await;
        assert_eq!(
            s.cl(id)
                .unwrap()
                .items
                .inv
                .get(13)
                .unwrap()
                .evolving
                .current_amount,
            0
        );
        crate::timer::set_for_test(31_000);
        // 0.1% of 500000 = 500: half way
        s.process_evolving_item(id, 500_000, kill).await;
        let i = s.cl(id).unwrap().items.inv.get(13).unwrap().clone();
        assert_eq!(
            (i.evolving.current_amount, i.evolving.progression),
            (500, 50.0)
        );
        let upd = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|o| o.0 == OP_EvolveItem)
            .count();
        assert_eq!(upd, 1);
        // the other half: the item becomes the next level on the cursor
        s.process_evolving_item(id, 500_000, kill).await;
        let c = s.cl(id).unwrap();
        assert!(c.items.inv.get(13).is_none());
        assert_eq!(c.items.inv.cursor_item().unwrap().id(), 9100002);
        assert_eq!(evo_rows(&db).await, vec![(9100001, true), (9100002, false)]);
    })
    .await;
}

#[tokio::test]
async fn a_kill_count_item_needs_a_mob() {
    with_scratch_at(P, &TABLES, |db| async move {
        let (mut s, id) = fixture(&db).await;
        put(&mut s, id, 9100201, 13, 0).await;
        s.cl(id)
            .unwrap()
            .items
            .inv
            .worn
            .get_mut(&13)
            .unwrap()
            .evolving
            .activated = true;
        crate::timer::set_for_test(31_000);
        // NUMBER_OF_KILLS counts every kill, but a quest gain has no mob
        s.process_evolving_item(id, 10, None).await;
        assert_eq!(
            s.cl(id)
                .unwrap()
                .items
                .inv
                .get(13)
                .unwrap()
                .evolving
                .current_amount,
            0
        );
        let kill = Some(KillInfo {
            race: 1,
            level: 10,
            zone_id: 2,
        });
        s.process_evolving_item(id, 10, kill).await;
        assert_eq!(
            s.cl(id)
                .unwrap()
                .items
                .inv
                .get(13)
                .unwrap()
                .evolving
                .current_amount,
            1
        );
    })
    .await;
}

#[tokio::test]
async fn transfer_xp_swaps_both_items() {
    with_scratch_at(P, &TABLES, |db| async move {
        let (mut s, id) = fixture(&db).await;
        // from: level 2 with 50 (150 earned), to: level 1 with nothing
        put(&mut s, id, 9100102, 23, 50).await;
        put(&mut s, id, 9100101, 24, 0).await;
        let req = unique_ids(&mut s, id, [23, 24]);
        let mut win = req.clone();
        win[0] = 2;
        s.handle_evolve_item(id, &win).await;
        let out = s.cl(id).unwrap().outbox.clone();
        let reply = out.iter().find(|o| o.0 == OP_EvolveItem).unwrap();
        assert_eq!(&reply.1[0..4], &2u32.to_le_bytes());
        // the window is an answer only
        assert!(s.cl(id).unwrap().items.inv.get(23).is_some());
        let mut go = req.clone();
        go[0] = 3;
        s.handle_evolve_item(id, &go).await;
        let c = s.cl(id).unwrap();
        assert!(c.items.inv.get(23).is_none() && c.items.inv.get(24).is_none());
        let cur: Vec<(u32, u64)> = c
            .items
            .inv
            .cursor
            .iter()
            .map(|i| (i.id(), i.evolving.current_amount))
            .collect();
        // the from item restarts at level 1, the to item takes the xp: 100 fills level 1, 50 is left
        assert_eq!(cur, vec![(9100101, 0), (9100102, 50)]);
        let rows = evo_rows(&db).await;
        assert_eq!(rows.iter().filter(|r| r.1).count(), 2);
        assert_eq!(rows.len(), 4);
    })
    .await;
}

#[tokio::test]
async fn an_incompatible_transfer_changes_nothing() {
    with_scratch_at(P, &TABLES, |db| async move {
        let (mut s, id) = fixture(&db).await;
        // type 1 (exp) to type 2 (kills)
        put(&mut s, id, 9100102, 23, 50).await;
        put(&mut s, id, 9100201, 24, 0).await;
        let mut go = unique_ids(&mut s, id, [23, 24]);
        go[0] = 3;
        s.handle_evolve_item(id, &go).await;
        let c = s.cl(id).unwrap();
        assert!(c.items.inv.get(23).is_some() && c.items.inv.get(24).is_some());
        assert!(c.items.inv.cursor.is_empty());
        assert_eq!(evo_rows(&db).await.iter().filter(|r| r.1).count(), 0);
    })
    .await;
}

/// `ItemInstance::TransferOwnership` after a trade: the item's row moves to the receiver's
/// character id (and is undeleted); a plain item changes nothing.
#[tokio::test]
async fn a_traded_evolving_item_changes_its_owner_row() {
    with_scratch_at(P, &TABLES, |db| async move {
        let (mut s, id) = fixture(&db).await;
        put(&mut s, id, 9100001, 23, 10).await;
        let mut c = crate::client::Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        c.character_id = CID + 1;
        let other = s.entity.add_client(c);
        let inst = s.cl(id).unwrap().items.inv.get(23).unwrap().clone();
        assert_ne!(inst.evolving.id, 0);
        s.evolve_transfer_ownership(&inst, other).await;
        let mut conn = db.conn().await.unwrap();
        let owners: Vec<u32> = conn
            .query(format!(
                "SELECT character_id FROM {P}character_evolving_items WHERE id = {}",
                inst.evolving.id
            ))
            .await
            .unwrap();
        assert_eq!(owners, vec![CID + 1]);
    })
    .await;
}
