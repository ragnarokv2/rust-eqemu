//! Parcels (zone/parcels.cpp; client_packet.cpp `Handle_OP_ShopSendParcel`,
//! `Handle_OP_ShopRetrieveParcel`; worldserver.cpp `ServerOP_ParcelDelivery`, `ServerOP_ParcelPrune`).
//! RoF2 only.
//!
//! A parcel merchant keeps a mailbox: the player sends an item or coin to a character by name
//! (a `character_parcels` row, and `character_parcels_containers` for what is in a bag), world
//! tells the zone the receiver is in, and the receiver picks parcels up at any parcel merchant.
//! The window gets one `OP_ItemPacket` per parcel (a cereal archive the RoF2 encoder turns into
//! the parcel item packet); a client sends coin by moving it into the trade slot (`OP_MoveCoin`).
//!
//! Not ported: evolving item amounts
//! beyond the instance field. The player event logs (`PARCEL_SEND`, `PARCEL_RETRIEVE`) are `pe_parcel`.

use crate::transfer_check::Transfer;
use std::collections::BTreeMap;

use eq_db_repos::repo::query_affected;
use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::character_parcels_containers::CharacterParcelsContainers;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::Parcel_Struct;
use mysql_async::Conn;
use mysql_async::prelude::Queryable;

use crate::Server;
use crate::chat::clean_mob_name;
use crate::db::{Db, ok};
use crate::inventory::{
    InvOp, chat_color, check_lore_conflict, slot_save, write_inventory, write_op,
};
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile, invbag, invslot};
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::log;
use crate::timer::Timer;

const PARCEL_MONEY_ITEM_ID: u32 = 99990;
/// PARCEL_LIMIT
const PARCEL_LIMIT: usize = 5;
const PARCEL_SEND_ITEMS: u32 = 0;
const PARCEL_SEND_MONEY: u32 = 1;
/// ItemPacketParcel
const ITEM_PACKET_PARCEL: u32 = 115;
/// ParcelIcon_Struct::status
const ICON_OFF: u32 = 0;
const ICON_ON: u32 = 1;
const OVERLIMIT: u32 = 2;

const TRADER_BUSY_TWO: u32 = 3192;
const DUP_LORE: u32 = 290;
const PARCEL_DELAY: u32 = 734;
const PARCEL_DUPLICATE_DELETE: u32 = 737;
const PARCEL_INV_FULL: u32 = 790;
const PARCEL_STATUS_2: u32 = 5433;
const PARCEL_STATUS_1: u32 = 5434;
const PARCEL_DELIVERY_ARRIVED: u32 = 6465;
const PARCEL_DELIVERY: u32 = 6466;
const PARCEL_UNKNOWN_NAME: u32 = 6467;
const PARCEL_DELIVERED: u32 = 6471;
const PARCEL_DELIVERED_2: u32 = 6472;

/// What a client has of the parcel system (m_parcel_*, parcel_timer, m_parcels).
pub struct ParcelState {
    /// the coin moved into the parcel window: platinum, gold, silver, copper
    pub coin: [i32; 4],
    pub count: i32,
    pub enabled: bool,
    /// GetEngagedWithParcelMerchant
    pub engaged: bool,
    pub parcels: BTreeMap<u32, CharacterParcels>,
    pub timer: Timer,
}

impl ParcelState {
    /// Client::Client: `parcel_timer(RuleI(Parcel, ParcelDeliveryDelay))`, running from the client's creation
    pub(crate) fn new(rules: &crate::rules::Rules) -> Self {
        ParcelState {
            coin: [0; 4],
            count: 0,
            enabled: true,
            engaged: false,
            parcels: BTreeMap::new(),
            timer: Timer::new(rules.i("Parcel:ParcelDeliveryDelay").max(0) as u32),
        }
    }
}

fn s(b: &[i8]) -> String {
    String::from_utf8_lossy(&crate::pod::cstr(b)).into_owned()
}

/// The error of a statement that has no connection to run on: what the pool said, so that only a closed
/// pool reads as closed (`db::kind`).
fn no_connection(e: &mut mysql_async::Error) -> mysql_async::Error {
    use mysql_async::{DriverError::PoolDisconnected, Error};
    match e {
        Error::Server(s) => Error::Server(s.clone()),
        Error::Driver(PoolDisconnected) => PoolDisconnected.into(),
        e => Error::Other(e.to_string().into()),
    }
}

/// What the one who sends a parcel no longer has, saved with the row.
pub(crate) struct Sender {
    pub cid: u32,
    pub ops: Vec<InvOp>,
    /// The COMMIT failed and the row could not be read: the parcel may or may not be there
    pub unknown: bool,
}

/// Writes a send: the row, for a bag its contents, and the sender's side in one transaction, so what is
/// sent is in one place and a parcel never sits in a mailbox without its contents. Returns the row's id.
/// The reply to a COMMIT can be lost after it was made: then the row says.
/// shortcut: without a `sender`, a row that cannot be read back counts as not sent
pub(crate) async fn write_parcel(
    db: &crate::db::Db,
    c: &mut Conn,
    parcel: CharacterParcels,
    mut contents: Vec<CharacterParcelsContainers>,
    sender: Option<&mut Sender>,
) -> Result<u32, mysql_async::Error> {
    // no exit hands the pool an open transaction
    c.reset_connection(true);
    query_affected(c, "START TRANSACTION").await?;
    let repo = db.repo::<CharacterParcels>();
    let written = async {
        let id = repo.insert_one(c, parcel).await?.id;
        if id == 0 {
            return Ok(0);
        }
        if !contents.is_empty() {
            contents.iter_mut().for_each(|e| e.parcels_id = id);
            db.repo::<CharacterParcelsContainers>()
                .insert_many(c, &contents)
                .await?;
        }
        if let Some(s) = &sender {
            for op in &s.ops {
                crate::inventory::write_op(db, c, s.cid, op).await?;
            }
        }
        Ok::<u32, mysql_async::Error>(id)
    }
    .await;
    let id = match written {
        Ok(id) if id != 0 => id,
        r => {
            if query_affected(c, "ROLLBACK").await.is_ok() {
                c.reset_connection(false);
            }
            return r;
        }
    };
    let Err(e) = query_affected(c, "COMMIT").await else {
        c.reset_connection(false);
        return Ok(id);
    };
    // a connection of its own: this one is broken, and the pool may have no other
    let row = async { repo.find_one(&mut db.own_conn().await?, id).await }.await;
    match row {
        Ok(row) if row.id == id => Ok(id),
        Ok(_) => Err(e),
        Err(_) => {
            if let Some(s) = sender {
                s.unknown = true;
            }
            Err(e)
        }
    }
}

fn u32le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

impl Server {
    fn parcel_max(&self) -> i32 {
        self.rules.i("Parcel:ParcelMaxItems")
    }

    fn parcels_enabled(&self) -> bool {
        self.rules.b("Parcel:EnableParcelMerchants")
    }

    /// The name of the NPC a client deals with (GetCleanName)
    fn parcel_merchant_name(&self, npc: u32) -> Option<String> {
        let n = self.entity.npcs.get(&(npc as u16))?;
        Some(String::from_utf8_lossy(&clean_mob_name(&n.name)).into_owned())
    }

    /// The parcel rows changed under whoever read them before (a delivery, a prune): the rows a zone-in
    /// prefetched are read again.
    pub(crate) fn parcel_rows_changed(&self) {
        self.connect_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Client::LoadParcels (a zone-in uses the rows its prefetch read, when none came since)
    pub(crate) async fn load_parcels(&mut self, id: u16) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let rows = match self.fresh_connect(id).and_then(|c| c.parcels.clone()) {
            Some(rows) => rows,
            None => read_parcel_rows(&self.db, cid).await,
        };
        if let Some(c) = self.cl(id) {
            c.parcel.parcels = rows.into_iter().map(|p| (p.slot_id, p)).collect();
            c.parcel.count = c.parcel.parcels.len() as i32;
        }
    }

    /// The item of a parcel row, as the parcel window shows it.
    async fn parcel_instance(&mut self, p: &CharacterParcels) -> Option<ItemInstance> {
        let mut ids = vec![p.item_id];
        ids.extend([
            p.aug_slot_1,
            p.aug_slot_2,
            p.aug_slot_3,
            p.aug_slot_4,
            p.aug_slot_5,
            p.aug_slot_6,
        ]);
        ids.retain(|&i| i != 0);
        self.load_items(ids).await;
        self.create_parcel_item(
            p.item_id,
            p.quantity,
            [
                p.aug_slot_1,
                p.aug_slot_2,
                p.aug_slot_3,
                p.aug_slot_4,
                p.aug_slot_5,
                p.aug_slot_6,
            ],
        )
    }

    /// database.CreateItem(item_id, charges, augments); the items are loaded.
    fn create_parcel_item(
        &mut self,
        item_id: u32,
        charges: u32,
        augs: [u32; 6],
    ) -> Option<ItemInstance> {
        let item = self.get_item(item_id)?;
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let serials = &mut self.items.serials;
        let mut inst = ItemInstance::create_base(item, charges as i16, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        Some(inst)
    }

    /// The `OP_ItemPacket` of one parcel (the ParcelMessaging_Struct archive).
    async fn parcel_packet(&mut self, id: u16, p: &CharacterParcels) -> Option<Vec<u8>> {
        let mut inst = self.parcel_instance(p).await?;
        inst.charges = p.quantity as i16;
        inst.merchant_count = 1;
        inst.merchant_slot = p.slot_id;
        inst.evolving.current_amount = u64::from(p.evolve_amount);
        if inst.item.ID == PARCEL_MONEY_ITEM_ID {
            inst.price = p.quantity;
            inst.charges = 1;
        }
        let cl = self.cl(id)?;
        let ser = cl.items.serialize(&inst, p.slot_id as i16);
        let mut o = eq_rof2::cereal::Out::default();
        o.u32(ITEM_PACKET_PARCEL);
        o.string(&ser);
        o.u32(p.sent_date as u32);
        o.string(&eq_db_repos::latin1_encode(&p.from_name));
        o.string(&eq_db_repos::latin1_encode(&p.note));
        o.u32(p.slot_id);
        Some(o.0)
    }

    /// Client::SendBulkParcels: opening a parcel merchant
    pub(crate) async fn send_bulk_parcels(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.parcel.engaged = true;
        }
        self.load_parcels(id).await;
        let parcels: Vec<CharacterParcels> = match self.entity.clients.get(&id) {
            Some(c) => c.parcel.parcels.values().cloned().collect(),
            None => return,
        };
        if parcels.is_empty() {
            return;
        }
        for p in &parcels {
            if let Some(pkt) = self.parcel_packet(id, p).await
                && let Some(c) = self.cl(id)
            {
                c.queue(OP_ItemPacket, pkt);
            }
        }
        if parcels.len() >= self.parcel_max().max(0) as usize + PARCEL_LIMIT {
            let name = self
                .entity
                .clients
                .get(&id)
                .map(|c| String::from_utf8_lossy(&c.name).into_owned())
                .unwrap_or_default();
            log!(
                Error,
                "Found {} parcels for Character {name}.  List truncated to the ParcelMaxItems rule [{}] + PARCEL_LIMIT.",
                parcels.len(),
                self.parcel_max()
            );
            self.send_parcel_status(id).await;
        }
    }

    /// Client::SendParcel: one new parcel in the open window
    pub(crate) async fn send_parcel(&mut self, id: u16, slot: u32) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterParcels>()
                .get_where(
                    &mut c,
                    &format!("`char_id` = '{cid}' AND `slot_id` = '{slot}' LIMIT 1"),
                )
                .await
        }
        .await;
        let Some(p) = ok(r, "CharacterParcelsRepository::GetWhere")
            .into_iter()
            .next()
        else {
            return;
        };
        if let Some(pkt) = self.parcel_packet(id, &p).await
            && let Some(c) = self.cl(id)
        {
            c.queue(OP_ItemPacket, pkt);
            c.parcel.parcels.insert(p.slot_id, p);
        }
    }

    /// Client::DoParcelCancel: the coin put in the window goes back
    pub(crate) async fn do_parcel_cancel(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        if c.parcel.coin == [0; 4] {
            return;
        }
        let coin = c.parcel.coin;
        c.pp.platinum = c.pp.platinum.saturating_add(coin[0]);
        c.pp.gold = c.pp.gold.saturating_add(coin[1]);
        c.pp.silver = c.pp.silver.saturating_add(coin[2]);
        c.pp.copper = c.pp.copper.saturating_add(coin[3]);
        c.parcel.coin = [0; 4];
        let (cid, pp) = (c.character_id, c.saved_pp());
        c.send_money_update();
        crate::writer::save_currency(&self.writer, cid, &pp).await;
    }

    /// The purse after coin has gone to somebody else who has it written: not dropped however late.
    pub(crate) async fn save_coin_moved(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, pp) = (c.character_id, std::sync::Arc::new(c.saved_pp()));
        self.writer
            .submit_always(cid, move |db| {
                let mut pp = (*pp).clone();
                async move { db.save_character_currency(cid, &mut pp).await }
            })
            .await;
    }

    /// Client::SendParcelIconStatus
    pub(crate) fn send_parcel_icon_status(&mut self, id: u16) {
        let max = self.parcel_max();
        let Some(c) = self.cl(id) else { return };
        let n = c.parcel.count;
        let status = if n == 0 {
            ICON_OFF
        } else if n > max {
            OVERLIMIT
        } else {
            ICON_ON
        };
        c.queue(OP_ShopParcelIcon, status.to_le_bytes().to_vec());
    }

    /// Client::SendParcelStatus
    pub(crate) async fn send_parcel_status(&mut self, id: u16) {
        self.load_parcels(id).await;
        let max = self.parcel_max();
        let Some(c) = self.cl(id) else { return };
        let n = c.parcel.count;
        if n > 0 {
            let over = (n - max).max(0);
            if n == max {
                c.message(
                    chat_color::RED,
                    &format!(
                        "You have reached the limit of {max} parcels in your mailbox.  You will not be able to send parcels until you retrieve at least 1 parcel. "
                    ),
                );
            } else if over == 1 {
                c.message_string_args(
                    chat_color::RED,
                    PARCEL_STATUS_1,
                    &[n.to_string().as_bytes(), max.to_string().as_bytes()],
                );
            } else if over > 1 {
                c.message_string_args(
                    chat_color::RED,
                    PARCEL_STATUS_2,
                    &[
                        n.to_string().as_bytes(),
                        over.to_string().as_bytes(),
                        max.to_string().as_bytes(),
                    ],
                );
            } else {
                c.message(
                    chat_color::YELLOW,
                    &format!(
                        "You have {n} parcels in your mailbox. Please visit a parcel merchant soon."
                    ),
                );
            }
        }
        self.send_parcel_icon_status(id);
    }

    /// Client::SendParcelAck
    fn send_parcel_ack(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_FinishTrade, vec![]);
        let mut p: Parcel_Struct = eq_rof2::pod::zeroed();
        p.item_slot = 0xFFFF_FFFF;
        p.quantity = 0xFFFF_FFFF;
        c.queue(OP_ShopSendParcel, eq_rof2::pod::to_vec(&p));
    }

    fn send_parcel_retrieve_ack(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_ShopRetrieveParcel, vec![]);
        }
    }

    /// Client::SendParcelDeliveryToWorld: ServerOP_ParcelDelivery (Parcel_Struct)
    pub fn send_parcel_delivery_to_world(&mut self, slot: u32, to: &str) {
        let mut p: Parcel_Struct = eq_rof2::pod::zeroed();
        p.item_slot = slot;
        crate::pod::strn0cpy(&mut p.send_to, &eq_db_repos::latin1_encode(to));
        self.world.send(
            crate::servertalk::OP_PARCEL_DELIVERY,
            &eq_rof2::pod::to_vec(&p),
        );
    }

    /// Client::FindNextFreeParcelSlot
    pub(crate) async fn find_next_free_parcel_slot(&self, char_id: u32) -> i32 {
        let db = self.db.clone();
        let mut conn = db.conn().await;
        self.find_next_free_parcel_slot_on(&mut conn, char_id).await
    }

    /// `find_next_free_parcel_slot` on a connection the caller already holds.
    async fn find_next_free_parcel_slot_on(
        &self,
        conn: &mut crate::db::R<mysql_async::Conn>,
        char_id: u32,
    ) -> i32 {
        let max = self.parcel_max().max(0) as u32;
        let db = self.db.clone();
        let r = async {
            let c = conn.as_mut().map_err(no_connection)?;
            db.repo::<CharacterParcels>()
                .get_next_free_parcel_slot(c, char_id, max)
                .await
        }
        .await;
        match r {
            Ok(v) => v,
            Err(e) => {
                log!(Error, "MySQL query failed (FindNextFreeParcelSlot): {e}");
                INVALID_INDEX as i32
            }
        }
    }

    /// The slots `RemoveItemBySerialNumber` looks in (the trade window, the cursor's bag contents
    /// excepted, and the world slots are not among them).
    fn serial_search_slots() -> Vec<i16> {
        let mut slots: Vec<i16> = vec![];
        for (a, b) in [
            (invslot::POSSESSIONS_BEGIN, invslot::POSSESSIONS_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
            (invbag::CURSOR_BAG_BEGIN, invbag::CURSOR_BAG_END),
            (invslot::BANK_BEGIN, invslot::BANK_END),
            (invbag::BANK_BAGS_BEGIN, invbag::BANK_BAGS_END),
            (invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END),
            (invbag::SHARED_BANK_BAGS_BEGIN, invbag::SHARED_BANK_BAGS_END),
        ] {
            slots.extend(a..=b);
        }
        slots
    }

    /// How many of the item with this serial number `RemoveItemBySerialNumber` can take: what a parcel
    /// may carry. An item the search does not reach (one in the trade window) would be sent and kept.
    pub(crate) fn serial_quantity(&self, id: u16, serial: i32) -> u32 {
        let Some(cl) = self.entity.clients.get(&id) else {
            return 0;
        };
        Self::serial_search_slots()
            .into_iter()
            .filter_map(|slot| cl.items.inv.get(slot))
            .filter(|it| it.serial_number == serial)
            .map(|it| {
                if it.is_stackable() {
                    it.charges.max(0) as u32
                } else {
                    1
                }
            })
            .sum()
    }

    /// Client::RemoveItemBySerialNumber on `inv`: the slots taken from and the charges taken
    pub(crate) fn take_by_serial(
        inv: &mut InventoryProfile,
        serial: i32,
        quantity: u32,
    ) -> Vec<(i16, i16)> {
        let mut taken = vec![];
        let mut removed = 0u32;
        for slot in Self::serial_search_slots() {
            if removed == quantity {
                break;
            }
            let Some(it) = inv.get(slot) else {
                continue;
            };
            if it.serial_number != serial {
                continue;
            }
            let charges = if it.is_stackable() {
                it.charges.max(0) as u32
            } else {
                0
            };
            let stack_size = charges.max(1);
            let take = if removed + stack_size <= quantity {
                removed += stack_size;
                charges as i16
            } else {
                let left = quantity - removed;
                removed += left;
                left as i16
            };
            inv.delete_item(slot, take);
            taken.push((slot, take));
        }
        taken
    }

    /// Client::RemoveItemBySerialNumber
    pub(crate) async fn remove_item_by_serial_number(
        &mut self,
        id: u16,
        serial: i32,
        quantity: u32,
    ) {
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        for (slot, charges) in Self::take_by_serial(&mut cl.items.inv.clone(), serial, quantity) {
            self.delete_item_in_inventory(id, slot, charges, true, true)
                .await;
        }
    }

    /// A send that may or may not have been written: the sender keeps nothing of it in memory, where a
    /// later save would put it back, and comes in again with what the tables say.
    fn parcel_send_unknown(&mut self, id: u16, after: Option<InventoryProfile>) {
        let Some(c) = self.cl(id) else { return };
        match after {
            Some(inv) => c.items.inv = inv,
            None => c.parcel.coin = [0; 4],
        }
        c.world_kick();
    }

    /// Client::DoParcelSend
    async fn do_parcel_send(&mut self, id: u16, p: &Parcel_Struct) {
        let started = std::time::Instant::now();
        // IsCasting(): StopCasting()
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.mob.casting.is_casting())
        {
            self.interrupt_active_spell(id);
        }
        let (npc_id, item_slot, quantity_in, money_flag) =
            (p.npc_id, p.item_slot, p.quantity, p.money_flag);
        let send_to = s(&p.send_to);
        let note = s(&p.note);

        // the send writes the sender's side itself, not through the queue: what is queued goes first, or
        // nothing is sent
        if let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id)
            && self.writer.wait_at(cid, "parcel send").await.is_err()
        {
            let merchant = self.parcel_merchant_name(npc_id).unwrap_or_default();
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::YELLOW,
                    &format!("{merchant} tells you, 'Unfortunately, I cannot send your parcel at this time. Please try again later.'"),
                );
            }
            self.do_parcel_cancel(id).await;
            self.send_parcel_ack(id);
            return;
        }
        // what may need a connection of its own comes first: none while the send's is held
        self.load_parcels_if_unknown(id).await;
        if money_flag == PARCEL_SEND_MONEY {
            self.load_items(vec![PARCEL_MONEY_ITEM_ID]).await;
        }

        // one connection for the statements of the send (the name and count, the free slot, the rows): each
        // `conn()` of its own waited for the pool and these run on the zone thread
        let db = self.db.clone();
        let mut conn = db.conn().await;
        let r = async {
            let c = conn.as_mut().map_err(no_connection)?;
            db.repo::<CharacterParcels>()
                .get_parcel_count_and_character_name(c, &db.t("character_data"), &send_to)
                .await
        }
        .await;
        let to = ok(
            r.map(|o| o.unwrap_or_default()),
            "GetParcelCountAndCharacterName",
        );
        let t_name = started.elapsed();
        let Some(merchant) = self.parcel_merchant_name(npc_id) else {
            self.send_parcel_ack(id);
            return;
        };
        let me = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let max = self.parcel_max();
        let tells = |m: &str, text: &str| format!("{m} tells you, '{text}");

        if money_flag != 0 && item_slot != u32::MAX {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::YELLOW,
                    &format!("{merchant} tells you, 'I am confused!  Do you want to send money or an item?'"),
                );
            }
            self.do_parcel_cancel(id).await;
            self.send_parcel_ack(id);
            return;
        }

        let count = self.entity.clients.get(&id).map_or(0, |c| c.parcel.count);
        if count >= max {
            self.send_parcel_icon_status(id);
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::YELLOW,
                    &tells(&merchant, &format!("Unfortunately, I cannot send your parcel as you are at your parcel limit of {max}. Please retrieve a parcel and try again.")),
                );
            }
            self.do_parcel_cancel(id).await;
            self.send_parcel_ack(id);
            return;
        }
        if to.parcel_count as i32 >= max {
            let who = if to.character_name == me {
                "you".to_string()
            } else {
                to.character_name.clone()
            };
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::YELLOW,
                    &tells(&merchant, &format!("Unfortunately, {who} cannot accept any more parcels at this time. Please try again later.")),
                );
            }
            self.send_parcel_ack(id);
            self.do_parcel_cancel(id).await;
            return;
        }

        if let Some(c) = self.cl(id) {
            if c.parcel.timer.check() {
                c.parcel.enabled = true;
            }
            if !c.parcel.enabled {
                c.message_string_args(chat_color::YELLOW, PARCEL_DELAY, &[merchant.as_bytes()]);
                self.do_parcel_cancel(id).await;
                self.send_parcel_ack(id);
                return;
            }
        }

        let mut next_slot = INVALID_INDEX as i32;
        if !to.character_name.is_empty() {
            next_slot = self
                .find_next_free_parcel_slot_on(&mut conn, to.char_id)
                .await;
            if started.elapsed() > std::time::Duration::from_millis(250) {
                log!(
                    Warning,
                    "OP_ShopSendParcel: the name lookup took {} ms and the free slot {} ms",
                    t_name.as_millis(),
                    (started.elapsed() - t_name).as_millis()
                );
            }
            if next_slot == INVALID_INDEX as i32 {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat_color::YELLOW,
                        &tells(&merchant, &format!("Unfortunately, {} cannot accept any more parcels at this time. Please try again later.", to.character_name)),
                    );
                }
                self.send_parcel_ack(id);
                self.do_parcel_cancel(id).await;
                return;
            }
        }

        match money_flag {
            PARCEL_SEND_ITEMS => {
                let inst = self
                    .entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.items.inv.get(item_slot as i32 as i16))
                    .cloned();
                let Some(inst) = inst else {
                    log!(
                        Error,
                        "Handle_OP_ShopSendParcel Could not find item in inventory slot {} for character {me}.",
                        item_slot as i32
                    );
                    self.send_parcel_ack(id);
                    self.do_parcel_cancel(id).await;
                    return;
                };
                if to.character_name.is_empty() {
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(
                            chat_color::YELLOW,
                            PARCEL_UNKNOWN_NAME,
                            &[
                                merchant.as_bytes(),
                                send_to.as_bytes(),
                                inst.item.name().as_bytes(),
                            ],
                        );
                    }
                    self.send_parcel_ack(id);
                    self.do_parcel_cancel(id).await;
                    return;
                }
                // Fixed vs C++: the sender must hold what the parcel carries (upstream sends the
                // quantity the packet says and removes what exists: a stack of 1 sent as 1000 makes 999)
                let held = self.serial_quantity(id, inst.serial_number);
                if held == 0 {
                    log!(
                        Error,
                        "Handle_OP_ShopSendParcel: item in slot {} of {me} is not where a parcel can take it from.",
                        item_slot as i32
                    );
                    self.send_parcel_ack(id);
                    self.do_parcel_cancel(id).await;
                    return;
                }
                let mut quantity = 1u32;
                if inst.is_stackable() {
                    quantity = parcel_stack_quantity(quantity_in, held);
                } else if inst.item.MaxCharges > 0 {
                    quantity = inst.charges.max(0) as u32;
                }
                let augs = inst.augment_ids();
                let mut out = CharacterParcels {
                    from_name: me.clone(),
                    note: note.clone(),
                    sent_date: crate::trader::unix_now(),
                    quantity,
                    item_id: inst.id(),
                    char_id: to.char_id,
                    slot_id: next_slot as u32,
                    evolve_amount: inst.evolving.current_amount as u32,
                    id: 0,
                    ..Default::default()
                };
                if inst.is_augmented() {
                    out.aug_slot_1 = augs[0];
                    out.aug_slot_2 = augs[1];
                    out.aug_slot_3 = augs[2];
                    out.aug_slot_4 = augs[3];
                    out.aug_slot_5 = augs[4];
                    out.aug_slot_6 = augs[5];
                }
                if !inst.is_droppable(true, self.rules.i("World:FVNoDropFlag")) {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            "Unable to send a parcel that is NO-DROP or contains a NO-DROP item.",
                        );
                    }
                    self.send_parcel_ack(id);
                    self.do_parcel_cancel(id).await;
                    return;
                }
                if inst.has_unrecorded() {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            "Unable to send a parcel with custom data or an ornamentation that it would lose.",
                        );
                    }
                    self.send_parcel_ack(id);
                    self.do_parcel_cancel(id).await;
                    return;
                }
                let db = self.db.clone();
                let contents: Vec<(u8, &ItemInstance)> =
                    inst.contents.iter().map(|(k, v)| (*k, v)).collect();
                let bag = inst.is_none_empty_container();
                let entries: Vec<CharacterParcelsContainers> = contents
                    .iter()
                    .filter(|_| bag)
                    .map(|(slot, i)| {
                        let a = i.augment_ids();
                        CharacterParcelsContainers {
                            slot_id: u32::from(*slot),
                            item_id: i.id(),
                            aug_slot_1: a[0],
                            aug_slot_2: a[1],
                            aug_slot_3: a[2],
                            aug_slot_4: a[3],
                            aug_slot_5: a[4],
                            aug_slot_6: a[5],
                            quantity: if i.charges >= 0 { i.charges as u32 } else { 1 },
                            evolve_amount: i.evolving.current_amount as u32,
                            ..Default::default()
                        }
                    })
                    .collect();
                let quantity = if out.quantity == 0 { 1 } else { out.quantity };
                let Some(c) = self.entity.clients.get(&id) else {
                    return;
                };
                let mut after = c.items.inv.clone();
                let taken = Self::take_by_serial(&mut after, inst.serial_number, quantity);
                let mut sender = Sender {
                    cid: c.character_id,
                    ops: taken.iter().map(|&(s, _)| slot_save(&after, s)).collect(),
                    unknown: false,
                };
                let r = async {
                    let c = conn.as_mut().map_err(no_connection)?;
                    write_parcel(&db, c, out.clone(), entries, Some(&mut sender)).await
                }
                .await;
                let t_insert = started.elapsed();
                if r.unwrap_or(0) == 0 {
                    log!(
                        Error,
                        "Failed to add parcel to database.  From {} to {} item {} quantity {}",
                        out.from_name,
                        out.char_id,
                        out.item_id,
                        out.quantity
                    );
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            "Unable to save parcel to the database. Please see an administrator.",
                        );
                    }
                    if sender.unknown {
                        self.parcel_send_unknown(id, Some(after));
                    }
                    return;
                }
                // the last statement of the send: removing the item may take a connection (evolving items)
                drop(conn);
                // the parcel is written, without what left the sender: memory follows, and saves it again
                self.items.moving = true;
                self.remove_item_by_serial_number(id, inst.serial_number, quantity)
                    .await;
                self.items.moving = false;
                if started.elapsed() > std::time::Duration::from_millis(250) {
                    log!(
                        Warning,
                        "OP_ShopSendParcel took {} ms (until the row was written {} ms, removing the item {} ms)",
                        started.elapsed().as_millis(),
                        t_insert.as_millis(),
                        (started.elapsed() - t_insert).as_millis()
                    );
                }
                if let Some(c) = self.cl(id) {
                    c.queue(OP_ShopSendParcel, vec![]);
                    // a stack sends exactly what was asked, so nothing is put back
                    c.message_string_args(
                        chat_color::YELLOW,
                        PARCEL_DELIVERY,
                        &[
                            merchant.as_bytes(),
                            inst.item.name().as_bytes(),
                            to.character_name.as_bytes(),
                        ],
                    );
                }
                let mut rows = vec![(
                    out.item_id,
                    [
                        out.aug_slot_1,
                        out.aug_slot_2,
                        out.aug_slot_3,
                        out.aug_slot_4,
                        out.aug_slot_5,
                        out.aug_slot_6,
                    ],
                    out.quantity,
                )];
                for i in inst.contents.values() {
                    rows.push((
                        i.id(),
                        i.augment_ids(),
                        if i.charges >= 0 { i.charges as u32 } else { 1 },
                    ));
                }
                self.pe_parcel(
                    id,
                    Some(&to.character_name),
                    &out.from_name,
                    out.sent_date,
                    &rows,
                );
                self.send_parcel_delivery_to_world(out.slot_id, &to.character_name);
            }
            PARCEL_SEND_MONEY => {
                if self.get_item(PARCEL_MONEY_ITEM_ID).is_none() {
                    self.do_parcel_cancel(id).await;
                    self.send_parcel_ack(id);
                    return;
                }
                if to.character_name.is_empty() {
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(
                            chat_color::YELLOW,
                            PARCEL_UNKNOWN_NAME,
                            &[merchant.as_bytes(), send_to.as_bytes(), b"Money"],
                        );
                    }
                    self.do_parcel_cancel(id).await;
                    self.send_parcel_ack(id);
                    return;
                }
                // Fixed vs C++: the parcel carries the coin the sender put in the window (already out of
                // the purse), never the amount the packet says
                let window = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| parcel_window_copper(c.parcel.coin));
                if window == 0 {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            &tells(&merchant, "You have not put any money in the window."),
                        );
                    }
                    self.do_parcel_cancel(id).await;
                    self.send_parcel_ack(id);
                    return;
                }
                // a parcel row carries a 32 bit count of copper: more is not sent, the window's coin goes back
                if window > u64::from(u32::MAX) {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            &tells(&merchant, "That is too much money for one parcel."),
                        );
                    }
                    self.do_parcel_cancel(id).await;
                    self.send_parcel_ack(id);
                    return;
                }
                if u64::from(quantity_in) != window {
                    log!(
                        Error,
                        "Handle_OP_ShopSendParcel: {me} sent money parcel of {quantity_in} with {window} in the window."
                    );
                }
                let out = CharacterParcels {
                    from_name: me.clone(),
                    note,
                    sent_date: crate::trader::unix_now(),
                    quantity: window as u32,
                    item_id: PARCEL_MONEY_ITEM_ID,
                    char_id: to.char_id,
                    slot_id: next_slot as u32,
                    id: 0,
                    ..Default::default()
                };
                let Some(c) = self.entity.clients.get(&id) else {
                    return;
                };
                // the purse without the window's coin
                let purse = Db::currency_row(c.character_id, &mut c.saved_pp());
                let mut sender = Sender {
                    cid: c.character_id,
                    ops: vec![InvOp::Coin(Box::new(purse))],
                    unknown: false,
                };
                let r = async {
                    let c = conn.as_mut().map_err(no_connection)?;
                    write_parcel(&db, c, out.clone(), Vec::new(), Some(&mut sender)).await
                }
                .await;
                if r.unwrap_or(0) == 0 {
                    log!(
                        Error,
                        "Failed to add parcel to database.  From {} to {} item {} quantity {}",
                        out.from_name,
                        to.character_name,
                        out.item_id,
                        out.quantity
                    );
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            "Unable to save parcel to the database. Please see an administrator.",
                        );
                    }
                    // shortcut: if it was not written, the save at the disconnect loses the window's coin
                    if sender.unknown {
                        self.parcel_send_unknown(id, None);
                    }
                    return;
                }
                if let Some(c) = self.cl(id) {
                    c.message_string_args(
                        chat_color::YELLOW,
                        PARCEL_DELIVERY,
                        &[merchant.as_bytes(), b"Money", to.character_name.as_bytes()],
                    );
                    c.parcel.coin = [0; 4];
                    c.queue(OP_FinishTrade, vec![]);
                }
                self.save_coin_moved(id).await;
                self.pe_parcel(
                    id,
                    Some(&to.character_name),
                    &out.from_name,
                    out.sent_date,
                    &[(out.item_id, [0; 6], out.quantity)],
                );
                self.send_parcel_delivery_to_world(out.slot_id, &to.character_name);
            }
            _ => {}
        }

        self.send_parcel_ack(id);
        self.send_parcel_icon_status(id);
        if let Some(c) = self.cl(id) {
            c.parcel.enabled = false;
            c.parcel.timer.enable();
        }
    }

    /// GetParcelCount() is what LoadParcels last read: read it when nothing has yet (the window
    /// was never opened and the zone-in status did not run).
    async fn load_parcels_if_unknown(&mut self, id: u16) {
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.parcel.parcels.is_empty() && c.parcel.count == 0)
        {
            self.load_parcels(id).await;
        }
    }

    /// Client::DoParcelRetrieve
    async fn do_parcel_retrieve(&mut self, id: u16, d: &[u8]) {
        let (merchant_id, player_id, slot_id, item_id) =
            (u32le(d, 0), u32le(d, 4), u32le(d, 8), u32le(d, 12));
        let Some(merchant) = self.parcel_merchant_name(merchant_id) else {
            self.send_parcel_retrieve_ack(id);
            return;
        };
        let p = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.parcel.parcels.get(&slot_id))
            .filter(|p| p.item_id == item_id)
            .cloned();
        if p.is_none() {
            let held: Vec<(u32, u32)> = self
                .entity
                .clients
                .get(&id)
                .map(|c| {
                    c.parcel
                        .parcels
                        .iter()
                        .map(|(s, p)| (*s, p.item_id))
                        .collect()
                })
                .unwrap_or_default();
            log!(
                Error,
                "Handle_OP_ShopRetrieveParcel: no parcel with item {item_id} in slot {slot_id} for {} (the mailbox has (slot, item) {held:?})",
                self.name_of(id)
            );
        }
        if let Some(p) = p {
            let quantity = p.quantity;
            let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
            if item_id == 0 {
                log!(
                    Error,
                    "Attempt to retrieve parcel with erroneous item id for client character id {cid}."
                );
                self.send_parcel_retrieve_ack(id);
                return;
            }
            // Fixed vs C++: an augment that could not be read is not there when the row is deleted
            let (inst, unread) = crate::db::unread(self.parcel_instance(&p)).await;
            let Some(mut inst) = inst.filter(|_| !unread) else {
                self.send_parcel_retrieve_ack(id);
                return;
            };
            inst.evolving.current_amount = u64::from(p.evolve_amount);
            // one stack holds under 32767 charges (saved, that number means unlimited on a non-stack, and the C++
            // reads a stack's so too): a larger row stays.
            // Money pays the row's count as coin (parcels.cpp:692), whatever its item row says
            if item_id != PARCEL_MONEY_ITEM_ID && inst.is_stackable() && quantity >= i16::MAX as u32
            {
                log!(
                    Error,
                    "Parcel {} of character {cid} holds {quantity} charges: too many for one item, kept",
                    p.id
                );
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat_color::YELLOW,
                        "That parcel is too large to hand out. Please see an administrator.",
                    );
                }
                self.send_parcel_retrieve_ack(id);
                return;
            }
            if inst.is_stackable() {
                // the whole count, also past a stack (parcels.cpp:688): the row goes with it
                inst.charges = if quantity > 0 { quantity as i16 } else { 1 };
            }
            let mut bag_rows: Vec<(u32, [u32; 6], u32)> = vec![];
            let claim;
            // what is paid is saved on the claim's transaction; `before` puts it back if it cannot be
            let mut ops = vec![];
            let before;
            if item_id == PARCEL_MONEY_ITEM_ID {
                let ids = [merchant_id, player_id, slot_id, item_id];
                let Some(c) = self.claim_parcel(id, p.id, ids).await else {
                    return;
                };
                claim = c;
                before = None;
                if let Some(c) = self.cl(id) {
                    c.add_money_to_pp(u64::from(p.quantity), true);
                    c.message_string_args(
                        chat_color::YELLOW,
                        PARCEL_DELIVERED,
                        &[merchant.as_bytes(), b"Money", p.from_name.as_bytes()],
                    );
                }
                if let Some(c) = self.entity.clients.get(&id) {
                    let row = Db::currency_row(cid, &mut c.saved_pp());
                    ops.push(InvOp::Coin(Box::new(row)));
                }
            } else {
                let delete_on_duplicate = self.rules.b("Parcel:DeleteOnDuplicate");
                if inst.is_class_bag() && inst.item.BagSlots > 0 {
                    let db = self.db.clone();
                    let pid = p.id;
                    let r = async {
                        let mut c = db.conn().await?;
                        db.repo::<CharacterParcelsContainers>()
                            .get_where(&mut c, &format!("`parcels_id` = {pid}"))
                            .await
                    }
                    .await;
                    // a bag whose contents cannot be read is not handed out empty: deleting its row
                    // would take the contents with it
                    let contents = match r {
                        Ok(rows) => rows,
                        Err(e) => {
                            ok::<()>(Err(e), "CharacterParcelsContainersRepository::GetWhere");
                            self.send_parcel_retrieve_ack(id);
                            return;
                        }
                    };
                    for i in contents {
                        bag_rows.push((
                            i.item_id,
                            [
                                i.aug_slot_1,
                                i.aug_slot_2,
                                i.aug_slot_3,
                                i.aug_slot_4,
                                i.aug_slot_5,
                                i.aug_slot_6,
                            ],
                            i.quantity,
                        ));
                        let mut ids = vec![i.item_id];
                        ids.extend([
                            i.aug_slot_1,
                            i.aug_slot_2,
                            i.aug_slot_3,
                            i.aug_slot_4,
                            i.aug_slot_5,
                            i.aug_slot_6,
                        ]);
                        ids.retain(|&x| x != 0);
                        if crate::db::unread(self.load_items(ids)).await.1 {
                            self.send_parcel_retrieve_ack(id);
                            return;
                        }
                        let Some(mut item) = self.create_parcel_item(
                            i.item_id,
                            i.quantity,
                            [
                                i.aug_slot_1,
                                i.aug_slot_2,
                                i.aug_slot_3,
                                i.aug_slot_4,
                                i.aug_slot_5,
                                i.aug_slot_6,
                            ],
                        ) else {
                            self.send_parcel_retrieve_ack(id);
                            return;
                        };
                        item.evolving.current_amount = u64::from(i.evolve_amount);
                        let conflict = self
                            .entity
                            .clients
                            .get(&id)
                            .is_some_and(|c| check_lore_conflict(&c.items.inv, &item.item));
                        if conflict {
                            if delete_on_duplicate {
                                if let Some(c) = self.cl(id) {
                                    c.message_string_args(
                                        chat_color::YELLOW,
                                        PARCEL_DUPLICATE_DELETE,
                                        &[inst.item.name().as_bytes()],
                                    );
                                }
                                continue;
                            }
                            if let Some(c) = self.cl(id) {
                                c.message_string(chat_color::YELLOW, DUP_LORE);
                            }
                            self.send_parcel_retrieve_ack(id);
                            return;
                        }
                        inst.put(i.slot_id as u8, item);
                    }
                }
                let free = self.entity.clients.get(&id).map_or(INVALID_INDEX, |c| {
                    c.items
                        .inv
                        .find_first_free_slot_that_fits_item_with_stacking(&inst)
                });
                if free == INVALID_INDEX {
                    self.send_parcel_retrieve_ack(id);
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(
                            chat_color::WHITE,
                            PARCEL_INV_FULL,
                            &[merchant.as_bytes()],
                        );
                    }
                    return;
                }
                let conflict = self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| check_lore_conflict(&c.items.inv, &inst.item));
                if conflict {
                    if delete_on_duplicate {
                        if let Some(c) = self.cl(id) {
                            c.message_string_args(
                                chat_color::YELLOW,
                                PARCEL_DUPLICATE_DELETE,
                                &[inst.item.name().as_bytes()],
                            );
                        }
                    } else {
                        if let Some(c) = self.cl(id) {
                            c.message_string(chat_color::YELLOW, DUP_LORE);
                        }
                        self.send_parcel_retrieve_ack(id);
                        return;
                    }
                }
                let name = inst.item.name();
                let ids = [merchant_id, player_id, slot_id, item_id];
                let Some(c) = self.claim_parcel(id, p.id, ids).await else {
                    return;
                };
                claim = c;
                before = self.entity.clients.get(&id).map(|c| c.items.inv.clone());
                self.hold_pay(cid);
                if self
                    .auto_put_loot_in_inventory(id, &mut inst, false, true)
                    .await
                    && let Some(c) = self.cl(id)
                {
                    c.message_string_args(
                        chat_color::YELLOW,
                        PARCEL_DELIVERED_2,
                        &[
                            merchant.as_bytes(),
                            quantity.to_string().as_bytes(),
                            name.as_bytes(),
                            p.from_name.as_bytes(),
                        ],
                    );
                }
                ops.extend(self.take_held_saves(true));
            }

            let mut rows = vec![(
                p.item_id,
                [
                    p.aug_slot_1,
                    p.aug_slot_2,
                    p.aug_slot_3,
                    p.aug_slot_4,
                    p.aug_slot_5,
                    p.aug_slot_6,
                ],
                p.quantity,
            )];
            rows.extend(bag_rows);
            self.pe_parcel(id, None, &p.from_name, p.sent_date, &rows);
            // DeleteParcel, with the save of the coin or item (upstream's AddMoneyToPP / AutoPutLootInInventory
            // write apart from it): a crash can neither lose the parcel nor leave it beside what it held
            if !self.commit_claimed_parcel(claim, cid, &p, ops).await {
                log!(
                    Error,
                    "Parcel id {} of character [{cid}] could not be saved and is not deleted",
                    p.id
                );
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat_color::RED,
                        "Your parcel could not be saved. It stays in your mailbox.",
                    );
                    match before {
                        // the client holds an item the server takes back: it loads again
                        Some(inv) => {
                            c.items.inv = inv;
                            c.world_kick();
                        }
                        None => {
                            c.take_money_from_pp(u64::from(p.quantity), true);
                        }
                    }
                }
                self.send_parcel_retrieve_ack(id);
                return;
            }
            self.forget_parcel(id, [merchant_id, player_id, slot_id, item_id]);
        }
        self.send_parcel_retrieve_ack(id);
        self.send_parcel_icon_status(id);
    }

    /// SendParcelDelete, and the parcel out of the client's mailbox. `ids`: the retrieve's merchant,
    /// player, slot and item.
    fn forget_parcel(&mut self, id: u16, ids: [u32; 4]) {
        if let Some(c) = self.cl(id) {
            c.queue(
                OP_ShopDeleteParcel,
                ids.iter().flat_map(|v| v.to_le_bytes()).collect(),
            );
            if c.parcel.parcels.remove(&ids[2]).is_some() {
                c.parcel.count -= 1;
            }
        }
    }

    /// `Client::DeleteParcel`, first half: the row is deleted in a transaction left open while the client is paid.
    /// None (the client is answered): the row is not there or the delete failed, and nothing may be paid. Upstream pays
    /// first and only logs a failed delete, so the parcel is there to retrieve again. A server that dies before the
    /// commit still has the parcel and none of what was paid.
    pub(crate) async fn claim_parcel(&mut self, id: u16, pid: u32, ids: [u32; 4]) -> Option<Conn> {
        // a delete of this row may still be queued (`commit_claimed_parcel`)
        if let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id)
            && self.writer.flush_at(cid, "parcel claim").await.is_err()
        {
            self.send_parcel_retrieve_ack(id);
            return None;
        }
        let db = self.db.clone();
        let r = async {
            // a connection of its own: it is held while the saves are written, which need the pool.
            // Dropped on a failure, so the server rolls back.
            let mut c = db.own_conn().await?;
            c.query_drop("START TRANSACTION").await?;
            let n = db
                .repo::<CharacterParcels>()
                .delete_one(&mut c, pid)
                .await?;
            Ok::<_, mysql_async::Error>((c, n))
        }
        .await;
        match r {
            Ok((c, n)) if n > 0 => return Some(c),
            // the row is gone (pruned, or another session took it): out of the window too
            Ok(_) => {
                log!(Error, "Parcel id {pid} is not in the database any more.");
                self.forget_parcel(id, ids);
                self.send_parcel_icon_status(id);
            }
            Err(e) => {
                ok::<()>(Err(e), "CharacterParcelsRepository::DeleteOne");
                log!(Error, "Error deleting parcel id {pid} from the database.");
            }
        }
        self.send_parcel_retrieve_ack(id);
        None
    }

    /// The second half: the delete of [`Self::claim_parcel`] and the saves of what the client was paid
    /// (`ops`) are one transaction. When it fails, both go to the save queue as one job. False: that job
    /// was lost, so nothing is written and the parcel stays.
    pub(crate) async fn commit_claimed_parcel(
        &mut self,
        claim: Conn,
        cid: u32,
        p: &CharacterParcels,
        ops: Vec<InvOp>,
    ) -> bool {
        let (pid, item) = (p.id, p.item_id);
        let again = format!(
            "DELETE FROM {} WHERE `id` = {pid} AND `char_id` = {cid} AND `item_id` = {item}",
            self.db.t("character_parcels")
        );
        let what = format!(
            "Parcel id {pid} (item {item} x {} from {})",
            p.quantity, p.from_name
        );
        self.commit_claimed(claim, cid, ops, again, &what).await
    }

    /// Commits `ops` in the transaction of `claim`, which has taken a row. When it fails, `ops` and
    /// `again` (the statement that took the row, harmless run twice) go to the save queue as one job.
    /// False: that job was lost, so nothing is written.
    pub(crate) async fn commit_claimed(
        &mut self,
        mut claim: Conn,
        cid: u32,
        mut ops: Vec<InvOp>,
        again: String,
        what: &str,
    ) -> bool {
        let r = async {
            for op in &ops {
                write_op(&self.db, &mut claim, cid, op).await?;
            }
            claim.query_drop("COMMIT").await
        }
        .await;
        let e = match r {
            Ok(()) => {
                // committed: a connection that will not close cleanly changes nothing
                if let Err(e) = claim.disconnect().await {
                    log!(Debug, "Closing the parcel connection: {e}");
                }
                return true;
            }
            Err(e) => e,
        };
        log!(
            Error,
            "{what}, character {cid}, is not saved yet, queued: {e}"
        );
        // closing it rolls the claim back
        drop(claim);
        ops.push(InvOp::Sql(again));
        let ops = std::sync::Arc::new(ops);
        let mark = self.writer.mark(cid);
        self.writer
            .submit(cid, move |db| write_inventory(db, cid, ops.clone(), true))
            .await;
        // still waiting for the database: it is written, parcel and all, when that is back
        if self.writer.flush_at(cid, "claimed row").await.is_err() {
            log!(Debug, "{what} is still queued");
        }
        !mark.lost()
    }

    /// Client::Handle_OP_ShopSendParcel
    pub async fn handle_shop_send_parcel(&mut self, id: u16, d: &[u8]) {
        if d.len() != size_of::<Parcel_Struct>() {
            log!(
                Error,
                "Received Handle_OP_ShopSendParcel packet. Expected size {}, received size {}.",
                size_of::<Parcel_Struct>(),
                d.len()
            );
            return;
        }
        if let Ok(p) = eq_rof2::pod::read::<Parcel_Struct>(d) {
            let send_to = s(&p.send_to);
            let recipient = if send_to.is_empty() {
                0
            } else {
                self.character_id_by_name(&send_to).await
            };
            if self
                .transfer_blocked(
                    id,
                    Transfer::Parcel,
                    (recipient != 0).then_some(recipient),
                    true,
                )
                .await
            {
                self.send_parcel_icon_status(id);
                self.do_parcel_cancel(id).await;
                self.send_parcel_ack(id);
                return;
            }
            self.do_parcel_send(id, &p).await;
        }
    }

    /// Client::Handle_OP_ShopRetrieveParcel
    pub async fn handle_shop_retrieve_parcel(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Error,
                "Received Handle_OP_ShopRetrieveParcel packet. Expected size 16, received size {}.",
                d.len()
            );
            return;
        }
        // a parcel from another player is a transfer; system and NPC parcels have no sender
        let from = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.parcel.parcels.get(&u32le(d, 8)))
            .map(|p| p.from_name.clone())
            .filter(|n| !n.is_empty());
        if let Some(name) = from {
            let from_id = self.character_id_by_name(&name).await;
            let me = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
            if from_id != 0
                && from_id != me
                && self
                    .transfer_blocked(id, Transfer::Parcel, Some(from_id), true)
                    .await
            {
                self.send_parcel_retrieve_ack(id);
                return;
            }
        }
        self.do_parcel_retrieve(id, d).await;
    }

    /// ServerOP_ParcelDelivery: a parcel for a character in this zone has arrived
    pub async fn world_parcel_delivery(&mut self, d: &[u8]) {
        let Some(p) = (d.len() == size_of::<Parcel_Struct>())
            .then(|| eq_rof2::pod::read::<Parcel_Struct>(d).ok())
            .flatten()
        else {
            return;
        };
        let name = s(&p.send_to);
        if name.is_empty() {
            log!(
                Error,
                "ServerOP_ParcelDelivery pack received with incorrect character_name of {name}."
            );
            return;
        }
        let slot = p.item_slot;
        let target = self
            .entity
            .clients
            .iter()
            .find(|(_, c)| String::from_utf8_lossy(&c.name).eq_ignore_ascii_case(&name))
            .map(|(i, _)| *i);
        // the rows a zone-in prefetched may not hold this one
        self.parcel_rows_changed();
        if let Some(cid) = target {
            if let Some(c) = self.cl(cid) {
                c.message_string(chat_color::YELLOW, PARCEL_DELIVERY_ARRIVED);
            }
            self.send_parcel_status(cid).await;
            if self
                .entity
                .clients
                .get(&cid)
                .is_some_and(|c| c.parcel.engaged)
            {
                self.send_parcel(cid, slot).await;
            }
        }
    }

    /// ServerOP_ParcelPrune: the parcels changed under every open parcel window
    pub async fn world_parcel_prune(&mut self) {
        self.parcel_rows_changed();
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.parcel.engaged)
            .map(|(i, _)| *i)
            .collect();
        // the C++ stops at the first client it finds
        let Some(&id) = ids.first() else { return };
        if let Some(c) = self.cl(id) {
            c.message(
                chat_color::RED,
                "Parcel data has been updated.  Please re-open the Merchant Window.",
            );
            c.parcel.engaged = false;
        }
        self.do_parcel_cancel(id).await;
        if let Some(c) = self.cl(id) {
            c.queue(OP_ShopEndConfirm, vec![]);
        }
    }

    /// The parcel part of Handle_OP_Camp: a client with a parcel window open cannot camp
    pub(crate) fn parcel_blocks_camp(&mut self, id: u16) -> bool {
        if !self.parcels_enabled() {
            return false;
        }
        let Some(c) = self.cl(id) else { return false };
        if !c.parcel.engaged {
            return false;
        }
        c.message_string(chat_color::YELLOW, TRADER_BUSY_TWO);
        true
    }

    /// OP_MoveCoin from the inventory into the parcel window (trade slot 3, no trade partner)
    pub(crate) fn parcel_move_coin(
        &mut self,
        id: u16,
        from: i32,
        to: i32,
        t1: usize,
        t2: usize,
        amount: i32,
    ) {
        if !self.parcels_enabled()
            || !(0..=1).contains(&from)
            || to != 3
            || amount < 0
            || t1 > 3
            || t2 > 3
        {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        // shortcut: upstream moves the coin with no parcel window open too (it comes back at the next
        // cancel); here only an open parcel window takes coin
        if !c.parcel.engaged {
            return;
        }
        // coin types: 0 copper, 1 silver, 2 gold, 3 platinum; the window keeps platinum first
        let value = [1u64, 10, 100, 1000];
        let have = if from == 0 {
            [
                c.pp.copper_cursor,
                c.pp.silver_cursor,
                c.pp.gold_cursor,
                c.pp.platinum_cursor,
            ][t1]
        } else {
            [c.pp.copper, c.pp.silver, c.pp.gold, c.pp.platinum][t1]
        };
        let slot = [3usize, 2, 1, 0][t2];
        let (take, add) = parcel_coin_move(
            i64::from(have.min(amount)).max(0) as u64,
            value[t1],
            value[t2],
            (i32::MAX - c.parcel.coin[slot]).max(0) as u64,
        );
        match (from, t1) {
            (0, 0) => c.pp.copper_cursor -= take as i32,
            (0, 1) => c.pp.silver_cursor -= take as i32,
            (0, 2) => c.pp.gold_cursor -= take as i32,
            (0, _) => c.pp.platinum_cursor -= take as i32,
            (_, 0) => c.pp.copper -= take as i32,
            (_, 1) => c.pp.silver -= take as i32,
            (_, 2) => c.pp.gold -= take as i32,
            _ => c.pp.platinum -= take as i32,
        }
        c.parcel.coin[slot] += add as i32;
    }
}

/// The `character_parcels` rows of a character (the database's failure is logged and reads as none).
pub(crate) async fn read_parcel_rows(db: &crate::db::Db, cid: u32) -> Vec<CharacterParcels> {
    let r = async {
        let mut c = db.conn().await?;
        db.repo::<CharacterParcels>()
            .get_where(&mut c, &format!("char_id = '{cid}'"))
            .await
    }
    .await;
    ok(r, "CharacterParcelsRepository::GetWhere")
}

/// What a parcel carries of a stack: at least one, at most what the sender holds.
pub(crate) fn parcel_stack_quantity(requested: u32, held: u32) -> u32 {
    requested.clamp(1, held.max(1))
}

/// The parcel window's coin (platinum, gold, silver, copper) in copper.
pub(crate) fn parcel_window_copper(coin: [i32; 4]) -> u64 {
    let v = |n: i32| u64::try_from(n).unwrap_or(0);
    v(coin[0]) * 1000 + v(coin[1]) * 100 + v(coin[2]) * 10 + v(coin[3])
}

/// Moving `take` coins of a denomination worth `from` copper into the window's denomination worth `to`
/// copper: (coins taken from the purse, coins added to the window). Nothing is lost or made: a
/// remainder too small for the new denomination stays in the purse, and the window's counter takes at
/// most `room` coins.
pub(crate) fn parcel_coin_move(take: u64, from: u64, to: u64, room: u64) -> (u64, u64) {
    if from >= to {
        let k = from / to;
        let take = take.min(room / k);
        (take, take * k)
    } else {
        let k = to / from;
        let add = (take / k).min(room);
        (add * k, add)
    }
}

#[cfg(test)]
mod integrity_tests {
    use super::*;

    #[test]
    fn a_missing_connection_is_closed_only_for_a_closed_pool() {
        use crate::db::{Kind, kind};
        use mysql_async::{DriverError::PoolDisconnected, Error};
        let mut closed: Error = PoolDisconnected.into();
        assert_eq!(kind(&no_connection(&mut closed)), Kind::Closed);
        let mut down = Error::Io(std::io::Error::other("refused").into());
        let e = no_connection(&mut down);
        assert_eq!(kind(&e), Kind::Again);
        assert!(e.to_string().contains("refused"), "{e}");
    }

    #[test]
    fn a_stack_parcel_carries_no_more_than_the_sender_holds() {
        assert_eq!(parcel_stack_quantity(1000, 1), 1);
        assert_eq!(parcel_stack_quantity(0, 20), 1);
        assert_eq!(parcel_stack_quantity(7, 20), 7);
        assert_eq!(parcel_stack_quantity(u32::MAX, 20), 20);
    }

    #[test]
    fn the_window_coin_is_what_a_money_parcel_carries() {
        assert_eq!(parcel_window_copper([5, 0, 0, 0]), 5000);
        assert_eq!(parcel_window_copper([1, 2, 3, 4]), 1234);
        assert_eq!(parcel_window_copper([0; 4]), 0);
        assert_eq!(parcel_window_copper([-5, 0, 0, 1]), 1);
    }

    #[test]
    fn moving_coin_into_the_window_keeps_the_total() {
        // purse platinum into a copper counter (the window may count in any denomination)
        let (take, add) = parcel_coin_move(3_000_000, 1000, 1, i32::MAX as u64);
        assert_eq!((take, add), (2_147_483, 2_147_483_000));
        assert_eq!(take * 1000, add);
        // copper into a platinum counter: 1500 copper moves 1 platinum, 500 stay
        assert_eq!(parcel_coin_move(1500, 1, 1000, 100), (1000, 1));
        // the window's room bounds what moves
        assert_eq!(parcel_coin_move(10, 1000, 1000, 4), (4, 4));
        assert_eq!(parcel_coin_move(10, 1, 1, 0), (0, 0));
    }

    #[test]
    fn a_parcel_takes_an_item_only_from_where_the_removal_looks() {
        use crate::client::Client;
        use crate::item_instance::{Serials, test_item};
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let id = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let it = test_item(500, |d| {
            d.Stackable = 1;
            d.StackSize = 20;
        });
        let mut serials = Serials::default();
        let put = |s: &mut Server, slot: i16, n: i16, serials: &mut Serials| {
            let inst = ItemInstance::new(it.clone(), n, serials);
            let serial = inst.serial_number;
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
            serial
        };
        let in_bag_slot = put(&mut s, invslot::GENERAL_BEGIN, 5, &mut serials);
        assert_eq!(s.serial_quantity(id, in_bag_slot), 5);
        // in the trade window it would be sent and stay: the search finds nothing
        let in_trade = put(&mut s, invslot::TRADE_BEGIN, 9, &mut serials);
        assert_eq!(s.serial_quantity(id, in_trade), 0);
        assert_eq!(s.serial_quantity(id, 123_456), 0);
    }

    /// `Client::Client`'s `parcel_timer(RuleI(Parcel, ParcelDeliveryDelay))`: a client keeps the delay the rule had when
    /// it was made, timed from then. Before, it was made with 30 s and took the rule's delay at each send (a 0 was not
    /// taken).
    #[test]
    fn the_parcel_timer_runs_from_the_clients_creation() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        assert!(s.rules.set("Parcel:ParcelDeliveryDelay", "6000"));
        crate::timer::set_for_test(1000);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        crate::timer::set_for_test(7001);
        assert!(c.parcel.timer.check());
    }

    /// The COMMIT is made and its reply lost: the parcel is there, so the send went through.
    #[tokio::test]
    async fn a_parcel_whose_commit_reply_is_lost_is_sent() {
        let tables: &[(&str, &str)] = &[
            ("character_parcels", ""),
            ("character_parcels_containers", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let mut c = through.conn().await.unwrap();
            faults
                .lose_commit_reply
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let parcel = CharacterParcels {
                char_id: 7,
                item_id: 1001,
                ..Default::default()
            };
            let bag = vec![CharacterParcelsContainers::default()];
            let id = write_parcel(&through, &mut c, parcel, bag, None)
                .await
                .unwrap();
            assert!(id != 0);
            assert!(
                !faults
                    .lose_commit_reply
                    .load(std::sync::atomic::Ordering::SeqCst),
                "a reply was lost"
            );
        })
        .await;
    }

    /// More charges than one item can hold are not cut down and the row deleted: the parcel stays.
    #[tokio::test]
    async fn a_parcel_too_large_for_one_stack_is_kept() {
        use crate::client::{Client, ClientState};
        use crate::item_data::{DbItems, ItemData};
        use std::sync::Arc;
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut src = DbItems::default();
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 9002;
        d.Stackable = 1;
        d.StackSize = 20;
        src.insert(d);
        s.items.source = Box::new(src);
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.client_state = ClientState::Connected;
        c.items.loaded = true;
        c.parcel.count = 1;
        c.parcel.parcels.insert(
            1,
            CharacterParcels {
                id: 1,
                char_id: 9,
                item_id: 9002,
                quantity: 40_000,
                slot_id: 1,
                ..Default::default()
            },
        );
        let id = s.entity.add_client(c);
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        let d: Vec<u8> = [u32::from(npc), u32::from(id), 1, 9002]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_shop_retrieve_parcel(id, &d).await;
        let c = s.cl(id).unwrap();
        // with this database down a claim would keep the parcel too: the message shows it was the size
        let said = |text: &[u8]| {
            c.outbox
                .iter()
                .any(|(_, d)| d.windows(text.len()).any(|w| w == text))
        };
        assert!(said(b"too large to hand out"));
        assert!(c.parcel.parcels.contains_key(&1));
        assert_eq!(c.items.inv.top_items().count(), 0);
    }

    #[tokio::test]
    async fn a_parcel_with_an_unreadable_augment_stays() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [
            ("character_parcels", ""),
            ("character_parcels_containers", ""),
            ("items", "id IN (1001, 1002, 17005)"),
            ("inventory", ""),
        ];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id, npc) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.cl(id).unwrap().items.loaded = true;
            let cid = s.entity.clients[&id].character_id;
            let parcels = db.t("character_parcels");
            let contents = db.t("character_parcels_containers");
            let items = db.t("items");
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {parcels} (id, char_id, item_id, aug_slot_1, slot_id, quantity) VALUES (1, {cid}, 17005, 0, 1, 1), (2, {cid}, 1001, 1002, 2, 1)"),
                format!("INSERT INTO {contents} (parcels_id, slot_id, item_id, aug_slot_1, quantity) VALUES (1, 0, 1001, 1002, 1)"),
            ] {
                c.query_drop(q).await.unwrap();
            }
            for p in super::read_parcel_rows(&db, cid).await {
                s.cl(id).unwrap().parcel.parcels.insert(p.slot_id, p);
            }
            let take = |slot: u32, item: u32| {
                [u32::from(npc), 0, slot, item]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<u8>>()
            };
            let rows = format!("SELECT COUNT(*) FROM {parcels}");
            // the bag and the other item are read, the augment can not be
            s.load_items(vec![1001, 17005]).await;
            c.query_drop(format!("ALTER TABLE {items} RENAME COLUMN Name TO gone")).await.unwrap();
            s.do_parcel_retrieve(id, &take(2, 1001)).await;
            assert_eq!(c.query_first::<i64, _>(&rows).await.unwrap(), Some(2), "the item");
            s.do_parcel_retrieve(id, &take(1, 17005)).await;
            assert_eq!(c.query_first::<i64, _>(&rows).await.unwrap(), Some(2), "the bag");
            // and read again it is handed out
            c.query_drop(format!("ALTER TABLE {items} RENAME COLUMN gone TO Name")).await.unwrap();
            s.do_parcel_retrieve(id, &take(2, 1001)).await;
            assert_eq!(c.query_first::<i64, _>(&rows).await.unwrap(), Some(1));
        })
        .await;
    }

    /// A parcel row has no place for custom data: such an item is not sent. Before, it went without it. An item
    /// with only the hero's forge model of its own row is sent; before, it was refused after a login.
    #[tokio::test]
    async fn an_item_with_custom_data_is_not_sent() {
        use mysql_async::prelude::Queryable;
        let t = [
            ("character_data", "id = 0"),
            ("character_parcels", ""),
            ("character_parcels_containers", ""),
            ("inventory", ""),
        ];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id, npc) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            let mut c = db.conn().await.unwrap();
            let who = db.t("character_data");
            c.query_drop(format!("INSERT INTO {who} (id, name) VALUES (77, 'Far')"))
                .await
                .unwrap();
            let mut thing: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (thing.ID, thing.NoDrop) = (1001, 1);
            let mut serials = crate::item_instance::Serials::default();
            let mut it = ItemInstance::new(std::sync::Arc::new(thing), 1, &mut serials);
            it.custom_data.insert("maker".into(), "me".into());
            let slot = invslot::GENERAL_BEGIN;
            let cl = s.cl(id).unwrap();
            cl.items.loaded = true;
            cl.parcel.enabled = true;
            cl.items.inv.put_item(slot, it);
            let mut p: Parcel_Struct = eq_rof2::pod::zeroed();
            (p.npc_id, p.item_slot, p.quantity) = (u32::from(npc), slot as u32, 1);
            p.money_flag = PARCEL_SEND_ITEMS;
            crate::pod::strn0cpy(&mut p.send_to, b"Far");
            s.do_parcel_send(id, &p).await;
            let rows = format!("SELECT COUNT(*) FROM {}", db.t("character_parcels"));
            assert_eq!(c.query_first::<i64, _>(rows).await.unwrap(), Some(0));
            assert!(s.cl(id).unwrap().items.inv.get(slot).is_some());
            // the hero's forge model a load gives an item is its own, not an ornament: it is sent
            let mut armor: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (armor.ID, armor.NoDrop, armor.HerosForgeModel) = (1002, 1, 7);
            let mut it = ItemInstance::new(std::sync::Arc::new(armor), 1, &mut serials);
            it.ornament_hero_model = 7;
            s.cl(id).unwrap().items.inv.put_item(slot + 1, it);
            p.item_slot = (slot + 1) as u32;
            s.do_parcel_send(id, &p).await;
            let rows = format!("SELECT COUNT(*) FROM {}", db.t("character_parcels"));
            assert_eq!(c.query_first::<i64, _>(rows).await.unwrap(), Some(1));
        })
        .await;
    }
}
