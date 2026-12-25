//! zone/inventory.cpp and the item handlers of zone/client_packet.cpp: the client's inventory in
//! the zone (Client::SwapItem, SwapItemResync, DeleteItemInInventory, PushItemOnCursor,
//! PutItemInInventory, SummonItem, SendItemPacket, SendCursorBuffer, CheckLoreConflict,
//! IsValidSlot, IsBankSlot, RemoveNoRent, RemoveDuplicateLore, MoveSlotNotAllowed, IsAugmentRestricted),
//! Client::BulkSendInventoryItems (client_process.cpp), the zone-in inventory load, and the
//! OP_MoveItem / OP_DeleteItem / OP_ItemLinkResponse handlers.
//!
//! Every change is saved the moment it happens, as the C++ does. A client whose inventory could
//! not be read (a database error) gets no inventory writes at all, so a failed load can never wipe
//! the stored items.

use std::collections::HashMap;

use eq_rof2::ops::*;

use crate::db::R;
use crate::inventory_db::LoadCtx;
use crate::inventory_profile::{
    INV_WHERE_CURSOR, INV_WHERE_SHARED_BANK, INVALID_INDEX, InventoryProfile, SwapFail, invaug,
    invbag, invslot,
};
use crate::item_data::{DbItems, ItemData, ItemDataExt, ItemSource, item};
use crate::item_instance::{ItemInstance, Serials};
use crate::{Server, log};
use eq_db_repos::tables::{
    character_alt_currency::CharacterAltCurrency, character_currency::CharacterCurrency,
};

/// Chat:: colours used here
pub mod chat_color {
    pub const WHITE: u32 = 0;
    pub const RED: u32 = 13;
    pub const LIME: u32 = 14;
    pub const YELLOW: u32 = 15;
    pub const LOOT: u32 = 286;
}

/// ItemPacketType
pub mod packet_type {
    pub const VIEW_LINK: i32 = 0x00;
    pub const MERCHANT: i32 = 0x64;
    pub const LOOT: i32 = 0x66;
    pub const TRADE_VIEW: i32 = 0x65;
    pub const TRADE: i32 = 0x67;
    pub const WORLD_CONTAINER: i32 = 0x6B;
    pub const CHAR_INVENTORY: i32 = 0x69;
    pub const LIMBO: i32 = 0x6A;
    pub const TRIBUTE_ITEM: i32 = 0x6C;
    pub const GUILD_TRIBUTE_ITEM: i32 = 0x6D;
}

/// USE_NPC_RANGE2 (200 squared)
pub const USE_NPC_RANGE2: f32 = 200.0 * 200.0;

/// The zone's item state (the C++ globals: `database` items, the serial counter).
pub struct Items {
    pub source: Box<dyn ItemSource>,
    pub serials: Serials,
    /// Handle_OP_MoveItem's TransactionBegin .. TransactionCommit: the saves made in between are
    /// collected and written as one transaction by the write-behind queue.
    pub(crate) tx_ops: Vec<InvOp>,
    pub(crate) tx_open: bool,
    /// what each transaction held when it was submitted
    #[cfg(test)]
    pub(crate) batches: Vec<Vec<String>>,
    /// the saves made now move something to somebody else who has it written: they are not dropped for
    /// being late
    pub(crate) moving: bool,
    /// the second character of a trade: their saves are held beside those of `tx_only`, as `InvOp::Of`
    pub(crate) tx_with: Option<u32>,
    /// only this character's saves are held (`hold_pay`): a script run meanwhile may touch another's
    pub(crate) tx_only: Option<u32>,
}

impl Items {
    /// whether `hold_pay(cid)` is open
    pub(crate) fn holds_for(&self, cid: u32) -> bool {
        self.tx_open && self.tx_only == Some(cid)
    }
}

/// One queued inventory write.
pub(crate) enum InvOp {
    /// SaveInventory(character_id, inst or nullptr, slot)
    Slot(i16, Option<ItemInstance>),
    /// SaveCursor
    Cursor(std::collections::VecDeque<ItemInstance>),
    /// A statement that commits with the saves beside it (the world container's rows)
    Sql(String),
    /// The coin and a currency balance that pay for, or are paid for, the items beside them
    Coin(Box<CharacterCurrency>),
    Balance(CharacterAltCurrency),
    /// Coin added to the purse row as it stands (copper, silver, gold, platinum; negative: taken), for a
    /// job that may be written after the character has saved a later purse; with the id that makes a second
    /// run change nothing
    CoinChange([i64; 4], u64),
    /// An op of another character than the job's
    Of(u32, Box<InvOp>),
}

/// The held inventory saves as `inv` has those slots now, for saves made late: what has arrived in
/// an emptied slot since is not cleared.
pub(crate) fn as_it_stands(ops: &mut [InvOp], inv: &InventoryProfile) {
    for op in ops {
        match op {
            InvOp::Slot(s, inst) => *inst = inv.get(*s).cloned(),
            InvOp::Cursor(cur) => *cur = inv.cursor.clone(),
            InvOp::Sql(_)
            | InvOp::Coin(_)
            | InvOp::Balance(_)
            | InvOp::CoinChange(..)
            | InvOp::Of(..) => {}
        }
    }
}

impl Default for Items {
    fn default() -> Self {
        Items {
            source: Box::new(DbItems::default()),
            serials: Serials::default(),
            tx_ops: vec![],
            tx_open: false,
            #[cfg(test)]
            batches: vec![],
            moving: false,
            tx_with: None,
            tx_only: None,
        }
    }
}

/// A client's inventory and what the item packets need.
#[derive(Default)]
pub struct ClientItems {
    /// m_inv
    pub inv: InventoryProfile,
    /// GetInventory read the tables without a database error: inventory writes are allowed.
    pub loaded: bool,
    /// The instances the queued item packets point at (`EQ::ItemInstance*` values).
    pub refs: HashMap<u64, eq_rof2::ItemInstance>,
    next_ref: u64,
}

impl Default for InventoryProfile {
    fn default() -> Self {
        InventoryProfile::new(-1, true, false)
    }
}

impl ClientItems {
    /// ItemInstance::Serialize(slot_id): an InternalSerializedItem_Struct whose pointer the RoF2
    /// encoder resolves through `refs`.
    pub fn serialize(&mut self, inst: &ItemInstance, slot_id: i16) -> Vec<u8> {
        self.next_ref += 1;
        let ptr = self.next_ref;
        self.refs.insert(ptr, inst.to_rof2());
        let mut b = slot_id.to_le_bytes().to_vec();
        b.extend([0u8; 6]);
        b.extend(ptr.to_le_bytes());
        b
    }
}

/// The 12-byte MoveItem_Struct / DeleteItem_Struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveItem {
    pub from_slot: u32,
    pub to_slot: u32,
    pub number_in_stack: u32,
}

impl MoveItem {
    pub fn parse(d: &[u8]) -> Option<MoveItem> {
        if d.len() != 12 {
            return None;
        }
        let u = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        Some(MoveItem {
            from_slot: u(0),
            to_slot: u(4),
            number_in_stack: u(8),
        })
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut b = self.from_slot.to_le_bytes().to_vec();
        b.extend(self.to_slot.to_le_bytes());
        b.extend(self.number_in_stack.to_le_bytes());
        b
    }
}

/// The link body for item `id` with lore group `lg`: the action nibble, the item and the six
/// augments in `w` hex digits (5 in the 56 char RoF2 body; a client with another
/// `SAY_LINK_BODY_SIZE` widens them: 7 fields + 21 fixed characters), then the evolving nibble,
/// group, level, ornament and hash.
fn link_body(
    id: u32,
    aug: [u32; 6],
    is_evolving: u32,
    lg: u32,
    ornament_icon: u32,
    w: usize,
) -> String {
    let mask = if w >= 8 {
        u32::MAX
    } else {
        (1u32 << (4 * w)) - 1
    };
    format!(
        "{:1X}{:0w$X}{:0w$X}{:0w$X}{:0w$X}{:0w$X}{:0w$X}{:0w$X}{:1X}{:04X}{:02X}{:05X}{:08X}",
        0,
        id & mask,
        aug[0] & mask,
        aug[1] & mask,
        aug[2] & mask,
        aug[3] & mask,
        aug[4] & mask,
        aug[5] & mask,
        is_evolving & 0xF,
        lg & 0xFFFF,
        0,
        ornament_icon & 0xF_FFFF,
        0
    )
}

fn link_width() -> usize {
    (eq_rof2::say_link_body_size().saturating_sub(21) / 7).max(1)
}

fn link_wrap(body: String, text: String) -> String {
    if text.is_empty() {
        return "<LINKER ERROR>".into();
    }
    format!("{x}{body}{text}{x}", x = '\x12')
}

/// `SAYLINK_ITEM_ID`: the item id of a quest saylink (0xFFFFF unless an eq_rof2 extension says another)
pub fn saylink_item_id() -> u32 {
    eq_rof2::saylink_item_id()
}
/// `EQ::constants::SAY_LINK_TEXT_SIZE`
const SAY_LINK_TEXT_SIZE: usize = 256;

/// `EQ::SayLinkEngine::GenerateQuestSaylink`'s link: the saylink item id, the saylink's id in the
/// first augment (the second for a silent link) and `text` shown. An empty text, or a link longer
/// than `SAY_LINK_MAXIMUM_SIZE`, is "<LINKER ERROR>".
pub fn quest_saylink(saylink_id: u32, silent: bool, text: &str) -> String {
    let mut aug = [0; 6];
    aug[usize::from(silent)] = saylink_id;
    let body = link_body(saylink_item_id(), aug, 0, 0, 0, link_width());
    if text.chars().count() > SAY_LINK_TEXT_SIZE {
        return "<LINKER ERROR>".into();
    }
    link_wrap(body, text.to_string())
}

/// SharedDatabase::CreateItemLink (`EQ::SayLinkEngine`, `SayLinkItemData`): 0x12 + the link body (56 chars
/// for RoF2, or the width `eq_rof2::say_link_body_size()` says) + the name + 0x12.
pub fn item_link(item: Option<&ItemData>) -> String {
    let (id, lg) = item.map_or((0, 0), |i| (i.ID, i.LoreGroup as u32));
    let body = link_body(id, [0; 6], 0, lg, 0, link_width());
    link_wrap(body, item.map_or("null".to_string(), |i| i.name()))
}

/// `EQ::SayLinkEngine` with `SayLinkItemData` and `SetTaskUse` (a task reward): the body's hash is 0x14505DC2;
/// `text` replaces the item's name when given (`SetProxyText`)
pub fn item_link_task(item: &ItemData, text: Option<&str>) -> String {
    let mut body = link_body(item.ID, [0; 6], 0, item.LoreGroup as u32, 0, link_width());
    body.truncate(body.len() - 8);
    body.push_str(&format!("{:08X}", 0x1450_5DC2u32));
    link_wrap(body, text.map_or_else(|| item.name(), str::to_string))
}

/// `EQ::SayLinkEngine` with `SayLinkLootItem`: the link of an NPC loot item, with its augments (an
/// unknown item gives the same empty "null" link as `item_link`).
pub fn item_link_loot(item: Option<&ItemData>, augs: [u32; 6]) -> String {
    let Some(i) = item else {
        return item_link(None);
    };
    let body = link_body(i.ID, augs, 0, i.LoreGroup as u32, 0, link_width());
    link_wrap(body, i.name())
}

/// `EQ::SayLinkEngine` with `SayLinkItemInst`: the link of an item instance, with its augments, the evolving
/// flag and the ornament icon.
pub fn item_link_inst(inst: &crate::item_instance::ItemInstance) -> String {
    let body = link_body(
        inst.item.ID,
        inst.augment_ids(),
        u32::from(inst.is_evolving()),
        inst.item.LoreGroup as u32,
        inst.ornament_icon,
        link_width(),
    );
    link_wrap(body, inst.item.name())
}

/// Client::IsAugmentRestricted
pub fn is_augment_restricted(item_type: u8, restriction: u32) -> bool {
    let allowed: &[u8] = match restriction {
        0 => return false,
        1 => &[10],
        2 => &[0, 3, 2, 45, 1, 4, 35, 5],
        3 => &[0, 3, 2, 45],
        4 => &[1, 4, 35, 5],
        5 => &[0],
        6 => &[3],
        7 => &[2],
        8 => &[45],
        9 => &[1],
        10 => &[4],
        11 => &[35],
        12 => &[5],
        13 => &[8],
        14 => &[0, 3, 45],
        15 => &[3, 45],
        _ => return true,
    };
    !allowed.contains(&item_type)
}

/// Client::IsValidSlot
pub fn is_valid_slot(inv: &InventoryProfile, slot: u32) -> bool {
    use invbag::*;
    use invslot::*;
    let r = |lo: i16, hi: i16| (lo as u32..=hi as u32).contains(&slot);
    if r(POSSESSIONS_BEGIN, POSSESSIONS_END) {
        return (1u64 << slot) & inv.lookup.possessions != 0;
    }
    if r(GENERAL_BAGS_BEGIN, GENERAL_BAGS_END) {
        let t = GENERAL_BEGIN as u32 + (slot - GENERAL_BAGS_BEGIN as u32) / SLOT_COUNT as u32;
        return (1u64 << t) & inv.lookup.possessions != 0;
    }
    if r(BANK_BEGIN, BANK_END) {
        return slot - (BANK_BEGIN as u32) < inv.lookup.bank as u32;
    }
    if r(BANK_BAGS_BEGIN, BANK_BAGS_END) {
        return (slot - BANK_BAGS_BEGIN as u32) / (SLOT_COUNT as u32) < inv.lookup.bank as u32;
    }
    slot == INVALID_INDEX as u32
        || slot == slotCursor as u32
        || r(CURSOR_BAG_BEGIN, CURSOR_BAG_END)
        || r(TRIBUTE_BEGIN, TRIBUTE_END)
        || r(GUILD_TRIBUTE_BEGIN, GUILD_TRIBUTE_END)
        || r(SHARED_BANK_BEGIN, SHARED_BANK_END)
        || r(SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END)
        || r(TRADE_BEGIN, TRADE_END)
        || r(WORLD_BEGIN, WORLD_END)
}

/// Client::IsBankSlot
pub fn is_bank_slot(slot: u32) -> bool {
    use invbag::*;
    use invslot::*;
    let r = |lo: i16, hi: i16| (lo as u32..=hi as u32).contains(&slot);
    r(BANK_BEGIN, BANK_END)
        || r(BANK_BAGS_BEGIN, BANK_BAGS_END)
        || r(SHARED_BANK_BEGIN, SHARED_BANK_END)
        || r(SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END)
}

/// Client::CheckLoreConflict
pub fn check_lore_conflict(inv: &InventoryProfile, item: &ItemData) -> bool {
    if item.LoreFlag == 0 || item.LoreGroup == 0 {
        return false;
    }
    if item.LoreGroup == -1 {
        return inv.has_item(item.ID, 0, !INV_WHERE_SHARED_BANK) != INVALID_INDEX;
    }
    inv.has_item_by_lore_group(item.LoreGroup as u32, !INV_WHERE_SHARED_BANK) != INVALID_INDEX
}

/// The lore test of SendCursorBuffer and the summon-on-cursor branch of SwapItem: false when the
/// cursor item duplicates a lore item outside the cursor and shared bank.
fn cursor_lore_pass(inv: &InventoryProfile, it: &ItemData) -> bool {
    let wh = !(INV_WHERE_SHARED_BANK | INV_WHERE_CURSOR);
    if it.LoreGroup == -1 {
        inv.has_item(it.ID, 0, wh) == INVALID_INDEX
    } else if it.LoreGroup != 0 {
        inv.has_item_by_lore_group(it.LoreGroup as u32, wh) == INVALID_INDEX
    } else {
        true
    }
}

/// Which save a slot change needs.
pub(crate) enum Save<'a> {
    /// SaveInventory(character_id, m_inv[slot], slot)
    Slot(i16),
    /// SaveInventory(character_id, nullptr, slot)
    Clear(i16),
    /// SaveInventory(character_id, inst, slot)
    Inst(&'a ItemInstance, i16),
    /// SaveCursor(character_id, ...)
    Cursor,
}

/// `Client::SlotConvert2`: the material slot of an armor slot; every other slot gives 0 (the head).
fn slot_convert2(slot: i16) -> usize {
    match slot {
        invslot::slotHead => 0,
        invslot::slotChest => 1,
        invslot::slotArms => 2,
        invslot::slotWrist1 => 3,
        invslot::slotHands => 4,
        invslot::slotLegs => 5,
        invslot::slotFeet => 6,
        _ => 0,
    }
}

impl Server {
    /// One inventory save of the C++. The write is queued (the caller never sees a database error
    /// there: it is logged by the writer); true unless the inventory was not loaded.
    pub(crate) async fn inv_save(&mut self, id: u16, what: Save<'_>) -> bool {
        let Some(cl) = self.entity.clients.get(&id) else {
            return false;
        };
        if !cl.items.loaded {
            log!(
                Error,
                "Inventory of [{}] was not loaded: save skipped",
                String::from_utf8_lossy(&cl.name)
            );
            return false;
        }
        let cid = cl.character_id;
        let inv = &cl.items.inv;
        #[cfg(test)]
        {
            let saved = match &what {
                Save::Inst(i, _) => Some(*i),
                Save::Slot(s) => inv.get(*s),
                _ => None,
            };
            if saved.is_some_and(|i| i.id() == 2002) {
                self.writer.journal.lock().unwrap().push("flour saved");
            }
        }
        let op = match what {
            Save::Slot(s) | Save::Clear(s) | Save::Inst(_, s) if by_queue(s) => {
                InvOp::Cursor(inv.cursor.clone())
            }
            Save::Slot(s) => slot_save(inv, s),
            Save::Clear(s) => InvOp::Slot(s, None),
            Save::Inst(i, s) => InvOp::Slot(s, Some(i.clone())),
            Save::Cursor => InvOp::Cursor(inv.cursor.clone()),
        };
        if self.saves_held(cid) {
            self.hold_op(cid, op);
        } else {
            let ops = std::sync::Arc::new(vec![op]);
            let job = move |db| write_inventory(db, cid, ops.clone(), false);
            let moving = self.items.moving;
            // boxed: a save deep in a quest or a death adds nothing to the frames above it
            Box::pin(self.writer.submit_item(cid, job, moving, None)).await;
        }
        true
    }

    /// SharedDatabase::GetItem
    pub fn get_item(&self, id: u32) -> Option<std::sync::Arc<ItemData>> {
        self.items.source.get_item(id)
    }

    /// Makes item ids available to get_item (a database-backed item source reads them).
    pub async fn load_items(&mut self, ids: Vec<u32>) {
        let db = self.db.clone();
        let rules = self.rules.clone();
        crate::db::ok(self.items.source.load(&db, &rules, ids).await, "LoadItems");
    }

    /// The zone-in inventory load of Handle_Connect_OP_ZoneEntry: ClearOldRecastTimestamps,
    /// SetGMInventory(true), GetInventory. Returns `loaditems`.
    pub async fn load_inventory(&mut self, id: u16) -> bool {
        let exp = self.rules.i("World:ExpansionSettings");
        let client_based = self.rules.b("World:UseClientBasedExpansionSettings");
        let fv = self.rules.i("World:FVNoDropFlag");
        let Some(cl) = self.cl(id) else { return false };
        let cid = cl.character_id;
        let mut inv = InventoryProfile::new(exp, client_based, true);
        inv.fv_no_drop_rule = fv;
        let db = self.db.clone();
        let rules = self.rules.clone();
        let r: R<bool> = async {
            let mut c = db.conn().await?;
            db.clear_old_recast_timestamps(&mut c, cid).await?;
            let mut ctx = LoadCtx {
                items: self.items.source.as_mut(),
                rules: &rules,
                serials: &mut self.items.serials,
            };
            db.get_inventory(&mut c, &mut ctx, cid, &mut inv).await
        }
        .await;
        let Some(cl) = self.cl(id) else { return false };
        match r {
            Ok(loaded) => {
                cl.items.inv = inv;
                cl.items.loaded = true;
                loaded
            }
            Err(e) => {
                // fixed: the C++ sees an empty result and plays on with an empty inventory that
                // later saves (cursor rewrite, moves) write over the stored items
                log!(
                    Error,
                    "Inventory load for character [{cid}] failed ({e}): inventory changes will not be saved"
                );
                cl.items.inv = InventoryProfile::new(exp, client_based, true);
                cl.items.loaded = false;
                false
            }
        }
    }

    /// `load_inventory` from rows a task read (zone_entry.rs): the items they name are taken into the
    /// item source, the inventory is built here and its rows go back to the database through the
    /// write-behind queue. Returns `loaditems`.
    pub async fn apply_zone_in_inventory(
        &mut self,
        id: u16,
        raw: Result<crate::inventory_db::InventoryRaw, String>,
        item_rows: Vec<eq_db_repos::tables::items::Items>,
    ) -> bool {
        let exp = self.rules.i("World:ExpansionSettings");
        let client_based = self.rules.b("World:UseClientBasedExpansionSettings");
        let fv = self.rules.i("World:FVNoDropFlag");
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return false;
        };
        let mut inv = InventoryProfile::new(exp, client_based, true);
        inv.fv_no_drop_rule = fv;
        let built = match raw {
            Ok(mut raw) => {
                let rules = self.rules.clone();
                self.items.source.absorb(&item_rows, &rules);
                let mut ctx = LoadCtx {
                    items: self.items.source.as_mut(),
                    rules: &rules,
                    serials: &mut self.items.serials,
                };
                Ok(crate::inventory_db::build_inventory(
                    &mut raw, &mut ctx, cid, &mut inv,
                ))
            }
            Err(e) => Err(e),
        };
        let Some(cl) = self.cl(id) else { return false };
        match built {
            Ok(b) => {
                cl.items.inv = inv;
                cl.items.loaded = true;
                let loaded = b.loaded;
                if !b.queue.is_empty() || !b.bad_bank_slots.is_empty() {
                    let (queue, bad) = (b.queue, b.bad_bank_slots);
                    // queued in order with the character's later saves (the rows must not land after them)
                    self.writer
                        .submit(cid, move |db| {
                            let (queue, bad) = (queue.clone(), bad.clone());
                            async move {
                                let r: crate::db::R<()> = async {
                                    let mut c = db.conn().await?;
                                    let slots = bad.iter().copied();
                                    if db.shared_bank_moved_on(&mut c, cid, slots).await? {
                                        return Ok(());
                                    }
                                    if !queue.is_empty() {
                                        db.repo::<eq_db_repos::tables::inventory::Inventory>()
                                            .replace_many(&mut c, &queue)
                                            .await?;
                                    }
                                    for s in &bad {
                                        db.save_inventory(&mut c, cid, None, *s).await?;
                                    }
                                    Ok(())
                                }
                                .await;
                                crate::db::ok(r, "SaveZoneInInventory");
                            }
                        })
                        .await;
                }
                loaded
            }
            Err(e) => {
                log!(
                    Error,
                    "Inventory load for character [{cid}] failed ({e}): inventory changes will not be saved"
                );
                cl.items.inv = InventoryProfile::new(exp, client_based, true);
                cl.items.loaded = false;
                false
            }
        }
    }

    /// The inventory packets of Handle_Connect_OP_ZoneEntry: BulkSendInventoryItems and the
    /// cursor queue after its front, with the GM-inventory switch around them.
    pub async fn send_zone_in_inventory(&mut self, id: u16) {
        let Some(cl) = self.cl(id) else { return };
        let gm = cl.get_gm();
        if gm {
            cl.items.inv.set_gm_inventory(true);
        }
        self.bulk_send_inventory_items(id).await;
        let Some(cl) = self.cl(id) else { return };
        let rest: Vec<ItemInstance> = cl.items.inv.cursor.iter().skip(1).cloned().collect();
        for inst in &rest {
            self.send_item_packet(id, invslot::slotCursor, inst, packet_type::LIMBO);
        }
        if let Some(cl) = self.cl(id) {
            cl.items.inv.set_gm_inventory(gm);
        }
    }

    /// Client::BulkSendInventoryItems
    pub async fn bulk_send_inventory_items(&mut self, id: u16) {
        let mut tm = crate::zone_entry::StepTimer::new("bulk_send_inventory_items");
        // linkdead trade items go back into the inventory
        for slot in invslot::TRADE_BEGIN..=invslot::TRADE_END {
            let Some(cl) = self.cl(id) else { return };
            let Some(inst) = cl.items.inv.pop_item(slot) else {
                continue;
            };
            let is_arrow = inst.item.ItemType == item::ITEM_TYPE_ARROW;
            let free =
                cl.items
                    .inv
                    .find_free_slot(inst.is_class_bag(), true, inst.item.Size, is_arrow);
            log!(
                Inventory,
                "Incomplete Trade Transaction: Moving [{}] from slot [{slot}] to [{free}]",
                inst.item.name()
            );
            // the bulk send below shows it
            self.return_trade_item(id, slot, free, inst, false).await;
        }
        tm.step("trade slots");
        let name = self.cl(id).map(|c| c.name.clone()).unwrap_or_default();
        let expired = match self.zone_in_no_rent.remove(&id) {
            Some(v) => v,
            None => {
                self.db
                    .no_rent_expired(&eq_db_repos::latin1_decode(&name))
                    .await
            }
        };
        if expired {
            if self.rules.b("Inventory:TransformSummonedBags") {
                self.disenchant_summoned_bags(id).await;
            }
            self.remove_no_rent(id, false).await;
        }
        tm.step("no rent");
        self.remove_duplicate_lore(id).await;
        tm.step("duplicate lore");
        self.move_slot_not_allowed(id, false).await;
        tm.step("slots not allowed");

        let lazy_bank = self.rules.b("Inventory:LazyLoadBank");
        let Some(cl) = self.cl(id) else { return };
        let mut ob = vec![];
        let mut send = vec![];
        for s in invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END {
            if let Some(i) = cl.items.inv.get(s) {
                send.push((s, i.clone()));
            }
        }
        if !lazy_bank {
            for s in (invslot::BANK_BEGIN..=invslot::BANK_END)
                .chain(invslot::SHARED_BANK_BEGIN..=invslot::SHARED_BANK_END)
            {
                if let Some(i) = cl.items.inv.get(s) {
                    send.push((s, i.clone()));
                }
            }
        }
        for (s, i) in &send {
            ob.extend(cl.items.serialize(i, *s));
        }
        cl.queue(OP_CharInventory, ob);
        tm.step("serialize");
        tm.finish();
    }

    /// Client::SendItemPacket
    pub fn send_item_packet(&mut self, id: u16, slot: i16, inst: &ItemInstance, ptype: i32) {
        let Some(cl) = self.cl(id) else { return };
        if ptype != packet_type::MERCHANT && !cl.items.inv.slot_enabled(slot) {
            log!(Error, "Item not sent to merchant : slot [{slot}]");
            return;
        }
        let mut b = ptype.to_le_bytes().to_vec();
        b.extend(cl.items.serialize(inst, slot));
        let op = if ptype == packet_type::VIEW_LINK {
            OP_ItemLinkResponse
        } else {
            OP_ItemPacket
        };
        cl.queue(op, b);
    }

    pub(crate) fn send_item_packet_at(&mut self, id: u16, slot: i16, ptype: i32) {
        let inst = self.cl(id).and_then(|c| c.items.inv.get(slot).cloned());
        if let Some(i) = inst {
            self.send_item_packet(id, slot, &i, ptype);
        }
    }

    /// Client::SendCursorBuffer (RoF+): the next queued cursor item goes to the cursor, unless it
    /// is a lore duplicate (then it is destroyed and the next one tried).
    pub async fn send_cursor_buffer(&mut self, id: u16) {
        loop {
            let Some(cl) = self.cl(id) else { return };
            let Some(front) = cl.items.inv.cursor_item().cloned() else {
                return;
            };
            if cursor_lore_pass(&cl.items.inv, &front.item) {
                self.send_item_packet(id, invslot::slotCursor, &front, packet_type::LIMBO);
                return;
            }
            log!(
                Inventory,
                "([{}]) Duplicate lore items are not allowed - destroying item [{}](id:[{}]) on cursor",
                String::from_utf8_lossy(&cl.name),
                front.item.name(),
                front.id()
            );
            cl.message_string(chat_color::LOOT, 290);
            self.quest_destroy_item(id, &front);
            self.delete_item_in_inventory(id, invslot::slotCursor, 0, false, true)
                .await;
        }
    }

    /// Client::DeleteItemInInventory(slot_id, quantity, client_update, update_db)
    pub async fn delete_item_in_inventory(
        &mut self,
        id: u16,
        slot: i16,
        quantity: i16,
        client_update: bool,
        update_db: bool,
    ) {
        let Some(cl) = self.cl(id) else { return };
        let valid = is_valid_slot(&cl.items.inv, slot as i32 as u32);
        let del = |from: i16| MoveItem {
            from_slot: from as i32 as u32,
            to_slot: 0xFFFF_FFFF,
            number_in_stack: 0xFFFF_FFFF,
        };
        if cl.items.inv.get(slot).is_none() {
            if client_update && valid {
                cl.queue(OP_DeleteItem, del(slot).bytes());
            }
            return;
        }
        let evolve_id = cl.items.inv.get(slot).map_or(0, |i| i.evolving.id);
        let is_deleted = cl.items.inv.delete_item(slot, quantity);
        if is_deleted
            && evolve_id != 0
            && !(invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&slot)
        {
            let db = self.db.clone();
            let r = async {
                let mut c = db.conn().await?;
                db.repo::<eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems>()
                    .soft_delete(&mut c, evolve_id, None)
                    .await
            }
            .await;
            if let Err(e) = r {
                log!(Error, "Evolving item row {evolve_id} not deleted: {e}");
            }
        }
        if update_db {
            if slot == invslot::slotCursor {
                self.inv_save(id, Save::Cursor).await;
            } else {
                self.inv_save(id, Save::Slot(slot)).await;
            }
        }
        let Some(cl) = self.cl(id) else { return };
        if client_update && valid {
            // inst is only looked at for non-cursor slots, as in the C++
            let inst = (slot != invslot::slotCursor)
                .then(|| cl.items.inv.get(slot))
                .flatten();
            match inst {
                Some(i) => {
                    let op = if !i.is_stackable() && !is_deleted {
                        OP_DeleteCharge
                    } else {
                        OP_DeleteItem
                    };
                    for _ in 0..quantity.max(0) {
                        cl.queue(op, del(slot).bytes());
                    }
                }
                None => cl.queue(OP_MoveItem, del(slot).bytes()),
            }
        }
    }

    /// Client::PushItemOnCursor
    pub async fn push_item_on_cursor(
        &mut self,
        id: u16,
        mut inst: ItemInstance,
        client_update: bool,
    ) -> bool {
        self.evolve_loot_checks(id, invslot::slotCursor, &mut inst)
            .await;
        let Some(cl) = self.cl(id) else { return false };
        cl.items.inv.push_cursor(inst.clone());
        if client_update {
            self.send_item_packet(id, invslot::slotCursor, &inst, packet_type::LIMBO);
        }
        self.inv_save(id, Save::Cursor).await
    }

    /// Client::PutItemInInventory
    pub async fn put_item_in_inventory(
        &mut self,
        id: u16,
        slot: i16,
        mut inst: ItemInstance,
        client_update: bool,
    ) -> bool {
        if slot == invslot::slotCursor {
            return self.push_item_on_cursor(id, inst, client_update).await;
        }
        self.evolve_loot_checks(id, slot, &mut inst).await;
        let Some(cl) = self.cl(id) else { return false };
        cl.items.inv.put_item(slot, inst.clone());
        if client_update {
            self.send_item_packet(id, slot, &inst, packet_type::TRADE);
        }
        // CalcBonuses (inventory.cpp:1070)
        self.recalculate_bonuses(id);
        self.inv_save(id, Save::Inst(&inst, slot)).await
    }

    /// Client::SummonItem (to_slot defaults to slotCursor; charges -1 = the item's MaxCharges)
    #[allow(clippy::too_many_arguments)]
    pub async fn summon_item(
        &mut self,
        id: u16,
        item_id: u32,
        mut charges: i16,
        augs: [u32; 6],
        attuned: bool,
        mut to_slot: u16,
        ornament: (u32, u32, u32),
    ) -> bool {
        let mut ids = vec![item_id];
        ids.extend(augs);
        self.load_items(ids).await;
        let enforce_wear = self.rules.b("Inventory:EnforceAugmentWear");
        let enforce_restr = self.rules.b("Inventory:EnforceAugmentRestriction");
        let enforce_usable = self.rules.b("Inventory:EnforceAugmentUsability");
        let allow_invis = self.rules.b("Items:SummonItemAllowInvisibleAugments");
        let item = self.get_item(item_id);
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let Some(cl) = self.cl(id) else { return false };
        let msg = |cl: &mut crate::client::Client, m: String| cl.message(chat_color::RED, &m);
        let Some(item) = item else {
            msg(cl, format!("Item {item_id} does not exist."));
            return false;
        };
        if check_lore_conflict(&cl.items.inv, &item) {
            msg(
                cl,
                format!(
                    "You already have a lore {} ({item_id}) in your inventory.",
                    item_link(Some(&item))
                ),
            );
            return false;
        }
        if (!item.is_class_common() || item.AugType > 0) && augs.iter().any(|&a| a != 0) {
            msg(
                cl,
                "You can not augment an augment or a non-common class item.".into(),
            );
            return false;
        }
        let (mut classes, mut races, mut slots) = (item.Classes, item.Races, item.Slots);
        for i in 0..6 {
            let aslot = i + 1;
            let Some(aug) = &aug_items[i] else {
                if augs[i] != 0 {
                    msg(
                        cl,
                        format!(
                            "Augment {} in Augment Slot {aslot} does not exist.",
                            augs[i]
                        ),
                    );
                    return false;
                }
                continue;
            };
            if check_lore_conflict(&cl.items.inv, aug) {
                msg(
                    cl,
                    format!(
                        "You already have a lore {} ({}) in your inventory.",
                        item_link(Some(aug)),
                        { aug.ID }
                    ),
                );
                return false;
            }
            if aug.AugType == 0 {
                msg(
                    cl,
                    format!(
                        "{} ({}) in Augment Slot {aslot} is not an actual augment.",
                        item_link(Some(aug)),
                        { aug.ID }
                    ),
                );
                return false;
            }
            if enforce_wear {
                let t = item.AugSlotType[i];
                if t == item::AUG_TYPE_NONE || (1u32.wrapping_shl(t as u32 - 1)) & aug.AugType == 0
                {
                    msg(
                        cl,
                        format!(
                            "Augment {} ({}) in Augment Slot {aslot} is not capable of being socketed in to {} ({item_id}).",
                            item_link(Some(aug)),
                            augs[i],
                            item_link(Some(&item))
                        ),
                    );
                    return false;
                }
                if !allow_invis && item.AugSlotVisible[i] == 0 {
                    msg(
                        cl,
                        format!(
                            "{} ({item_id}) has not evolved enough to accept {} ({}) in Augment Slot {aslot}.",
                            item_link(Some(&item)),
                            item_link(Some(aug)),
                            augs[i]
                        ),
                    );
                    return false;
                }
            }
            if enforce_restr && is_augment_restricted(item.ItemType, aug.AugRestrict) {
                msg(
                    cl,
                    format!(
                        "{} ({}) in Augment Slot {aslot} is restricted from being augmented in to {} ({item_id}).",
                        item_link(Some(aug)),
                        augs[i],
                        item_link(Some(&item))
                    ),
                );
                return false;
            }
            if enforce_usable {
                if item.Classes != 0 && {
                    classes &= aug.Classes;
                    classes == 0
                } {
                    msg(
                        cl,
                        format!(
                            "{} ({}) in Augment Slot {aslot} will result in an item unusable by any class.",
                            item_link(Some(aug)),
                            augs[i]
                        ),
                    );
                    return false;
                }
                if item.Races != 0 && {
                    races &= aug.Races;
                    races == 0
                } {
                    msg(
                        cl,
                        format!(
                            "{} ({}) in Augment Slot {aslot} will result in an item unusable by any race.",
                            item_link(Some(aug)),
                            augs[i]
                        ),
                    );
                    return false;
                }
                if item.Slots != 0 && {
                    slots &= aug.Slots;
                    slots == 0
                } {
                    msg(
                        cl,
                        format!(
                            "{} ({}) in Augment Slot {aslot} will result in an item unusable in any slot.",
                            item_link(Some(aug)),
                            augs[i]
                        ),
                    );
                    return false;
                }
            }
        }
        if charges <= 0 && item.Stackable != 0 {
            charges = 1;
        } else if charges == -1 {
            charges = item.MaxCharges;
        }
        let cid = cl.character_id;
        let mut inst = ItemInstance::create_base(item.clone(), charges, &mut self.items.serials);
        // CreateItem(item, charges): PutAugment of 0s, SetAttuned(false), ornaments 0
        if item.RecastDelay != 0 {
            let db = self.db.clone();
            let ts = match db.conn().await {
                Ok(mut c) => crate::db::ok(
                    db.item_recast_timestamps(&mut c, cid).await,
                    "GetItemRecastTimestamps",
                ),
                Err(e) => crate::db::ok(Err(e), "GetItemRecastTimestamps"),
            };
            let key = if item.RecastType != item::RECAST_TYPE_UNLINKED_ITEM {
                item.RecastType as u32
            } else {
                item.ID
            };
            inst.recast_timestamp = ts.get(&key).copied().unwrap_or(0);
        }
        for (i, a) in aug_items.iter().enumerate() {
            if let Some(a) = a {
                let aug = ItemInstance::create_base(a.clone(), 0, &mut self.items.serials);
                inst.put_augment(i as u8, aug);
            }
        }
        if attuned && item.Attuneable != 0 {
            inst.attuned = true;
        }
        inst.ornament_icon = ornament.0;
        inst.ornament_idfile = ornament.1;
        inst.ornament_hero_model = ornament.2;
        if enforce_usable
            && (invslot::EQUIPMENT_BEGIN as u16..=invslot::EQUIPMENT_END as u16).contains(&to_slot)
            && slots & (1u32 << to_slot) == 0
        {
            if let Some(cl) = self.cl(id) {
                cl.message(
                    chat_color::WHITE,
                    &format!(
                        "{} ({item_id}) cannot be equipped in {} ({to_slot}), moving to cursor.",
                        item_link(Some(&item)),
                        possessions_slot_name(to_slot as i16)
                    ),
                );
            }
            to_slot = invslot::slotCursor as u16;
        }
        // inventory.cpp:812: the first character to get an item discovers it (not a GM); EVENT_DISCOVER_ITEM follows
        if !self.entity.clients.get(&id).is_some_and(|c| c.get_gm())
            && self.rules.b("Character:EnableDiscoveredItems")
            && !self.is_discovered(item.ID).await
        {
            self.discover_item(id, item.ID).await;
        }
        self.pe_item_creation(id, &item, to_slot, charges, augs, attuned);
        if to_slot == invslot::slotCursor as u16 {
            self.push_item_on_cursor(id, inst.clone(), false).await;
            self.send_item_packet(id, invslot::slotCursor, &inst, packet_type::LIMBO);
        } else {
            self.put_item_in_inventory(id, to_slot as i16, inst, true)
                .await;
        }
        // inventory.cpp:658: a hand-in does not return an item given meanwhile
        self.handin_items_noted.insert((id, item_id));
        true
    }

    /// Client::SummonItemIntoInventory (inventory.cpp:4581): the item is created with the charges as given (-1 stays
    /// -1), stacked or put into the first free slot that fits it by PutItemInInventoryWithStacking (inventory.cpp:4673),
    /// which has no lore check; only when that fails is it a SummonItem to FindFreeSlot (the cursor when full).
    pub async fn summon_item_into_inventory(
        &mut self,
        id: u16,
        item_id: u32,
        charges: i16,
        augs: [u32; 6],
        attuned: bool,
    ) {
        use crate::item_data::ItemDataExt as _;
        let mut ids = vec![item_id];
        ids.extend(augs);
        self.load_items(ids).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let mut inst = ItemInstance::create_base(item.clone(), charges, &mut self.items.serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                let aug = ItemInstance::create_base(a, 0, &mut self.items.serials);
                inst.put_augment(i as u8, aug);
            }
        }
        if attuned && item.Attuneable != 0 {
            inst.attuned = true;
        }
        let Some(cl) = self.cl(id) else { return };
        let free = cl.items.inv.find_first_free_slot_that_fits_item(&item);
        if inst.is_stackable() && self.try_stacking(id, &mut inst, true, false).await {
            return;
        }
        if free != INVALID_INDEX
            && !(invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&free)
            && self.put_item_in_inventory(id, free, inst, true).await
        {
            return;
        }
        let Some(cl) = self.cl(id) else { return };
        let slot = cl.items.inv.find_free_slot(
            item.is_class_bag(),
            true,
            item.Size,
            item.ItemType == item::ITEM_TYPE_ARROW,
        );
        if slot == INVALID_INDEX {
            return;
        }
        self.summon_item(id, item_id, charges, augs, attuned, slot as u16, (0, 0, 0))
            .await;
    }

    /// Client::RemoveNoRent
    pub async fn remove_no_rent(&mut self, id: u16, client_update: bool) {
        use invbag::*;
        use invslot::*;
        // (range, slot check, client update); bank slots never update the client
        let general_bag_ok = |inv: &InventoryProfile, s: i16| {
            let t = GENERAL_BEGIN + (s - GENERAL_BAGS_BEGIN) / SLOT_COUNT;
            1u64.wrapping_shl(t as u32) & inv.lookup.possessions != 0
        };
        type Check = fn(&InventoryProfile, i16) -> bool;
        let enabled: Check = |inv, s| inv.slot_enabled(s);
        let any: Check = |_, _| true;
        let ranges: [(i16, i16, Check, bool); 7] = [
            (EQUIPMENT_BEGIN, EQUIPMENT_END, enabled, client_update),
            (GENERAL_BEGIN, GENERAL_END, enabled, client_update),
            (
                GENERAL_BAGS_BEGIN,
                CURSOR_BAG_END,
                general_bag_ok,
                client_update,
            ),
            (BANK_BEGIN, BANK_END, enabled, false),
            (BANK_BAGS_BEGIN, BANK_BAGS_END, enabled, false),
            (SHARED_BANK_BEGIN, SHARED_BANK_END, any, false),
            (SHARED_BANK_BAGS_BEGIN, SHARED_BANK_BAGS_END, any, false),
        ];
        for (lo, hi, check, cu) in ranges {
            for s in lo..=hi {
                let Some(cl) = self.cl(id) else { return };
                let inv = &cl.items.inv;
                if check(inv, s) && inv.get(s).is_some_and(|i| i.item.NoRent == 0) {
                    log!(Inventory, "NoRent Timer Lapse: Deleting slot [{s}]");
                    self.delete_item_in_inventory(id, s, 0, cu, true).await;
                }
            }
        }
        let Some(cl) = self.cl(id) else { return };
        if !cl.items.inv.cursor_empty() {
            let q = std::mem::take(&mut cl.items.inv.cursor);
            for i in q {
                if i.item.NoRent != 0 {
                    cl.items.inv.push_cursor(i);
                }
            }
            self.inv_save(id, Save::Cursor).await;
        }
    }

    /// Client::RemoveDuplicateLore
    pub async fn remove_duplicate_lore(&mut self, id: u16) {
        let slots = (invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END)
            .chain(invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END)
            .chain(invslot::BANK_BEGIN..=invslot::BANK_END)
            .chain(invbag::BANK_BAGS_BEGIN..=invbag::BANK_BAGS_END);
        // (the shared bank ranges are skipped)
        for s in slots {
            let Some(cl) = self.cl(id) else { return };
            // kept: `(uint64)1 << slot_id` for every slot id, the shift wrapping at 64 on x86
            if 1u64.wrapping_shl(s as u32) & cl.items.inv.lookup.possessions == 0
                || s == invslot::slotCursor
            {
                continue;
            }
            let Some(inst) = cl.items.inv.pop_item(s) else {
                continue;
            };
            if check_lore_conflict(&cl.items.inv, &inst.item) {
                log!(
                    Error,
                    "Lore Duplication Error | Deleting [{}] ({}) from slot [{s}] client [{}]",
                    inst.item.name(),
                    inst.id(),
                    String::from_utf8_lossy(&cl.name)
                );
                self.inv_save(id, Save::Clear(s)).await;
                continue;
            }
            cl.items.inv.push_item(s, inst);
        }
        let Some(cl) = self.cl(id) else { return };
        if cl.items.inv.cursor_empty() {
            return;
        }
        let local: Vec<ItemInstance> = std::mem::take(&mut cl.items.inv.cursor).into();
        let name = String::from_utf8_lossy(&cl.name).to_string();
        let mut keep = vec![];
        for i in local {
            if check_lore_conflict(&cl.items.inv, &i.item) {
                log!(
                    Error,
                    "Lore Duplication Error | Deleting [{}] ({}) from `Limbo` client [{name}]",
                    i.item.name(),
                    i.id()
                );
            } else {
                keep.push(i);
            }
        }
        for i in keep {
            let it = &i.item;
            let inv = &cl.items.inv;
            let ok = it.LoreFlag == 0
                || (it.LoreGroup == -1
                    && inv.has_item(i.id(), 0, INV_WHERE_CURSOR) == INVALID_INDEX)
                || (it.LoreGroup != 0
                    && it.LoreGroup != -1
                    && inv.has_item_by_lore_group(it.LoreGroup as u32, INV_WHERE_CURSOR)
                        == INVALID_INDEX);
            if ok {
                cl.items.inv.push_cursor(i);
            } else {
                log!(
                    Error,
                    "Lore Duplication Error | Deleting [{}] ({}) from `Limbo` client [{name}]",
                    i.item.name(),
                    i.id()
                );
            }
        }
        self.inv_save(id, Save::Cursor).await;
    }

    /// Client::MoveSlotNotAllowed
    pub async fn move_slot_not_allowed(&mut self, id: u16, client_update: bool) {
        for s in invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END {
            let Some(cl) = self.cl(id) else { return };
            if !cl.items.inv.get(s).is_some_and(|i| !i.is_slot_allowed(s)) {
                continue;
            }
            let Some(inst) = cl.items.inv.pop_item(s) else {
                continue;
            };
            let is_arrow = inst.item.ItemType == item::ITEM_TYPE_ARROW;
            let free =
                cl.items
                    .inv
                    .find_free_slot(inst.is_class_bag(), true, inst.item.Size, is_arrow);
            log!(
                Inventory,
                "Slot Assignment Error: Moving [{}] from slot [{s}] to [{free}]",
                inst.item.name()
            );
            self.put_item_in_inventory(id, free, inst, client_update)
                .await;
            self.inv_save(id, Save::Clear(s)).await;
        }
    }

    /// Handle_OP_MoveItem: a client that moves an item out of the inventory, a bag or the bank while it casts
    /// a spell that is no bard song is kicked, so that its slots and the server's cannot drift apart.
    fn kick_for_move_in_cast(&mut self, id: u16, mi: &MoveItem) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let Some(spell) = c.casting.casting_spell_id() else {
            return false;
        };
        let (from, to) = (mi.from_slot, mi.to_slot);
        if self
            .spells
            .get(spell)
            .is_some_and(|s| crate::bard::is_bard_song(s))
            || from == to
            || (from > invslot::GENERAL_END as u32 && from <= 39)
            || !is_valid_slot(&c.items.inv, from)
            || !is_valid_slot(&c.items.inv, to)
        {
            return false;
        }
        let item = |s: u32| c.items.inv.get(s as i16).map_or(0, |i| i.id());
        let msg = format!(
            "Player issued a move item from {from}(item id {}) to {to}(item id {}) while casting {spell}.",
            item(from),
            item(to)
        );
        self.pe_possible_hack(id, &msg);
        if let Some(c) = self.cl(id) {
            c.kick("Inventory desync");
        }
        true
    }

    /// Handle_OP_MoveItem
    pub async fn handle_move_item(&mut self, id: u16, d: &[u8]) {
        let Some(cl) = self.cl(id) else { return };
        if cl.character_id == 0 {
            return;
        }
        let Some(mut mi) = MoveItem::parse(d) else {
            log!(
                Error,
                "Wrong size: OP_MoveItem, size=[{}], expected [12]",
                d.len()
            );
            return;
        };
        self.reset_afk_timer(id);
        if self.kick_for_move_in_cast(id, &mi) {
            return;
        }
        self.begin_transaction(id).await;
        let ok = self.swap_item(id, &mut mi).await;
        let equipment = invslot::EQUIPMENT_BEGIN as u32..=invslot::EQUIPMENT_END as u32;
        if ok && (equipment.contains(&mi.from_slot) || equipment.contains(&mi.to_slot)) {
            self.refresh_client_attack_timers(id);
            self.equipment_changed(id);
            Box::pin(self.apply_weapons_stance(id)).await;
        } else if ok {
            // `Client::SwapItem` ends with `CalcBonuses()` for every move (inventory.cpp:2233): a bag, a stack or the
            // cursor too, and the mitigation AC, which it caches before it calculates the stats, catches up with them
            self.recalculate_bonuses(id);
        }
        if !ok
            && let Some(cl) = self.cl(id)
            && is_valid_slot(&cl.items.inv, mi.from_slot)
            && is_valid_slot(&cl.items.inv, mi.to_slot)
        {
            self.swap_item_resync(id, &mi).await;
            // InterrogateInventory (a consistency report) is not ported
        }
        // the evolving item rows follow the move (to_slot, then from_slot)
        for slot in [mi.to_slot, mi.from_slot] {
            let row = self
                .cl(id)
                .and_then(|c| c.items.inv.get(slot as i32 as i16))
                .filter(|i| i.is_evolving())
                .map(crate::evolving_items::row_of);
            if let Some(row) = row {
                let db = self.db.clone();
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems>()
                        .update_one(&mut c, &row)
                        .await
                }
                .await;
                if let Err(e) = r {
                    log!(Error, "Evolving item row {} not saved: {e}", row.id);
                }
            }
        }
        self.commit_transaction(id).await;
    }

    pub(crate) async fn begin_transaction(&mut self, _id: u16) {
        self.hold_inventory_saves();
    }

    /// Holds the inventory saves that follow (a cross-character transfer: what leaves one character is
    /// written only after what reaches the other is saved); `take_held_saves` takes them out.
    pub(crate) fn hold_inventory_saves(&mut self) {
        self.items.tx_ops.clear();
        self.items.tx_open = true;
        self.items.tx_only = None;
        self.items.tx_with = None;
    }

    pub(crate) fn saves_held(&self, cid: u32) -> bool {
        let with = self.items.tx_with == Some(cid);
        self.items.tx_open && self.items.tx_only.is_none_or(|c| c == cid || with)
    }

    pub(crate) fn hold_op(&mut self, cid: u32, op: InvOp) {
        let other = self.items.tx_with == Some(cid);
        self.items.tx_ops.push(if other {
            InvOp::Of(cid, Box::new(op))
        } else {
            op
        });
    }

    /// What a player pays and what they get are one job of the save queue and one transaction: the
    /// saves of `cid` from here to `commit_pay` are held, its coin and balances with them. (Two jobs
    /// each give up on their own after an outage, and then one half lands without the other.)
    pub(crate) fn hold_pay(&mut self, cid: u32) {
        self.hold_inventory_saves();
        self.items.tx_only = Some(cid);
    }

    pub(crate) async fn commit_pay(&mut self, cid: u32) {
        let ops = self.take_held_saves(true);
        self.submit_held_saves(cid, ops).await;
    }

    /// SaveCharacterCurrency as part of the held transaction. None for a purse that was never read, or
    /// beside items that are not written (the inventory never loaded).
    pub(crate) fn hold_coin(&mut self, id: u16) {
        self.hold_coin_plus(id, 0);
    }

    /// `hold_coin` with `copper` on the row that the purse in memory does not have yet.
    pub(crate) fn hold_coin_plus(&mut self, id: u16, copper: u64) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.currency_loaded || !c.items.loaded {
            return;
        }
        let (cid, mut pp) = (c.character_id, c.saved_pp());
        crate::merchant::add_copper(&mut pp, copper);
        let row = crate::db::Db::currency_row(cid, &mut pp);
        self.hold_op(cid, InvOp::Coin(Box::new(row)));
    }

    /// What `id`'s purse changed by since it held `before`, as part of the held transaction: a `moving` job
    /// is never dropped as late, so it must not carry a whole row.
    pub(crate) fn hold_coin_change(&mut self, id: u16, before: [i32; 4]) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, now) = (c.character_id, c.purse());
        let change = std::array::from_fn(|i| i64::from(now[i]) - i64::from(before[i]));
        if change != [0; 4] {
            self.hold_op(cid, InvOp::CoinChange(change, rand::random()));
        }
    }

    /// A save of `cid` that is no inventory slot: part of the held transaction, else a job of its own
    pub(crate) async fn save_op(&mut self, cid: u32, op: InvOp) {
        if self.saves_held(cid) {
            self.hold_op(cid, op);
        } else {
            let ops = std::sync::Arc::new(vec![op]);
            self.writer
                .submit(cid, move |db| write_inventory(db, cid, ops.clone(), false))
                .await;
        }
    }

    /// The saves held since `hold_inventory_saves` (holding goes on unless `release`).
    pub(crate) fn take_held_saves(&mut self, release: bool) -> Vec<InvOp> {
        if release {
            self.items.tx_open = false;
            self.items.tx_only = None;
            self.items.tx_with = None;
        }
        std::mem::take(&mut self.items.tx_ops)
    }

    /// Writes held saves of character `cid` as one transaction (queued).
    pub(crate) async fn submit_held_saves(&mut self, cid: u32, ops: Vec<InvOp>) {
        self.submit_held_behind(cid, ops, None).await
    }

    /// `behind`: see `DbWriter::submit_item`.
    pub(crate) async fn submit_held_behind(
        &mut self,
        cid: u32,
        ops: Vec<InvOp>,
        behind: Option<crate::writer::Mark>,
    ) {
        if ops.is_empty() {
            return;
        }
        #[cfg(test)]
        self.items.batches.push(
            ops.iter()
                .map(|op| match op {
                    InvOp::Slot(s, _) => format!("slot {s}"),
                    InvOp::Cursor(_) => "cursor".to_string(),
                    InvOp::Sql(sql) => sql.clone(),
                    InvOp::Coin(_) | InvOp::CoinChange(..) => "coin".to_string(),
                    InvOp::Balance(_) => "balance".to_string(),
                    InvOp::Of(c, _) => format!("of {c}"),
                })
                .collect(),
        );
        let ops = std::sync::Arc::new(ops);
        let job = move |db| write_inventory(db, cid, ops.clone(), true);
        let moving = self.items.moving;
        self.writer.submit_item(cid, job, moving, behind).await;
    }

    /// `ops` of character `cid` join the held saves if a transaction is open, else they are one of
    /// their own.
    pub(crate) async fn save_in_transaction(&mut self, cid: u32, ops: Vec<InvOp>) {
        if self.items.tx_open {
            for op in ops {
                self.hold_op(cid, op);
            }
        } else {
            self.submit_held_saves(cid, ops).await;
        }
    }

    /// TransactionCommit: the collected saves go out as one transaction.
    pub(crate) async fn commit_transaction(&mut self, id: u16) {
        let ops = self.take_held_saves(true);
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        self.submit_held_saves(cid, ops).await;
    }

    /// Handle_OP_DeleteItem (destroying an item from the inventory window; drinking alcohol)
    pub async fn handle_delete_item(&mut self, id: u16, d: &[u8]) {
        let Some(m) = MoveItem::parse(d) else {
            log!(
                Error,
                "Wrong size on OP_DeleteItem. Got: {}, Expected: 12",
                d.len()
            );
            return;
        };
        let slot = m.from_slot as i16;
        // an item in the window of a trade with a player stays until the trade ends
        if self.pc_partner(id).is_some()
            && ((invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&slot)
                || (invbag::TRADE_BAGS_BEGIN..=invbag::TRADE_BAGS_END).contains(&slot))
        {
            return;
        }
        let alcohol = self
            .cl(id)
            .and_then(|cl| cl.items.inv.get(slot))
            .filter(|i| i.item.ItemType == item::ITEM_TYPE_ALCOHOL)
            .map(|i| {
                (
                    i.item.name(),
                    crate::player_events::destroy_item_body(i, "Client deleted"),
                )
            });
        if let Some((name, body)) = alcohol {
            self.drink_alcohol(id, &name);
            self.record_player_event(id, crate::player_events::kind::ITEM_DESTROY, body);
        }
        // DeleteItemInInventory(alc->from_slot, 1): client_update defaults to false (client_packet.cpp:5725), the client
        // already took the item out of its window
        self.delete_item_in_inventory(id, slot, 1, false, true)
            .await;
        if (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&slot) {
            self.refresh_client_attack_timers(id);
            self.equipment_changed(id);
        }
    }

    /// The `CalcBonuses()` at the end of Client::SwapItem and DeleteItemInInventory: what is worn
    /// changed, so the bonuses, the maximums and what the client is told of its HP follow at once (not
    /// at the next tic, and not with the item HP of what was worn before).
    pub(crate) fn equipment_changed(&mut self, id: u16) {
        self.recalculate_bonuses(id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let health = c.send_hp_update(true);
        self.send_health_to_targeters(id, health);
    }

    /// `Client::CalcBonuses()`: the worn effects of what is worn now join the item bonuses (`AddItemBonuses`'
    /// ApplySpellsBonuses), then the bonuses and the maximums.
    pub(crate) fn recalculate_bonuses(&mut self, id: u16) {
        self.refresh_worn_fx(id);
        let (data, rules) = (&self.combat_data, &self.rules);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.calc_bonuses(data, rules);
    }

    /// Handle_OP_ItemLinkResponse
    pub async fn handle_item_link_response(&mut self, id: u16, d: &[u8]) {
        if d.len() != 72 {
            log!(
                Error,
                "OP size error: OP_ItemLinkResponse expected:[72] got:[{}]",
                d.len()
            );
            return;
        }
        let item_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let inst = ItemInstance::create_base(item, 0, &mut self.items.serials);
        self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
    }

    /// Mob::IsCloseToBanker: a Class::Banker NPC in the close mob list (the scan distance)
    pub(crate) fn close_to_banker(&self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let range = self.rules.i("Range:MobCloseScanDistance") as f32;
        self.entity.npcs.values().any(|n| {
            let d: f32 = (0..3)
                .map(|i| (n.position[i] - c.position[i]).powi(2))
                .sum();
            n.class_ == 40 && d <= range * range
        })
    }

    /// Client::Process, Inventory:LazyLoadBank: once a banker is close, the bank and the shared
    /// bank go out as OP_ItemPacket (ItemPacketTrade), one per item.
    pub(crate) fn lazy_load_bank(&mut self, id: u16) {
        if !self.rules.b("Inventory:LazyLoadBank") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (loaded, sent) = (c.lazy_load_bank, c.lazy_sent_bank_slots);
        if !loaded
            && self
                .cl(id)
                .is_some_and(|c| c.lazy_load_bank_check_timer.check())
            && sent <= invslot::SHARED_BANK_END
            && self.close_to_banker(id)
        {
            let Some(c) = self.cl(id) else { return };
            c.lazy_load_bank = true;
            c.lazy_load_bank_check_timer.disable();
        }
        for _ in 0..5000 {
            let Some(c) = self.cl(id) else { return };
            if !c.lazy_load_bank || c.lazy_sent_bank_slots > invslot::SHARED_BANK_END {
                break;
            }
            // jump the gaps
            let s = c.lazy_sent_bank_slots;
            c.lazy_sent_bank_slots = if s < invslot::BANK_BEGIN {
                invslot::BANK_BEGIN
            } else if s > invslot::BANK_END && s < invslot::SHARED_BANK_BEGIN {
                invslot::SHARED_BANK_BEGIN
            } else {
                s + 1
            };
            let slot = c.lazy_sent_bank_slots;
            if let Some(inst) = c.items.inv.get(slot).cloned() {
                self.send_item_packet(id, slot, &inst, packet_type::TRADE);
            }
        }
    }

    /// EntityList::GetClosestBanker: the nearest Class::Banker NPC and its squared X/Y distance
    /// (a uint32 in the C++).
    pub(crate) fn closest_banker(&self, id: u16) -> Option<(String, f32)> {
        let p = self.entity.clients.get(&id)?.position;
        let mut best: Option<(String, u32)> = None;
        for n in self.entity.npcs.values().filter(|n| n.class_ == 40) {
            let (dx, dy) = (n.position[0] - p[0], n.position[1] - p[1]);
            let d = (dy * dy + dx * dx) as u32;
            if best.as_ref().is_none_or(|b| d < b.1) {
                best = Some((eq_db_repos::latin1_decode(&n.name), d));
            }
        }
        best.map(|(n, d)| (n, d as f32))
    }

    /// Client::SwapItem
    pub async fn swap_item(&mut self, id: u16, mi: &mut MoveItem) -> bool {
        let (src_check, dst_check, stack_check) = (mi.from_slot, mi.to_slot, mi.number_in_stack);
        let Some(cl) = self.cl(id) else { return false };
        // the server fills the tribute slots and nothing is moved into or out of them: what lies there
        // counts in the bonuses with no class, race or slot check (upstream takes the move)
        let tribute = |s: u32| {
            [
                (invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END),
                (invslot::GUILD_TRIBUTE_BEGIN, invslot::GUILD_TRIBUTE_END),
            ]
            .iter()
            .any(|&(a, b)| (a as u32..=b as u32).contains(&s))
        };
        if tribute(src_check) || tribute(dst_check) {
            return false;
        }
        for check in [src_check, dst_check] {
            if !is_valid_slot(&cl.items.inv, check) {
                if src_check < 2_147_483_647 {
                    cl.message(
                        chat_color::RED,
                        &format!("Warning: Invalid slot move from slot {src_check} to slot {dst_check} with {stack_check} charges!"),
                    );
                }
                log!(
                    Inventory,
                    "Invalid slot move from slot [{src_check}] to slot [{dst_check}] with [{stack_check}] charges!"
                );
                return false;
            }
        }
        if mi.from_slot == mi.to_slot {
            // item summon: RoF2 needs nothing more
            return true;
        }
        if mi.to_slot == INVALID_INDEX as u32 {
            if mi.from_slot == invslot::slotCursor as u32 {
                log!(
                    Inventory,
                    "Client destroyed item from cursor slot [{}]",
                    mi.from_slot
                );
                // player event ITEM_DESTROY: not ported
                if let Some(inst) = self
                    .cl(id)
                    .and_then(|c| c.items.inv.get(invslot::slotCursor).cloned())
                {
                    self.quest_destroy_item(id, &inst);
                }
                self.delete_item_in_inventory(id, invslot::slotCursor, 0, false, true)
                    .await;
                self.send_cursor_buffer(id).await;
            } else {
                log!(
                    Inventory,
                    "Deleted item from slot [{}] as a result of an inventory container tradeskill combine",
                    mi.from_slot
                );
                self.delete_item_in_inventory(id, mi.from_slot as i16, 0, false, true)
                    .await;
            }
            return true;
        }
        // auto attack timers: `handle_move_item` sets them after the swap (`refresh_client_attack_timers`)
        let src = mi.from_slot as i16;
        let dst = mi.to_slot as i16;
        // _PutItem destroys what has no place: a bag slot without its bag, or the bag of the item that moves.
        // A move out of a world container is refused, with its resync, by step 3 below
        let from_world = (invslot::WORLD_BEGIN..=invslot::WORLD_END).contains(&src);
        if !from_world
            && !self.cl(id).is_some_and(|c| {
                c.items.inv.has_room_at(dst) && InventoryProfile::calc_slot_id(dst) != src
            })
        {
            return false;
        }
        if is_bank_slot(src as i32 as u32)
            || is_bank_slot(dst as i32 as u32)
            || is_bank_slot(src_check)
            || is_bank_slot(dst_check)
        {
            let banker = self.closest_banker(id);
            if banker.as_ref().is_none_or(|b| b.1 > USE_NPC_RANGE2) {
                let msg = format!(
                    "Player tried to make use of a banker (items) but banker [{}] is non-existent or too far away [{}] units",
                    banker.as_ref().map_or("UNKNOWN NPC", |b| b.0.as_str()),
                    banker.as_ref().map_or(0, |b| b.1 as u32)
                );
                log!(Inventory, "{msg}");
                self.pe_possible_hack(id, &msg);
                if let Some(cl) = self.cl(id) {
                    cl.kick("Inventory desync");
                }
                return false;
            }
        }
        let Some(cl) = self.cl(id) else { return false };
        let src_inst = cl.items.inv.get(src).cloned();
        let dst_inst = cl.items.inv.get(dst).cloned();
        let srcitemid = src_inst.as_ref().map_or(0, |i| i.id());
        let dstitemid = dst_inst.as_ref().map_or(0, |i| i.id());
        if let Some(s) = &src_inst {
            log!(
                Inventory,
                "Src slot [{src}] has item [{}] ([{}]) with [{}] charges in it",
                s.item.name(),
                s.id(),
                s.charges
            );
            if s.charges > 0
                && (s.charges < mi.number_in_stack as i16
                    || mi.number_in_stack > s.item.StackSize as i32 as u32)
            {
                cl.message(chat_color::RED, "Error: Insufficient number in stack.");
                return false;
            }
        }
        // a trader may not move the satchels or what is in them (IsBuyer: the buyer mode is not ported)
        let trader_move = cl.bazaar.trader && srcitemid > 0 && {
            let inv = &cl.items.inv;
            let satchel = |i: Option<&ItemInstance>| {
                i.is_some_and(|b| {
                    b.item.BagType == crate::item_data::item::BAG_TYPE_TRADERS_SATCHEL
                })
            };
            let in_bag = |slot: i16| {
                if (crate::inventory_profile::invbag::GENERAL_BAGS_BEGIN
                    ..=crate::inventory_profile::invbag::GENERAL_BAGS_END)
                    .contains(&slot)
                {
                    inv.get(InventoryProfile::calc_slot_id(slot))
                } else {
                    None
                }
            };
            satchel(in_bag(src))
                || satchel(in_bag(dst))
                || satchel(src_inst.as_ref())
                || satchel(dst_inst.as_ref())
        };
        // a buyer who moves an item that is a compensation item of a buy line ends buyer mode (barter.rs)
        let buyer_move = cl.buyer.active
            && srcitemid > 0
            && cl
                .buyer
                .lines
                .iter()
                .any(|l| l.trade_items.iter().any(|t| t.item_id == srcitemid));
        if trader_move {
            self.trader_end_trader(id).await;
            if let Some(cl) = self.cl(id) {
                cl.message(
                    chat_color::RED,
                    "You cannot move your Trader Satchels, or items inside them, while Trading.",
                );
            }
        }
        if buyer_move {
            if let Some(cl) = self.cl(id) {
                cl.message(
                    chat_color::RED,
                    "You moved an item that is part of an active buy line.",
                );
            }
            self.toggle_buyer_mode(id, false).await;
        }
        // Step 2: a source item is required (world container slots aside)
        if src_inst.is_none() && !(invslot::WORLD_BEGIN..=invslot::WORLD_END).contains(&src) {
            if let Some(d) = &dst_inst {
                mi.from_slot = dst_check;
                mi.to_slot = src_check;
                mi.number_in_stack = d.charges as i32 as u32;
                if !Box::pin(self.swap_item(id, mi)).await {
                    log!(
                        Inventory,
                        "Recursive SwapItem call failed due to non-existent destination item (fromslot: [{src}], toslot: [{dst}])"
                    );
                }
            }
            return false;
        }
        // trading with a player: only the cursor goes into a trade slot; the partner was shown what is
        // in the window, so nothing moves out of it or around in it (Fixed vs C++, trade_pc.rs)
        if self.pc_partner(id).is_some() {
            let area = |s: i16| {
                (invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&s)
                    || (invbag::TRADE_BAGS_BEGIN..=invbag::TRADE_BAGS_END).contains(&s)
            };
            let to_slot = (invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&dst)
                && src == invslot::slotCursor;
            if area(src) || (area(dst) && !to_slot) {
                log!(
                    Inventory,
                    "Refused a move of [{src}] to [{dst}] while trading with a player"
                );
                return false;
            }
        }
        // shared bank transactions are checked against the database
        let shared = |s: i16| {
            (invslot::SHARED_BANK_BEGIN..=invslot::SHARED_BANK_END).contains(&s)
                || (invbag::SHARED_BANK_BAGS_BEGIN..=invbag::SHARED_BANK_BAGS_END).contains(&s)
        };
        for (inst, slot, other) in [(&src_inst, src, dst), (&dst_inst, dst, src)] {
            let Some(inst) = inst else { continue };
            if !shared(slot) {
                continue;
            }
            if !self.verify_shared(id, slot, inst).await {
                log!(
                    Error,
                    "Player [{}] was found exploiting the shared bank.",
                    self.name_of(id)
                );
                self.delete_item_in_inventory(id, other, 0, true, true)
                    .await;
                return false;
            }
            if (invslot::SHARED_BANK_BEGIN..=invslot::SHARED_BANK_END).contains(&slot)
                && inst.is_class_bag()
            {
                for idx in 0..=invbag::SLOT_END as u8 {
                    let Some(b) = inst.get(idx) else { continue };
                    let bs = InventoryProfile::calc_slot_id2(slot, idx);
                    if !self.verify_shared(id, bs, b).await {
                        self.delete_item_in_inventory(id, bs, 0, false, true).await;
                    }
                }
            }
        }
        // No Drop hacks: no-drop into a client trade or the shared bank
        let fv_trade = self.can_trade_fv_no_drop_item(id);
        let to_player_trade = (invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&dst)
            && self.pc_partner(id).is_some();
        let Some(cl) = self.cl(id) else { return false };
        if (shared(dst) || to_player_trade) && cl.items.inv.check_no_drop(src, true) && !fv_trade {
            log!(
                Error,
                "WorldKick() of Player [{}](id:[{}], acct:[{}]) due to 'NoDrop Hack' detection >> SlotID:[{src}]",
                String::from_utf8_lossy(&cl.name),
                cl.character_id,
                cl.account_id
            );
            self.delete_item_in_inventory(id, src, 0, false, true).await;
            if let Some(cl) = self.cl(id) {
                cl.world_kick();
            }
            return false;
        }
        if let Some(r) =
            crate::item_data::hooks().on_swap(&mut cl.items.inv, src, dst, mi.number_in_stack)
        {
            return r;
        }
        // Step 3: the world container (tradeskill object) the client has open
        if let Some(r) = self.swap_world_container(id, src, dst, dstitemid).await {
            return r;
        }
        // the client's window can outlive the container (closed by the server): the inventory has no
        // such slot and `put_item` would drop the item
        let world = invslot::WORLD_BEGIN..=invslot::WORLD_END;
        if world.contains(&src) || world.contains(&dst) {
            return false;
        }
        // Step 4: entity trade
        if (invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&dst) {
            if src != invslot::slotCursor {
                if let Some(cl) = self.cl(id) {
                    cl.kick("Trade with non-cursor item");
                }
                return false;
            }
            let has_partner = self.cl(id).and_then(|c| c.trade.with).is_some_and(|w| {
                self.entity.clients.contains_key(&w) || self.entity.npcs.contains_key(&w)
            });
            if has_partner {
                // Fill Trade list with items from cursor
                let Some(cl) = self.cl(id) else { return false };
                if cl.items.inv.get(invslot::slotCursor).is_none() {
                    cl.message(chat_color::RED, "Error: Cursor item not located on server!");
                    return false;
                }
                self.trade_add_entity(id, dst, mi.number_in_stack).await;
                if dstitemid == 0 {
                    self.send_cursor_buffer(id).await;
                }
                return true;
            }
            // no trade partner: the item stays on the cursor, and the client is told. (The C++ summons
            // a new item of the same id and deletes the cursor one, which loses a bag's contents and
            // an item's augments: Fixed vs C++.)
            self.send_cursor_buffer(id).await;
            return true;
        }
        let mut all_to_stack = false;
        let Some(src_i) = src_inst else {
            // the C++ swaps and then dereferences the missing source item
            return false;
        };
        let (race, class, deity, level) = {
            let Some(cl) = self.cl(id) else { return false };
            // GetBaseRace: an illusion does not change what may be worn
            (cl.pp.race as u16, cl.class_, cl.deity, cl.level)
        };
        // Step 5: swap (or stack) items
        if mi.number_in_stack > 0 {
            if !src_i.is_stackable() {
                log!(
                    Inventory,
                    "Move from [{src}] to [{dst}] with stack size [{}]. [{}] is not a stackable item.",
                    mi.number_in_stack,
                    src_i.item.name()
                );
                return false;
            }
            if let Some(d) = &dst_inst {
                if src_i.id() != d.id() {
                    log!(
                        Inventory,
                        "Move from [{src}] to [{dst}] with stack size [{}]. Incompatible item types: [{}] != [{}]",
                        mi.number_in_stack,
                        src_i.id(),
                        d.id()
                    );
                    return false;
                }
                if d.charges >= d.item.StackSize {
                    log!(
                        Inventory,
                        "Move from [{src}] to [{dst}] with stack size [{}]. Exceeds dest maximum stack size",
                        mi.number_in_stack
                    );
                    return false;
                }
                let mut used = (d.item.StackSize as i32 - d.charges as i32) as u16;
                if used as u32 > mi.number_in_stack {
                    used = mi.number_in_stack as u16;
                }
                let Some(cl) = self.cl(id) else { return false };
                if let Some(di) = cl.items.inv.get_mut(dst) {
                    di.charges = (di.charges as i32 + used as i32) as i16;
                }
                let left = if let Some(si) = cl.items.inv.get_mut(src) {
                    si.charges = (si.charges as i32 - used as i32) as i16;
                    si.charges
                } else {
                    0
                };
                if left < 1 {
                    log!(
                        Inventory,
                        "Dest ([{dst}]) source ([{src}]) was entirely consumed. ([{used}] moved)"
                    );
                    if let Some(cl) = self.cl(id) {
                        cl.items.inv.delete_item(src, 0);
                    }
                    self.inv_save(id, Save::Clear(src)).await;
                    all_to_stack = true;
                }
            } else if mi.number_in_stack as i16 >= src_i.charges {
                let Some(cl) = self.cl(id) else { return false };
                if !cl.items.inv.swap_item(src, dst, 0, 0, 0, 0, 0).0 {
                    return false;
                }
                log!(
                    Inventory,
                    "Move entire stack from [{src}] to [{dst}] with stack size [{}]. Dest empty",
                    mi.number_in_stack
                );
            } else {
                let n = mi.number_in_stack as i16;
                let Some(cl) = self.cl(id) else { return false };
                if let Some(si) = cl.items.inv.get_mut(src) {
                    si.charges = si.charges.wrapping_sub(n);
                }
                let split =
                    ItemInstance::create_base(src_i.item.clone(), n, &mut self.items.serials);
                if let Some(cl) = self.cl(id) {
                    cl.items.inv.put_item(dst, split);
                }
            }
        } else {
            let Some(cl) = self.cl(id) else { return false };
            if (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&dst)
                && let Some(si) = cl.items.inv.get_mut(src)
            {
                if si.item.Attuneable != 0 {
                    si.attuned = true;
                }
                if si.is_augmented() {
                    for s in invaug::SOCKET_BEGIN..=invaug::SOCKET_END {
                        if let Some(a) = si.get_mut(s as u8)
                            && a.item.Attuneable != 0
                        {
                            a.attuned = true;
                        }
                    }
                }
                // SetMaterial: the material/tint profile is not ported
            }
            let (ok, fail) =
                cl.items
                    .inv
                    .swap_item(src, dst, race, class, cl.class_mask, deity, level);
            if !ok {
                let m = match fail {
                    SwapFail::RaceClass | SwapFail::Deity => {
                        "Your class, deity and/or race may not equip that item."
                    }
                    SwapFail::Level => "You are not sufficient level to use this item.",
                    _ => "The selected slot was invalid.",
                };
                cl.message(chat_color::RED, m);
                return false;
            }
            log!(
                Inventory,
                "Moving entire item from slot [{src}] to slot [{dst}]"
            );
            // EVENT_EQUIP_ITEM / UNEQUIP_ITEM and the *_CLIENT forms; the trader's satchel re-put
            // (bazaar) is not ported
            self.quest_swap_events(id, src, dst, &src_i, dst_inst.as_ref());
        }
        // SendWearChange(SlotConvert2(dst)) for an equipment slot (SlotConvert2 maps any slot but the armor to the
        // head, the second wrist too)
        if (0..=invslot::EQUIPMENT_END).contains(&dst) {
            self.send_wear_change(id, slot_convert2(dst));
        }
        // Step 7: save
        if src == invslot::slotCursor {
            if dstitemid == 0 || all_to_stack {
                self.send_cursor_buffer(id).await;
            }
            self.inv_save(id, Save::Cursor).await;
        } else {
            self.inv_save(id, Save::Slot(src)).await;
        }
        if dst == invslot::slotCursor {
            self.inv_save(id, Save::Cursor).await;
        } else {
            self.inv_save(id, Save::Slot(dst)).await;
        }
        // CalcBonuses, ApplyWeaponsStance: not ported
        true
    }

    /// Client::CanTradeFVNoDropItem
    pub(crate) fn can_trade_fv_no_drop_item(&self, id: u16) -> bool {
        let rule = self.rules.i("World:FVNoDropFlag");
        let gm_min = self.rules.i("Character:MinStatusForNoDropExemptions");
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin as i32);
        match rule {
            1 => true,
            2 => admin >= gm_min,
            _ => false,
        }
    }

    pub(crate) async fn verify_shared(&mut self, id: u16, slot: i16, inst: &ItemInstance) -> bool {
        let (aid, cid) = self
            .entity
            .clients
            .get(&id)
            .map_or((0, 0), |c| (c.account_id, c.character_id));
        // the read must see the saves queued so far (including this move's)
        if self.items.tx_open && !self.items.tx_ops.is_empty() {
            let ops = std::mem::take(&mut self.items.tx_ops);
            self.writer
                .submit(cid, {
                    let ops = std::sync::Arc::new(ops);
                    move |db| write_inventory(db, cid, ops.clone(), true)
                })
                .await;
        }
        if self.writer.flush_at(cid, "verify_shared").await.is_err() {
            return false;
        }
        let mut c = match self.db.conn().await {
            Ok(c) => c,
            Err(e) => {
                log!(Error, "MySQL connection failed (VerifyInventory): {e}");
                return false;
            }
        };
        let r = self.db.verify_inventory(&mut c, aid, slot, inst).await;
        crate::db::ok(r, "VerifyInventory")
    }

    /// Client::SwapItemResync: the slots of a refused move are sent again (a copper coin first, so
    /// the client closes any phantom bag).
    pub async fn swap_item_resync(&mut self, id: u16, mi: &MoveItem) {
        log!(
            Inventory,
            "Inventory desyncronization. (source: [{}], destination: [{}])",
            mi.from_slot,
            mi.to_slot
        );
        if let Some(cl) = self.cl(id) {
            cl.message(
                chat_color::YELLOW,
                "Inventory Desyncronization detected: Resending slot data...",
            );
        }
        self.load_items(vec![22292]).await;
        for (slot, what) in [(mi.from_slot, "Source"), (mi.to_slot, "Destination")] {
            let s16 = slot as i16;
            let parent = InventoryProfile::calc_slot_id(s16);
            let resync = if parent == INVALID_INDEX { s16 } else { parent };
            // a world container slot is numbered inside the possessions range: what is still in
            // it is shown again, the delete below would empty it on the client
            if (invslot::WORLD_BEGIN..=invslot::WORLD_END).contains(&s16)
                && let Some(it) = self
                    .world_inst(id)
                    .and_then(|i| i.get(InventoryProfile::calc_bag_idx(s16)))
                    .cloned()
            {
                self.send_item_packet(id, s16, &it, packet_type::WORLD_CONTAINER);
                continue;
            }
            let Some(cl) = self.cl(id) else { return };
            let valid =
                is_valid_slot(&cl.items.inv, resync as i32 as u32) && resync != INVALID_INDEX;
            let has = cl.items.inv.get(resync).is_some();
            let possessions =
                slot >= invslot::EQUIPMENT_BEGIN as u32 && slot <= invbag::CURSOR_BAG_END as u32;
            let token = || self.get_item(22292);
            if valid && (possessions || has) {
                if let Some(t) = token() {
                    let inst = ItemInstance::create_base(t, 1, &mut self.items.serials);
                    self.send_item_packet(id, resync, &inst, packet_type::TRADE);
                }
                if has {
                    self.send_item_packet_at(id, resync, packet_type::TRADE);
                } else {
                    let b = MoveItem {
                        from_slot: resync as i32 as u32,
                        to_slot: 0xFFFF_FFFF,
                        number_in_stack: 0xFFFF_FFFF,
                    };
                    if let Some(cl) = self.cl(id) {
                        cl.queue(OP_DeleteItem, b.bytes());
                    }
                }
                if let Some(cl) = self.cl(id) {
                    cl.message(
                        chat_color::LIME,
                        &format!("{what} slot {} resyncronized.", slot as i32),
                    );
                }
            } else if let Some(cl) = self.cl(id) {
                let lower = if what == "Source" {
                    "source"
                } else {
                    "destination"
                };
                cl.message(
                    chat_color::RED,
                    &format!("Could not resyncronize {lower} slot {}.", slot as i32),
                );
            }
        }
    }

    /// Client::Save's inventory snapshot (Character:ActiveInvSnapshots), also run from the
    /// client tic.
    pub async fn inv_snapshot_if_due(&mut self, id: u16) {
        if !self.rules.b("Character:ActiveInvSnapshots") {
            return;
        }
        let interval = self.rules.i("Character:InvSnapshotMinIntervalM") as u32;
        let retry = self.rules.i("Character:InvSnapshotMinRetryM") as u32;
        let now = crate::unix_now() as u32;
        let Some(cl) = self.cl(id) else { return };
        if now < cl.epp.next_invsnapshot_time || !cl.items.loaded {
            return;
        }
        let cid = cl.character_id;
        // the snapshot copies the table rows: the queued inventory writes go first
        if self.writer.flush(cid).await.is_err() {
            return;
        }
        let db = self.db.clone();
        let ok = match db.conn().await {
            Ok(mut c) => db.save_character_inv_snapshot(&mut c, cid).await.is_ok(),
            Err(_) => false,
        };
        if let Some(cl) = self.cl(id) {
            let m = if ok { interval } else { retry };
            cl.epp.last_invsnapshot_time = now;
            cl.epp.next_invsnapshot_time = now.wrapping_add(m.wrapping_mul(60));
        }
    }
}

/// EQ::invslot::GetInvPossessionsSlotName
pub fn possessions_slot_name(slot: i16) -> &'static str {
    const N: [&str; 34] = [
        "Charm",
        "Ear 1",
        "Head",
        "Face",
        "Ear 2",
        "Neck",
        "Shoulders",
        "Arms",
        "Back",
        "Wrist 1",
        "Wrist 2",
        "Range",
        "Hands",
        "Primary",
        "Secondary",
        "Finger 1",
        "Finger 2",
        "Chest",
        "Legs",
        "Feet",
        "Waist",
        "Power Source",
        "Ammo",
        "General 1",
        "General 2",
        "General 3",
        "General 4",
        "General 5",
        "General 6",
        "General 7",
        "General 8",
        "General 9",
        "General 10",
        "Cursor",
    ];
    usize::try_from(slot)
        .ok()
        .and_then(|i| N.get(i))
        .copied()
        .unwrap_or("Unknown Slot")
}

/// The cursor's rows are not by slot number (`cursor_rows`: a queued item may take the row of a front
/// bag's content), so a save of any of them writes the queue as memory has it now.
fn by_queue(s: i16) -> bool {
    s == invslot::slotCursor || (invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END).contains(&s)
}

/// What saves `slot` as `inv` has it.
pub(crate) fn slot_save(inv: &InventoryProfile, slot: i16) -> InvOp {
    if by_queue(slot) {
        InvOp::Cursor(inv.cursor.clone())
    } else {
        InvOp::Slot(slot, inv.get(slot).cloned())
    }
}

/// The queued form of the inventory saves: one connection, a transaction when asked or when one save
/// is several statements (a bag's slot is cleared, then written with its contents; the cursor rows are
/// deleted, then written): a crash between them must not lose the bag or the cursor.
pub(crate) async fn write_inventory(
    db: crate::db::Db,
    cid: u32,
    ops: std::sync::Arc<Vec<InvOp>>,
    tx: bool,
) {
    let mut c = match db.conn().await {
        Ok(c) => c,
        Err(e) => {
            // only a closed pool gives the save up: as `note_err` a server error at connect would too
            match crate::db::kind(&e) {
                crate::db::Kind::Closed => crate::db::note_err(&e),
                _ => crate::db::note_fail(),
            }
            log!(Error, "MySQL connection failed (inventory save): {e}");
            return;
        }
    };
    let slots = ops.iter().filter_map(|op| match op {
        InvOp::Slot(s, _) => Some(*s),
        InvOp::Cursor(_)
        | InvOp::Sql(_)
        | InvOp::Coin(_)
        | InvOp::Balance(_)
        | InvOp::CoinChange(..)
        | InvOp::Of(..) => None,
    });
    match db.shared_bank_moved_on(&mut c, cid, slots).await {
        Ok(false) => {}
        Ok(true) => return,
        Err(e) => return crate::db::ok::<()>(Err(e), "a late save's last login"),
    }
    // late, the writer has asked about `cid` alone: not over what the other of a trade has read since
    let other = ops.iter().find_map(|op| match op {
        InvOp::Of(c, _) => Some(*c),
        _ => None,
    });
    if let (Some(other), Ok(since)) = (other, crate::db::LATE_SINCE.try_with(|s| *s)) {
        match db.entered_a_zone_since(&mut c, other, since, false).await {
            Ok(false) => {}
            Ok(true) => return crate::db::note_dropped(),
            Err(e) if crate::db::is_missing_table(&e) => {}
            Err(e) => return crate::db::ok::<()>(Err(e), "a late save's last login"),
        }
    }
    let tx = tx || ops.iter().any(op_is_several_statements);
    if tx {
        // as in the currency save: no exit hands the pool an open transaction
        c.reset_connection(true);
        let r = eq_db_repos::repo::query_affected(&mut c, "START TRANSACTION").await;
        if r.is_err() {
            // without it each statement would commit on its own
            crate::db::ok(r.map(|_| ()), "TransactionBegin");
            return;
        }
    }
    let mut failed = false;
    for op in ops.iter() {
        let r = write_op(&db, &mut c, cid, op).await;
        failed = r.is_err();
        crate::db::ok(r, "SaveInventory");
        // after a deadlock InnoDB has rolled everything back: the rest would commit on its own
        if failed {
            break;
        }
    }
    if tx {
        // a failed save is rolled back whole: the writer runs the job again, and a half-written bag
        // or move must not be committed in between
        let sql = if failed { "ROLLBACK" } else { "COMMIT" };
        let r = eq_db_repos::repo::query_affected(&mut c, sql).await;
        let committed = !failed && r.is_ok();
        if r.is_ok() {
            c.reset_connection(false);
        }
        crate::db::ok(r.map(|_| ()), "TransactionCommit");
        // a coin change's id has done its work once the reply to COMMIT is here
        let ids: Vec<String> = ops
            .iter()
            .filter_map(|op| match op {
                InvOp::CoinChange(_, id) => Some(format!("'rust-coin-{id}'")),
                _ => None,
            })
            .collect();
        if committed && !ids.is_empty() {
            let (buckets, ids) = (db.t("data_buckets"), ids.join(","));
            let sql = format!("DELETE FROM {buckets} WHERE `key` IN ({ids})");
            crate::zonedb::forget_later(c, sql);
        }
    }
}

pub(crate) async fn write_op(
    db: &crate::db::Db,
    c: &mut mysql_async::Conn,
    cid: u32,
    op: &InvOp,
) -> eq_db_repos::repo::R<()> {
    let (cid, op) = match op {
        InvOp::Of(other, op) => (*other, &**op),
        op => (cid, op),
    };
    match op {
        InvOp::Slot(s, inst) => db
            .save_inventory(c, cid, inst.as_ref(), *s)
            .await
            .map(|_| ()),
        InvOp::Cursor(cur) => db.save_cursor(c, cid, cur).await.map(|_| ()),
        InvOp::Sql(sql) => eq_db_repos::repo::query_affected(c, sql).await.map(|_| ()),
        InvOp::Coin(row) => db
            .rp::<CharacterCurrency>()
            .replace_one(c, row)
            .await
            .map(|_| ()),
        // `ReplaceOne`: one statement, so a balance is never left deleted and not written
        InvOp::Balance(row) => db
            .repo::<CharacterAltCurrency>()
            .replace_many(c, std::slice::from_ref(row))
            .await
            .map(|_| ()),
        InvOp::CoinChange(change, move_id) => db.change_purse(c, cid, *change, *move_id).await,
        // `hold_op` wraps once
        InvOp::Of(..) => Ok(()),
    }
}

/// Whether saving the op is more than one statement (see `write_inventory`).
fn op_is_several_statements(op: &InvOp) -> bool {
    match op {
        InvOp::Cursor(_) | InvOp::Sql(_) | InvOp::CoinChange(..) | InvOp::Of(..) => true,
        InvOp::Coin(_) | InvOp::Balance(_) => false,
        InvOp::Slot(s, _) => InventoryProfile::supports_containers(*s),
    }
}

/// IsSummonedBagID: the bags a spell summons (the 12 slot "Artisan Satchel" 96960 is left out upstream: no
/// disenchanted bag has 12 slots)
fn is_summoned_bag_id(item_id: u32) -> bool {
    matches!(
        item_id,
        17147
            | 17303..=17310
            | 17510
            | 17900
            | 57260..=57262
            | 60224
            | 95199..=95204
    )
}

/// GetDisenchantedBagID: the disenchanted backpack with the same number of slots
fn disenchanted_bag_id(bag_slots: u8) -> u32 {
    match bag_slots {
        4 => 77772,
        6 => 77774,
        8 => 77776,
        10 => 77778,
        _ => 0,
    }
}

impl Server {
    /// CopyBagContents: the new bag takes the old one's contents if it has as many slots and each item fits
    fn copy_bag_contents(new_bag: &mut ItemInstance, old_bag: &ItemInstance) -> bool {
        if new_bag.item.BagSlots < old_bag.item.BagSlots {
            return false;
        }
        if old_bag
            .contents
            .values()
            .any(|i| i.item.Size > new_bag.item.BagSize)
        {
            return false;
        }
        new_bag.contents = old_bag.contents.clone();
        true
    }

    /// The disenchanted bag for a summoned bag with something in it (None: leave it as it is)
    fn disenchanted_bag(&mut self, old: &ItemInstance) -> Option<ItemInstance> {
        if !is_summoned_bag_id(old.item.ID) || !old.is_class_bag() || old.total_item_count() == 1 {
            return None;
        }
        let data = self.get_item(disenchanted_bag_id(old.item.BagSlots))?;
        let mut new = ItemInstance::create_base(data, 0, &mut self.items.serials);
        Self::copy_bag_contents(&mut new, old).then_some(new)
    }

    /// Client::DisenchantSummonedBags (Inventory:TransformSummonedBags, at a zone in after the no-rent time
    /// ran out): a summoned bag with contents in a general, bank or shared bank slot, or at the front of the
    /// cursor, becomes the disenchanted backpack of its size with the contents in it. Nothing is lost: a bag
    /// whose contents would not fit stays as it is.
    pub(crate) async fn disenchant_summoned_bags(&mut self, id: u16) {
        self.load_items(vec![77772, 77774, 77776, 77778]).await;
        let slots: Vec<i16> = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
            .chain(invslot::BANK_BEGIN..=invslot::BANK_END)
            .chain(invslot::SHARED_BANK_BEGIN..=invslot::SHARED_BANK_END)
            .collect();
        for slot in slots {
            let Some(old) = self.cl(id).and_then(|c| c.items.inv.get(slot).cloned()) else {
                continue;
            };
            let Some(new) = self.disenchanted_bag(&old) else {
                continue;
            };
            log!(
                Inventory,
                "Disenchant Summoned Bags: Replacing [{}] with [{}] in slot [{slot}]",
                old.item.name(),
                new.item.name()
            );
            self.put_item_in_inventory(id, slot, new, false).await;
        }
        // the cursor: its front bag (the C++ walks the queue while the front qualifies; a replaced front goes
        // back to the front)
        let front = self
            .cl(id)
            .and_then(|c| c.items.inv.cursor.front().cloned());
        if let Some(old) = front
            && let Some(new) = self.disenchanted_bag(&old)
        {
            if let Some(c) = self.cl(id) {
                c.items.inv.cursor[0] = new;
            }
            self.inv_save(id, Save::Cursor).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_instance::test_item;

    fn server_with_client() -> (Server, u16) {
        let (s, _rx) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut s = s;
        let addr = "127.0.0.1:1".parse().unwrap();
        let mut c = Client::new(addr, 0, &s.rules);
        c.character_id = 7;
        c.race = 1;
        c.class_ = 1;
        c.level = 50;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn put(s: &mut Server, id: u16, slot: i16, item: Arc<ItemData>, charges: i16) {
        let inst = ItemInstance::create_base(item, charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    use std::sync::Arc;

    /// Client::IsValidSlot at the last slot the client has and the first it lacks
    #[test]
    fn a_slot_past_what_the_client_has_is_not_valid() {
        let mut inv = InventoryProfile::new(-1, true, false);
        inv.lookup.bank = 16;
        inv.lookup.possessions = 1 << (invslot::GENERAL_BEGIN + 1);
        let bags = invbag::GENERAL_BAGS_BEGIN as u32;
        let size = invbag::SLOT_COUNT as u32;
        let bank = invslot::BANK_BEGIN as u32;
        let bank_bags = invbag::BANK_BAGS_BEGIN as u32;
        for (slot, valid) in [
            (bags + size - 1, false),
            (bags + size, true),
            (bags + 2 * size - 1, true),
            (bags + 2 * size, false),
            (bank + 15, true),
            (bank + 16, false),
            (bank_bags + 16 * size - 1, true),
            (bank_bags + 16 * size, false),
        ] {
            assert_eq!(is_valid_slot(&inv, slot), valid, "slot {slot}");
        }
    }

    /// A lore item of its own (group -1) conflicts with a copy of itself, not with another such item
    #[tokio::test]
    async fn two_different_lore_items_do_not_conflict() {
        let (mut s, id) = server_with_client();
        let lore = |item_id| {
            test_item(item_id, |d| {
                d.LoreFlag = 1;
                d.LoreGroup = -1;
            })
        };
        put(&mut s, id, 23, lore(7702), 1);
        let inv = &s.cl(id).unwrap().items.inv;
        for (item_id, clash) in [(7702, true), (7703, false)] {
            assert_eq!(check_lore_conflict(inv, &lore(item_id)), clash);
            assert_eq!(cursor_lore_pass(inv, &lore(item_id)), !clash);
        }
    }

    /// Client::SummonItem: an augment goes into a socket of its type, and never into an augment
    #[tokio::test]
    async fn a_summoned_augment_needs_a_socket_of_its_type() {
        let (mut s, id) = server_with_client();
        let mut src = DbItems::default();
        for (item_id, socket, aug_type) in [(1, 7, 0), (2, 0, 1 << 6), (3, 7, 1), (4, 0, 1 << 5)] {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = item_id;
            d.AugSlotType[0] = socket;
            d.AugSlotVisible[0] = 1;
            d.AugType = aug_type;
            src.insert(d);
        }
        s.items.source = Box::new(src);
        s.rules.set("Inventory:EnforceAugmentWear", "true");
        let aug = [2, 0, 0, 0, 0, 0];
        assert!(s.summon_item(id, 1, 1, aug, false, 33, (0, 0, 0)).await);
        assert!(!s.summon_item(id, 3, 1, aug, false, 33, (0, 0, 0)).await);
        let wrong_type = [4, 0, 0, 0, 0, 0];
        assert!(
            !s.summon_item(id, 1, 1, wrong_type, false, 33, (0, 0, 0))
                .await
        );
    }

    /// Every serialized item gets a reference of its own, so the encoder finds each one
    #[tokio::test]
    async fn serialized_items_do_not_share_a_reference() {
        let (mut s, id) = server_with_client();
        let inst = ItemInstance::create_base(test_item(7702, |_| {}), 1, &mut s.items.serials);
        let items = &mut s.cl(id).unwrap().items;
        let (a, b) = (items.serialize(&inst, 23), items.serialize(&inst, 24));
        assert_ne!(a[8..], b[8..]);
    }

    /// An illusion changes `race`, not what the character may wear (C++ SwapItem takes GetBaseRace).
    #[tokio::test]
    async fn an_illusion_does_not_stop_equipping_own_armor() {
        let (mut s, id) = server_with_client();
        let c = s.cl(id).unwrap();
        (c.pp.race, c.race, c.class_) = (1, 60, 1);
        let ring = test_item(7702, |d| {
            d.Slots = 1 << 13;
            d.Races = 1;
            d.Classes = 1;
        });
        put(&mut s, id, 23, ring, 0);
        let mut d = 23u32.to_le_bytes().to_vec();
        d.extend(13u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        s.handle_move_item(id, &d).await;
        assert!(s.cl(id).unwrap().items.inv.get(13).is_some());
    }

    /// A bag's save is the slot cleared, the slot written and its contents written: when a write of it
    /// fails the old rows stay (before, the delete was committed and the bag lost with its contents).
    #[tokio::test]
    async fn a_bag_save_that_fails_midway_keeps_the_old_rows() {
        use mysql_async::prelude::Queryable;
        const P: crate::itest::Scratch = crate::itest::Scratch("zz_rustitems_");
        crate::itest::with_scratch_at(P, &[("inventory", "")], |db| async move {
            let t = format!("{P}inventory");
            let inner = InventoryProfile::calc_slot_id2(23, 0);
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {t} (character_id, slot_id, item_id) VALUES (7, 23, 1), (7, {inner}, 5)"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "CREATE TRIGGER {t}_fail BEFORE INSERT ON {t} FOR EACH ROW \
                 IF NEW.slot_id = {inner} THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'boom'; END IF"
            ))
            .await
            .unwrap();
            let mut serials = crate::item_instance::Serials::default();
            let mut bag = ItemInstance::new(
                test_item(2, |d| {
                    d.ItemClass = 1;
                    d.BagSlots = 10;
                    d.BagSize = 4;
                }),
                0,
                &mut serials,
            );
            bag.contents.insert(
                0,
                ItemInstance::new(test_item(3, |_| {}), 1, &mut serials),
            );
            let ops = Arc::new(vec![InvOp::Slot(23, Some(bag))]);
            write_inventory(db.clone(), 7, ops, false).await;
            let rows: Vec<(i32, u32)> = c
                .query(format!("SELECT slot_id, item_id FROM {t} ORDER BY slot_id"))
                .await
                .unwrap();
            assert_eq!(rows, vec![(23, 1), (inner as i32, 5)]);
        })
        .await;
    }

    /// A move between a slot of the character and the shared bank whose save waited, the account having
    /// entered a zone since: neither half is written, so the item is not lost or doubled.
    #[tokio::test]
    async fn a_late_move_over_the_shared_bank_is_written_whole_or_not_at_all() {
        use mysql_async::prelude::Queryable;
        let tables: &[(&str, &str)] = &[
            ("inventory", ""),
            ("sharedbank", ""),
            ("character_data", ""),
            ("character_item_recast", ""),
            ("character_evolving_items", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let now = eq_db_repos::now();
            let (inv, bank) = (db.t("inventory"), db.t("sharedbank"));
            let mut c = db.conn().await.unwrap();
            // 8, of the same account as 7, entered a zone 10 s ago
            c.query_drop(format!(
                "INSERT INTO {} (id, account_id, name, last_login) VALUES (7, 1, 'a', {}), (8, 1, 'b', {})",
                db.t("character_data"),
                now - 120,
                now - 10
            ))
            .await
            .unwrap();
            let item = ItemInstance::new(
                test_item(1001, |_| {}),
                1,
                &mut crate::item_instance::Serials::default(),
            );
            let rows = async |c: &mut mysql_async::Conn| {
                let n: Option<(u32, u32)> = c
                    .query_first(format!(
                        "SELECT (SELECT COUNT(*) FROM {inv}), (SELECT COUNT(*) FROM {bank})"
                    ))
                    .await
                    .unwrap();
                n.unwrap()
            };
            let late = async |ops: Vec<InvOp>| {
                let job = write_inventory(db.clone(), 7, Arc::new(ops), true);
                crate::db::LATE_SINCE.scope(now - 60, job).await
            };
            // in the personal slot, to be moved to the shared bank
            write_inventory(db.clone(), 7, Arc::new(vec![InvOp::Slot(23, Some(item.clone()))]), true)
                .await;
            late(vec![InvOp::Slot(23, None), InvOp::Slot(2500, Some(item.clone()))]).await;
            assert_eq!(rows(&mut c).await, (1, 0), "out to the bank");
            // and the other way: in the bank, to be moved to the personal slot
            write_inventory(
                db.clone(),
                7,
                Arc::new(vec![InvOp::Slot(23, None), InvOp::Slot(2500, Some(item.clone()))]),
                true,
            )
            .await;
            late(vec![InvOp::Slot(2500, None), InvOp::Slot(23, Some(item.clone()))]).await;
            assert_eq!(rows(&mut c).await, (0, 1), "back from the bank");
        })
        .await;
    }

    /// Client::DisenchantSummonedBags: a summoned bag holding something becomes the disenchanted backpack of its
    /// size with the contents in it; an empty one stays. Before, Inventory:TransformSummonedBags only logged.
    #[tokio::test]
    async fn summoned_bags_are_disenchanted_with_their_contents() {
        let (mut s, id) = server_with_client();
        let mut src = DbItems::default();
        let bag = |item_id: u32, slots: u8| {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = item_id;
            d.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
            d.BagSlots = slots;
            d.BagSize = 4;
            d
        };
        src.insert(bag(17306, 8));
        src.insert(bag(77776, 8));
        let mut gem: ItemData = eq_rof2::pod::zeroed();
        gem.ID = 1234;
        gem.Size = 1;
        src.insert(gem);
        s.items.source = Box::new(src);
        s.load_items(vec![17306, 77776, 1234]).await;
        let summoned = s.get_item(17306).unwrap();
        let mut full = ItemInstance::create_base(summoned.clone(), 0, &mut s.items.serials);
        let g = ItemInstance::create_base(s.get_item(1234).unwrap(), 0, &mut s.items.serials);
        full.contents.insert(2, g);
        s.cl(id).unwrap().items.inv.put_item(23, full);
        put(&mut s, id, 24, summoned, 0);
        s.disenchant_summoned_bags(id).await;
        let inv = &s.cl(id).unwrap().items.inv;
        let new = inv.get(23).unwrap();
        assert_eq!(new.id(), 77776);
        assert_eq!(new.contents.get(&2).map(|i| i.id()), Some(1234));
        assert_eq!(
            inv.get(24).unwrap().id(),
            17306,
            "an empty summoned bag stays"
        );
    }

    #[tokio::test]
    async fn failed_load_never_writes() {
        let (mut s, id) = server_with_client();
        // the database is down: the load fails and the client may not save inventory
        assert!(!s.load_inventory(id).await);
        assert!(!s.cl(id).unwrap().items.loaded);
        let mut src = DbItems::default();
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        d.Stackable = 1;
        d.StackSize = 20;
        src.insert(d);
        s.items.source = Box::new(src);
        assert!(
            s.summon_item(id, 1234, 5, [0; 6], false, 33, (0, 0, 0))
                .await
        );
        let c = s.cl(id).unwrap();
        assert_eq!(
            c.items.inv.cursor_item().map(|i| (i.id(), i.charges)),
            Some((1234, 5))
        );
        // the summon still reaches the client: the limbo item packet
        assert!(
            c.outbox
                .iter()
                .any(|(op, d)| *op == OP_ItemPacket && d[..4] == 0x6Au32.to_le_bytes())
        );
        assert!(
            !s.inv_save(id, Save::Cursor).await,
            "no write without a load"
        );
    }

    /// Client::SummonItem (inventory.cpp:812, 833): the first character to be given an item discovers it, whatever the way it is
    /// given; a known item and a GM discover nothing.
    #[tokio::test]
    async fn summoning_an_item_discovers_it() {
        let (mut s, id) = server_with_client();
        let mut src = DbItems::default();
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        src.insert(d);
        s.items.source = Box::new(src);
        s.rules.set("Character:EnableDiscoveredItems", "true");
        s.discovered_items.insert(999);
        assert!(
            s.summon_item(id, 1234, 1, [0; 6], false, 33, (0, 0, 0))
                .await
        );
        assert!(s.discovered_items.contains(&1234));
        s.cl(id).unwrap().pp.gm = 1;
        s.discovered_items.clear();
        assert!(
            s.summon_item(id, 1234, 1, [0; 6], false, 33, (0, 0, 0))
                .await
        );
        assert!(
            !s.discovered_items.contains(&1234),
            "a GM discovers nothing"
        );
    }

    /// Client::DiscoverItem raises EVENT_DISCOVER_ITEM with the item; the script
    /// runs once the summon is flushed.
    #[tokio::test]
    async fn a_discovery_by_a_summon_reaches_the_script() {
        let (mut s, id) = server_with_client();
        let dir = std::env::temp_dir().join(format!("zz_discover_event_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_discover_item(e) e.self:Message(15, 'found ' .. e.item:ID()) end",
        )
        .unwrap();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let mut src = DbItems::default();
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        src.insert(d);
        s.items.source = Box::new(src);
        s.rules.set("Character:EnableDiscoveredItems", "true");
        assert!(
            s.summon_item(id, 1234, 1, [0; 6], false, 33, (0, 0, 0))
                .await
        );
        s.quest_flush().await;
        let text = "found 1234";
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Client::SummonItemIntoInventory (what QuestReward uses) has no lore check and keeps its charges of -1: a lore
    /// item already carried is given again into the next free slot (inventory.cpp:4673).
    #[tokio::test]
    async fn summon_into_inventory_puts_a_second_lore_item_in_with_the_charges_as_given() {
        let (mut s, id) = server_with_client();
        let mut src = DbItems::default();
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 13520;
        d.LoreFlag = 1;
        d.LoreGroup = -1;
        d.Size = 2;
        src.insert(d);
        s.items.source = Box::new(src);
        s.summon_item_into_inventory(id, 13520, -1, [0; 6], false)
            .await;
        s.summon_item_into_inventory(id, 13520, -1, [0; 6], false)
            .await;
        let inv = &s.cl(id).unwrap().items.inv;
        let got: Vec<_> = (23..=30)
            .filter_map(|sl| inv.get(sl).map(|i| (sl, i.id(), i.charges)))
            .collect();
        assert_eq!(got, vec![(23, 13520, -1), (24, 13520, -1)]);
    }

    #[tokio::test]
    async fn bank_move_without_a_banker_kicks() {
        let (mut s, id) = server_with_client();
        put(&mut s, id, 2000, test_item(5, |_| {}), 0);
        let mut mi = MoveItem {
            from_slot: 2000,
            to_slot: 23,
            number_in_stack: 0,
        };
        assert!(!s.swap_item(id, &mut mi).await);
        let c = s.cl(id).unwrap();
        assert_eq!(
            c.client_state,
            ClientState::Kicked,
            "Kick(\"Inventory desync\")"
        );
        assert!(c.items.inv.get(2000).is_some(), "nothing moved");
    }

    fn banker(s: &mut Server, pos: [f32; 3]) {
        let t = crate::npc_types::NpcType {
            class_: 40,
            ..Default::default()
        };
        let p = [pos[0], pos[1], pos[2], 0.0];
        s.add_npc(crate::npc::Npc::new(Arc::new(t), 0, p, None));
    }

    /// The nearest banker decides, and 200 units away is still close enough.
    #[tokio::test]
    async fn a_bank_move_reaches_a_banker_at_200_units() {
        let (mut s, id) = server_with_client();
        put(&mut s, id, 2000, test_item(5, |_| {}), 0);
        banker(&mut s, [900.0, 0.0, 0.0]);
        banker(&mut s, [120.0, 160.0, 0.0]);
        let mut mi = MoveItem {
            from_slot: 2000,
            to_slot: 23,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        assert!(s.cl(id).unwrap().items.inv.get(23).is_some());
    }

    #[test]
    fn a_banker_is_close_up_to_the_scan_distance() {
        for (far, close) in [(0.0, true), (1.0, false)] {
            let (mut s, id) = server_with_client();
            let range = s.rules.i("Range:MobCloseScanDistance") as f32;
            banker(&mut s, [0.0, 0.0, range + far]);
            assert_eq!(s.close_to_banker(id), close, "{far} past the range");
        }
    }

    /// The bank and the shared bank go out once each, jumping the slots between them.
    #[test]
    fn a_lazy_loaded_bank_sends_each_item_once() {
        let (mut s, id) = server_with_client();
        s.rules.set("Inventory:LazyLoadBank", "true");
        let slots = [
            invslot::BANK_BEGIN,
            invslot::BANK_END,
            invslot::SHARED_BANK_BEGIN,
            invslot::SHARED_BANK_END,
        ];
        for slot in slots {
            put(&mut s, id, slot, test_item(5, |_| {}), 0);
        }
        let c = s.cl(id).unwrap();
        c.lazy_load_bank = true;
        c.outbox.clear();
        s.lazy_load_bank(id);
        let c = s.cl(id).unwrap();
        let sent = c
            .outbox
            .iter()
            .filter(|p| p.0 == eq_rof2::ops::OP_ItemPacket);
        assert_eq!(sent.count(), slots.len());
    }

    /// A summoned item that does not stack takes its MaxCharges only for -1 charges.
    #[tokio::test]
    async fn summoned_charges_of_minus_one_are_the_items_maximum() {
        for (asked, got) in [(-1, 5), (1, 1)] {
            let (mut s, id) = server_with_client();
            let mut src = DbItems::default();
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = 1234;
            d.MaxCharges = 5;
            src.insert(d);
            s.items.source = Box::new(src);
            assert!(
                s.summon_item(id, 1234, asked, [0; 6], false, 33, (0, 0, 0))
                    .await
            );
            let c = s.cl(id).unwrap();
            assert_eq!(c.items.inv.cursor_item().map(|i| i.charges), Some(got));
        }
    }

    /// A bag slot is checked by the general slot of its bag, not by another one.
    #[tokio::test]
    async fn no_rent_removal_skips_the_bags_of_slots_the_client_lacks() {
        let (mut s, id) = server_with_client();
        let bag = test_item(1, |d| {
            d.ItemClass = 1;
            d.BagSlots = 10;
            d.BagSize = 4;
            d.NoRent = 1;
        });
        let no_rent = test_item(2, |_| {});
        let first = invbag::GENERAL_BAGS_BEGIN + 5;
        let second = first + invbag::SLOT_COUNT;
        for (slot, item) in [
            (invslot::GENERAL_BEGIN, &bag),
            (invslot::GENERAL_BEGIN + 1, &bag),
            (first, &no_rent),
            (second, &no_rent),
        ] {
            put(&mut s, id, slot, item.clone(), 0);
        }
        let all = s.cl(id).unwrap().items.inv.lookup.possessions;
        s.cl(id).unwrap().items.inv.lookup.possessions = 1 << (invslot::GENERAL_BEGIN + 1);
        s.remove_no_rent(id, false).await;
        // a slot the client lacks cannot be read either
        s.cl(id).unwrap().items.inv.lookup.possessions = all;
        let inv = &s.cl(id).unwrap().items.inv;
        assert!(inv.get(first).is_some());
        assert!(inv.get(second).is_none());
    }

    /// Lore group -1 is lore by item id: a second copy on the cursor goes, another such item stays.
    #[tokio::test]
    async fn duplicate_lore_on_the_cursor_is_by_item_for_group_minus_one() {
        let (mut s, id) = server_with_client();
        for item_id in [5, 5, 6] {
            let item = test_item(item_id, |d| {
                d.LoreFlag = 1;
                d.LoreGroup = -1;
            });
            let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(inst);
        }
        s.remove_duplicate_lore(id).await;
        let inv = &s.cl(id).unwrap().items.inv;
        let left: Vec<u32> = inv.cursor.iter().map(|i| i.id()).collect();
        assert_eq!(left, vec![5, 6]);
    }

    /// A stack move that leaves one behind keeps the source.
    #[tokio::test]
    async fn a_stack_move_that_leaves_one_keeps_the_source() {
        let (mut s, id) = server_with_client();
        let arrows = test_item(10, |d| {
            d.Stackable = 1;
            d.StackSize = 20;
        });
        put(&mut s, id, 23, arrows.clone(), 6);
        put(&mut s, id, 24, arrows, 10);
        let mut mi = MoveItem {
            from_slot: 23,
            to_slot: 24,
            number_in_stack: 5,
        };
        assert!(s.swap_item(id, &mut mi).await);
        let inv = &s.cl(id).unwrap().items.inv;
        assert_eq!(inv.get(23).map(|i| i.charges), Some(1));
        assert_eq!(inv.get(24).unwrap().charges, 15);
    }

    #[tokio::test]
    async fn world_slot_move_without_a_container_is_refused() {
        let (mut s, id) = server_with_client();
        put(&mut s, id, 23, test_item(5, |_| {}), 0);
        // the C++ swaps the general item into nowhere (destroyed) and then dereferences the
        // missing world item
        let mut mi = MoveItem {
            from_slot: 4001,
            to_slot: 23,
            number_in_stack: 0,
        };
        assert!(!s.swap_item(id, &mut mi).await);
        assert!(s.cl(id).unwrap().items.inv.get(23).is_some());
    }

    /// EVENT_EQUIP_ITEM / EVENT_UNEQUIP_ITEM (the item's script) and the *_CLIENT forms (the player
    /// script) of a swap that wears an item and one that takes it off.
    /// A worn effect (a haste and a strength effect) joins the item bonuses when the item is moved into a worn
    /// slot through the real move packet, and leaves them when it is moved out again.
    #[tokio::test]
    async fn a_worn_effect_follows_the_equip_and_unequip_moves() {
        let (mut s, id) = server_with_client();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut worn = crate::spell_effects::tests::spell(7700, 11, 130, 0, false);
        worn.formula.effect_id[1] = 4;
        worn.formula.formula[1] = 100;
        worn.formula.base_value[1] = 15;
        // and an effect the class and AA consumers read (ReduceFallDamage)
        worn.formula.effect_id[2] = 228;
        worn.formula.formula[2] = 100;
        worn.formula.base_value[2] = 40;
        s.spells.insert_for_test(worn);
        let ring = test_item(7701, |d| {
            d.Slots = 1 << 13;
            d.Races = 65535;
            d.Classes = 65535;
            d.Worn.Effect = 7700;
            d.Worn.Type = 2;
            d.Worn.Level = 10;
        });
        s.cl(id).unwrap().pp.race = 1;
        put(&mut s, id, 23, ring, 0);
        let bonuses = |s: &mut Server| {
            let m = s.spell_mob(id).unwrap();
            (m.itembonuses.haste, m.itembonuses.str)
        };
        assert_eq!(bonuses(&mut s), (0, 0));
        let packet = |from: u32, to: u32| {
            let mut d = from.to_le_bytes().to_vec();
            d.extend(to.to_le_bytes());
            d.extend(0u32.to_le_bytes());
            d
        };
        s.handle_move_item(id, &packet(23, 13)).await;
        assert!(
            s.cl(id).unwrap().items.inv.get(13).is_some(),
            "the move landed"
        );
        assert_eq!(
            bonuses(&mut s),
            (30, 15),
            "haste 30 and strength 15 from the worn effect"
        );
        assert_eq!(
            s.bonus_sum_limit(id, 228, None),
            40,
            "the item part of a class bonus"
        );
        s.handle_move_item(id, &packet(13, 23)).await;
        assert_eq!(bonuses(&mut s), (0, 0));
        assert_eq!(s.bonus_sum_limit(id, 228, None), 0);
    }

    /// Worn effects of augments count, the best of equal effects wins, `Spells:AdditiveBonusWornType` stacks them,
    /// and the spell of an `ItemEffectFocus` item adds its non-focus effects.
    #[tokio::test]
    async fn worn_effects_of_augments_stack_and_focus_items_add_their_bonuses() {
        let (mut s, id) = server_with_client();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.cl(id).unwrap().pp.race = 1;
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(7710, 158, 40, 0, false));
        let worn = |item_id: u32, aug_type: u32| {
            test_item(item_id, move |d| {
                d.Slots = (1 << 13) | (1 << 14);
                d.Races = 65535;
                d.Classes = 65535;
                d.Worn.Effect = 7710;
                d.Worn.Type = 2;
                d.Worn.Level = 10;
                d.AugType = aug_type;
            })
        };
        let reflect = |s: &mut Server| {
            s.refresh_worn_fx(id);
            s.spell_mob(id).unwrap().itembonuses.reflect[0]
        };
        let strength = |s: &mut Server| {
            s.refresh_worn_fx(id);
            s.spell_mob(id).unwrap().itembonuses.str
        };
        put(&mut s, id, 13, worn(7711, 0), 0);
        put(&mut s, id, 14, worn(7712, 0), 0);
        // equal reflect effects: the best wins
        assert_eq!(reflect(&mut s), 40);
        // the rule stacks them (2: every worn effect)
        s.rules.set("Spells:AdditiveBonusWornType", "2");
        s.cl(id).unwrap().vitals.worn_key.clear();
        assert_eq!(reflect(&mut s), 80);
        s.rules.set("Spells:AdditiveBonusWornType", "0");
        s.cl(id).unwrap().vitals.worn_key.clear();
        // an augment with a worn effect counts as a third source
        let mut ring = s.cl(id).unwrap().items.inv.pop_item(14).unwrap();
        let aug = ItemInstance::create_base(worn(7713, 1), 0, &mut s.items.serials);
        ring.put_augment(0, aug);
        s.cl(id).unwrap().items.inv.put_item(14, ring);
        s.cl(id).unwrap().items.inv.pop_item(13);
        assert_eq!(reflect(&mut s), 40, "the worn effect of the augment alone");
        // a focus item: only the non-focus effects of its spell apply
        s.cl(id).unwrap().items.inv.pop_item(14);
        let mut focus = crate::spell_effects::tests::spell(7714, 4, 9, 0, false);
        focus.formula.effect_id[1] = 124;
        s.spells.insert_for_test(focus);
        let item = test_item(7715, |d| {
            d.Slots = 1 << 13;
            d.Races = 65535;
            d.Classes = 65535;
            d.Focus.Effect = 7714;
            d.Focus.Type = 6;
            d.Focus.Level = 10;
        });
        put(&mut s, id, 13, item, 0);
        assert_eq!(strength(&mut s), 9);
    }

    /// `Client::SwapItem`: a move into an equipment slot sends `SendWearChange(SlotConvert2(dst))`, the chest
    /// as material slot 1; a move into the general inventory sends none. Before, equipping armor sent no wear
    /// change, so the others saw the old look until they zoned.
    #[tokio::test]
    async fn equipping_armor_sends_the_wear_change() {
        let (mut s, id) = server_with_client();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let chest = test_item(16, |d| {
            d.Slots = 1 << 17;
            d.Races = 65535;
            d.Classes = 65535;
            d.Material = 3;
        });
        put(&mut s, id, 23, chest, 0);
        s.cl(id).unwrap().client_state = crate::client::ClientState::Connected;
        let wear = |s: &mut Server| -> Vec<u8> {
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_WearChange)
                .map(|(_, b)| {
                    let w: eq_rof2::structs::emu::WearChange_Struct =
                        eq_rof2::pod::read(b).unwrap();
                    w.wear_slot_id
                })
                .collect()
        };
        let mut mi = MoveItem {
            from_slot: 23,
            to_slot: 17,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        assert_eq!(wear(&mut s), [1]);
        let mut mi = MoveItem {
            from_slot: 17,
            to_slot: 24,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        assert_eq!(wear(&mut s), [1], "a move into the inventory");
    }

    #[tokio::test]
    async fn wearing_and_removing_an_item_raise_the_equip_events() {
        let (mut s, id) = server_with_client();
        let dir = std::env::temp_dir().join(format!("zz_equip_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global/items")).unwrap();
        std::fs::write(
            dir.join("global/items/15.lua"),
            "function event_equip_item(e) e.owner:Message(15, 'item on ' .. e.slot_id) end\n\
             function event_unequip_item(e) e.owner:Message(15, 'item off ' .. e.slot_id) end",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_equip_item_client(e) e.self:Message(15, 'client on ' .. e.item_id .. ' ' .. e.item_quantity .. ' ' .. e.slot_id) end\n\
             function event_unequip_item_client(e) e.self:Message(15, 'client off ' .. e.item_id .. ' ' .. e.slot_id) end",
        )
        .unwrap();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let ring = test_item(15, |d| {
            d.Slots = 1 << 2;
            d.Races = 65535;
            d.Classes = 65535;
        });
        put(&mut s, id, 23, ring, 0);
        let mut mi = MoveItem {
            from_slot: 23,
            to_slot: 2,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        let mut mi = MoveItem {
            from_slot: 2,
            to_slot: 23,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        s.quest_flush().await;
        let has = |s: &mut Server, text: &str| {
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        for t in [
            "item on 2",
            "client on 15 1 2",
            "item off 2",
            "client off 15 2",
        ] {
            assert!(has(&mut s, t), "{t}");
        }
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A move into a trade slot with no trade partner (a merchant that did not answer). The C++ summons the item again,
    /// which a lore item refuses, and deletes the cursor one (`Client::SwapItem`, inventory.cpp:2012-2013): ours keeps it.
    #[tokio::test]
    async fn a_lore_item_moved_to_a_trade_slot_without_a_partner_stays_on_the_cursor() {
        let (mut s, id) = server_with_client();
        let lore = test_item(4848, |d| d.LoreGroup = -1);
        put(&mut s, id, invslot::slotCursor, lore, 1);
        let mut mi = MoveItem {
            from_slot: invslot::slotCursor as u32,
            to_slot: invslot::TRADE_BEGIN as u32,
            number_in_stack: 0,
        };
        assert!(s.swap_item(id, &mut mi).await);
        let inv = &s.cl(id).unwrap().items.inv;
        assert_eq!(inv.get(invslot::slotCursor).map(|i| i.id()), Some(4848));
        assert!(inv.get(invslot::TRADE_BEGIN).is_none());
    }

    #[tokio::test]
    async fn swap_rules_and_stacking_in_memory() {
        let (mut s, id) = server_with_client();
        let arrows = test_item(10, |d| {
            d.Stackable = 1;
            d.StackSize = 20;
        });
        put(&mut s, id, 23, arrows.clone(), 15);
        put(&mut s, id, 24, arrows, 10);
        // too many in the stack for the source: refused with the C++ message
        let mut mi = MoveItem {
            from_slot: 23,
            to_slot: 24,
            number_in_stack: 16,
        };
        assert!(!s.swap_item(id, &mut mi).await);
        // 5 fit into the 10-stack (up to 20): 10 left in the source
        let mut mi = MoveItem {
            from_slot: 23,
            to_slot: 24,
            number_in_stack: 15,
        };
        assert!(s.swap_item(id, &mut mi).await);
        let inv = &s.cl(id).unwrap().items.inv;
        assert_eq!(
            (inv.get(23).unwrap().charges, inv.get(24).unwrap().charges),
            (5, 20)
        );
        // a level 50 cannot wear a level 60 item
        let hi = test_item(11, |d| {
            d.Slots = 1 << 2;
            d.Races = 65535;
            d.Classes = 65535;
            d.ReqLevel = 60;
        });
        put(&mut s, id, 25, hi, 0);
        let mut mi = MoveItem {
            from_slot: 25,
            to_slot: 2,
            number_in_stack: 0,
        };
        assert!(!s.swap_item(id, &mut mi).await);
        assert!(s.cl(id).unwrap().items.inv.get(25).is_some());
    }

    #[test]
    fn link_body_width_follows_the_body_size() {
        let (b5, b8) = (
            link_body(1001, [0; 6], 0, 0xFFFF_FFFF, 0, 5),
            link_body(1001, [0; 6], 0, 0xFFFF_FFFF, 0, 8),
        );
        assert_eq!(b5.len(), 56);
        assert_eq!(b8.len(), 77);
        assert!(b5.starts_with("0003E9"));
        assert!(b8.starts_with("0000003E9"));
        assert!(b8.ends_with("FFFF000000000000000"));
    }

    #[test]
    fn item_link_is_the_rof2_saylink() {
        let it = test_item(1001, |d| {
            d.LoreGroup = -1;
            for (a, b) in d.Name.iter_mut().zip(b"Sword") {
                *a = *b as i8;
            }
        });
        let l = item_link(Some(&it));
        // \x12, 56 hex chars (item id 003E9, lore group FFFF), the name, \x12
        assert_eq!(
            l,
            format!(
                "\x12{}{}{}{}{}Sword\x12",
                "0",
                "003E9",
                "00000".repeat(6),
                "0FFFF00",
                "0000000000000"
            )
        );
        assert_eq!(l.len(), 1 + 56 + 5 + 1);
        assert!(is_augment_restricted(10, 2));
        assert!(!is_augment_restricted(10, 1));
        assert!(is_augment_restricted(0, 16));
    }

    /// `Handle_OP_MoveItem` (client_packet.cpp:10912): a client that moves an item out of the inventory, a bag
    /// or the bank while it casts a spell that is no song is kicked, and the move is not made.
    #[tokio::test]
    async fn an_item_moved_in_mid_cast_kicks() {
        let (mut s, id) = server_with_client();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.cl(id).unwrap().client_state = ClientState::Connected;
        let item = test_item(1001, |_| {});
        put(&mut s, id, 23, item, 1);
        let mv = |from: u32, to: u32| -> Vec<u8> {
            [from, to, 0].iter().flat_map(|x| x.to_le_bytes()).collect()
        };
        let mut sp = crate::spell_data::SpellData::from_row(Default::default(), 6);
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        sp.formula.good_effect = 1;
        sp.formula.detrimental = false;
        sp.formula.classes = [255; 16];
        s.cast_spell_from_item_slot(id, id, &Arc::new(sp), -1, 3000)
            .await;
        assert!(s.cl(id).unwrap().casting.is_casting());
        s.handle_move_item(id, &mv(23, 24)).await;
        let c = s.cl(id).unwrap();
        assert!(c.client_state == ClientState::Kicked);
        assert!(c.items.inv.get(23).is_some() && c.items.inv.get(24).is_none());
    }

    /// The moves that do not kick in mid cast (client_packet.cpp:10912): a bard song goes on, the cursor and
    /// equipment-to-nowhere range 33..=39 move, a move onto itself is none; destroying a general slot's item
    /// kicks like any move out of it.
    #[tokio::test]
    async fn what_a_move_in_mid_cast_leaves_alone() {
        let mv = |from: u32, to: u32| -> Vec<u8> {
            [from, to, 0].iter().flat_map(|x| x.to_le_bytes()).collect()
        };
        let casting = async |song: bool| {
            let (mut s, id) = server_with_client();
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.cl(id).unwrap().client_state = ClientState::Connected;
            put(&mut s, id, 23, test_item(1001, |_| {}), 1);
            put(&mut s, id, 33, test_item(1002, |_| {}), 1);
            let mut sp = crate::spell_data::SpellData::from_row(Default::default(), 6);
            sp.formula.effect_id = [254; 12];
            sp.formula.target_type = 6;
            sp.formula.good_effect = 1;
            sp.formula.detrimental = false;
            sp.formula.classes = [255; 16];
            if song {
                sp.formula.classes[usize::from(crate::bard::BARD) - 1] = 1;
            }
            s.spells.insert_for_test(sp.clone());
            s.cast_spell_from_item_slot(id, id, &Arc::new(sp), -1, 3000)
                .await;
            assert!(s.cl(id).unwrap().casting.is_casting(), "song {song}");
            (s, id)
        };
        for (song, from, to) in [(true, 23, 24), (false, 33, 24), (false, 23, 23)] {
            let (mut s, id) = casting(song).await;
            s.handle_move_item(id, &mv(from, to)).await;
            let c = s.cl(id).unwrap();
            assert!(c.client_state != ClientState::Kicked, "{song} {from} {to}");
        }
        let (mut s, id) = casting(false).await;
        s.handle_move_item(id, &mv(23, u32::MAX)).await;
        assert!(s.cl(id).unwrap().client_state == ClientState::Kicked);
    }

    /// A trade holds only the trader's saves; the next move of anybody else is one transaction again.
    #[tokio::test]
    async fn a_move_after_anothers_trade_is_one_job() {
        let (mut s, a) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let _ = a;
        let mk = |s: &mut Server, cid: u32| {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.character_id = cid;
            c.items.loaded = true;
            s.entity.add_client(c)
        };
        let (_a, b) = (mk(&mut s, 1), mk(&mut s, 2));
        s.hold_pay(1);
        s.commit_pay(1).await;
        let ring = test_item(7701, |d| d.Slots = 1 << 13);
        put(&mut s, b, 23, ring, 0);
        let before = s.writer.submitted(2);
        let mut d = 23u32.to_le_bytes().to_vec();
        d.extend(24u32.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        s.handle_move_item(b, &d).await;
        assert!(s.cl(b).unwrap().items.inv.get(24).is_some(), "moved");
        assert_eq!(s.writer.submitted(2), before + 1);
    }

    /// A queued cursor item takes the row of the front bag's content, which then saves to another one: a
    /// save by slot number would hit the queued item's row. Each item is in the rows exactly once.
    #[tokio::test]
    async fn cursor_bag_saves_keep_the_queued_items() {
        const TABLES: &[(&str, &str)] = &[
            ("inventory", ""),
            ("sharedbank", ""),
            ("character_data", ""),
            ("character_item_recast", ""),
            ("character_evolving_items", ""),
        ];
        crate::itest::with_scratch(TABLES, |db| async move {
            // without its character row a load finds no account and counts as failed
            db.raw(&format!(
                "INSERT INTO {} (id, account_id, name) VALUES (7, 1, 'a')",
                db.t("character_data")
            ))
            .await;
            let (mut s, _rx) = crate::itest::server(0, db.clone(), vec![]);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.character_id = 7;
            c.items.loaded = true;
            let id = s.entity.add_client(c);
            let bag = test_item(9001, |d| {
                d.ItemClass = 1;
                d.BagSlots = 10;
                d.BagSize = 4;
                d.Slots = 1 << 13;
            });
            let (t, j, k) = (
                test_item(9002, |_| {}),
                test_item(9003, |_| {}),
                test_item(9004, |_| {}),
            );
            let mut items = crate::item_data::DbItems::default();
            for d in [&bag, &t, &j, &k] {
                items.insert(**d);
            }
            s.items.source = Box::new(items);
            let content = invbag::CURSOR_BAG_BEGIN + 1;

            // the bag with T in it on the cursor, J queued behind it
            let fill = |s: &mut Server| {
                let inv = &mut s.cl(id).unwrap().items.inv;
                *inv = InventoryProfile::default();
                let mut serials = Default::default();
                let mut b = ItemInstance::new(bag.clone(), 0, &mut serials);
                b.contents
                    .insert(1, ItemInstance::new(t.clone(), 0, &mut serials));
                inv.push_cursor(b);
                inv.push_cursor(ItemInstance::new(j.clone(), 0, &mut serials));
            };
            async fn reloaded(s: &mut Server, id: u16) -> Vec<u32> {
                assert!(s.load_inventory(id).await);
                let inv = &s.cl(id).unwrap().items.inv;
                let mut ids: Vec<u32> = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                    .filter_map(|slot| inv.get(slot))
                    .chain(inv.cursor.iter())
                    .flat_map(|i| {
                        std::iter::once(i.id()).chain(i.contents.values().map(ItemInstance::id))
                    })
                    .collect();
                ids.sort_unstable();
                ids
            }
            let mv = |from: i16, to: i16| {
                let mut d = (from as u32).to_le_bytes().to_vec();
                d.extend((to as u32).to_le_bytes());
                d.extend(0u32.to_le_bytes());
                d
            };

            // moved out of the bag
            fill(&mut s);
            s.inv_save(id, Save::Cursor).await;
            s.handle_move_item(id, &mv(content, 23)).await;
            assert_eq!(reloaded(&mut s, id).await, [9001, 9002, 9003], "move out");

            // moved into the bag
            fill(&mut s);
            let inv = &mut s.cl(id).unwrap().items.inv;
            inv.put_item(23, ItemInstance::new(k.clone(), 0, &mut Default::default()));
            s.inv_save(id, Save::Cursor).await;
            s.inv_save(id, Save::Slot(23)).await;
            s.handle_move_item(id, &mv(23, content + 1)).await;
            assert_eq!(
                reloaded(&mut s, id).await,
                [9001, 9002, 9003, 9004],
                "move in"
            );

            // deleted by slot (a combine in the bag does this), and by item id (alternate currency reclaim)
            for by_id in [false, true] {
                fill(&mut s);
                s.inv_save(id, Save::Cursor).await;
                if by_id {
                    s.nuke_item(id, 9002, INV_WHERE_CURSOR).await;
                } else {
                    s.delete_item_in_inventory(id, content, 0, false, true)
                        .await;
                }
                assert_eq!(reloaded(&mut s, id).await, [9001, 9003], "delete {by_id}");
            }
        })
        .await;
    }

    /// A move into a trade slot with no trade open, then a camp: the item is in the rows exactly once.
    #[tokio::test]
    async fn an_item_put_in_an_unopened_trade_window_survives_the_camp() {
        const TABLES: &[(&str, &str)] = &[
            ("inventory", ""),
            ("sharedbank", ""),
            ("character_data", ""),
            ("character_item_recast", ""),
            ("character_evolving_items", ""),
        ];
        crate::itest::with_scratch(TABLES, |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, account_id, name) VALUES (7, 1, 'a')",
                db.t("character_data")
            ))
            .await;
            let (mut s, _rx) = crate::itest::server(0, db.clone(), vec![]);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.character_id = 7;
            c.items.loaded = true;
            let id = s.entity.add_client(c);
            let ring = test_item(9005, |d| d.Slots = 1 << 13);
            let mut items = crate::item_data::DbItems::default();
            items.insert(*ring);
            s.items.source = Box::new(items);
            let ring = ItemInstance::new(ring, 0, &mut Default::default());
            s.cl(id).unwrap().items.inv.put_item(23, ring);
            s.inv_save(id, Save::Slot(23)).await;
            let mv = |from: u32, to: u32| {
                let mut d = from.to_le_bytes().to_vec();
                d.extend(to.to_le_bytes());
                d.extend(0u32.to_le_bytes());
                d
            };
            s.handle_move_item(id, &mv(23, 33)).await;
            s.handle_move_item(id, &mv(33, 3000)).await;
            s.on_disconnect(id, true).await;
            assert!(s.load_inventory(id).await);
            let inv = &s.cl(id).unwrap().items.inv;
            let held: Vec<u32> = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                .filter_map(|slot| inv.get(slot))
                .chain(inv.cursor.iter())
                .map(ItemInstance::id)
                .collect();
            assert_eq!(held, [9005]);
        })
        .await;
    }

    /// The first failed statement ends the job: after a deadlock InnoDB has rolled the transaction back, and
    /// what followed would commit on its own.
    #[tokio::test]
    async fn an_inventory_job_stops_at_its_first_failed_save() {
        crate::itest::with_scratch(&[], |db| async move {
            db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("inventory")))
                .await;
            let ops = vec![
                InvOp::Slot(23, None),
                InvOp::Slot(24, None),
                InvOp::Slot(25, None),
            ];
            let before = crate::db::query_fails();
            write_inventory(db.clone(), 9, std::sync::Arc::new(ops), true).await;
            assert_eq!(crate::db::query_fails() - before, 1);
        })
        .await;
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::item_instance::ItemInstance;

    fn item(id: u32, lore: i32, name: &str) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.LoreGroup = lore;
        for (i, b) in name.bytes().enumerate() {
            d.Name[i] = b as i8;
        }
        d
    }

    /// `GenerateQuestSaylink`: item 0xFFFFF, the saylink id in augment 1 (2 when silent)
    #[test]
    fn quest_saylinks_carry_the_id_in_the_first_or_second_augment() {
        let x12 = '\u{12}';
        let tail = format!("{}{}{}{}{}", "0", "0000", "00", "00000", "00000000");
        assert_eq!(
            quest_saylink(0x2A, false, "yes"),
            format!("{x12}0FFFFF0002A{}{tail}yes{x12}", "00000".repeat(5))
        );
        assert_eq!(
            quest_saylink(0x2A, true, "yes"),
            format!("{x12}0FFFFF000000002A{}{tail}yes{x12}", "00000".repeat(4))
        );
        assert_eq!(quest_saylink(1, false, "x").len(), 2 + 56 + 1);
        assert_eq!(quest_saylink(1, false, ""), "<LINKER ERROR>");
        assert_eq!(quest_saylink(1, false, &"a".repeat(257)), "<LINKER ERROR>");
        assert_eq!(
            quest_saylink(1, false, &"a".repeat(256)).len(),
            2 + 56 + 256
        );
    }

    /// `SetTaskUse`: the last 8 characters of the body are the task hash
    #[test]
    fn a_task_reward_link_ends_its_body_with_the_task_hash() {
        let plain = item(13071, 0, "Rat Whiskers");
        assert_eq!(
            item_link_task(&plain, None),
            item_link(Some(&plain)).replace("00000000Rat", "14505DC2Rat")
        );
    }

    /// The links of `EQ::SayLinkEngine` for RoF2: 0x12, the 56 characters of
    /// "%1X%05X%05X%05X%05X%05X%05X%05X%1X%04X%02X%05X%08X" (action, item, six augments, is_evolving, lore
    /// group, evolve level, ornament icon, hash), the item name, 0x12 - written out by hand piece by piece.
    #[test]
    fn item_links_are_the_engines_bytes() {
        let x12 = '\x12';
        // a plain item: id 13071 = 0x0330F
        let plain = item(13071, 0, "Rat Whiskers");
        let want = format!(
            "{x12}{}{}{}{}{}{}{}{}Rat Whiskers{x12}",
            "0",
            "0330F",
            "00000".repeat(6),
            "0",
            "0000",
            "00",
            "00000",
            "00000000"
        );
        assert_eq!(item_link(Some(&plain)), want);
        assert_eq!(want.len(), 2 + 56 + "Rat Whiskers".len());
        // a lore item: the lore group is the evolve group field, -1 is 0xFFFF in it
        let lore = item(5, -1, "Lore Thing");
        let want = format!(
            "{x12}{}{}{}{}{}{}{}{}Lore Thing{x12}",
            "0",
            "00005",
            "00000".repeat(6),
            "0",
            "FFFF",
            "00",
            "00000",
            "00000000"
        );
        assert_eq!(item_link(Some(&lore)), want);
        // the largest id the field holds
        let big = item(0xF_FFFF, 7, "Big");
        assert_eq!(
            item_link(Some(&big)),
            format!(
                "{x12}0FFFFF{}0{}00{}{}Big{x12}",
                "00000".repeat(6),
                "0007",
                "00000",
                "00000000"
            )
        );
        // an instance of a plain item is the same link; no name is the engine's error text
        let mut serials = crate::item_instance::Serials::default();
        let inst = ItemInstance::new(std::sync::Arc::new(plain), 1, &mut serials);
        assert_eq!(item_link_inst(&inst), item_link(Some(&plain)));
        assert_eq!(item_link(Some(&item(1, 0, ""))), "<LINKER ERROR>");
        // the link with a different body width (a client with a 77 char body: 8 digit fields)
        assert_eq!(
            link_body(5, [1, 0, 0, 0, 0, 0], 0, 0, 0, 8),
            format!(
                "0{}{}{}00000000000000000000",
                "00000005",
                "00000001",
                "00000000".repeat(5)
            )
        );
    }
}
