//! World tradeskill containers (forge, oven, kiln, brew barrel, loom ...): the part of zone/object.cpp that
//! holds items (`Object::PutItem`, `PopItem`, `Close`, the item half of `HandleClick`),
//! `ZoneDatabase::LoadWorldContainer` / `SaveWorldContainer` and step 3 of `Client::SwapItem`.
//!
//! The object's `item` is the container instance (an `ItemInstWorldContainer` for a plain object); the
//! client's `m_tradeskill_object` is `tradeskills.objects`. Not ported: `Object::Save()` after each put
//! (it rewrites the unchanged object row; only `object_contents` is saved).
use crate::inventory::{InvOp, packet_type};
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile, invslot};
use crate::item_data::item;
use crate::item_instance::{ByFlag, ItemInstance};
use crate::tradeskills::WorldContainer;
use crate::{Server, log};
use eq_db_repos::tables::object_contents::ObjectContents;
use eq_rof2::ops::{OP_ClearObject, OP_ClientReady};
use std::collections::HashMap;

type BoxFut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// EQ::invtype::WORLD_SIZE
const WORLD_SIZE: u8 = 10;

impl Server {
    /// `ItemInstance(ItemInstWorldContainer)`: a bag of ten slots without an item id.
    pub(crate) fn new_world_container(&mut self) -> ItemInstance {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ItemClass = item::ITEM_CLASS_BAG;
        d.BagSlots = WORLD_SIZE;
        let mut i = ItemInstance::new(std::sync::Arc::new(d), 0, &mut self.items.serials);
        i.world_container = true;
        i
    }

    /// The container instance of the tradeskill object the client has open (`m_tradeskill_object->m_inst`).
    pub(crate) fn world_inst(&self, client: u16) -> Option<&ItemInstance> {
        let w = self.tradeskills.objects.get(&client)?;
        self.entity.objects.get(&w.entity)?.item.as_ref()
    }

    pub(crate) fn world_inst_mut(&mut self, client: u16) -> Option<&mut ItemInstance> {
        let w = self.tradeskills.objects.get(&client)?;
        self.entity.objects.get_mut(&w.entity)?.item.as_mut()
    }

    /// The `object_contents` rows of the given parents, by parent (the first half of LoadWorldContainer);
    /// their items are loaded into the item cache.
    pub(crate) async fn world_container_rows(
        &mut self,
        parents: &[u32],
    ) -> HashMap<u32, Vec<ObjectContents>> {
        let mut out: HashMap<u32, Vec<ObjectContents>> = HashMap::new();
        if parents.is_empty() {
            return out;
        }
        let list: Vec<String> = parents.iter().map(u32::to_string).collect();
        let w = format!("parentid IN ({})", list.join(","));
        let db = self.db.clone();
        let rows: Vec<ObjectContents> = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ObjectContents>().get_where(&mut c, &w).await
            }
            .await,
            "LoadWorldContainer",
        );
        let mut ids = Vec::new();
        for r in &rows {
            ids.push(r.itemid);
            ids.extend([r.augslot1, r.augslot2, r.augslot3, r.augslot4, r.augslot5]);
            ids.push(r.augslot6 as u32);
        }
        ids.retain(|&i| i != 0);
        self.load_items(ids).await;
        for r in rows {
            out.entry(r.parentid).or_default().push(r);
        }
        out
    }

    /// The second half of LoadWorldContainer: the rows go into the container (an item that does not
    /// exist is skipped, augments only go into common items).
    pub(crate) fn fill_world_container(
        &mut self,
        inst: &mut ItemInstance,
        rows: &[ObjectContents],
    ) {
        for e in rows {
            let Some(data) = self.get_item(e.itemid) else {
                continue;
            };
            let Ok(idx) = u8::try_from(e.bagidx) else {
                continue;
            };
            if idx >= WORLD_SIZE {
                continue;
            }
            let mut it = ItemInstance::create_base(data, e.charges, &mut self.items.serials);
            if it.is_class_common() {
                let augs = [e.augslot1, e.augslot2, e.augslot3, e.augslot4, e.augslot5];
                for (slot, aug) in augs.into_iter().chain([e.augslot6 as u32]).enumerate() {
                    if aug != 0
                        && let Some(d) = self.get_item(aug)
                    {
                        let a = ItemInstance::create_base(d, 1, &mut self.items.serials);
                        it.put_augment(slot as u8, a);
                    }
                }
            }
            inst.put(idx, it);
        }
    }

    /// ZoneDatabase::SaveWorldContainer for the object (DeleteWorldContainer, then one row per item).
    /// `client` only picks the write-behind queue.
    pub(crate) async fn save_world_container(&mut self, oid: u16, client: u16) {
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let Some(o) = self.entity.objects.get(&oid) else {
            return;
        };
        let parent = o.db_id;
        let Some(inst) = o.item.as_ref() else { return };
        if parent == 0 {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut rows = Vec::new();
        for idx in 0..WORLD_SIZE {
            let Some(it) = inst.get(idx) else { continue };
            let a = it.augment_ids();
            rows.push(format!(
                "({zone_id},{parent},{idx},{},{},FROM_UNIXTIME({now}),{},{},{},{},{},{})",
                it.id(),
                it.charges,
                a[0],
                a[1],
                a[2],
                a[3],
                a[4],
                a[5] as i32
            ));
        }
        #[cfg(test)]
        self.writer.journal.lock().unwrap().push("container");
        let t = self.db.t("object_contents");
        let cid = self.cl(client).map_or(0, |c| c.character_id);
        let mut ops = vec![InvOp::Sql(format!(
            "DELETE FROM {t} WHERE parentid = {parent} AND zoneid = {zone_id}"
        ))];
        if !rows.is_empty() {
            ops.push(InvOp::Sql(format!(
                "REPLACE INTO {t} (zoneid, parentid, bagidx, itemid, charges, droptime, augslot1, augslot2, augslot3, augslot4, augslot5, augslot6) VALUES {}",
                rows.join(",")
            )));
        }
        // during a move the rows commit in the inventory's transaction: a crash keeps both or neither
        self.save_in_transaction(cid, ops).await;
    }

    /// (boxed here so that a caller's frame holds a pointer, not the whole future: the cast and item flows run
    /// on 1 MB stacks in the tests)
    #[inline(never)]
    pub(crate) fn open_world_container(&mut self, sender: u16, oid: u16) -> BoxFut<'_, ()> {
        Box::pin(self.open_world_container_body(sender, oid))
    }

    /// The tradeskill half of Object::HandleClick after the action packet: the clicker becomes the user
    /// and is shown what is inside. (A second click of the user, or of another client, stops before.)
    async fn open_world_container_body(&mut self, sender: u16, oid: u16) {
        // opening another one closes the one before
        if self
            .tradeskills
            .objects
            .get(&sender)
            .is_some_and(|w| w.entity != oid)
        {
            self.close_object_of(sender).await;
        }
        let Some(o) = self.entity.objects.get_mut(&oid) else {
            return;
        };
        o.user = Some(sender);
        self.tradeskills.objects.insert(
            sender,
            WorldContainer {
                id: o.db_id,
                c_type: o.kind as u8,
                entity: oid,
            },
        );
        let fresh_user = o.last_user != Some(sender);
        let Some(inst) = o.item.as_mut().filter(|i| i.is_class_bag()) else {
            return;
        };
        let mut changed = false;
        if fresh_user && !inst.contents.is_empty() {
            // ClearByFlags(byFlagSet, byFlagSet): kept, it deletes every item of the container
            inst.clear_by_flags(ByFlag::Set, ByFlag::Set);
            changed = true;
        }
        let items: Vec<(u8, ItemInstance)> = (0..WORLD_SIZE)
            .filter_map(|i| inst.get(i).map(|x| (i, x.clone())))
            .collect();
        if changed {
            self.save_world_container(oid, sender).await;
        }
        if let Some(c) = self.cl(sender) {
            c.queue(OP_ClientReady, vec![]);
        }
        for (i, inst) in items {
            self.send_item_packet(
                sender,
                invslot::WORLD_BEGIN + i16::from(i),
                &inst,
                packet_type::WORLD_CONTAINER,
            );
        }
    }

    /// (boxed here so that a caller's frame holds a pointer, not the whole future: the cast and item flows run
    /// on 1 MB stacks in the tests)
    #[inline(never)]
    pub(crate) fn close_object_of(&mut self, id: u16) -> BoxFut<'_, ()> {
        Box::pin(self.close_object_of_body(id))
    }

    /// `m_tradeskill_object` is a member of the client: it goes with the client to the id its death gives it.
    pub(crate) fn container_rekey(&mut self, old: u16, new: u16) {
        if let Some(w) = self.tradeskills.objects.remove(&old) {
            self.tradeskills.objects.insert(new, w);
        }
        for o in self.entity.objects.values_mut() {
            if o.user == Some(old) {
                o.user = Some(new);
            }
            if o.last_user == Some(old) {
                o.last_user = Some(new);
            }
        }
    }

    /// Closes the container for whoever has it open, before the object is removed (the C++ drops it
    /// with what is inside).
    pub(crate) async fn close_object_user(&mut self, oid: u16) {
        if let Some(user) = self.entity.objects.get(&oid).and_then(|o| o.user) {
            self.close_object_of(user).await;
        }
    }

    /// Object::Close for the container this client is using: what is left inside goes back into the
    /// client's inventory, OP_ClearObject goes to the client.
    async fn close_object_of_body(&mut self, id: u16) {
        self.tradeskills.objects.remove(&id);
        let Some((&oid, o)) = self
            .entity
            .objects
            .iter_mut()
            .find(|(_, o)| o.user == Some(id))
        else {
            return;
        };
        o.last_user = Some(id);
        o.user = None;
        let left: Vec<ItemInstance> = o
            .item
            .as_mut()
            .map(|i| std::mem::take(&mut i.contents).into_values().collect())
            .unwrap_or_default();
        if !left.is_empty() {
            // one transaction: the inventory gets the items and the container's rows go, or neither
            let cid = self.cl(id).map_or(0, |c| c.character_id);
            self.hold_pay(cid);
            for it in left {
                self.move_item_to_inventory(id, it, true).await;
            }
            // Fixed vs C++: the emptied container is saved too (the C++ leaves the rows, so the items
            // come back after a zone restart)
            self.save_world_container(oid, id).await;
            self.commit_pay(cid).await;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            // ClearObject_Struct {Clear, Unknown001[7]}: 8 bytes (object.cpp:452)
            c.queue(OP_ClearObject, vec![1, 0, 0, 0, 0, 0, 0, 0]);
        }
    }

    /// (boxed here so that a caller's frame holds a pointer, not the whole future: the cast and item flows run
    /// on 1 MB stacks in the tests)
    #[inline(never)]
    pub(crate) fn swap_world_container(
        &mut self,
        id: u16,
        src: i16,
        dst: i16,
        dstitemid: u32,
    ) -> BoxFut<'_, Option<bool>> {
        Box::pin(self.swap_world_container_body(id, src, dst, dstitemid))
    }

    /// Step 3 of Client::SwapItem: an item taken out of, or put into, the open world container (None: the
    /// client has none open, the swap goes on).
    async fn swap_world_container_body(
        &mut self,
        id: u16,
        src: i16,
        dst: i16,
        dstitemid: u32,
    ) -> Option<bool> {
        let w = self.tradeskills.objects.get(&id)?.clone();
        let world = invslot::WORLD_BEGIN..=invslot::WORLD_END;
        if world.contains(&src) {
            // picking up an item from the world container
            let idx = InventoryProfile::calc_bag_idx(src);
            // Fixed vs C++: a destination that cannot hold the item destroyed it (a crafted packet)
            let filled = self
                .world_inst(id)
                .and_then(|i| i.get(idx))
                .is_some_and(|i| i.is_class_bag() && !i.contents.is_empty());
            let holds = self
                .cl(id)
                .is_some_and(|c| can_receive(&c.items.inv, dst, filled));
            if !holds {
                if let Some(it) = self.world_inst(id).and_then(|i| i.get(idx)).cloned() {
                    self.send_item_packet(id, src, &it, packet_type::WORLD_CONTAINER);
                }
                return Some(false);
            }
            let popped = self
                .entity
                .objects
                .get_mut(&w.entity)?
                .item
                .as_mut()?
                .pop(idx);
            if let Some(it) = popped {
                self.put_item_in_inventory(id, dst, it, false).await;
            }
            self.save_world_container(w.entity, id).await;
            return Some(true);
        }
        if !world.contains(&dst) {
            return None;
        }
        let idx = InventoryProfile::calc_bag_idx(dst);
        let world_inst = self
            .entity
            .objects
            .get_mut(&w.entity)?
            .item
            .as_mut()?
            .pop(idx);
        let Some(src_inst) = self.cl(id).and_then(|c| c.items.inv.get(src).cloned()) else {
            if let Some(wi) = world_inst {
                self.put_world_item(w.entity, idx, wi);
            }
            return Some(false);
        };
        let mut stacked = None;
        let mut took_out = false;
        if let Some(mut wi) = world_inst {
            if wi.id() == src_inst.id() && src_inst.is_stackable() {
                // same stackable item: fill the stack, what does not fit stays on the source
                let total = i32::from(wi.charges) + i32::from(src_inst.charges);
                let cap = i32::from(wi.item.StackSize);
                let (wc, sc) = if total > cap {
                    (cap, total - cap)
                } else {
                    (total, 0)
                };
                wi.charges = wc as i16;
                stacked = Some(sc as i16);
                self.put_world_item(w.entity, idx, wi);
            } else {
                // swap with what is in the container
                let Some(c) = self.cl(id) else {
                    return Some(false);
                };
                let inv_inst = c.items.inv.pop_item(src);
                let filled = wi.is_class_bag() && !wi.contents.is_empty();
                if !can_receive(&c.items.inv, src, filled) {
                    // Fixed vs C++: as above, the other way round
                    if let Some(x) = inv_inst {
                        c.items.inv.put_back(src, x);
                    }
                    self.put_world_item(w.entity, idx, wi);
                    return Some(false);
                }
                // fixed vs C++: PutItem destroys up to two items queued behind the cursor
                c.items.inv.put_back(src, wi);
                took_out = true;
                if let Some(x) = inv_inst {
                    self.put_world_item(w.entity, idx, x);
                }
            }
        } else if let Some(c) = self.cl(id) {
            // an empty slot: the item moves in
            if let Some(x) = c.items.inv.pop_item(src) {
                self.put_world_item(w.entity, idx, x);
            }
        }
        match stacked {
            Some(0) => {
                if let Some(c) = self.cl(id) {
                    c.items.inv.pop_item(src);
                }
            }
            Some(rest) => {
                if let Some(it) = self.cl(id).and_then(|c| c.items.inv.get_mut(src)) {
                    it.charges = rest;
                }
            }
            None => {}
        }
        // whichever side receives an item is saved first
        if !took_out {
            self.save_world_container(w.entity, id).await;
        }
        if src == invslot::slotCursor {
            if dstitemid == 0 {
                self.send_cursor_buffer(id).await;
            }
            self.inv_save(id, crate::inventory::Save::Cursor).await;
        } else {
            self.inv_save(id, crate::inventory::Save::Slot(src)).await;
        }
        if took_out {
            self.save_world_container(w.entity, id).await;
        }
        log!(
            Inventory,
            "world container [{}]: slot [{src}] to [{dst}]",
            w.id
        );
        Some(true)
    }

    fn put_world_item(&mut self, oid: u16, idx: u8, it: ItemInstance) {
        if let Some(i) = self
            .entity
            .objects
            .get_mut(&oid)
            .and_then(|o| o.item.as_mut())
        {
            i.put(idx, it);
        }
    }
}

/// Whether an item taken out of the container can go to `slot` without anything being lost
/// (`filled`: it is a bag with something in it). Tribute slots are never saved.
fn can_receive(inv: &InventoryProfile, slot: i16, filled: bool) -> bool {
    use invslot::*;
    if slot == slotCursor {
        return true;
    }
    if !inv.slot_enabled(slot) || inv.get(slot).is_some() {
        return false;
    }
    let parent = InventoryProfile::calc_slot_id(slot);
    if parent != INVALID_INDEX {
        return !filled
            && inv.get(parent).is_some_and(|b| {
                b.is_class_bag() && InventoryProfile::calc_bag_idx(slot) < b.item.BagSlots
            });
    }
    [
        POSSESSIONS_BEGIN..=POSSESSIONS_END,
        BANK_BEGIN..=BANK_END,
        SHARED_BANK_BEGIN..=SHARED_BANK_END,
        TRADE_BEGIN..=TRADE_END,
    ]
    .iter()
    .any(|r| r.contains(&slot))
}
