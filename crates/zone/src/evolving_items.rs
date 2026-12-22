//! common/evolving_items.cpp (`EvolvingItemsManager`) and zone/client_evolving_items.cpp: the
//! `items_evolving_details` cache, the evolve experience of worn items (`ProcessEvolvingItem`),
//! the level-up of an item (`DoEvolveCheckProgression`), `DoLootChecks` (the
//! `character_evolving_items` row of an item), and the XP transfer window (`TRANSFER_XP`,
//! `TRANSFER_WINDOW_DETAILS`).
//!
//! Not ported: the `PARCEL_SEND` player event of the augments sent by parcel,
//! the GM `#evolve` commands. The `EVOLVE_ITEM` player event is `pe_evolve`; `CheckItemDiscoverability` runs.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use eq_db_repos::tables::character_evolving_items::CharacterEvolvingItems;
use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::items_evolving_details::ItemsEvolvingDetails;

use crate::inventory_profile::invslot;
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::{Server, log};

/// EvolvingItems::Types
const AMOUNT_OF_EXP: u32 = 1;
const NUMBER_OF_KILLS: u32 = 2;
const SPECIFIC_MOB_RACE: u32 = 3;
const SPECIFIC_ZONE_ID: u32 = 4;
/// EvolvingItems::SubTypes
const ALL_EXP: u32 = 0;
const SOLO_EXP: u32 = 1;
const GROUP_EXP: u32 = 2;
const RAID_EXP: u32 = 3;
/// EvolvingItems::Actions
pub(crate) const ACTION_UPDATE_ITEMS: u32 = 0;
pub(crate) const ACTION_TRANSFER_WINDOW_DETAILS: u32 = 2;
/// EVOLVE_ITEM_EVOLVED
const EVOLVE_ITEM_EVOLVED: u32 = 6145;
const CHAT_YELLOW: u32 = 15;
const CHAT_RED: u32 = 13;

/// `EvolvingItemsManager::m_evolving_items_cache`, keyed by item id.
pub type Cache = BTreeMap<u32, ItemsEvolvingDetails>;

// Per thread, as `timer`: a zone is one thread, and what a C++ zone process has of its own (the rule of its
// rule set, the rows read when it started) is not the other zones' of `rust-server`. Item instances have no
// access to the `Server`, so the zone puts its own here (`install`, `Server::sync_evolving_delay`).
thread_local! {
    static DELAY_UPON_EQUIPPING: Cell<u32> = const { Cell::new(30000) };
    static CACHE: RefCell<Arc<Cache>> = Default::default();
}

/// RuleI(EvolvingItems, DelayUponEquipping) of this zone.
pub fn delay_upon_equipping() -> u32 {
    DELAY_UPON_EQUIPPING.get()
}

pub fn set_delay_upon_equipping(ms: u32) {
    DELAY_UPON_EQUIPPING.set(ms);
}

/// This zone's `EvolvingItemsManager::Instance()` cache.
pub fn with_cache<R>(f: impl FnOnce(&Cache) -> R) -> R {
    CACHE.with_borrow(|c| f(c))
}

/// The zone of this thread has these rows (`Server::evolving_items`).
pub fn install(cache: Arc<Cache>) {
    CACHE.set(cache);
}

/// Rows added to this thread's cache (existing keys stay).
#[cfg(test)]
pub(crate) fn load_cache(rows: Vec<ItemsEvolvingDetails>) {
    CACHE.with_borrow_mut(|c| {
        let c = Arc::make_mut(c);
        for r in rows {
            c.entry(r.item_id).or_insert(r);
        }
    });
}

/// The `required_amount` of an item id (0 when it is not in the cache).
pub fn required_amount(item_id: u32) -> i64 {
    with_cache(|c| c.get(&item_id).map_or(0, |d| d.required_amount))
}

/// `CalculateProgression`
pub fn calculate_progression(c: &Cache, current_amount: u64, item_id: u32) -> f64 {
    match c.get(&item_id) {
        Some(d) if d.required_amount > 0 => {
            current_amount as f64 / d.required_amount as f64 * 100.0
        }
        _ => 0.0,
    }
}

/// `GetFinalItemID`: the C++ walks `max_element` with a comparator that is not an ordering; the
/// same walk is kept.
pub fn final_item_id(c: &Cache, lore_id: u32) -> u32 {
    let mut it = c.iter().skip_while(|(_, d)| d.item_evo_id != lore_id);
    let Some(mut largest) = it.next() else {
        return 0;
    };
    for x in it {
        if largest.1.item_evo_id == x.1.item_evo_id
            && largest.1.item_evolve_level < x.1.item_evolve_level
        {
            largest = x;
        }
    }
    *largest.0
}

/// `GetNextEvolveItemID`
pub fn next_evolve_item_id(c: &Cache, lore_id: u32, level: u32) -> u32 {
    c.iter()
        .find(|(_, d)| d.item_evo_id == lore_id && d.item_evolve_level == level + 1)
        .map_or(0, |(k, _)| *k)
}

/// `GetEvolveIDItems`: the group sorted by level.
pub fn evolve_id_items(c: &Cache, lore_id: u32) -> Vec<&ItemsEvolvingDetails> {
    let mut v: Vec<_> = c.values().filter(|d| d.item_evo_id == lore_id).collect();
    v.sort_by_key(|d| d.item_evolve_level);
    v
}

/// `GetFirstItemInLoreGroup`
pub fn first_item_in_lore_group(c: &Cache, lore_id: u32) -> u32 {
    c.iter()
        .find(|(_, d)| d.item_evo_id == lore_id && d.item_evolve_level == 1)
        .map_or(0, |(k, _)| *k)
}

/// `GetTotalEarnedXP`
pub fn total_earned_xp(c: &Cache, inst: &ItemInstance) -> u64 {
    let level = u32::from(inst.item.EvolvingLevel);
    let mut xp = inst.evolving.current_amount;
    for d in evolve_id_items(c, inst.item.EvolvingID) {
        if d.item_evolve_level < level {
            xp = xp.wrapping_add(d.required_amount as u64);
        }
    }
    xp
}

/// `EvolveGetNextItem`
#[derive(Debug, Default, PartialEq)]
pub struct NextItem {
    pub new_item_id: u32,
    pub new_current_amount: u64,
    pub from_current_amount: u64,
    pub max_transfer_level: u32,
}

/// `GetNextItemByXP`
pub fn next_item_by_xp(c: &Cache, inst: &ItemInstance, in_xp: i64) -> NextItem {
    let mut r = NextItem::default();
    let level = u32::from(inst.item.EvolvingLevel);
    let mut max_transfer_level = 0u32;
    let mut xp = in_xp;
    for e in evolve_id_items(c, inst.item.EvolvingID) {
        if e.item_evolve_level < level {
            continue;
        }
        let have = if e.item_evolve_level == level {
            inst.evolving.current_amount as i64
        } else {
            0
        };
        let required = e.required_amount;
        let need = required - have;
        let balance = xp - need;
        if balance <= 0 {
            r.new_current_amount = (have + xp) as u64;
            r.new_item_id = e.item_id;
            r.from_current_amount = 0;
            r.max_transfer_level = max_transfer_level;
            return r;
        }
        xp = balance;
        max_transfer_level += 1;
        r.new_current_amount = required as u64;
        r.new_item_id = e.item_id;
        // never below zero (the C++ wraps to about 4 billion item XP)
        r.from_current_amount = (balance - required).max(0) as u64;
        r.max_transfer_level = max_transfer_level;
    }
    r
}

/// `EvolveTransfer`
#[derive(Debug, Default, PartialEq)]
pub struct Transfer {
    pub item_from_id: u32,
    pub item_from_current_amount: u32,
    pub item_to_id: u32,
    pub item_to_current_amount: u32,
    pub compatibility: u32,
    pub max_transfer_level: u32,
}

/// `DetermineTransferResults`
pub fn determine_transfer(c: &Cache, from: &ItemInstance, to: &ItemInstance) -> Transfer {
    let mut t = Transfer::default();
    let (Some(a), Some(b)) = (c.get(&from.id()), c.get(&to.id())) else {
        return t;
    };
    if a.id == 0 || b.id == 0 || a.r#type != b.r#type {
        return t;
    }
    let compatibility = if a.sub_type == b.sub_type { 100 } else { 30 };
    let xp = total_earned_xp(c, from).wrapping_mul(u64::from(compatibility)) / 100;
    let r = next_item_by_xp(c, to, xp as i64);
    t.item_from_id = first_item_in_lore_group(c, from.item.EvolvingID);
    t.item_from_current_amount = r.from_current_amount as u32;
    t.item_to_id = r.new_item_id;
    t.item_to_current_amount = r.new_current_amount as u32;
    t.compatibility = compatibility;
    t.max_transfer_level = r.max_transfer_level;
    t
}

/// The row of an instance (`GetEvolvingDetails`).
pub fn row_of(inst: &ItemInstance) -> CharacterEvolvingItems {
    let e = &inst.evolving;
    CharacterEvolvingItems {
        id: e.id,
        character_id: e.character_id,
        item_id: e.item_id,
        activated: u8::from(e.activated),
        equipped: u8::from(e.equipped),
        current_amount: e.current_amount as i64,
        progression: e.progression,
        final_item_id: e.final_item_id,
        deleted_at: 0,
    }
}

/// `CalculateEvolveProgression`
pub fn calculate_evolve_progression(inst: &mut ItemInstance) {
    inst.evolving.progression =
        with_cache(|c| calculate_progression(c, inst.evolving.current_amount, inst.id()));
}

/// `EvolveItemToggle` as sent to the client.
fn packet(action: u32, row: &CharacterEvolvingItems) -> Vec<u8> {
    let mut p = vec![0u8; 24];
    p[0..4].copy_from_slice(&action.to_le_bytes());
    p[8..16].copy_from_slice(&row.id.to_le_bytes());
    p[16..20].copy_from_slice(&(row.progression as u32).to_le_bytes());
    p[20..24].copy_from_slice(&u32::from(row.activated).to_le_bytes());
    p
}

/// `Strings::Split(sub_type, ".")`
fn sub_types(s: &str) -> Vec<&str> {
    s.split('.').collect()
}

/// What `ProcessEvolvingItem` looks at in the mob that died.
#[derive(Clone, Copy, Debug)]
pub struct KillInfo {
    pub race: u16,
    pub level: u8,
    pub zone_id: u32,
}

impl Server {
    /// `ItemInstance::TransferOwnership`: the evolving item's row goes to the character that
    /// received it in a trade. The receiver's copy keeps the old character id in memory, as the
    /// C++ changes the giver's instance only.
    pub(crate) async fn evolve_transfer_ownership(&mut self, inst: &ItemInstance, to: u16) {
        let to_char = self.cl(to).map_or(0, |c| c.character_id);
        if to_char == 0 || !inst.is_evolving() {
            return;
        }
        let (db, uid) = (self.db.clone(), inst.evolving.id);
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterEvolvingItems>()
                .update_char_id(&mut c, uid, to_char)
                .await
        }
        .await;
        if let Err(err) = r {
            log!(Error, "Evolving item row {uid} not handed over: {err}");
        }
    }

    /// `DoLootChecks`: the equipped flag and the item's `character_evolving_items` row.
    pub(crate) async fn evolve_loot_checks(&mut self, id: u16, slot: i16, inst: &mut ItemInstance) {
        inst.set_evolve_equipped(false);
        if inst.is_evolving() && (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&slot)
        {
            inst.set_evolve_equipped(true);
        }
        if !inst.is_evolving() {
            return;
        }
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let db = self.db.clone();
        if inst.evolving.id == 0 {
            let e = CharacterEvolvingItems {
                character_id: cid,
                item_id: inst.id(),
                equipped: u8::from(inst.evolving.equipped),
                final_item_id: with_cache(|c| final_item_id(c, inst.item.EvolvingID)),
                current_amount: inst.evolving.current_amount as i64,
                ..Default::default()
            };
            if inst.evolving.current_amount > 0 {
                calculate_evolve_progression(inst);
            }
            let r = async {
                let mut c = db.conn().await?;
                db.repo::<CharacterEvolvingItems>()
                    .insert_one(&mut c, e)
                    .await
            }
            .await;
            match r {
                Ok(e) => {
                    inst.evolving.id = e.id;
                    inst.evolving.character_id = e.character_id;
                    inst.evolving.item_id = e.item_id;
                    inst.evolving.final_item_id = e.final_item_id;
                }
                Err(err) => log!(
                    Error,
                    "Evolving item row of item {} not saved: {err}",
                    inst.id()
                ),
            }
            return;
        }
        let (uid, equipped) = (inst.evolving.id, inst.evolving.equipped);
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterEvolvingItems>()
                .set_equipped(&mut c, uid, equipped)
                .await
        }
        .await;
        if let Err(err) = r {
            log!(Error, "Evolving item row {uid} not saved: {err}");
        }
    }

    /// The end of `Client::AddEXP`: `ProcessEvolvingItem(exp_gained, npc)` for a gain.
    pub(crate) async fn process_evolve_exp(&mut self, id: u16, npc: Option<&crate::npc::Npc>) {
        let Some(exp) = self.cl(id).and_then(|c| c.evolve_exp_gain.take()) else {
            return;
        };
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let kill = npc.map(|n| KillInfo {
            race: n.race,
            level: n.level,
            zone_id,
        });
        self.process_evolving_item(id, exp, kill).await;
    }

    /// `Client::SendEvolvingPacket`
    pub(crate) fn send_evolving_packet(
        &mut self,
        id: u16,
        action: u32,
        row: &CharacterEvolvingItems,
    ) {
        if let Some(c) = self.cl(id) {
            c.queue(eq_rof2::ops::OP_EvolveItem, packet(action, row));
        }
    }

    /// `Client::ProcessEvolvingItem`: the worn, activated evolving items earn from a kill.
    pub(crate) async fn process_evolving_item(
        &mut self,
        id: u16,
        exp: u64,
        kill: Option<KillInfo>,
    ) {
        let Some(cl) = self.cl(id) else { return };
        let name = String::from_utf8_lossy(&cl.name).to_string();
        let grouped = self.groups.get_group_by_client_name(&name).is_some();
        let raided = self.raids.by_member(&name).is_some();
        let (solo, group, raid) = (
            f64::from(self.rules.r("EvolvingItems:PercentOfSoloExperience")),
            f64::from(self.rules.r("EvolvingItems:PercentOfGroupExperience")),
            f64::from(self.rules.r("EvolvingItems:PercentOfRaidExperience")),
        );
        let db = self.db.clone();
        let slots: Vec<i16> = self
            .cl(id)
            .map(|c| c.items.inv.worn.keys().copied().collect())
            .unwrap_or_default();
        let mut queue: Vec<i32> = vec![];
        for slot in slots {
            let Some(cl) = self.cl(id) else { return };
            let Some(inst) = cl.items.inv.worn.get_mut(&slot) else {
                continue;
            };
            if !inst.is_evolving() || !inst.evolving.activated {
                continue;
            }
            if let Some(t) = inst.evolve_timer.as_mut()
                && !t.check_reset(false)
            {
                continue;
            }
            let Some((ty, sub)) =
                with_cache(|c| c.get(&inst.id()).map(|d| (d.r#type, d.sub_type.clone())))
            else {
                log!(
                    Error,
                    "Character ID {} has an evolving item that is not found in the db. Please check your items_evolving_details table for item id {}",
                    cl.character_id,
                    inst.id()
                );
                continue;
            };
            let subs = sub_types(&sub);
            let has = |n: u32| subs.contains(&n.to_string().as_str());
            let add = match ty {
                AMOUNT_OF_EXP => {
                    let pct = if has(ALL_EXP) || (has(GROUP_EXP) && grouped) {
                        group
                    } else if has(ALL_EXP) || (has(RAID_EXP) && raided) {
                        raid
                    } else if has(ALL_EXP) || has(SOLO_EXP) {
                        solo
                    } else {
                        0.0
                    };
                    Some((exp as f64 * pct / 100.0) as i32 as u64)
                }
                SPECIFIC_MOB_RACE => kill.filter(|k| has(u32::from(k.race))).map(|_| 1),
                SPECIFIC_ZONE_ID => kill.filter(|k| has(k.zone_id)).map(|_| 1),
                NUMBER_OF_KILLS => {
                    let min = subs.first().map_or(0, |s| s.parse::<u32>().unwrap_or(0));
                    kill.filter(|k| u32::from(k.level) >= min || min == 0)
                        .map(|_| 1)
                }
                _ => continue,
            };
            if let Some(add) = add {
                inst.evolving.current_amount += add;
                calculate_evolve_progression(inst);
                let (uid, amount, prog) = (
                    inst.evolving.id,
                    inst.evolving.current_amount as i64,
                    inst.evolving.progression,
                );
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<CharacterEvolvingItems>()
                        .set_current_amount_and_progression(&mut c, uid, amount, prog)
                        .await
                }
                .await;
                match r {
                    Ok(Some(row)) => self.send_evolving_packet(id, ACTION_UPDATE_ITEMS, &row),
                    // the row is gone: nothing more for this item (the C++ `break`)
                    _ => continue,
                }
            }
            let Some(inst) = self.cl(id).and_then(|c| c.items.inv.worn.get(&slot)) else {
                continue;
            };
            if inst.evolving.progression >= 100.0 {
                queue.push(inst.serial_number);
            }
        }
        for serial in queue {
            self.do_evolve_check_progression(id, serial).await;
        }
    }

    /// `Client::DoEvolveCheckProgression`: at 100% the item is swapped for the next level.
    pub(crate) async fn do_evolve_check_progression(&mut self, id: u16, serial: i32) -> bool {
        let Some(old) = self
            .cl(id)
            .and_then(|c| {
                c.items
                    .inv
                    .worn
                    .values()
                    .find(|i| i.serial_number == serial)
            })
            .cloned()
        else {
            return false;
        };
        if old.evolving.progression < 100.0 || old.item.EvolvingLevel == old.item.EvolvingMax {
            return false;
        }
        let new_id = with_cache(|c| {
            next_evolve_item_id(c, old.item.EvolvingID, u32::from(old.item.EvolvingLevel))
        });
        if new_id == 0 {
            return false;
        }
        self.load_items(vec![new_id]).await;
        let Some(item) = self.get_item(new_id) else {
            return false;
        };
        let new_inst = ItemInstance::create_base(item, 0, &mut self.items.serials);
        if self.rules.b("Parcel:EnableParcelMerchants")
            && !self.rules.b("EvolvingItems:DestroyAugmentsOnEvolve")
            && old.is_augmented()
        {
            self.evolve_augments_to_parcels(id, &old).await;
        }
        let mut name = old.item.name().to_string();
        self.pe_evolve(
            id,
            "Evolved Item due to obtaining progression - Old Evolve Item removed from inventory.",
            &old,
        );
        self.remove_item_by_serial_number(id, serial, 1).await;
        let new_copy = new_inst.clone();
        self.push_item_on_cursor(id, new_inst, true).await;
        self.pe_evolve(
            id,
            "Evolved Item due to obtaining progression - New Evolve Item placed in inventory.",
            &new_copy,
        );
        self.check_item_discoverability(id, new_id).await;
        if let Some(c) = self.cl(id) {
            name.push('\0');
            c.message_string_args(
                CHAT_YELLOW,
                EVOLVE_ITEM_EVOLVED,
                &[name.trim_end_matches('\0').as_bytes()],
            );
        }
        log!(Info, "Evolved item id {} into item id {new_id}", old.id());
        true
    }

    /// The augments of an evolved item go to the parcel system (`DestroyAugmentsOnEvolve` off).
    async fn evolve_augments_to_parcels(&mut self, id: u16, old: &ItemInstance) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let mut next = self.find_next_free_parcel_slot(cid).await;
        let mut rows = vec![];
        for aug in old.augment_ids() {
            if aug == 0 {
                continue;
            }
            if next < 0 {
                break;
            }
            let p = CharacterParcels {
                char_id: cid,
                from_name: "Evolving Item Sub-System".into(),
                note: format!(
                    "System automatically removed from {} which recently evolved.",
                    old.item.name()
                ),
                slot_id: next as u32,
                sent_date: crate::unix_now(),
                item_id: aug,
                quantity: 1,
                ..Default::default()
            };
            if let Some(c) = self.cl(id) {
                c.parcel.parcels.insert(p.slot_id, p.clone());
            }
            rows.push(p);
            next = self.find_next_free_parcel_slot(cid).await;
        }
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterParcels>()
                .insert_many(&mut c, &rows)
                .await
        }
        .await;
        if let Err(e) = r {
            log!(Error, "Evolve augment parcels not saved: {e}");
        }
        Box::pin(self.send_parcel_status(id)).await;
        self.send_parcel_icon_status(id);
    }

    /// The two items of an `EvolveXPWindowReceive` (personal, worn and cursor).
    fn evolve_pair(&self, id: u16, d: &[u8]) -> Option<(i16, i16)> {
        let u1 = u64::from_le_bytes(d.get(8..16)?.try_into().ok()?);
        let u2 = u64::from_le_bytes(d.get(16..24)?.try_into().ok()?);
        let inv = &self.entity.clients.get(&id)?.items.inv;
        let s1 = inv.has_evolving_item(u1, 1, 0x01 | 0x02 | 0x20);
        let s2 = inv.has_evolving_item(u2, 1, 0x01 | 0x02 | 0x20);
        // Fixed vs C++: the two must be two items (the same one twice would come back as two)
        (s1 != crate::inventory_profile::INVALID_INDEX
            && s2 != crate::inventory_profile::INVALID_INDEX
            && s1 != s2)
            .then_some((s1, s2))
    }

    /// The new items of a transfer, with their amounts.
    async fn evolve_transfer_items(
        &mut self,
        id: u16,
        s1: i16,
        s2: i16,
    ) -> Option<(
        ItemInstance,
        ItemInstance,
        ItemInstance,
        ItemInstance,
        Transfer,
    )> {
        let inv = &self.entity.clients.get(&id)?.items.inv;
        let (from, to) = (inv.get(s1)?.clone(), inv.get(s2)?.clone());
        let t = with_cache(|c| determine_transfer(c, &from, &to));
        if t.item_from_id == 0 || t.item_to_id == 0 {
            return None;
        }
        self.load_items(vec![t.item_from_id, t.item_to_id]).await;
        let (a, b) = (self.get_item(t.item_from_id)?, self.get_item(t.item_to_id)?);
        let mut from_new = ItemInstance::create_base(a, 0, &mut self.items.serials);
        let mut to_new = ItemInstance::create_base(b, 0, &mut self.items.serials);
        from_new.evolving.current_amount = u64::from(t.item_from_current_amount);
        calculate_evolve_progression(&mut from_new);
        to_new.evolving.current_amount = u64::from(t.item_to_current_amount);
        calculate_evolve_progression(&mut to_new);
        Some((from, to, from_new, to_new, t))
    }

    /// `Client::SendEvolveXPWindowDetails` (`TRANSFER_WINDOW_DETAILS`)
    pub(crate) async fn send_evolve_xp_window_details(&mut self, id: u16, d: &[u8]) {
        let Some((s1, s2)) = self.evolve_pair(id, d) else {
            return;
        };
        match self.evolve_transfer_items(id, s1, s2).await {
            Some((from, to, from_new, to_new, t)) => {
                self.send_evolve_transfer_results(
                    id,
                    &from,
                    &to,
                    &from_new,
                    &to_new,
                    t.compatibility,
                    t.max_transfer_level,
                );
            }
            None => {
                let inv = self.entity.clients.get(&id).map(|c| &c.items.inv);
                let (Some(from), Some(to)) = (
                    inv.and_then(|i| i.get(s1)).cloned(),
                    inv.and_then(|i| i.get(s2)).cloned(),
                ) else {
                    return;
                };
                self.send_evolve_transfer_results(id, &from, &to, &from, &to, 0, 0);
            }
        }
    }

    /// `Client::SendEvolveTransferResults`: the cereal reply the RoF2 encoder unpacks.
    #[allow(clippy::too_many_arguments)]
    fn send_evolve_transfer_results(
        &mut self,
        id: u16,
        from: &ItemInstance,
        to: &ItemInstance,
        from_new: &ItemInstance,
        to_new: &ItemInstance,
        compatibility: u32,
        max_transfer_level: u32,
    ) {
        let Some(cl) = self.cl(id) else { return };
        let (s1, s2) = (
            cl.items.serialize(from_new, 0),
            cl.items.serialize(to_new, 0),
        );
        let mut b = ACTION_TRANSFER_WINDOW_DETAILS.to_le_bytes().to_vec();
        b.extend(ACTION_TRANSFER_WINDOW_DETAILS.to_le_bytes());
        b.extend(from.evolving.id.to_le_bytes());
        b.extend(to.evolving.id.to_le_bytes());
        b.extend(compatibility.to_le_bytes());
        b.extend(max_transfer_level.to_le_bytes());
        b.extend([1u8, 1u8]);
        for s in [s1, s2] {
            b.extend((s.len() as u64).to_le_bytes());
            b.extend(s);
        }
        cl.queue(eq_rof2::ops::OP_EvolveItem, b);
    }

    /// `Client::DoEvolveTransferXP` (`TRANSFER_XP`): both items are replaced by the results.
    pub(crate) async fn do_evolve_transfer_xp(&mut self, id: u16, d: &[u8]) {
        let fail = |s: &mut Server| {
            if let Some(c) = s.cl(id) {
                c.message(CHAT_RED, "Transfer Failed.  Incompatible Items.");
            }
            log!(Info, "Transfer Failed for evolve item");
        };
        let Some((s1, s2)) = self.evolve_pair(id, d) else {
            return;
        };
        let Some((from, to, from_new, to_new, _)) = self.evolve_transfer_items(id, s1, s2).await
        else {
            return fail(self);
        };
        // both new items are made before anything is removed, so a failure loses nothing
        self.remove_item_by_serial_number(id, from.serial_number, 1)
            .await;
        self.pe_evolve(
            id,
            "Transfer XP - Original FROM Evolve Item removed from inventory.",
            &from,
        );
        let (from_copy, to_copy) = (from_new.clone(), to_new.clone());
        self.push_item_on_cursor(id, from_new, true).await;
        self.pe_evolve(
            id,
            "Transfer XP - Updated FROM item placed in inventory.",
            &from_copy,
        );
        self.remove_item_by_serial_number(id, to.serial_number, 1)
            .await;
        self.pe_evolve(
            id,
            "Transfer XP - Original TO Evolve Item removed from inventory.",
            &to,
        );
        self.push_item_on_cursor(id, to_new, true).await;
        self.pe_evolve(
            id,
            "Transfer XP - Updated TO Evolve item placed in inventory.",
            &to_copy,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_instance::{Serials, test_item};

    fn det(item_id: u32, evo: u32, lvl: u32, ty: u32, sub: &str, req: i64) -> ItemsEvolvingDetails {
        ItemsEvolvingDetails {
            id: item_id,
            item_evo_id: evo,
            item_evolve_level: lvl,
            item_id,
            r#type: ty,
            sub_type: sub.into(),
            required_amount: req,
        }
    }

    /// `rust-server`'s zones are threads of one process: each has its own rows and its own delay rule, and a
    /// zone that boots another zone on its thread takes that zone's rule.
    #[test]
    fn each_zone_has_its_own_rows_and_delay() {
        // a `Server` started on one thread and served on another (the bot harness) takes its rows along
        let rows: Arc<Cache> = Arc::new([(100, det(100, 7, 1, 2, "0", 10))].into());
        let (mut s, _rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
        install(rows);
        assert!(s.rules.set("EvolvingItems:DelayUponEquipping", "5000"));
        s.sync_evolving_delay();
        std::thread::spawn(|| {
            assert_eq!((required_amount(100), delay_upon_equipping()), (0, 30000));
            load_cache(vec![det(100, 7, 1, 2, "0", 99)]);
            set_delay_upon_equipping(1);
        })
        .join()
        .unwrap();
        assert_eq!((required_amount(100), delay_upon_equipping()), (10, 5000));
        // the same thread boots a zone whose rule set says something else
        assert!(s.rules.set("EvolvingItems:DelayUponEquipping", "700"));
        s.sync_evolving_delay();
        assert_eq!(delay_upon_equipping(), 700);
    }

    /// The loop pass is what gives item instances the zone's delay rule.
    #[tokio::test]
    async fn a_loop_pass_takes_the_zones_delay_rule() {
        let (mut s, _rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        assert!(s.rules.set("EvolvingItems:DelayUponEquipping", "5000"));
        s.process().await;
        assert_eq!(delay_upon_equipping(), 5000);
    }

    fn cache() -> Cache {
        [
            det(100, 7, 1, 2, "0", 10),
            det(101, 7, 2, 2, "0", 20),
            det(102, 7, 3, 2, "0", 30),
            det(200, 8, 1, 2, "5", 10),
            det(201, 8, 2, 2, "5", 20),
        ]
        .into_iter()
        .map(|d| (d.item_id, d))
        .collect()
    }

    fn inst(id: u32, evo: u32, lvl: u8, amount: u64) -> ItemInstance {
        let it = test_item(id, |d| {
            d.EvolvingItem = 1;
            d.EvolvingID = evo;
            d.EvolvingLevel = lvl;
            d.EvolvingMax = 3;
        });
        let mut i = ItemInstance::new(it, 1, &mut Serials::default());
        i.evolving.current_amount = amount;
        i
    }

    #[test]
    fn progression_and_lookups() {
        let c = cache();
        assert_eq!(calculate_progression(&c, 5, 100), 50.0);
        assert_eq!(calculate_progression(&c, 5, 999), 0.0);
        assert_eq!(final_item_id(&c, 7), 102);
        assert_eq!(final_item_id(&c, 99), 0);
        assert_eq!(next_evolve_item_id(&c, 7, 1), 101);
        assert_eq!(next_evolve_item_id(&c, 7, 3), 0);
        assert_eq!(first_item_in_lore_group(&c, 8), 200);
    }

    /// What goes back to the source of a transfer is never more than the source earned: the upstream subtraction
    /// goes below zero when the leftover is smaller than the last level, and wraps.
    #[test]
    fn a_transfer_never_gives_the_source_more_than_it_had() {
        let c = cache();
        let t = determine_transfer(&c, &inst(102, 7, 3, 30), &inst(101, 7, 2, 10));
        assert!(t.item_from_current_amount <= 60, "{t:?}");
    }

    #[test]
    fn total_xp_counts_finished_levels() {
        let c = cache();
        assert_eq!(total_earned_xp(&c, &inst(102, 7, 3, 4)), 4 + 10 + 20);
    }

    #[test]
    fn next_item_by_xp_walks_levels() {
        let c = cache();
        // 5 into level 1 (needs 5 more): 8 xp finishes level 1 and puts 3 into level 2
        let r = next_item_by_xp(&c, &inst(100, 7, 1, 5), 8);
        assert_eq!((r.new_item_id, r.new_current_amount), (101, 3));
        assert_eq!(r.max_transfer_level, 1);
        // not enough for the first level
        let r = next_item_by_xp(&c, &inst(100, 7, 1, 5), 2);
        assert_eq!(
            (r.new_item_id, r.new_current_amount, r.max_transfer_level),
            (100, 7, 0)
        );
    }

    #[test]
    fn an_evolving_item_cannot_be_transferred_to_itself() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let id = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        for (slot, uid) in [(23i16, 77u64), (24, 78)] {
            let mut i = inst(100, 7, 1, 0);
            i.evolving.id = uid;
            s.cl(id).unwrap().items.inv.put_item(slot, i);
        }
        let mut d = vec![0u8; 24];
        let pair = |a: u64, b: u64, d: &mut Vec<u8>| {
            d[8..16].copy_from_slice(&a.to_le_bytes());
            d[16..24].copy_from_slice(&b.to_le_bytes());
        };
        pair(77, 77, &mut d);
        assert_eq!(s.evolve_pair(id, &d), None);
        pair(77, 78, &mut d);
        assert_eq!(s.evolve_pair(id, &d), Some((23, 24)));
    }

    #[test]
    fn transfer_compatibility() {
        let c = cache();
        let from = inst(101, 7, 2, 5); // 10 + 5 = 15 xp
        let to = inst(100, 7, 1, 0);
        let t = determine_transfer(&c, &from, &to);
        assert_eq!(
            (t.compatibility, t.item_from_id, t.item_to_id),
            (100, 100, 101)
        );
        assert_eq!(t.item_to_current_amount, 5);
        // a different sub type moves 30%: 15 * 30 / 100 = 4
        let to = inst(200, 8, 1, 0);
        assert_eq!(determine_transfer(&c, &from, &to).compatibility, 30);
        // not in the cache: nothing
        assert_eq!(
            determine_transfer(&c, &from, &inst(5, 7, 1, 0)),
            Transfer::default()
        );
    }
}
