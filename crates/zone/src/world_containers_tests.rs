//! World tradeskill containers: opening, putting items in and out, closing, two users, the combine.
use crate::Server;
use crate::client::{Client, ClientState};
use crate::doors::Object;
use crate::inventory::MoveItem;
use crate::inventory_profile::invslot;
use crate::item_instance::ItemInstance;
use eq_rof2::ops::{
    OP_ClearObject, OP_ClickObjectAction, OP_ClientReady, OP_ItemPacket, OP_TradeSkillCombine,
};

const FLOUR: u32 = 2002;
const BREAD: u32 = 2004;

fn client(s: &mut Server, character: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    c.character_id = character;
    c.client_state = ClientState::Connected;
    c.items.loaded = true;
    s.entity.add_client(c)
}

/// A server with one client, a forge (type 15, object table id 7) and two items (flour stacks to 20).
fn setup() -> (Server, u16, u16) {
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut src = crate::item_data::DbItems::default();
    for (id, stack) in [(FLOUR, 20u8), (BREAD, 0)] {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Stackable = u8::from(stack > 0);
        d.StackSize = stack as _;
        src.insert(d);
    }
    s.items.source = Box::new(src);
    let id = client(&mut s, 9);
    let mut o = Object::blank(eq_rof2::pod::zeroed(), 15);
    o.db_id = 7;
    o.display_name = "Forge".into();
    o.item = Some(s.new_world_container());
    let oid = s.add_object(o, false);
    (s, id, oid)
}

fn make(s: &mut Server, item: u32, charges: i16) -> ItemInstance {
    ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials)
}

fn click(id: u16, oid: u16) -> Vec<u8> {
    let mut b = u32::from(oid).to_le_bytes().to_vec();
    b.extend(u32::from(id).to_le_bytes());
    b
}

/// The packets of one opcode the client was sent since the last call.
fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    let (hit, rest): (Vec<_>, Vec<_>) = c.outbox.drain(..).partition(|(o, _)| *o == op);
    c.outbox = rest;
    hit.into_iter().map(|(_, b)| b).collect()
}

async fn mv(s: &mut Server, id: u16, from: i16, to: i16) -> bool {
    let mut m = MoveItem {
        from_slot: from as u32,
        to_slot: to as u32,
        number_in_stack: 0,
    };
    s.swap_item(id, &mut m).await
}

fn on_cursor(s: &mut Server, id: u16, it: ItemInstance) {
    let inv = &mut s.cl(id).unwrap().items.inv;
    inv.pop_item(invslot::slotCursor);
    inv.put_item(invslot::slotCursor, it);
}

#[tokio::test]
async fn a_click_opens_the_container_and_registers_it_for_the_client() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    assert_eq!(out(&mut s, id, OP_ClickObjectAction).len(), 1);
    assert_eq!(out(&mut s, id, OP_ClientReady).len(), 1);
    let w = &s.tradeskills.objects[&id];
    assert_eq!((w.id, w.c_type, w.entity), (7, 15, oid));
    assert!(s.world_inst(id).unwrap().is_class_bag());
    // the same client clicking again changes nothing
    s.handle_click_object(id, &click(id, oid)).await;
    assert_eq!(s.entity.objects[&oid].user, Some(id));
}

#[tokio::test]
async fn items_go_in_and_out_and_close_returns_what_is_left() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    for (item, slot) in [(FLOUR, 4000), (FLOUR, 4001), (BREAD, 4002)] {
        let it = make(&mut s, item, 1);
        on_cursor(&mut s, id, it);
        assert!(mv(&mut s, id, invslot::slotCursor, slot).await);
        assert!(
            s.cl(id)
                .unwrap()
                .items
                .inv
                .get(invslot::slotCursor)
                .is_none()
        );
    }
    let ids: Vec<u32> = (0..3)
        .map(|i| s.world_inst(id).unwrap().get(i).unwrap().id())
        .collect();
    assert_eq!(ids, [FLOUR, FLOUR, BREAD]);
    // the bread comes out into a general slot
    assert!(mv(&mut s, id, 4002, 23).await);
    assert_eq!(s.cl(id).unwrap().items.inv.get(23).unwrap().id(), BREAD);
    assert!(s.world_inst(id).unwrap().get(2).is_none());
    // closing gives the flour back and frees the object
    out(&mut s, id, OP_ItemPacket);
    s.handle_click_object_action(id, &[]).await;
    // object.cpp:452: a ClearObject_Struct is 8 bytes; and Close() returns the items with `MoveItemToInventory(inst,
    // true)`: the client is sent the slot each flour went to (found by the item differential)
    assert_eq!(
        out(&mut s, id, OP_ClearObject),
        vec![vec![1, 0, 0, 0, 0, 0, 0, 0]]
    );
    assert_eq!(
        out(&mut s, id, OP_ItemPacket).len(),
        2,
        "one free slot taken, one stack grown"
    );
    assert_eq!(s.entity.objects[&oid].user, None);
    assert!(
        s.entity.objects[&oid]
            .item
            .as_ref()
            .unwrap()
            .contents
            .is_empty()
    );
    assert!(!s.tradeskills.objects.contains_key(&id));
    let inv = &s.cl(id).unwrap().items.inv;
    let flour: i16 = (22..=33)
        .filter_map(|i| inv.get(i).filter(|x| x.id() == FLOUR))
        .map(|x| x.charges)
        .sum();
    assert_eq!(flour, 2, "both flour are back in the inventory (stacked)");
}

#[tokio::test]
async fn a_stack_on_a_stack_fills_it_and_a_different_item_swaps() {
    let (mut s, id, _) = setup();
    let oid = s.entity.objects.keys().copied().next().unwrap();
    s.handle_click_object(id, &click(id, oid)).await;
    let a = make(&mut s, FLOUR, 15);
    on_cursor(&mut s, id, a);
    assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
    // 10 more on 15 of 20: 5 fit, 5 stay on the cursor
    let b = make(&mut s, FLOUR, 10);
    on_cursor(&mut s, id, b);
    assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
    assert_eq!(s.world_inst(id).unwrap().get(0).unwrap().charges, 20);
    let cur = s
        .cl(id)
        .unwrap()
        .items
        .inv
        .get(invslot::slotCursor)
        .unwrap();
    assert_eq!(cur.charges, 5);
    // bread on top of the flour: they trade places
    let c = make(&mut s, BREAD, 1);
    on_cursor(&mut s, id, c);
    assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
    assert_eq!(s.world_inst(id).unwrap().get(0).unwrap().id(), BREAD);
    let cur = s
        .cl(id)
        .unwrap()
        .items
        .inv
        .get(invslot::slotCursor)
        .unwrap();
    assert_eq!(cur.id(), FLOUR);
}

#[tokio::test]
async fn a_second_client_is_told_it_is_busy_and_a_new_user_finds_it_emptied() {
    let (mut s, a, oid) = setup();
    let b = client(&mut s, 10);
    s.handle_click_object(a, &click(a, oid)).await;
    let it = make(&mut s, FLOUR, 1);
    s.entity
        .objects
        .get_mut(&oid)
        .unwrap()
        .item
        .as_mut()
        .unwrap()
        .put(3, it);
    s.handle_click_object(b, &click(b, oid)).await;
    let act = out(&mut s, b, OP_ClickObjectAction).remove(0);
    assert_eq!(act[8..12], 0u32.to_le_bytes(), "open = 0");
    assert_eq!(act[4..8], u32::MAX.to_le_bytes(), "drop id");
    assert!(!s.tradeskills.objects.contains_key(&b));
    assert_eq!(s.entity.objects[&oid].user, Some(a));
    // a closes (the flour goes back to it), b opens: nothing left to show
    s.handle_click_object_action(a, &[]).await;
    assert_eq!(s.entity.objects[&oid].last_user, Some(a));
    s.handle_click_object(b, &click(b, oid)).await;
    assert_eq!(s.entity.objects[&oid].user, Some(b));
    assert!(out(&mut s, b, OP_ItemPacket).is_empty());
}

#[tokio::test]
async fn contents_left_by_another_user_are_cleared_on_opening_and_shown_to_the_same_user() {
    let (mut s, a, oid) = setup();
    let it = make(&mut s, FLOUR, 1);
    s.entity
        .objects
        .get_mut(&oid)
        .unwrap()
        .item
        .as_mut()
        .unwrap()
        .put(0, it);
    // the first user is not the last one: ClearByFlags(byFlagSet, byFlagSet) clears it all (kept)
    s.handle_click_object(a, &click(a, oid)).await;
    assert!(s.world_inst(a).unwrap().contents.is_empty());
    // the same user opening it again sees what is left
    let it = make(&mut s, BREAD, 1);
    s.entity
        .objects
        .get_mut(&oid)
        .unwrap()
        .item
        .as_mut()
        .unwrap()
        .put(1, it);
    s.entity.objects.get_mut(&oid).unwrap().user = None;
    out(&mut s, a, OP_ItemPacket);
    s.tradeskills.objects.remove(&a);
    s.entity.objects.get_mut(&oid).unwrap().last_user = Some(a);
    s.handle_click_object(a, &click(a, oid)).await;
    let p = out(&mut s, a, OP_ItemPacket);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0][..4], 0x6Bi32.to_le_bytes(), "ItemPacketWorldContainer");
}

#[tokio::test]
async fn a_combine_in_the_world_container_finds_the_container() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    s.handle_combine(id, invslot::SLOT_TRADESKILL_EXPERIMENT_COMBINE)
        .await;
    // the empty forge has no recipe; the old answer was "Server is not aware of the tradeskill container"
    let c = s.cl(id).unwrap();
    assert!(c.outbox.iter().any(|(op, _)| *op == OP_TradeSkillCombine));
    assert!(!c.outbox.iter().any(|(_, b)| {
        String::from_utf8_lossy(b).contains("not aware of the tradeskill container")
    }));
}

#[tokio::test]
async fn a_client_that_leaves_frees_the_container() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    s.remove_entity(id, None);
    assert_eq!(s.entity.objects[&oid].user, None);
    assert!(s.tradeskills.objects.is_empty());
}

/// Client::~Client and a zone change close the container: what was left in it goes back to the one who leaves,
/// and is not left for the next opener's click to clear.
#[tokio::test]
async fn leaving_the_zone_takes_the_items_out_of_the_container() {
    for destroy in [false, true] {
        let (mut s, id, oid) = setup();
        s.handle_click_object(id, &click(id, oid)).await;
        let it = make(&mut s, BREAD, 1);
        on_cursor(&mut s, id, it);
        assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
        if destroy {
            s.client_destroy(id).await;
        } else {
            s.handle_zone_change(id, &[]).await;
            assert!(
                s.cl(id)
                    .unwrap()
                    .items
                    .inv
                    .top_items()
                    .any(|(_, i)| i.item.ID == BREAD),
                "back in the inventory"
            );
        }
        assert!(
            s.entity.objects[&oid]
                .item
                .as_ref()
                .unwrap()
                .contents
                .is_empty(),
            "destroy {destroy}"
        );
    }
}

/// The forge is open with one bread in it.
async fn bread_in_the_forge() -> (Server, u16, u16) {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    let it = make(&mut s, BREAD, 1);
    on_cursor(&mut s, id, it);
    assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
    (s, id, oid)
}

fn breads(s: &Server, id: u16) -> usize {
    let inv = &s.entity.clients[&id].items.inv;
    let carried = inv
        .top_items()
        .filter(|(slot, _)| *slot != invslot::slotCursor)
        .map(|(_, i)| i);
    carried
        .chain(&inv.cursor)
        .filter(|i| i.item.ID == BREAD)
        .count()
}

/// OP_Logout ends a camp: the container is closed before the save the reply waits for.
#[tokio::test]
async fn a_logout_takes_the_items_out_of_the_container_before_the_reply() {
    let (mut s, id, _oid) = bread_in_the_forge().await;
    s.handle_packet(id, eq_rof2::ops::OP_Logout, &[]).await;
    assert_eq!(breads(&s, id), 1);
}

/// Closing twice gives back one copy (a zone change and then the removal of the client).
#[tokio::test]
async fn a_container_gives_its_items_back_once() {
    let (mut s, id, oid) = bread_in_the_forge().await;
    s.handle_zone_change(id, &[]).await;
    s.handle_zone_change(id, &[]).await;
    s.close_object_of(id).await;
    assert_eq!(breads(&s, id), 1);
    s.client_destroy(id).await;
    assert!(
        s.entity.objects[&oid]
            .item
            .as_ref()
            .unwrap()
            .contents
            .is_empty()
    );
}

/// A death does not close the container (Client::Death does not): it stays the client's under its new id, and
/// its close, at the latest the one of leaving the zone, gives the items back.
#[tokio::test]
async fn a_death_keeps_the_container_with_the_client() {
    let (mut s, id, oid) = bread_in_the_forge().await;
    s.rules.set("Character:LeaveNakedCorpses", "true");
    {
        let c = s.cl(id).unwrap();
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.current_hp = 5;
    }
    let npc = s.add_npc(crate::npc::Npc::new(
        std::sync::Arc::new(crate::npc_types::NpcType::default()),
        0,
        [0.0; 4],
        None,
    ));
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 1000,
        ..Default::default()
    };
    s.apply_melee_damage(npc, id, &hit).await;
    let new = *s.entity.clients.keys().next().unwrap();
    assert_ne!(new, id, "the corpse took the old id");
    assert_eq!(s.entity.objects[&oid].user, Some(new));
    s.close_object_of(new).await;
    assert_eq!(breads(&s, new), 1);
}

/// The kick of a zone shutdown closes the container before the last save.
#[tokio::test]
async fn a_shutdown_takes_the_items_out_of_the_container() {
    let (mut s, id, _oid) = bread_in_the_forge().await;
    s.save_and_world_kick_all().await;
    assert_eq!(breads(&s, id), 1);
}

/// A login of the same character over the live session saves the old client: its container goes back first, so
/// the new session reads the item.
#[tokio::test]
async fn a_second_login_takes_the_items_out_of_the_old_container() {
    let (mut s, id, _oid) = bread_in_the_forge().await;
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone
        .as_mut()
        .unwrap()
        .client_auth_list
        .push(crate::zone::ClientAuth {
            charid: 9,
            charname: b"Cook".to_vec(),
            ..Default::default()
        });
    s.cl(id).unwrap().name = b"Cook".to_vec();
    let again = client(&mut s, 0);
    let mut d = vec![0u8; 68];
    d[4..8].copy_from_slice(b"Cook");
    s.connect_zone_entry(again, &d).await;
    assert_eq!(breads(&s, id), 1);
}

/// The items are not deleted from the container's rows when the save that takes them is given up: the client is
/// dropped and reads back what the database has.
#[tokio::test]
async fn a_lost_save_on_close_keeps_the_container_rows() {
    let (mut s, id, _oid) = bread_in_the_forge().await;
    s.writer.set_sync(false);
    let cid = s.cl(id).unwrap().character_id;
    let jobs = s.writer.submitted(cid);
    s.close_object_of(id).await;
    assert_eq!(s.cl(id).unwrap().client_state, ClientState::Kicked);
    // the inventory save only: no delete of the container's rows is queued
    assert_eq!(s.writer.submitted(cid) - jobs, 1);
}

/// Taking out: the container's row is not deleted when the inventory save is given up. Putting in: the inventory
/// does not let go when the container's row is given up. Either way the client is dropped to read back the database.
#[tokio::test]
async fn a_lost_save_on_a_container_move_leaves_the_other_side() {
    // (the jobs a move queues: a take the inventory save only, a put the container's two statements only)
    for (put, jobs) in [(false, 1), (true, 2)] {
        let (mut s, id, _oid) = bread_in_the_forge().await;
        if put {
            let it = make(&mut s, BREAD, 1);
            on_cursor(&mut s, id, it);
        }
        s.writer.set_sync(false);
        let cid = s.cl(id).unwrap().character_id;
        let before = s.writer.submitted(cid);
        let (from, to) = if put {
            (invslot::slotCursor, 4001)
        } else {
            (4000, invslot::slotCursor)
        };
        assert!(mv(&mut s, id, from, to).await);
        assert_eq!(
            s.cl(id).unwrap().client_state,
            ClientState::Kicked,
            "put {put}"
        );
        assert_eq!(s.writer.submitted(cid) - before, jobs, "put {put}");
    }
}
