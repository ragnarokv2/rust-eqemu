//! World tradeskill containers: opening, putting items in and out, closing, two users, the combine.
use crate::Server;
use crate::client::{Client, ClientState};
use crate::doors::Object;
use crate::inventory::MoveItem;
use crate::inventory_profile::{InventoryProfile, invslot};
use crate::item_instance::ItemInstance;
use eq_rof2::ops::{
    OP_ClearObject, OP_ClickObjectAction, OP_ClientReady, OP_DeleteItem, OP_ItemPacket,
    OP_TradeSkillCombine,
};

const FLOUR: u32 = 2002;
const BREAD: u32 = 2004;
const BAG: u32 = 2006;

fn client(s: &mut Server, character: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    c.character_id = character;
    c.client_state = ClientState::Connected;
    c.items.loaded = true;
    s.entity.add_client(c)
}

/// A server with one client, a forge (type 15, object table id 7) and two items (flour stacks to 20).
fn setup() -> (Server, u16, u16) {
    setup_on(crate::itest::dead_db())
}

fn setup_on(db: crate::db::Db) -> (Server, u16, u16) {
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(0, db, vec![]);
    let mut src = crate::item_data::DbItems::default();
    for (id, stack) in [(FLOUR, 20u8), (BREAD, 0), (BAG, 0)] {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        if id == BAG {
            d.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
            d.BagSlots = 8;
            d.BagSize = 4;
        }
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

/// `Client::~Client` closes the open container (client.cpp:746): what is inside goes back into the
/// inventory. Before, it stayed in the container, and the next user's opening deleted it.
#[tokio::test]
async fn a_client_that_is_destroyed_takes_its_items_out_of_the_container() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    let it = make(&mut s, FLOUR, 1);
    on_cursor(&mut s, id, it);
    assert!(mv(&mut s, id, invslot::slotCursor, 4000).await);
    // the client is gone after this: the save is what shows the item reached the inventory
    s.writer.journal.lock().unwrap().clear();
    s.client_destroy(id).await;
    let o = &s.entity.objects[&oid];
    assert!(o.item.as_ref().unwrap().contents.is_empty());
    assert_eq!(o.user, None);
    assert!(s.writer.journal.lock().unwrap().contains(&"flour saved"));
}

/// A death that leaves a corpse gives the client a new id; `m_tradeskill_object` stays with the client
/// (object.cpp keeps the pointer). Before, the container stayed with the old id, the corpse's: it could
/// not be closed and others were told it was in use.
#[tokio::test]
async fn a_death_keeps_the_open_container_with_the_client() {
    let (mut s, id, oid) = setup();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.rules.set("Character:LeaveNakedCorpses", "true");
    s.handle_click_object(id, &click(id, oid)).await;
    let c = s.cl(id).unwrap();
    c.conn_state = crate::client::ConnState::ClientConnectFinished;
    c.current_hp = 1;
    let mut npc = crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None);
    npc.id = 500;
    s.entity.npcs.insert(500, npc.into());
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 600,
        ..Default::default()
    };
    s.apply_melee_damage(500, id, &hit).await;
    let new = *s.entity.clients.keys().next().unwrap();
    assert_ne!(new, id, "the corpse took the old id");
    assert_eq!(s.entity.objects[&oid].user, Some(new));
    s.close_object_of(new).await;
    assert_eq!(s.entity.objects[&oid].user, None);
}

/// Zoning with the window open: the items are back in the inventory before the save the next zone reads.
/// Before, they came out only when the old client was destroyed, after that read.
#[tokio::test]
async fn zoning_closes_the_open_container_before_the_save() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.do_zone_success(id, &crate::pod::zeroed(), 99, 0, [0.0; 4], 0)
        .await;
    assert_returned(&s, id, oid);
}

async fn put_flour_in(s: &mut Server, id: u16) {
    let it = make(s, FLOUR, 1);
    on_cursor(s, id, it);
    assert!(mv(s, id, invslot::slotCursor, 4000).await);
}

/// The container is free and empty, and the flour is in the inventory.
fn assert_returned(s: &Server, id: u16, oid: u16) {
    let o = &s.entity.objects[&oid];
    assert_eq!(o.user, None);
    assert!(o.item.as_ref().unwrap().contents.is_empty());
    let inv = &s.entity.clients[&id].items.inv;
    assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == FLOUR)));
}

/// The server closed the container and the client's window is still up: the move is refused.
/// Before, `put_internal` dropped the item.
#[tokio::test]
async fn a_move_into_a_world_slot_with_no_container_open_keeps_the_item() {
    let (mut s, id, _) = setup();
    let it = make(&mut s, FLOUR, 5);
    on_cursor(&mut s, id, it);
    assert!(!mv(&mut s, id, invslot::slotCursor, 4000).await);
    let inv = &s.cl(id).unwrap().items.inv;
    assert_eq!(inv.get(invslot::slotCursor).unwrap().charges, 5);
    for number_in_stack in [2, 5] {
        let it = make(&mut s, FLOUR, 5);
        s.cl(id).unwrap().items.inv.put_item(23, it);
        let mut m = MoveItem {
            from_slot: 23,
            to_slot: 4009,
            number_in_stack,
        };
        assert!(!s.swap_item(id, &mut m).await);
        assert_eq!(s.cl(id).unwrap().items.inv.get(23).unwrap().charges, 5);
    }
}

/// The writes run in the order queued: a crash between them must not lose the item, so the inventory
/// that receives it is saved before the container forgets it.
#[tokio::test]
async fn what_leaves_the_container_is_saved_before_the_container_is() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    for take_out in [false, true] {
        put_flour_in(&mut s, id).await;
        s.writer.journal.lock().unwrap().clear();
        if take_out {
            assert!(mv(&mut s, id, 4000, 23).await);
        } else {
            s.close_object_of(id).await;
        }
        let j = s.writer.journal.lock().unwrap().clone();
        assert_eq!(j, ["flour saved", "container"], "take out: {take_out}");
        if !take_out {
            s.cl(id).unwrap().items.inv.pop_item(23);
            s.handle_click_object(id, &click(id, oid)).await;
        }
    }
}

/// A swap takes an item out and puts one in: the one taken out is saved first too.
#[tokio::test]
async fn a_swap_with_the_container_saves_the_inventory_first() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    let bread = make(&mut s, BREAD, 1);
    s.cl(id).unwrap().items.inv.put_item(23, bread);
    s.writer.journal.lock().unwrap().clear();
    assert!(mv(&mut s, id, 23, 4000).await);
    assert_eq!(
        *s.writer.journal.lock().unwrap(),
        ["flour saved", "container"]
    );
}

/// `Zone::Shutdown`: `~Client` closes the container, so it is closed here before the save.
#[tokio::test]
async fn a_zone_shutdown_closes_the_open_container() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.save_and_world_kick_all().await;
    assert_returned(&s, id, oid);
}

#[tokio::test]
async fn a_logout_closes_the_open_container() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.handle_connected(id, eq_rof2::ops::OP_Logout, &[]).await;
    assert_returned(&s, id, oid);
}

#[tokio::test]
async fn a_second_login_closes_the_open_container() {
    let (mut s, id, oid) = setup();
    s.cl(id).unwrap().lsaccountid = 77;
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.kick_and_save_lsid(77, "second login").await;
    assert_returned(&s, id, oid);
}

#[tokio::test]
async fn a_ghost_kick_closes_the_open_container() {
    let (mut s, id, oid) = setup();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.cl(id).unwrap().name = b"Bob".to_vec();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    let mut auth: crate::structs::emu::ServerZoneIncomingClient_Struct = crate::pod::zeroed();
    auth.charname[..3].copy_from_slice(&[66, 111, 98]);
    auth.charid = 9;
    s.zone.as_mut().unwrap().add_auth(&auth);
    let new = s.client_new("127.0.0.1:2".parse().unwrap());
    let mut cze: crate::structs::emu::ClientZoneEntry_Struct = crate::pod::zeroed();
    cze.char_name[..3].copy_from_slice(&[66i8, 111, 98]);
    s.connect_zone_entry(new, crate::pod::bytes(&cze)).await;
    assert_returned(&s, id, oid);
}

#[tokio::test]
async fn a_sacrifice_keeps_the_open_container_with_the_client() {
    let (mut s, id, oid) = setup();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.handle_click_object(id, &click(id, oid)).await;
    let mut npc = crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None);
    npc.id = 500;
    s.entity.npcs.insert(500, npc.into());
    let c = s.cl(id).unwrap();
    c.conn_state = crate::client::ConnState::ClientConnectFinished;
    c.level = 50;
    c.pp.exp = 5_000_000;
    c.tracking.sacrifice_caster = Some(500);
    let mut yes = vec![0u8; 12];
    yes[8] = 1;
    s.handle_sacrifice(id, &yes).await;
    let new = *s.entity.clients.keys().next().unwrap();
    assert_ne!(new, id, "the corpse took the old id");
    assert_eq!(s.entity.objects[&oid].user, Some(new));
}

/// A logout saved the character: a container opened now would not be closed before world's read.
#[tokio::test]
async fn a_click_after_the_logout_save_opens_nothing() {
    let (mut s, id, oid) = setup();
    s.cl(id).unwrap().logout_saved = true;
    s.handle_click_object(id, &click(id, oid)).await;
    assert_eq!(s.entity.objects[&oid].user, None);
}

async fn packet_move(s: &mut Server, id: u16, from: i16, to: i16) {
    let mut d = (from as u32).to_le_bytes().to_vec();
    d.extend((to as u32).to_le_bytes());
    d.extend(0u32.to_le_bytes());
    s.handle_move_item(id, &d).await;
}

/// One move gives one transaction, with the container's rows and the inventory save in it.
async fn moved_in_one_transaction(
    s: &mut Server,
    id: u16,
    from: i16,
    to: i16,
    rows_left: bool,
    inv: &str,
) {
    s.items.batches.clear();
    let jobs = s.writer.submitted(9);
    packet_move(s, id, from, to).await;
    assert_eq!(s.writer.submitted(9), jobs + 1, "one job");
    let b = &s.items.batches[0];
    assert!(b.iter().any(|o| o.starts_with("DELETE FROM")), "{b:?}");
    assert_eq!(
        b.iter().any(|o| o.starts_with("REPLACE INTO")),
        rows_left,
        "{b:?}"
    );
    assert!(b.iter().any(|o| o == inv), "{b:?}");
}

async fn open_forge() -> (Server, u16) {
    let (mut s, id, oid) = setup();
    s.writer.set_sync(true);
    s.handle_click_object(id, &click(id, oid)).await;
    (s, id)
}

async fn put_in(s: &mut Server, id: u16, item: u32, charges: i16) {
    let it = make(s, item, charges);
    on_cursor(s, id, it);
    packet_move(s, id, invslot::slotCursor, 4000).await;
}

#[tokio::test]
async fn putting_in_saves_container_and_inventory_together() {
    let (mut s, id) = open_forge().await;
    let it = make(&mut s, FLOUR, 1);
    on_cursor(&mut s, id, it);
    moved_in_one_transaction(&mut s, id, invslot::slotCursor, 4000, true, "cursor").await;
}

#[tokio::test]
async fn taking_out_saves_container_and_inventory_together() {
    let (mut s, id) = open_forge().await;
    put_in(&mut s, id, FLOUR, 1).await;
    moved_in_one_transaction(&mut s, id, 4000, 23, false, "slot 23").await;
}

#[tokio::test]
async fn swapping_saves_container_and_inventory_together() {
    let (mut s, id) = open_forge().await;
    put_in(&mut s, id, FLOUR, 1).await;
    let it = make(&mut s, BREAD, 1);
    on_cursor(&mut s, id, it);
    moved_in_one_transaction(&mut s, id, invslot::slotCursor, 4000, true, "cursor").await;
}

#[tokio::test]
async fn splitting_a_stack_saves_container_and_inventory_together() {
    let (mut s, id) = open_forge().await;
    put_in(&mut s, id, FLOUR, 15).await;
    let it = make(&mut s, FLOUR, 10);
    on_cursor(&mut s, id, it);
    moved_in_one_transaction(&mut s, id, invslot::slotCursor, 4000, true, "cursor").await;
    let c = s.cl(id).unwrap().items.inv.get(invslot::slotCursor);
    assert_eq!(c.unwrap().charges, 5);
}

/// A crafted move out of the container to a place that cannot hold the item: refused, the item stays.
#[tokio::test]
async fn a_move_from_the_container_to_nowhere_keeps_the_item() {
    let (mut s, id) = open_forge().await;
    put_in(&mut s, id, FLOUR, 1).await;
    let it = make(&mut s, BREAD, 1);
    s.cl(id).unwrap().items.inv.put_item(24, it);
    // another world slot, a bag slot with no bag, an occupied slot, no slot, not a slot
    let shown = s.world_inst(id).unwrap().get(0).unwrap().clone();
    let kind = crate::inventory::packet_type::WORLD_CONTAINER;
    s.send_item_packet(id, 4000, &shown, kind);
    let world_slot = out(&mut s, id, OP_ItemPacket).remove(0);
    let bag_slot = InventoryProfile::calc_slot_id2(23, 0);
    for to in [4001, bag_slot, 24, -1, 9999] {
        out(&mut s, id, OP_ItemPacket);
        out(&mut s, id, OP_DeleteItem);
        packet_move(&mut s, id, 4000, to).await;
        // the item is shown in its world slot, shown again by the resync (which does not delete that
        // slot), then the destination is resent: an empty slot is deleted, an occupied one is sent
        // again; 9999 names nothing to resend
        let sent = out(&mut s, id, OP_ItemPacket);
        let (items, deleted) = match to {
            4001 => (2, vec![4001]),
            x if x == bag_slot => (2, vec![23]),
            24 => (3, vec![]),
            // -1 is the destroy request, not a refused move: nothing is sent
            -1 => (0, vec![]),
            _ => (1, vec![]),
        };
        assert_eq!(sent.len(), items, "to {to}");
        // the refusal, then the resync of the source
        for p in sent.iter().take(2) {
            assert_eq!(p[..8], world_slot[..8], "to {to}");
        }
        let got: Vec<i16> = out(&mut s, id, OP_DeleteItem)
            .iter()
            .map(|d| i32::from_le_bytes([d[0], d[1], d[2], d[3]]) as i16)
            .collect();
        assert_eq!(got, deleted, "to {to}");
        let w = s.world_inst(id).unwrap();
        assert_eq!(w.get(0).map(|i| i.id()), Some(FLOUR), "to {to}");
        assert_eq!(s.cl(id).unwrap().items.inv.get(24).unwrap().id(), BREAD);
    }
}

#[tokio::test]
async fn deleting_the_object_gives_back_what_is_in_it() {
    let (mut s, id) = open_forge().await;
    put_in(&mut s, id, BREAD, 1).await;
    let oid = s.tradeskills.objects[&id].entity;
    s.gm_tools.object.insert(id, oid);
    s.cmd_object(id, &crate::gmcmd::Sep::new(b"#object delete"))
        .await;
    assert!(!s.entity.objects.contains_key(&oid));
    assert!(!s.tradeskills.objects.contains_key(&id));
    let inv = &s.cl(id).unwrap().items.inv;
    assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == BREAD)));
}

/// A swap with the container puts the taken item on the front of the cursor without destroying what
/// is queued behind it (the C++ destroys up to two).
#[tokio::test]
async fn a_swap_keeps_the_items_queued_on_the_cursor() {
    use mysql_async::prelude::Queryable;
    let tables = [("object_contents", ""), ("inventory", "")];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, id, oid) = setup_on(db.clone());
        s.writer.set_sync(true);
        s.handle_click_object(id, &click(id, oid)).await;
        put_in(&mut s, id, BREAD, 1).await;
        let front = make(&mut s, FLOUR, 1);
        on_cursor(&mut s, id, front);
        for charges in [3, 4] {
            let it = make(&mut s, FLOUR, charges);
            s.cl(id).unwrap().items.inv.push_cursor(it);
        }
        packet_move(&mut s, id, invslot::slotCursor, 4000).await;
        let mut c = db.conn().await.unwrap();
        assert_eq!(s.world_inst(id).unwrap().get(0).unwrap().id(), FLOUR);
        let cursor: Vec<(u32, i16)> = s
            .cl(id)
            .unwrap()
            .items
            .inv
            .cursor
            .iter()
            .map(|i| (i.id(), i.charges))
            .collect();
        let want = [(BREAD, 1), (FLOUR, 3), (FLOUR, 4)];
        assert_eq!(cursor, want);
        let t = db.t("inventory");
        let rows: Vec<(u32, i16)> = c
            .query(format!(
                "SELECT item_id, charges FROM {t} WHERE character_id = 9 ORDER BY slot_id"
            ))
            .await
            .unwrap();
        assert_eq!(rows, want);
    })
    .await;
}

#[tokio::test]
async fn a_script_removing_an_open_object_gives_back_what_is_in_it() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.quest_object_op(oid, eq_quest_lua::ObjectOp::Depop).await;
    assert!(!s.entity.objects.contains_key(&oid));
    assert!(!s.tradeskills.objects.contains_key(&id));
    let inv = &s.cl(id).unwrap().items.inv;
    assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == FLOUR)));
}

/// Crafted moves out of the container to a slot that would lose the item or what is in it.
#[tokio::test]
async fn the_container_gives_nothing_to_a_slot_that_would_lose_it() {
    let (mut s, id) = open_forge().await;
    let bags = InventoryProfile::calc_slot_id2(23, 0);
    let empty = make(&mut s, BAG, 1);
    s.cl(id).unwrap().items.inv.put_item(23, empty);
    let mut full = make(&mut s, BAG, 1);
    full.put(0, make(&mut s, FLOUR, 1));
    let bread = make(&mut s, BREAD, 1);
    let oid = s.tradeskills.objects[&id].entity;
    let o = s.entity.objects.get_mut(&oid).unwrap();
    let w = o.item.as_mut().unwrap();
    w.put(0, bread);
    w.put(1, full);
    for (from, to) in [
        (4000, invslot::TRIBUTE_BEGIN),
        (4000, invslot::GUILD_TRIBUTE_BEGIN),
        (4001, bags),
    ] {
        packet_move(&mut s, id, from, to).await;
        assert!(s.cl(id).unwrap().items.inv.get(to).is_none(), "to {to}");
        let idx = InventoryProfile::calc_bag_idx(from);
        assert!(s.world_inst(id).unwrap().get(idx).is_some(), "to {to}");
    }
    // still legal: an item into a bag slot, a filled bag into a general slot
    packet_move(&mut s, id, 4000, bags).await;
    assert_eq!(s.cl(id).unwrap().items.inv.get(bags).unwrap().id(), BREAD);
    packet_move(&mut s, id, 4001, 24).await;
    let got = s.cl(id).unwrap().items.inv.get(24).unwrap();
    assert_eq!(got.contents.len(), 1);
}

/// The other way round: a swap would bring the filled bag into the slot of the item that goes in.
#[tokio::test]
async fn a_swap_from_a_bag_slot_leaves_a_filled_bag_in_the_container() {
    let (mut s, id) = open_forge().await;
    let bags = InventoryProfile::calc_slot_id2(23, 0);
    let (empty, bread) = (make(&mut s, BAG, 1), make(&mut s, BREAD, 1));
    let mut full = make(&mut s, BAG, 1);
    full.put(0, make(&mut s, FLOUR, 1));
    let inv = &mut s.cl(id).unwrap().items.inv;
    inv.put_item(23, empty);
    inv.put_item(bags, bread);
    let oid = s.tradeskills.objects[&id].entity;
    let o = s.entity.objects.get_mut(&oid).unwrap();
    o.item.as_mut().unwrap().put(0, full);
    packet_move(&mut s, id, bags, 4000).await;
    assert_eq!(s.cl(id).unwrap().items.inv.get(bags).unwrap().id(), BREAD);
    let kept = s.world_inst(id).unwrap().get(0).unwrap();
    assert_eq!((kept.id(), kept.contents.len()), (BAG, 1));
}

/// A slot of a bag saves no contents: a filled bag from a closed container goes past a roomy bag to a main slot.
#[tokio::test]
async fn a_filled_bag_is_not_given_back_into_a_bag() {
    let (mut s, id) = open_forge().await;
    let roomy = make(&mut s, BAG, 1);
    let mut full = make(&mut s, BAG, 1);
    full.put(0, make(&mut s, FLOUR, 1));
    s.cl(id).unwrap().items.inv.put_item(23, roomy);
    s.move_item_to_inventory(id, full, true).await;
    let inv = &s.cl(id).unwrap().items.inv;
    let bags = InventoryProfile::calc_slot_id2(23, 0);
    assert!(inv.get(bags).is_none());
    assert_eq!(inv.get(24).unwrap().contents.len(), 1);
}

#[tokio::test]
async fn object_undo_gives_back_what_is_in_it() {
    let (mut s, id, oid) = setup();
    s.handle_click_object(id, &click(id, oid)).await;
    put_flour_in(&mut s, id).await;
    s.gm_tools.object.insert(id, oid);
    s.cmd_object(id, &crate::gmcmd::Sep::new(b"#object undo"))
        .await;
    assert!(!s.tradeskills.objects.contains_key(&id));
    let inv = &s.cl(id).unwrap().items.inv;
    assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == FLOUR)));
}

#[tokio::test]
async fn a_reload_gives_back_what_is_in_an_open_container() {
    let tables = [("object", ""), ("object_contents", ""), ("inventory", "")];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, id, oid) = setup_on(db);
        s.handle_click_object(id, &click(id, oid)).await;
        put_flour_in(&mut s, id).await;
        assert!(s.reload_static_data().await);
        assert!(!s.tradeskills.objects.contains_key(&id));
        let inv = &s.cl(id).unwrap().items.inv;
        assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == FLOUR)));
    })
    .await;
}

/// `#object save` of a static object turns it into a door: the object goes.
#[tokio::test]
async fn saving_an_open_object_as_a_door_gives_back_what_is_in_it() {
    let tables = [("object", ""), ("object_contents", ""), ("inventory", "")];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, id, oid) = setup_on(db.clone());
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = db.t("object");
        db.raw_ok(&format!("INSERT INTO {t} SET id = 7, zoneid = 2"))
            .await
            .unwrap();
        s.handle_click_object(id, &click(id, oid)).await;
        put_flour_in(&mut s, id).await;
        s.entity.objects.get_mut(&oid).unwrap().kind = 255;
        s.gm_tools.object.insert(id, oid);
        s.cmd_object(id, &crate::gmcmd::Sep::new(b"#object save"))
            .await;
        assert!(!s.entity.objects.contains_key(&oid));
        assert!(!s.tradeskills.objects.contains_key(&id));
        let inv = &s.cl(id).unwrap().items.inv;
        assert!((22..=33).any(|i| inv.get(i).is_some_and(|x| x.id() == FLOUR)));
    })
    .await;
}

/// Every insert into character 9's inventory is refused from here on.
async fn refuse_inventory(db: &crate::db::Db) {
    use mysql_async::prelude::Queryable;
    let t = db.t("inventory");
    db.conn()
        .await
        .unwrap()
        .query_drop(format!(
            "CREATE TRIGGER {t}_full BEFORE INSERT ON {t} FOR EACH ROW \
             BEGIN IF NEW.character_id = 9 THEN SIGNAL SQLSTATE '45000'; END IF; END"
        ))
        .await
        .unwrap();
}

async fn count(db: &crate::db::Db, table: &str, cond: &str) -> u64 {
    use mysql_async::prelude::Queryable;
    let t = db.t(table);
    let q = format!("SELECT COUNT(*) FROM {t} WHERE {cond}");
    let mut c = db.conn().await.unwrap();
    c.query_first(q).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_close_whose_inventory_save_is_lost_keeps_the_container_rows() {
    let tables = [("object_contents", ""), ("inventory", "")];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, id, oid) = setup_on(db.clone());
        s.writer = crate::writer::DbWriter::new(db.clone());
        s.handle_click_object(id, &click(id, oid)).await;
        put_flour_in(&mut s, id).await;
        s.writer.flush(9).await.unwrap();
        assert_eq!(count(&db, "object_contents", "parentid = 7").await, 1);
        refuse_inventory(&db).await;
        s.close_object_of(id).await;
        assert!(s.writer.flush(9).await.is_err());
        assert_eq!(count(&db, "object_contents", "parentid = 7").await, 1);
    })
    .await;
}

/// The tables a combine reads and writes, with recipe 9001: one flour in a forge makes bread.
const COMBINE_TABLES: [(&str, &str); 7] = [
    ("object_contents", ""),
    ("inventory", ""),
    ("tradeskill_recipe", ""),
    ("tradeskill_recipe_entries", ""),
    ("char_recipe_list", ""),
    ("discovered_items", ""),
    ("character_skills", ""),
];

async fn bread_recipe(db: &crate::db::Db) {
    let (tr, tre) = (db.t("tradeskill_recipe"), db.t("tradeskill_recipe_entries"));
    db.raw_ok(&format!(
        "INSERT INTO {tr} (id, name, tradeskill, skillneeded, trivial, nofail, enabled) \
         VALUES (9001, 'Test Bread', 60, 0, 30, 1, 1)"
    ))
    .await
    .unwrap();
    db.raw_ok(&format!(
        "INSERT INTO {tre} (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) \
         VALUES (9001, 15, 0, 0, 0, 0, 1), (9001, {BREAD}, 1, 1, 0, 0, 0), (9001, {FLOUR}, 0, 0, 1, 0, 0)"
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn a_forge_combine_whose_product_is_not_saved_keeps_the_components() {
    crate::itest::with_scratch(&COMBINE_TABLES, |db| async move {
        bread_recipe(&db).await;
        let (mut s, id, oid) = setup_on(db.clone());
        s.writer = crate::writer::DbWriter::new(db.clone());
        s.handle_click_object(id, &click(id, oid)).await;
        put_flour_in(&mut s, id).await;
        s.writer.flush(9).await.unwrap();
        refuse_inventory(&db).await;
        let mut d = invslot::SLOT_TRADESKILL_EXPERIMENT_COMBINE
            .to_le_bytes()
            .to_vec();
        d.extend([0, 0]);
        s.handle_trade_skill_combine(id, &d).await;
        assert!(s.writer.flush(9).await.is_err());
        assert_eq!(count(&db, "object_contents", "parentid = 7").await, 1);
    })
    .await;
}

#[tokio::test]
async fn an_auto_combine_whose_product_is_not_saved_keeps_the_components() {
    crate::itest::with_scratch(&COMBINE_TABLES, |db| async move {
        bread_recipe(&db).await;
        let (mut s, id, _) = setup_on(db.clone());
        s.writer = crate::writer::DbWriter::new(db.clone());
        let flour = make(&mut s, FLOUR, 1);
        s.cl(id).unwrap().items.inv.put_item(23, flour);
        s.inv_save(id, crate::inventory::Save::Slot(23)).await;
        s.writer.flush(9).await.unwrap();
        let held = format!("character_id = 9 AND item_id = {FLOUR}");
        assert_eq!(count(&db, "inventory", &held).await, 1);
        refuse_inventory(&db).await;
        let d: Vec<u8> = [15u32, 0, 0, 9001, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_recipe_auto_combine(id, &d).await;
        assert!(s.writer.flush(9).await.is_err());
        assert_eq!(count(&db, "inventory", &held).await, 1);
    })
    .await;
}

/// The writer runs a combine's job again when the reply to its COMMIT was lost: one product, no component.
#[tokio::test]
async fn a_forge_combine_whose_commit_reply_is_lost_makes_one_product() {
    crate::itest::with_scratch(&COMBINE_TABLES, |db| async move {
        bread_recipe(&db).await;
        let (mut s, id, oid) = setup_on(db.clone());
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        s.writer = crate::writer::DbWriter::new(through);
        s.handle_click_object(id, &click(id, oid)).await;
        put_flour_in(&mut s, id).await;
        s.writer.flush(9).await.unwrap();
        let lost = &faults.lose_commit_reply;
        lost.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut d = invslot::SLOT_TRADESKILL_EXPERIMENT_COMBINE
            .to_le_bytes()
            .to_vec();
        d.extend([0, 0]);
        s.handle_trade_skill_combine(id, &d).await;
        s.writer.hold_at(9, "test").await.unwrap();
        assert!(
            !lost.load(std::sync::atomic::Ordering::SeqCst),
            "a reply was lost"
        );
        assert_eq!(count(&db, "object_contents", "parentid = 7").await, 0);
        let bread = format!("character_id = 9 AND item_id = {BREAD}");
        assert_eq!(count(&db, "inventory", &bread).await, 1);
    })
    .await;
}
