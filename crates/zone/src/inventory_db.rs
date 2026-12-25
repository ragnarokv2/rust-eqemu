//! The inventory part of common/shareddb.cpp (GetInventory, GetSharedBank, SaveInventory,
//! UpdateInventorySlot, UpdateSharedBankSlot, DeleteInventorySlot, DeleteSharedBankSlot, SaveCursor,
//! VerifyInventory, GetItemRecastTimestamps, ClearOldRecastTimestamps) and of zone/zonedb.cpp
//! (NoRentExpired, SaveCharacterInvSnapshot), on the eq-db-repos tables.
//!
//! The C++ ignores a failed query (it sees an empty result). These functions return the query
//! error instead, so the zone can tell "no rows" from "the database failed" and never writes an
//! inventory it could not read.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;

use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems;
use eq_db_repos::tables::character_item_recast::CharacterItemRecast;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::sharedbank::Sharedbank;
use mysql_async::Conn;

use crate::db::{Db, R};
use crate::inventory_profile::{InventoryProfile, invaug, invbag, invslot};
use crate::item_data::{ItemDataExt, ItemSource, item};
use crate::item_instance::{EvolvingDetails, ItemInstance, Serials};
use crate::log;
use crate::rules::Rules;

fn within(v: i16, lo: i16, hi: i16) -> bool {
    (lo..=hi).contains(&v)
}

fn in_shared_bank(slot: i16) -> bool {
    within(slot, invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END)
        || within(
            slot,
            invbag::SHARED_BANK_BAGS_BEGIN,
            invbag::SHARED_BANK_BAGS_END,
        )
}

/// `inst->GetCharges() >= 0 ? inst->GetCharges() : int16 max` as the uint16 column value.
/// The `inventory` row of an item in a slot (what UpdateInventorySlot writes), for writers that put it in
/// their own transaction.
pub fn inventory_row(char_id: u32, inst: &ItemInstance, slot: i16) -> Inventory {
    let a = inst.augment_ids();
    Inventory {
        character_id: char_id,
        slot_id: slot as i32 as u32,
        item_id: inst.id(),
        charges: db_charges(inst),
        color: inst.color,
        augment_one: a[0],
        augment_two: a[1],
        augment_three: a[2],
        augment_four: a[3],
        augment_five: a[4],
        augment_six: a[5],
        instnodrop: inst.attuned as u8,
        custom_data: inst.custom_data_string(),
        ornament_icon: inst.ornament_icon,
        ornament_idfile: inst.ornament_idfile,
        ornament_hero_model: inst.ornament_hero_model(-1) as i32,
        guid: inst.serial_number as i64 as u64,
    }
}

/// The `WHERE` of every `inventory` row `cursor_rows` can write for this character
pub fn cursor_filter(char_id: u32) -> String {
    format!(
        "`character_id` = {char_id} AND (`slot_id` = {} OR `slot_id` BETWEEN {} AND {} OR `slot_id` BETWEEN {} AND {})",
        invslot::slotCursor,
        invbag::CURSOR_BAG_BEGIN,
        invbag::CURSOR_BAG_END,
        invbag::CURSOR_OVERFLOW_BEGIN,
        invbag::CURSOR_OVERFLOW_END
    )
}

/// The cursor bag slots, then the overflow ones, in the order a load reads them back
/// shortcut: a queue and its bag contents past ~20,000 rows are still dropped (`slot_id` is an i16 in memory)
fn cursor_slots() -> impl Iterator<Item = i16> {
    (invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END)
        .chain(invbag::CURSOR_OVERFLOW_BEGIN..=invbag::CURSOR_OVERFLOW_END)
}

/// The `inventory` rows of a whole cursor queue: the first item in the cursor slot, the next ones in the cursor
/// bag slots, and what is in the bags in the cursor bag slots nothing else took. A load puts every cursor bag row
/// back as an item of the queue, so the contents survive, out of their bags. For `save_cursor` and for a writer
/// that puts the rows in its own transaction after deleting the cursor rows.
///
/// SaveCursor writes a front bag's contents where the queued items go (they overwrite each other) and no queued
/// bag's contents at all. A front bag's item keeps its upstream slot when no queued item has it.
pub fn cursor_rows(char_id: u32, cursor: &VecDeque<ItemInstance>) -> Vec<Inventory> {
    let mut rows = vec![];
    let mut taken = std::collections::HashSet::new();
    for (i, inst) in cursor_slots().zip(cursor.iter()) {
        let slot = if i == invbag::CURSOR_BAG_BEGIN {
            invslot::slotCursor
        } else {
            taken.insert(i);
            i
        };
        rows.push(inventory_row(char_id, inst, slot));
    }
    let mut free = cursor_slots();
    for (n, inst) in cursor.iter().enumerate() {
        if !inst.is_class_bag() {
            continue;
        }
        for b in 0..inst.item.BagSlots.min(invbag::SLOT_END as u8 + 1) {
            let Some(sub) = inst.get(b) else { continue };
            let own = InventoryProfile::calc_slot_id2(invslot::slotCursor, b);
            let slot = if n == 0 && taken.insert(own) {
                own
            } else {
                match free.find(|s| taken.insert(*s)) {
                    Some(s) => s,
                    None => return rows,
                }
            };
            rows.push(inventory_row(char_id, sub, slot));
        }
    }
    rows
}

fn db_charges(inst: &ItemInstance) -> u16 {
    if inst.charges >= 0 {
        inst.charges as u16
    } else {
        i16::MAX as u16
    }
}

/// What a load needs besides the database.
pub struct LoadCtx<'a> {
    pub items: &'a mut dyn ItemSource,
    pub rules: &'a Rules,
    pub serials: &'a mut Serials,
}

impl LoadCtx<'_> {
    /// ItemInstance::PutAugment(db, slot, item_id) -> db->CreateItem(item_id): CreateBaseItem
    /// (charges 0), not attuned, then the copy goes into the socket.
    fn put_augment(&mut self, inst: &mut ItemInstance, slot: u8, item_id: u32) {
        if item_id == 0 {
            return;
        }
        if let Some(d) = self.items.get_item(item_id) {
            let aug = ItemInstance::create_base(d, 0, self.serials);
            inst.put_augment(slot, aug);
        }
    }
}

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a zone-in reads of the inventory before any item is built (the reads can run on a task of
/// their own: the zone loop only builds).
#[derive(Default)]
pub struct InventoryRaw {
    pub rows: Vec<Inventory>,
    pub evolving: Vec<CharacterEvolvingItems>,
    pub timestamps: HashMap<u32, u32>,
    /// the account of the character (0: none, the shared bank is not read) and its shared bank rows
    pub bank_account: u32,
    pub bank_rows: Vec<Sharedbank>,
}

impl InventoryRaw {
    /// Every item id the rows and the shared bank name, augments included.
    pub fn item_ids(&self) -> Vec<u32> {
        let mut ids = vec![];
        for r in &self.rows {
            ids.extend([
                r.item_id,
                r.augment_one,
                r.augment_two,
                r.augment_three,
                r.augment_four,
                r.augment_five,
                r.augment_six,
            ]);
        }
        for e in &self.bank_rows {
            ids.extend([
                e.item_id,
                e.augment_one,
                e.augment_two,
                e.augment_three,
                e.augment_four,
                e.augment_five,
                e.augment_six,
            ]);
        }
        ids
    }
}

/// The result of building an inventory from its raw rows.
pub struct InventoryBuilt {
    /// SharedDatabase::GetInventory's return value
    pub loaded: bool,
    /// the rows to write back (their guid is the new serial number)
    pub queue: Vec<Inventory>,
    /// shared bank slots the profile refused: the row is deleted
    pub bad_bank_slots: Vec<i16>,
}

/// The build half of SharedDatabase::GetInventory + GetSharedBank, no database: the items the rows
/// name must already be in `ctx.items`.
pub fn build_inventory(
    raw: &mut InventoryRaw,
    ctx: &mut LoadCtx<'_>,
    char_id: u32,
    inv: &mut InventoryProfile,
) -> InventoryBuilt {
    let mut built = InventoryBuilt {
        loaded: false,
        queue: vec![],
        bad_bank_slots: vec![],
    };
    if raw.rows.is_empty() {
        log!(
            Error,
            "Error loading inventory for char_id {char_id} from the database."
        );
        return built;
    }
    for r in &raw.rows {
        if r.guid != 0 {
            ctx.serials.add_guid(r.guid);
        }
    }
    let timestamps = &raw.timestamps;
    let evolving = &raw.evolving;
    let pmask = inv.lookup.possessions;
    let bank_size = inv.lookup.bank;
    let mut cv_conflict = false;
    let queue = &mut built.queue;
    for row in raw.rows.iter_mut() {
        let slot_id = row.slot_id as i16;
        let charges = row.charges;
        let possession = |s: i16| (1u64 << s) & pmask != 0;
        if within(
            slot_id,
            invslot::POSSESSIONS_BEGIN,
            invslot::POSSESSIONS_END,
        ) {
            if !possession(slot_id) {
                cv_conflict = true;
                continue;
            }
        } else if within(
            slot_id,
            invbag::GENERAL_BAGS_BEGIN,
            invbag::GENERAL_BAGS_END,
        ) {
            let parent = invslot::GENERAL_BEGIN
                + (slot_id - invbag::GENERAL_BAGS_BEGIN) / invbag::SLOT_COUNT;
            if !possession(parent) {
                cv_conflict = true;
                continue;
            }
        } else if within(slot_id, invslot::BANK_BEGIN, invslot::BANK_END) {
            if slot_id - invslot::BANK_BEGIN >= bank_size {
                cv_conflict = true;
                continue;
            }
        } else if within(slot_id, invbag::BANK_BAGS_BEGIN, invbag::BANK_BAGS_END)
            && (slot_id - invbag::BANK_BAGS_BEGIN) / invbag::SLOT_COUNT >= bank_size
        {
            cv_conflict = true;
            continue;
        }
        let Some(item) = ctx.items.get_item(row.item_id) else {
            log!(
                Error,
                "Warning: charid [{char_id}] has an invalid item_id [{}] in inventory slot [{slot_id}]",
                row.item_id
            );
            continue;
        };
        let mut inst = ItemInstance::create_base(item.clone(), charges as i16, ctx.serials);
        if !row.custom_data.is_empty() {
            inst.set_custom_data_string(&row.custom_data);
        }
        inst.ornament_icon = row.ornament_icon;
        inst.ornament_idfile = row.ornament_idfile;
        inst.ornament_hero_model = item.HerosForgeModel; // kept: the item's, not the row's
        if row.instnodrop != 0
            || (item.Attuneable != 0
                && within(slot_id, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END))
        {
            inst.attuned = true;
        }
        if row.color > 0 {
            inst.color = row.color;
        }
        // a saved 32767 means unlimited charges, except on a stack: there it is the count (the C++ reads -1
        // and the stack is gone when turned in)
        if charges == i16::MAX as u16 && !inst.is_stackable() {
            inst.charges = -1;
        } else if charges == 0 && inst.is_stackable() {
            inst.charges = 1;
        } else {
            inst.charges = charges as i16;
        }
        if item.RecastDelay != 0 {
            let rt = item.RecastType;
            inst.recast_timestamp = if rt != item::RECAST_TYPE_UNLINKED_ITEM {
                timestamps.get(&(rt as u32)).copied().unwrap_or(0)
            } else {
                timestamps.get(&{ item.ID }).copied().unwrap_or(0)
            };
        }
        if item.is_class_common() {
            let augs = [
                row.augment_one,
                row.augment_two,
                row.augment_three,
                row.augment_four,
                row.augment_five,
                row.augment_six,
            ];
            for (i, a) in augs.into_iter().enumerate() {
                ctx.put_augment(&mut inst, i as u8, a);
            }
        }
        if item.EvolvingItem != 0 {
            if within(slot_id, invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END) {
                inst.set_evolve_equipped(true);
            }
            // the rows of items that had none were inserted by `ensure_evolving_rows`
            if let Some(t) = evolving.iter().find(|x| x.item_id == row.item_id) {
                inst.evolving = EvolvingDetails {
                    id: t.id,
                    character_id: t.character_id,
                    item_id: t.item_id,
                    activated: t.activated != 0,
                    equipped: t.equipped != 0,
                    current_amount: t.current_amount as u64,
                    progression: 0.0,
                    final_item_id: t.final_item_id,
                };
                crate::evolving_items::calculate_evolve_progression(&mut inst);
            }
        }
        let serial = inst.serial_number;
        let put = if within(slot_id, invbag::CURSOR_BAG_BEGIN, invbag::CURSOR_BAG_END)
            || slot_id >= invbag::CURSOR_OVERFLOW_BEGIN
        {
            inv.push_cursor(inst)
        } else {
            inv.put_item(slot_id, inst)
        };
        row.guid = serial as i64 as u64;
        queue.push(row.clone());
        if put == invslot::SLOT_INVALID {
            log!(
                Error,
                "Warning: Invalid slot_id for item in inventory for character_id [{char_id}] item_id [{}] slot_id [{slot_id}]",
                row.item_id
            );
        }
    }
    if cv_conflict {
        log!(
            Error,
            "ClientVersion/Expansion conflict during inventory load at zone entry for charid: [{char_id}] (inver: [RoF2], gmi: [{}])",
            inv.gm_inventory()
        );
    }
    ctx.serials.clear_guids();
    if raw.bank_account == 0 {
        return built;
    }
    let bad_bank_slots = &mut built.bad_bank_slots;
    for e in &raw.bank_rows {
        let Some(item) = ctx.items.get_item(e.item_id) else {
            log!(
                Error,
                "Warning: character_id [{char_id}] has an invalid item_id [{}] in slot_id [{}]",
                e.item_id,
                e.slot_id
            );
            continue;
        };
        let mut inst = ItemInstance::create_base(item.clone(), e.charges as i16, ctx.serials);
        if item.is_class_common() {
            let augs = [
                e.augment_one,
                e.augment_two,
                e.augment_three,
                e.augment_four,
                e.augment_five,
                e.augment_six,
            ];
            for (i, a) in augs.into_iter().enumerate() {
                ctx.put_augment(&mut inst, i as u8, a);
            }
        }
        if !e.custom_data.is_empty() {
            inst.set_custom_data_string(&e.custom_data);
        }
        let slot = e.slot_id as i16;
        if inv.put_item(slot, inst) != invslot::SLOT_INVALID {
            continue;
        }
        log!(
            Error,
            "Warning: Invalid slot_id for item in shared bank inventory for character_id [{char_id}] item_id [{}] slot_id [{slot}]",
            e.item_id
        );
        bad_bank_slots.push(slot);
    }
    built.loaded = true;
    built
}

impl Db {
    /// The part of GetInventory that inserts a `character_evolving_items` row for an evolving item
    /// that has none (one row per item id, as the C++ finds rows by item id). `evo_id` gives the
    /// evolving lore id of an item id that is an evolving item.
    pub async fn ensure_evolving_rows(
        &self,
        c: &mut Conn,
        raw: &mut InventoryRaw,
        char_id: u32,
        evo_id: impl Fn(u32) -> Option<u32>,
    ) -> R<()> {
        for r in &raw.rows {
            let Some(lore) = evo_id(r.item_id) else {
                continue;
            };
            if raw.evolving.iter().any(|x| x.item_id == r.item_id) {
                continue;
            }
            let slot = r.slot_id as i16;
            let e = CharacterEvolvingItems {
                character_id: char_id,
                item_id: r.item_id,
                equipped: u8::from(within(
                    slot,
                    invslot::EQUIPMENT_BEGIN,
                    invslot::EQUIPMENT_END,
                )),
                final_item_id: crate::evolving_items::with_cache(|c| {
                    crate::evolving_items::final_item_id(c, lore)
                }),
                ..Default::default()
            };
            let e = self
                .repo::<CharacterEvolvingItems>()
                .insert_one(c, e)
                .await?;
            raw.evolving.push(e);
        }
        Ok(())
    }

    /// The read half of GetInventory + GetSharedBank. Empty `rows` mean the character has no
    /// inventory rows (the shared bank is then not read either, as in the C++).
    pub async fn read_inventory_raw(&self, c: &mut Conn, char_id: u32) -> R<InventoryRaw> {
        let rows = self
            .repo::<Inventory>()
            .get_where(
                c,
                &format!("`character_id` = '{char_id}' ORDER BY `slot_id`"),
            )
            .await?;
        let evolving = self
            .repo::<CharacterEvolvingItems>()
            .get_where(
                c,
                &format!("`character_id` = '{char_id}' AND `deleted_at` IS NULL"),
            )
            .await?;
        let mut raw = InventoryRaw {
            rows,
            evolving,
            ..Default::default()
        };
        if raw.rows.is_empty() {
            return Ok(raw);
        }
        raw.timestamps = self.item_recast_timestamps(c, char_id).await?;
        raw.bank_account = self.account_id_by_char(c, char_id).await?;
        if raw.bank_account != 0 {
            raw.bank_rows = self
                .repo::<Sharedbank>()
                .get_where(c, &format!("`account_id` = {}", raw.bank_account))
                .await?;
        }
        Ok(raw)
    }

    /// SharedDatabase::GetInventory(Client*): Ok(false) when the character has no inventory rows
    /// (the shared bank is then not read either, as in the C++).
    pub async fn get_inventory(
        &self,
        c: &mut Conn,
        ctx: &mut LoadCtx<'_>,
        char_id: u32,
        inv: &mut InventoryProfile,
    ) -> R<bool> {
        let mut raw = self.read_inventory_raw(c, char_id).await?;
        ctx.items.load(self, ctx.rules, raw.item_ids()).await?;
        let items = &*ctx.items;
        self.ensure_evolving_rows(c, &mut raw, char_id, |id| {
            items
                .get_item(id)
                .filter(|i| i.EvolvingItem != 0)
                .map(|i| i.EvolvingID)
        })
        .await?;
        let built = build_inventory(&mut raw, ctx, char_id, inv);
        if !built.queue.is_empty() {
            self.repo::<Inventory>()
                .replace_many(c, &built.queue)
                .await?;
        }
        for slot in built.bad_bank_slots {
            self.save_inventory(c, char_id, None, slot).await?;
        }
        Ok(built.loaded)
    }

    /// Database::GetAccountIDByChar
    pub async fn account_id_by_char(&self, c: &mut Conn, char_id: u32) -> R<u32> {
        let e = self.repo::<CharacterData>().find_one(c, char_id).await?;
        Ok(if e.id != 0 { e.account_id as u32 } else { 0 })
    }

    /// The shared bank's rows are the account's: a job that runs late (`LATE_SINCE`) and writes one of
    /// `slots` there is not to land over what another character of the account has done since. Asked
    /// once for the whole job: half of a move would lose the item or double it.
    pub async fn shared_bank_moved_on(
        &self,
        c: &mut Conn,
        char_id: u32,
        mut slots: impl Iterator<Item = i16> + Send,
    ) -> R<bool> {
        let Ok(since) = crate::db::LATE_SINCE.try_with(|s| *s) else {
            return Ok(false);
        };
        if !slots.any(in_shared_bank) {
            return Ok(false);
        }
        let moved = self.entered_a_zone_since(c, char_id, since, true).await?;
        if moved {
            log!(
                Error,
                "Inventory save of character [{char_id}] is not made: it waited with a shared bank slot in it, and the account has entered a zone since"
            );
            crate::db::note_dropped();
        }
        Ok(moved)
    }

    /// SharedDatabase::SaveInventory(char_id, inst, slot_id): tribute slots are never saved; a
    /// container slot is cleared first so bag slots the REPLACE does not touch go too.
    pub fn save_inventory<'a>(
        &'a self,
        c: &'a mut Conn,
        char_id: u32,
        inst: Option<&'a ItemInstance>,
        slot: i16,
    ) -> BoxFut<'a, R<bool>> {
        Box::pin(async move {
            if within(
                slot,
                invslot::GUILD_TRIBUTE_BEGIN,
                invslot::GUILD_TRIBUTE_END,
            ) || within(slot, invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END)
            {
                return Ok(true);
            }
            if in_shared_bank(slot) {
                let Some(inst) = inst else {
                    return self.delete_shared_bank_slot(c, char_id, slot).await;
                };
                if InventoryProfile::supports_containers(slot) {
                    self.delete_shared_bank_slot(c, char_id, slot).await?;
                }
                return self.update_shared_bank_slot(c, char_id, inst, slot).await;
            }
            let Some(inst) = inst else {
                return self.delete_inventory_slot(c, char_id, slot).await;
            };
            if InventoryProfile::supports_containers(slot) {
                self.delete_inventory_slot(c, char_id, slot).await?;
            }
            self.update_inventory_slot(c, char_id, inst, slot).await
        })
    }

    /// The bag contents part of UpdateInventorySlot / UpdateSharedBankSlot.
    async fn save_bag_contents(
        &self,
        c: &mut Conn,
        char_id: u32,
        inst: &ItemInstance,
        slot: i16,
    ) -> R<()> {
        if inst.is_class_bag() && InventoryProfile::supports_containers(slot) {
            let n = inst.item.BagSlots;
            for i in 0..n.min(invbag::SLOT_END as u8 + 1) {
                self.save_inventory(
                    c,
                    char_id,
                    inst.get(i),
                    InventoryProfile::calc_slot_id2(slot, i),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// SharedDatabase::UpdateInventorySlot
    pub async fn update_inventory_slot(
        &self,
        c: &mut Conn,
        char_id: u32,
        inst: &ItemInstance,
        slot: i16,
    ) -> R<bool> {
        let e = inventory_row(char_id, inst, slot);
        let replaced = self.repo::<Inventory>().replace_one(c, &e).await?;
        self.save_bag_contents(c, char_id, inst, slot).await?;
        Ok(replaced != 0)
    }

    /// SharedDatabase::UpdateSharedBankSlot
    pub async fn update_shared_bank_slot(
        &self,
        c: &mut Conn,
        char_id: u32,
        inst: &ItemInstance,
        slot: i16,
    ) -> R<bool> {
        let a = inst.augment_ids();
        let account_id = self.account_id_by_char(c, char_id).await?;
        let e = Sharedbank {
            account_id,
            slot_id: slot as i32 as u32,
            item_id: inst.id(),
            charges: db_charges(inst),
            color: inst.color,
            augment_one: a[0],
            augment_two: a[1],
            augment_three: a[2],
            augment_four: a[3],
            augment_five: a[4],
            augment_six: a[5],
            custom_data: inst.custom_data_string(),
            ornament_icon: inst.ornament_icon,
            ornament_idfile: inst.ornament_idfile,
            ornament_hero_model: inst.ornament_hero_model(-1) as i32,
            guid: inst.serial_number as i64 as u64,
        };
        let replaced = self.repo::<Sharedbank>().replace_one(c, &e).await?;
        self.save_bag_contents(c, char_id, inst, slot).await?;
        Ok(replaced != 0)
    }

    /// SharedDatabase::DeleteInventorySlot (false when no row was deleted)
    pub async fn delete_inventory_slot(&self, c: &mut Conn, char_id: u32, slot: i16) -> R<bool> {
        let repo = self.repo::<Inventory>();
        let deleted = repo
            .delete_where(
                c,
                &format!("`character_id` = {char_id} AND `slot_id` = {slot}"),
            )
            .await?;
        if deleted == 0 {
            return Ok(false);
        }
        if !InventoryProfile::supports_containers(slot) {
            return Ok(true);
        }
        let base = InventoryProfile::calc_slot_id2(slot, 0);
        let n = repo
            .delete_where(
                c,
                &format!(
                    "`character_id` = {char_id} AND `slot_id` BETWEEN {base} AND {}",
                    base as i32 + (invbag::SLOT_COUNT as i32 - 1)
                ),
            )
            .await?;
        Ok(n != 0)
    }

    /// SharedDatabase::DeleteSharedBankSlot
    pub async fn delete_shared_bank_slot(&self, c: &mut Conn, char_id: u32, slot: i16) -> R<bool> {
        let account_id = self.account_id_by_char(c, char_id).await?;
        let repo = self.repo::<Sharedbank>();
        let deleted = repo
            .delete_where(
                c,
                &format!("`account_id` = {account_id} AND `slot_id` = {slot}"),
            )
            .await?;
        if deleted == 0 {
            return Ok(false);
        }
        if !InventoryProfile::supports_containers(slot) {
            return Ok(true);
        }
        let base = InventoryProfile::calc_slot_id2(slot, 0);
        let n = repo
            .delete_where(
                c,
                &format!(
                    "`account_id` = {account_id} AND `slot_id` BETWEEN {base} AND {}",
                    base as i32 + (invbag::SLOT_COUNT as i32 - 1)
                ),
            )
            .await?;
        Ok(n != 0)
    }

    /// SharedDatabase::SaveCursor: the cursor rows are rewritten; the front goes to slotCursor and
    /// the rest to CURSOR_BAG_BEGIN+1, +2, ... (kept: those are also the slots of the front bag's
    /// contents).
    pub async fn save_cursor(
        &self,
        c: &mut Conn,
        char_id: u32,
        cursor: &VecDeque<ItemInstance>,
    ) -> R<bool> {
        self.repo::<Inventory>()
            .delete_where(c, &cursor_filter(char_id))
            .await?;
        let rows = cursor_rows(char_id, cursor);
        if !rows.is_empty() {
            self.repo::<Inventory>().replace_many(c, &rows).await?;
        }
        Ok(true)
    }

    /// SharedDatabase::VerifyInventory: the shared bank row matches the item.
    pub async fn verify_inventory(
        &self,
        c: &mut Conn,
        account_id: u32,
        slot: i16,
        inst: &ItemInstance,
    ) -> R<bool> {
        let l = self
            .repo::<Sharedbank>()
            .get_where(
                c,
                &format!("`account_id` = {account_id} AND `slot_id` = {slot} LIMIT 1"),
            )
            .await?;
        let Some(e) = l.first() else { return Ok(false) };
        Ok(e.item_id == inst.id() && e.charges == db_charges(inst))
    }

    /// SharedDatabase::GetItemRecastTimestamps
    pub async fn item_recast_timestamps(&self, c: &mut Conn, char_id: u32) -> R<HashMap<u32, u32>> {
        let l = self
            .repo::<CharacterItemRecast>()
            .get_where(c, &format!("`id` = {char_id}"))
            .await?;
        Ok(l.into_iter()
            .map(|e| (e.recast_type, e.timestamp))
            .collect())
    }

    /// SharedDatabase::ClearOldRecastTimestamps
    pub async fn clear_old_recast_timestamps(&self, c: &mut Conn, char_id: u32) -> R<u64> {
        self.repo::<CharacterItemRecast>()
            .delete_where(
                c,
                &format!("`id` = {char_id} AND `timestamp` < UNIX_TIMESTAMP()"),
            )
            .await
    }

    /// ZoneDatabase::NoRentExpired (CharacterDataRepository::GetSecondsSinceLastLogin > 1800)
    pub async fn no_rent_expired(&self, name: &str) -> bool {
        let rows = self
            .raw(&format!(
                "SELECT (UNIX_TIMESTAMP(NOW()) - last_login) FROM {} WHERE name = '{}'",
                self.t("character_data"),
                eq_db_repos::escape(name)
            ))
            .await;
        let secs = rows
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .map_or(0, |v| crate::strings::to_unsigned_int(&v));
        secs > 1800
    }

    /// ZoneDatabase::SaveCharacterInvSnapshot
    pub async fn save_character_inv_snapshot(&self, c: &mut Conn, char_id: u32) -> R<()> {
        let q = format!(
            "INSERT INTO `{}` (`time_index`, `charid`, `slotid`, `itemid`, `charges`, `color`, `augslot1`, `augslot2`, `augslot3`, `augslot4`, `augslot5`, `augslot6`, `instnodrop`, `custom_data`, `ornamenticon`, `ornamentidfile`, `ornament_hero_model`, `guid`) SELECT {}, `character_id`, `slot_id`, `item_id`, `charges`, `color`, `augment_one`, `augment_two`, `augment_three`, `augment_four`, `augment_five`, `augment_six`, `instnodrop`, `custom_data`, `ornament_icon`, `ornament_idfile`, `ornament_hero_model`, `guid` FROM `{}` WHERE `character_id` = {char_id}",
            self.t("inventory_snapshots"),
            crate::unix_now() as u32,
            self.t("inventory"),
        );
        eq_db_repos::repo::query_affected(c, &q).await.map(|_| ())
    }
}

/// augment sockets as a range
pub fn sockets() -> impl Iterator<Item = u8> {
    invaug::SOCKET_BEGIN as u8..=invaug::SOCKET_END as u8
}
