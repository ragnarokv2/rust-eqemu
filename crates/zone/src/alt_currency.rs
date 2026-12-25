//! Alternate currencies: client.cpp `SendAltCurrencies`, `SendAlternateCurrencyValue(s)`,
//! `Get/Set/AddAlternateCurrencyValue`, inventory.cpp `NukeItem`, client_packet.cpp
//! `Handle_OP_AltCurrencyMerchantRequest`, `OP_AltCurrencyPurchase`, `OP_AltCurrencySell`,
//! `OP_AltCurrencySellSelection`, `OP_AltCurrencyReclaim` - upstream 1d9cb5c.
//!
//! The values live in `character_alt_currency` (`Client::alt_currency`, read when the client zones in and
//! written on every change); the currencies in `alternate_currency` are read when needed.
//! Not ported: the merchant buy and sell player event logs. The `EVENT_ALT_CURRENCY_*` quest events are raised below.

use crate::db::Db;
use crate::transfer_check::Transfer;
use eq_db_repos::tables::{
    alternate_currency::AlternateCurrency, character_alt_currency::CharacterAltCurrency,
};
use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::InvOp;
use crate::inventory::{USE_NPC_RANGE2, chat_color};
use crate::inventory_profile::{
    INV_WHERE_CURSOR, INV_WHERE_PERSONAL, INV_WHERE_WORN, invbag, invslot,
};
use crate::item_instance::ItemInstance;
use crate::log;

/// `Class::AlternateCurrencyMerchant`
const CLASS_ALT_CURRENCY_MERCHANT: u8 = 70;
/// `AlternateCurrencyMode::Populate` and `Update`
const MODE_POPULATE: u32 = 8;
const MODE_UPDATE: u32 = 7;

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// `database.LoadAltCurrencyValues`. None: the read failed.
pub(crate) async fn load_balances(db: &Db, cid: u32) -> Option<Vec<CharacterAltCurrency>> {
    let rows = async {
        let mut conn = db.conn().await?;
        db.repo::<CharacterAltCurrency>()
            .get_where(&mut conn, &format!("char_id = {cid}"))
            .await
    }
    .await;
    rows.inspect_err(|e| {
        crate::db::note_err(e);
        log!(Error, "MySQL query failed (LoadAltCurrencyValues): {e}");
    })
    .ok()
}

impl Server {
    /// `Zone::LoadAlternateCurrencies`. A read that fails changes nothing (the C++ keeps an empty list,
    /// and a purchase is then free).
    pub(crate) async fn load_alt_currencies(&mut self) -> bool {
        let r = async {
            let mut conn = self.db.conn().await?;
            self.db
                .repo::<AlternateCurrency>()
                .get_where(&mut conn, "TRUE ORDER BY id")
                .await
        }
        .await;
        let Some(rows) = crate::db::ok(r.map(Some), "LoadAlternateCurrencies") else {
            return false;
        };
        self.alt_currency_list = Some(
            rows.into_iter()
                .map(|r| (r.id as u32, r.item_id as u32))
                .collect(),
        );
        true
    }

    /// `Zone::AlternateCurrencies`: (currency id, item id); empty while it cannot be read
    pub(crate) async fn alt_currencies(&mut self) -> Vec<(u32, u32)> {
        if self.alt_currency_list.is_none() {
            self.load_alt_currencies().await;
        }
        self.alt_currency_list.clone().unwrap_or_default()
    }

    /// Before an item moves: the currency is on the list and the balance is known, so the other half of
    /// the trade can happen. (The C++ moves the item whatever `AddAlternateCurrencyValue` does.)
    async fn alt_currency_ready(&mut self, id: u16, currency_id: u32) -> bool {
        let listed = self
            .alt_currencies()
            .await
            .iter()
            .any(|(c, _)| *c == currency_id);
        let ready = listed && self.ensure_alt_currency(id).await;
        if !ready && let Some(c) = self.cl(id) {
            c.message(chat_color::RED, "That currency cannot be used right now.");
        }
        ready
    }

    /// `Zone::GetCurrencyItemID`
    pub(crate) async fn currency_item_id(&mut self, currency_id: u32) -> u32 {
        if currency_id == 0 {
            return 0;
        }
        self.alt_currencies()
            .await
            .into_iter()
            .find(|(id, _)| *id == currency_id)
            .map_or(0, |(_, item)| item)
    }

    /// `Client::GetAlternateCurrencyValue`
    pub(crate) async fn alt_currency_value(&mut self, id: u16, currency_id: u32) -> u32 {
        self.ensure_alt_currency(id).await;
        self.entity
            .clients
            .get(&id)
            .and_then(|c| c.alt_currency.get(&currency_id).copied())
            .unwrap_or(0)
    }

    /// `database.LoadAltCurrencyValues`, once. False: the balances are not known (the read failed and
    /// is tried again at the next use). Fixed vs C++: a balance is then not changed, where a change
    /// would start from 0 and write that over the stored balance.
    async fn ensure_alt_currency(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        if c.alt_currency_loaded {
            return true;
        }
        let cid = c.character_id;
        let Some(rows) = load_balances(&self.db, cid).await else {
            return false;
        };
        self.take_balances(id, rows);
        true
    }

    /// The stored balances, taken once: a value changed since the load keeps its place.
    fn take_balances(&mut self, id: u16, rows: Vec<CharacterAltCurrency>) {
        if let Some(c) = self.cl(id)
            && !c.alt_currency_loaded
        {
            for r in rows {
                c.alt_currency.entry(r.currency_id).or_insert(r.amount);
            }
            c.alt_currency_loaded = true;
        }
    }

    /// `ZoneDatabase::UpdateAltCurrencyValue`: part of the held trade (`hold_pay`), else a job of the save
    /// queue of its own.
    async fn save_alt_currency(&mut self, cid: u32, currency_id: u32, value: u32) {
        let row = CharacterAltCurrency {
            char_id: cid,
            currency_id,
            amount: value,
        };
        self.save_op(cid, InvOp::Balance(row)).await;
    }

    /// `Client::SendAlternateCurrencyValue`: AltCurrencyUpdate_Struct (88 bytes)
    fn send_alt_currency_value(&mut self, id: u16, currency_id: u32, send_if_null: bool) {
        let Some(c) = self.cl(id) else { return };
        let value = c.alt_currency.get(&currency_id).copied().unwrap_or(0);
        if value == 0 && !send_if_null {
            return;
        }
        let mut p = vec![0u8; 88];
        p[0..4].copy_from_slice(&MODE_UPDATE.to_le_bytes());
        let n = c.name.len().min(63);
        p[4..4 + n].copy_from_slice(&c.name[..n]);
        p[68..72].copy_from_slice(&currency_id.to_le_bytes());
        p[72..76].copy_from_slice(&1u32.to_le_bytes());
        p[76..80].copy_from_slice(&value.to_le_bytes());
        c.queue(OP_AltCurrency, p);
    }

    /// After a refusal the C++ does not have: the client may have moved its own number, so the balance goes again
    async fn resend_alt_currency_value(&mut self, id: u16, currency_id: u32) {
        if self.ensure_alt_currency(id).await {
            self.send_alt_currency_value(id, currency_id, true);
        }
    }

    /// The same for a refused sale: the client also took the item out of its window
    async fn resend_refused_sale(&mut self, id: u16, slot: i16, currency_id: u32) {
        self.send_item_packet_at(id, slot, crate::inventory::packet_type::TRADE);
        self.resend_alt_currency_value(id, currency_id).await;
    }

    /// `Client::AddAlternateCurrencyValue`: the new balance (a balance never goes below zero)
    pub async fn add_alt_currency(&mut self, id: u16, currency_id: u32, amount: i64) -> u32 {
        if amount == 0
            || !self
                .alt_currencies()
                .await
                .iter()
                .any(|(c, _)| *c == currency_id)
        {
            return 0;
        }
        if !self.ensure_alt_currency(id).await {
            return 0;
        }
        let Some(c) = self.cl(id) else { return 0 };
        let cur = i64::from(c.alt_currency.get(&currency_id).copied().unwrap_or(0));
        let new_value = (cur + amount).clamp(0, i64::from(u32::MAX)) as u32;
        c.alt_currency.insert(currency_id, new_value);
        let cid = c.character_id;
        self.save_alt_currency(cid, currency_id, new_value).await;
        self.send_alt_currency_value(id, currency_id, true);
        // EVENT_ALT_CURRENCY_GAIN / _LOSS: "currency amount total"
        let event = if amount > 0 {
            crate::quest::Event::AltCurrencyGain
        } else {
            crate::quest::Event::AltCurrencyLoss
        };
        let data = format!("{currency_id} {} {new_value}", amount.unsigned_abs());
        self.quest_event_player(event, id, &data);
        new_value
    }

    /// `Client::SetAlternateCurrencyValue`
    pub(crate) async fn set_alt_currency(&mut self, id: u16, currency_id: u32, value: u32) {
        let cur = self.alt_currency_value(id, currency_id).await;
        if !self.cl(id).is_some_and(|c| c.alt_currency_loaded) {
            return;
        }
        if cur == value
            || !self
                .alt_currencies()
                .await
                .iter()
                .any(|(c, _)| *c == currency_id)
        {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        c.alt_currency.insert(currency_id, value);
        let cid = c.character_id;
        self.save_alt_currency(cid, currency_id, value).await;
        self.send_alt_currency_value(id, currency_id, true);
        let event = if value > cur {
            crate::quest::Event::AltCurrencyGain
        } else {
            crate::quest::Event::AltCurrencyLoss
        };
        let data = format!("{currency_id} {} {value}", value.abs_diff(cur));
        self.quest_event_player(event, id, &data);
    }

    /// `Client::SendAltCurrencies` and `SendAlternateCurrencyValues`: at zone-in the list of currencies and
    /// the client's balances. `rows` were read with the zone-in's other tables (None: that read failed).
    pub(crate) async fn alt_currency_zone_in(
        &mut self,
        id: u16,
        rows: Option<Vec<CharacterAltCurrency>>,
    ) {
        let list = self.alt_currencies().await;
        if list.is_empty() {
            return;
        }
        // `database.GetItem` reads every item (shared memory); this item source holds only what was loaded
        self.load_items(list.iter().map(|(_, item)| *item).collect())
            .await;
        let mut items = vec![];
        for (_, item_id) in &list {
            items.push(self.get_item(*item_id).map(|i| (i.Icon, i.StackSize)));
        }
        // AltCurrencyPopulate_Struct {opcode, count, entries {currency_number, 1, currency_number, item_id,
        // icon, stack_size}}
        let mut p = MODE_POPULATE.to_le_bytes().to_vec();
        p.extend((list.len() as u32).to_le_bytes());
        for ((cur, item_id), item) in list.iter().zip(&items) {
            let (icon, stack) = item.map_or((1000, 1000), |(i, s)| (i, s as u32));
            for v in [*cur, 1, *cur, *item_id, icon, stack] {
                p.extend(v.to_le_bytes());
            }
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_AltCurrency, p);
        }
        match rows {
            Some(rows) => self.take_balances(id, rows),
            None => {
                self.ensure_alt_currency(id).await;
            }
        }
        for (cur, _) in &list {
            self.send_alt_currency_value(id, *cur, false);
        }
    }

    /// The alt currency merchant NPC within reach and its currency
    fn alt_merchant(&self, id: u16, entity: u32) -> Option<(u16, u32, u32, i32)> {
        let npc = u16::try_from(entity).ok()?;
        let n = self.entity.npcs.get(&npc)?;
        let c = self.entity.clients.get(&id)?;
        let d: [f32; 3] = std::array::from_fn(|i| c.position[i] - n.position[i]);
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > USE_NPC_RANGE2
            || n.class_ != CLASS_ALT_CURRENCY_MERCHANT
            || n.npc_type.alt_currency_type == 0
        {
            return None;
        }
        Some((
            npc,
            n.npc_type.alt_currency_type,
            n.npc_type.merchanttype,
            self.primary_faction_of(npc),
        ))
    }

    /// `EVENT_ALT_CURRENCY_MERCHANT_BUY` / `_SELL`: "currency, npc type, merchant type, item, cost"
    fn alt_merchant_event(
        &mut self,
        id: u16,
        event: crate::quest::Event,
        npc: u16,
        currency: u32,
        item: u32,
        cost: u32,
    ) {
        if !self.quest_player_has_sub(event) {
            return;
        }
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let data = format!(
            "{currency} {} {} {item} {cost}",
            n.npc_type.npc_id, n.npc_type.merchanttype
        );
        self.quest_event_player(event, id, &data);
    }

    /// Makes the merchant's list and its items known before `alt_merchant_entries` reads them: the
    /// item source holds only what was loaded (a plain merchant does this when it opens).
    async fn load_alt_merchant(&mut self, merchant: u32) {
        if !self.merchants.permanent.contains_key(&merchant) {
            self.load_new_merchant_data(merchant).await;
        }
        let ids = self
            .merchants
            .permanent
            .get(&merchant)
            .map(|l| l.iter().map(|m| m.item).collect())
            .unwrap_or_default();
        self.load_items(ids).await;
    }

    /// The entries of a merchant list a client may see: level and faction (`GetModCharacterFactionLevel`)
    fn alt_merchant_entries(
        &self,
        id: u16,
        merchant: u32,
        faction: i32,
    ) -> Vec<crate::merchant::MerchantEntry> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let modded = if faction != 0 {
            let m = crate::faction::client_faction_mob(c, faction, false);
            Some(
                self.rules
                    .f()
                    .mod_character_faction_level(&m, self.combat_data.factions.get(&faction)),
            )
        } else {
            None
        };
        self.merchants
            .permanent
            .get(&merchant)
            .map(|list| {
                list.iter()
                    .filter(|ml| c.level >= ml.level_required)
                    .filter(|ml| modded.is_none_or(|m| m >= i32::from(ml.faction_required)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `Handle_OP_AltCurrencyMerchantRequest`: the merchant's entity id (4 bytes); the answer is the text
    /// `currency|1|currency|count^name|id|cost|0|1|races|classes^...`
    pub(crate) async fn handle_alt_currency_merchant_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            return;
        }
        let Some((_, currency, merchant, faction)) = self.alt_merchant(id, u32_at(d, 0)) else {
            return;
        };
        if self
            .transfer_blocked(id, Transfer::AltCurrency(currency), None, true)
            .await
        {
            return;
        }
        if self.currency_item_id(currency).await == 0 {
            return;
        }
        self.load_alt_merchant(merchant).await;
        let mut head = format!("{currency}|1|{currency}");
        let mut body = String::new();
        let mut count = 0;
        for ml in self.alt_merchant_entries(id, merchant, faction) {
            if count >= 255 {
                break;
            }
            if let Some(item) = self.get_item(ml.item) {
                let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
                let (iid, races, classes) = (item.ID, item.Races, item.Classes);
                body.push_str(&format!(
                    "^{name}|{iid}|{}|0|1|{races}|{classes}",
                    ml.alt_currency_cost
                ));
                count += 1;
            }
        }
        if count > 0 {
            head.push_str(&format!("|{count}{body}"));
        } else {
            head.push_str("|0");
        }
        let mut p = head.into_bytes();
        p.push(0);
        if let Some(c) = self.cl(id) {
            c.queue(OP_AltCurrencyMerchantReply, p);
        }
    }

    /// `Handle_OP_AltCurrencyPurchase`: {merchant_entity_id, item_id, unknown}. The item must be on the
    /// merchant's list (people try to inject packets to get items summoned), the balance must cover the cost.
    pub(crate) async fn handle_alt_currency_purchase(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            return;
        }
        let Some((npc, currency, merchant, faction)) = self.alt_merchant(id, u32_at(d, 0)) else {
            return;
        };
        if self
            .transfer_blocked(id, Transfer::AltCurrency(currency), None, true)
            .await
        {
            self.resend_alt_currency_value(id, currency).await;
            return;
        }
        if !self.alt_currency_ready(id, currency).await {
            return;
        }
        let item_id = u32_at(d, 4);
        self.load_alt_merchant(merchant).await;
        let entry = self
            .alt_merchant_entries(id, merchant, faction)
            .into_iter()
            .find(|ml| ml.item == item_id && self.get_item(ml.item).is_some());
        let Some(ml) = entry else {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    "Error: The item you purchased does not exist!",
                );
            }
            return;
        };
        let Some(item) = self.get_item(ml.item) else {
            return;
        };
        let cost = u32::from(ml.alt_currency_cost);
        if cost > self.alt_currency_value(id, currency).await {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "You cannot afford that item right now.");
            }
            return;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &item))
        {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::YELLOW, "You can only have one of a lore item.");
            }
            return;
        }
        self.alt_merchant_event(
            id,
            crate::quest::Event::AltCurrencyMerchantBuy,
            npc,
            currency,
            item.ID,
            cost,
        );
        // the balance and the item: one transaction
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        self.hold_pay(cid);
        self.add_alt_currency(id, currency, -i64::from(cost)).await;
        let charges = if item.MaxCharges != 0 {
            item.MaxCharges
        } else {
            1
        };
        let item_id = item.ID;
        self.check_item_discoverability(id, item_id).await;
        let mut inst = ItemInstance::create_base(item, charges, &mut self.items.serials);
        if !self
            .auto_put_loot_in_inventory(id, &mut inst, true, true)
            .await
        {
            self.put_loot_in_inventory(id, invslot::slotCursor, inst)
                .await;
        }
        self.commit_pay(cid).await;
        Box::pin(self.client_save(id, 1)).await;
    }

    /// `Client::NukeItem(item, where)`: every item of that id leaves; what the stacks held is counted
    pub(crate) async fn nuke_item(&mut self, id: u16, item_id: u32, wh: u8) -> u32 {
        if item_id == 0 {
            return 0;
        }
        let mut slots: Vec<i16> = vec![];
        if wh & INV_WHERE_WORN != 0 {
            slots.extend(invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END);
        }
        if wh & INV_WHERE_CURSOR != 0 {
            slots.push(invslot::slotCursor);
            slots.extend(invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END);
        }
        if wh & INV_WHERE_PERSONAL != 0 {
            slots.extend(invslot::GENERAL_BEGIN..=invslot::GENERAL_END);
            slots.extend(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END);
        }
        let mut removed = 0u32;
        for slot in slots {
            let Some(c) = self.entity.clients.get(&id) else {
                return removed;
            };
            let Some(inst) = c.items.inv.get(slot).filter(|i| i.item.ID == item_id) else {
                continue;
            };
            removed += if inst.item.Stackable != 0 {
                inst.charges.max(0) as u32
            } else {
                1
            };
            self.delete_item_in_inventory(id, slot, 0, true, true).await;
        }
        removed
    }

    /// `Handle_OP_AltCurrencyReclaim`: AltCurrencyReclaim_Struct {currency_id, unknown, count, reclaim_flag}.
    /// Flag 1 turns the items on the character into currency, else currency becomes items on the cursor
    /// (never more than the balance).
    pub(crate) async fn handle_alt_currency_reclaim(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            return;
        }
        let (currency, count, flag) = (u32_at(d, 0), u32_at(d, 8), u32_at(d, 12));
        if self
            .transfer_blocked(id, Transfer::AltCurrency(currency), None, true)
            .await
        {
            self.resend_alt_currency_value(id, currency).await;
            return;
        }
        let item_id = self.currency_item_id(currency).await;
        if item_id == 0 || !self.alt_currency_ready(id, currency).await {
            return;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.bazaar.trader)
        {
            self.trader_end_trader(id).await;
        }
        if self.entity.clients.get(&id).is_some_and(|c| c.buyer.active) {
            self.toggle_buyer_mode(id, false).await;
        }
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        if flag == 1 {
            // the items and the balance: one transaction
            self.hold_pay(cid);
            let removed = self
                .nuke_item(
                    id,
                    item_id,
                    INV_WHERE_WORN | INV_WHERE_PERSONAL | INV_WHERE_CURSOR,
                )
                .await;
            self.add_alt_currency(id, currency, i64::from(removed))
                .await;
            self.commit_pay(cid).await;
        } else {
            let have = self.alt_currency_value(id, currency).await;
            if have == 0 || count == 0 {
                return;
            }
            // the amount comes off first; what is summoned is what came off. One reclaim is one stack, under
            // 32767 (saved, that number means unlimited on a non-stack, and the C++ reads a stack's so too):
            // the rest stays on the balance
            self.load_items(vec![item_id]).await;
            let stack = match self.get_item(item_id) {
                Some(i) if i.Stackable != 0 => i.StackSize.clamp(1, i16::MAX - 1) as u32,
                _ => 1,
            };
            let give = count.min(have).min(stack);
            self.hold_pay(cid);
            self.set_alt_currency(id, currency, have - give).await;
            let to_slot = invslot::slotCursor as u16;
            if !self
                .summon_item(id, item_id, give as i16, [0; 6], false, to_slot, (0, 0, 0))
                .await
            {
                // nothing was handed out: the currency goes back
                self.set_alt_currency(id, currency, have).await;
            }
            self.commit_pay(cid).await;
        }
    }

    /// The sell back price of an item an alt currency merchant lists (`LDoNSellBackRate`), clamped to the
    /// list price
    fn alt_sell_cost(&self, ml: &crate::merchant::MerchantEntry, sell_back_rate: u32) -> u32 {
        let list = u32::from(ml.alt_currency_cost);
        ((list + 1) * sell_back_rate / 100).min(list)
    }

    /// What one unit sells back for, as quoted and as paid. A buy gives `MaxCharges` units of a stack for the
    /// list price (`handle_alt_currency_buy`): each sells at that share of it, rounded down. The C++ pays the
    /// whole price for every unit.
    fn alt_unit_price(
        &self,
        ml: &crate::merchant::MerchantEntry,
        item: &crate::item_data::ItemData,
    ) -> u32 {
        let price = self.alt_sell_cost(ml, item.LDoNSellBackRate);
        if item.Stackable != 0 {
            price / item.MaxCharges.max(1) as u32
        } else {
            price
        }
    }

    /// `Handle_OP_AltCurrencySellSelection`: AltCurrencySelectItem_Struct {merchant_entity_id, slot_id, ..}
    /// (80 bytes: VERIFY_PACKET_LENGTH is sizeof, 20 words; this checked 48 and refused every real packet);
    /// the answer names the item and what the merchant would pay
    pub(crate) fn handle_alt_currency_sell_selection(&mut self, id: u16, d: &[u8]) {
        if d.len() != 80 {
            return;
        }
        let Some((_, _, merchant, faction)) = self.alt_merchant(id, u32_at(d, 0)) else {
            return;
        };
        let slot = u32_at(d, 4) as i16;
        let Some(item) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(slot))
            .map(|i| i.item.clone())
        else {
            return;
        };
        let mut cost = 0;
        if self.rules.b("Merchant:EnableAltCurrencySell")
            && let Some(ml) = self
                .alt_merchant_entries(id, merchant, faction)
                .into_iter()
                .find(|ml| ml.item == item.ID)
        {
            cost = self.alt_unit_price(&ml, &item);
        }
        // AltCurrencySelectItemReply_Struct (88 bytes)
        let mut p = vec![0u8; 88];
        p[4] = 0xFF;
        p[5] = 0xFF;
        p[6..8].copy_from_slice(&0xFFFFu16.to_le_bytes());
        p[8..10].copy_from_slice(&0xFFFFu16.to_le_bytes());
        let name = crate::pod::cstr(&item.Name);
        let n = name.len().min(63);
        p[10..10 + n].copy_from_slice(&name[..n]);
        p[76..80].copy_from_slice(&cost.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_AltCurrencySellSelection, p);
        }
    }

    /// `Handle_OP_AltCurrencySell`: AltCurrencySellItem_Struct {merchant_entity_id, slot_id, charges, cost}.
    /// The item (or the charges, never more than it has) goes, the currency comes.
    pub(crate) async fn handle_alt_currency_sell(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            return;
        }
        let Some((npc, currency, merchant, faction)) = self.alt_merchant(id, u32_at(d, 0)) else {
            return;
        };
        let slot = u32_at(d, 4) as i16;
        if self
            .transfer_blocked(id, Transfer::AltCurrency(currency), None, true)
            .await
            || !self.alt_currency_ready(id, currency).await
        {
            self.resend_refused_sale(id, slot, currency).await;
            return;
        }
        let mut charges = u32_at(d, 8);
        let Some((item, stackable, held, holds_items)) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(slot))
            .map(|i| {
                (
                    i.item.clone(),
                    i.is_stackable(),
                    i.charges,
                    !i.contents.is_empty(),
                )
            })
        else {
            return;
        };
        if !self.rules.b("Merchant:EnableAltCurrencySell") {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    "Selling alternate currency items is disabled.",
                );
            }
            return;
        }
        let Some(ml) = self
            .alt_merchant_entries(id, merchant, faction)
            .into_iter()
            .find(|ml| ml.item == item.ID)
        else {
            return;
        };
        // augments and bag contents would go with the item (a guard the C++ `Handle_OP_AltCurrencySell` lacks);
        // the client already took it out of its window, so the slot is sent again
        if holds_items {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, crate::merchant::SELL_HOLDS_ITEMS);
            }
            self.resend_refused_sale(id, slot, currency).await;
            return;
        }
        let mut cost = self.alt_unit_price(&ml, &item);
        // the share rounded to nothing: nothing is taken (as the adventure merchant refuses)
        if cost == 0 && item.Stackable != 0 && item.MaxCharges > 1 {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "The merchant does not want that item.");
            }
            // the client already took it out of its window, as above
            self.resend_refused_sale(id, slot, currency).await;
            return;
        }
        if stackable {
            charges = charges.min(held.max(0) as u32);
            if charges == 0 {
                if let Some(c) = self.cl(id) {
                    c.message(chat_color::RED, "Charge mismatch error.");
                }
                return;
            }
            cost = cost.saturating_mul(charges);
        }
        // the item and the balance: one transaction
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        self.hold_pay(cid);
        if !stackable {
            // `DeleteItemInInventory(slot)` / `(slot, charges)` (client_packet.cpp:2859, 2874): `client_update` defaults to false,
            // the client took the item out of its window itself
            self.delete_item_in_inventory(id, slot, 0, false, true)
                .await;
        } else {
            self.delete_item_in_inventory(id, slot, charges as i16, false, true)
                .await;
        }
        self.alt_merchant_event(
            id,
            crate::quest::Event::AltCurrencyMerchantSell,
            npc,
            currency,
            item.ID,
            cost,
        );
        let mut reply = d.to_vec();
        reply[8..12].copy_from_slice(&charges.to_le_bytes());
        reply[12..16].copy_from_slice(&cost.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_AltCurrencySell, reply);
        }
        self.add_alt_currency(id, currency, i64::from(cost)).await;
        self.commit_pay(cid).await;
        Box::pin(self.client_save(id, 1)).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData, ItemSource};
    use crate::merchant::MerchantEntry;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    const CURRENCY: u32 = 5;
    const CURRENCY_ITEM: u32 = 9001;
    const WARES: u32 = 9100;
    const NO_WARES: u32 = 9101;

    fn item(id: u32, stack: bool, sell_back: u32) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Icon = 500 + id;
        d.LDoNSellBackRate = sell_back;
        if stack {
            d.Stackable = 1;
            d.StackSize = 1000;
        }
        d
    }

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.alt_currency_list = Some(vec![(CURRENCY, CURRENCY_ITEM)]);
        s.rules.set("Merchant:EnableAltCurrencySell", "true");
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.client_state = ClientState::Connected;
        c.level = 30;
        c.items.loaded = true;
        c.alt_currency_loaded = true;
        let id = s.entity.add_client(c);
        let mut n = Npc::new(
            Arc::new(NpcType {
                max_hp: 10,
                current_hp: 10,
                level: 30,
                npc_id: 4242,
                merchanttype: 77,
                alt_currency_type: CURRENCY,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        n.class_ = CLASS_ALT_CURRENCY_MERCHANT;
        let npc = s.add_npc(n);
        s.merchants.permanent.insert(
            77,
            vec![MerchantEntry {
                merchant_id: 77,
                slot: 1,
                item: WARES,
                alt_currency_cost: 100,
                ..Default::default()
            }],
        );
        let mut src = DbItems::default();
        src.insert(item(CURRENCY_ITEM, true, 0));
        src.insert(item(WARES, false, 50));
        src.insert(item(NO_WARES, false, 50));
        s.items.source = Box::new(src);
        (s, id, npc)
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn count_of(s: &mut Server, id: u16, item: u32) -> i64 {
        let c = s.cl(id).unwrap();
        let mut n = 0i64;
        for slot in (invslot::EQUIPMENT_BEGIN..=invslot::slotCursor)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::CURSOR_BAG_END)
        {
            if let Some(i) = c.items.inv.get(slot).filter(|i| i.item.ID == item) {
                n += if i.is_stackable() {
                    i64::from(i.charges)
                } else {
                    1
                };
            }
        }
        // the items waiting behind the first on the cursor
        for i in c
            .items
            .inv
            .cursor
            .iter()
            .skip(1)
            .filter(|i| i.item.ID == item)
        {
            n += if i.is_stackable() {
                i64::from(i.charges)
            } else {
                1
            };
        }
        n
    }

    /// `Handle_OP_AltCurrencyReclaim` ends trader and buyer mode before it moves anything. Before, both stayed
    /// on while the items left or arrived.
    #[tokio::test]
    async fn a_reclaim_ends_trader_and_buyer_mode() {
        let (mut s, id, _npc) = world();
        let c = s.cl(id).unwrap();
        c.bazaar.trader = true;
        c.buyer.active = true;
        c.alt_currency.insert(CURRENCY, 1);
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 1, 0]))
            .await;
        let c = &s.entity.clients[&id];
        assert!(!c.bazaar.trader && !c.buyer.active);
    }

    /// A reclaim gives at most what one stack can hold as saved charges (32767 is stored for "unlimited"): the
    /// rest stays on the balance.
    #[tokio::test]
    async fn a_large_reclaim_keeps_what_it_cannot_hand_out() {
        let (mut s, id, _npc) = world();
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 100_000);
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 100_000, 0]))
            .await;
        let items = count_of(&mut s, id, CURRENCY_ITEM);
        let left = s.alt_currency_value(id, CURRENCY).await;
        assert_eq!(items + i64::from(left), 100_000, "{items} + {left}");
        assert!(items < i64::from(i16::MAX), "{items}");
    }

    /// A reclaim gives one stack of the currency's item (one of a non-stackable) and debits what it gave;
    /// turning it in credits the same. Before, reclaiming 40,000 made one stack of 32,766.
    #[tokio::test]
    async fn a_reclaim_gives_one_stack_and_debits_it() {
        for (stackable, want) in [(true, 1000), (false, 1)] {
            let (mut s, id, _npc) = world();
            let mut src = DbItems::default();
            src.insert(item(CURRENCY_ITEM, stackable, 0));
            s.items.source = Box::new(src);
            s.cl(id).unwrap().alt_currency.insert(CURRENCY, 40_000);
            s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 40_000, 0]))
                .await;
            assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), want);
            let left = s.alt_currency_value(id, CURRENCY).await;
            assert_eq!(i64::from(left), 40_000 - want);
            s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 1]))
                .await;
            assert_eq!(s.alt_currency_value(id, CURRENCY).await, 40_000);
        }
    }

    /// A stack saved as 32767 (an older reclaim made them) loads as -1 and is turned in for 32767. Before,
    /// it was taken and nothing was credited.
    #[tokio::test]
    async fn a_stack_saved_as_32767_is_credited_in_full() {
        use mysql_async::prelude::Queryable;
        let tables = [
            ("items", ""),
            ("inventory", ""),
            ("character_item_recast", ""),
            ("character_evolving_items", ""),
            ("character_data", ""),
            ("sharedbank", ""),
            ("character_alt_currency", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, id, _npc) = world();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.writer.set_sync(true);
            s.db = db.clone();
            let mut c = db.conn().await.unwrap();
            // a character without an account does not load (GetSharedBank)
            db.raw(&format!(
                "REPLACE INTO {} (id, account_id, name) VALUES (9, 1, 'a')",
                db.t("character_data")
            ))
            .await;
            c.query_drop(format!(
                "INSERT INTO {} (character_id, slot_id, item_id, charges, custom_data, guid) \
                 VALUES (9, 23, {CURRENCY_ITEM}, 32767, '', 0)",
                db.t("inventory")
            ))
            .await
            .unwrap();
            assert!(s.load_inventory(id).await);
            s.cl(id).unwrap().alt_currency.insert(CURRENCY, 0);
            s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 1]))
                .await;
            assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 0);
            let stored: Option<u32> = c
                .query_first(format!(
                    "SELECT amount FROM {}",
                    db.t("character_alt_currency")
                ))
                .await
                .unwrap();
            assert_eq!(stored, Some(32_767));
        })
        .await;
    }

    fn put(s: &mut Server, id: u16, slot: i16, item_id: u32, n: i16) {
        let inst = ItemInstance::create_base(s.get_item(item_id).unwrap(), n, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    /// Items are not taken for a balance that could not be read: nothing would be credited.
    #[tokio::test]
    async fn items_are_kept_while_the_balance_is_unknown() {
        let (mut s, id, npc) = world();
        s.cl(id).unwrap().alt_currency_loaded = false;
        put(&mut s, id, 23, WARES, 1);
        put(&mut s, id, 24, CURRENCY_ITEM, 7);
        s.handle_alt_currency_sell(id, &le(&[u32::from(npc), 23, 1, 0]))
            .await;
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 7, 1]))
            .await;
        assert_eq!(count_of(&mut s, id, WARES), 1);
        assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 7);
    }

    /// A stack bought as `MaxCharges` units for one price sells by the unit at that share of it: the quote
    /// times the quantity is what is paid, and a sale that would pay nothing takes nothing.
    #[tokio::test]
    async fn a_charged_stack_sells_for_what_is_quoted() {
        for (list, quote) in [(100u16, 2u32), (10, 0)] {
            let (mut s, id, npc) = world();
            let mut bundle = item(WARES, true, 50);
            bundle.MaxCharges = 20;
            let mut src = DbItems::default();
            src.insert(item(CURRENCY_ITEM, true, 0));
            src.insert(bundle);
            s.items.source = Box::new(src);
            s.merchants.permanent.get_mut(&77).unwrap()[0].alt_currency_cost = list;
            put(&mut s, id, 23, WARES, 20);
            let mut select = vec![0u8; 80];
            select[..4].copy_from_slice(&u32::from(npc).to_le_bytes());
            select[4..8].copy_from_slice(&23u32.to_le_bytes());
            s.handle_alt_currency_sell_selection(id, &select);
            let quoted = s
                .cl(id)
                .unwrap()
                .outbox
                .iter()
                .find(|(o, _)| *o == OP_AltCurrencySellSelection)
                .map(|(_, p)| u32_at(p, 76));
            assert_eq!(quoted, Some(quote), "list {list}");
            // part of the stack
            s.handle_alt_currency_sell(id, &le(&[u32::from(npc), 23, 3, 0]))
                .await;
            assert_eq!(s.alt_currency_value(id, CURRENCY).await, 3 * quote);
            let left = if quote == 0 { 20 } else { 17 };
            assert_eq!(count_of(&mut s, id, WARES), left, "list {list}");
            // refused: the client has taken the item out of its window, so the slot is sent again
            if quote == 0 {
                let c = s.cl(id).unwrap();
                assert!(c.outbox.iter().any(|(o, _)| *o == OP_ItemPacket));
            }
        }
    }

    /// A sale or a reclaim that `transfer_check` refuses sends the balance again, and a sale the item: the client
    /// has moved both on its own.
    #[tokio::test]
    async fn a_refused_trade_sends_the_balance_again() {
        struct Refuse;
        impl crate::hooks::ZoneHooks for Refuse {
            fn transfer_check<'a>(
                &'a self,
                _: &'a Server,
                _: u16,
                _: Transfer,
                _: Option<u32>,
            ) -> crate::hooks::Fut<'a, Option<String>> {
                Box::pin(async { Some("no".into()) })
            }
        }
        let (mut s, id, npc) = world();
        s.hooks = Arc::new(Refuse);
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 40);
        put(&mut s, id, 23, WARES, 1);
        let sell = le(&[u32::from(npc), 23, 1, 0]);
        let buy = le(&[u32::from(npc), WARES, 0]);
        let reclaim = le(&[CURRENCY, 0, 5, 0]);
        for (what, d) in [("sell", sell), ("buy", buy), ("reclaim", reclaim)] {
            s.cl(id).unwrap().outbox.clear();
            match what {
                "sell" => s.handle_alt_currency_sell(id, &d).await,
                "buy" => s.handle_alt_currency_purchase(id, &d).await,
                _ => s.handle_alt_currency_reclaim(id, &d).await,
            }
            let out = &s.cl(id).unwrap().outbox;
            let sent = out.iter().find(|(o, _)| *o == OP_AltCurrency);
            assert_eq!(sent.map(|(_, p)| u32_at(p, 76)), Some(40), "{what}");
            let item = out.iter().any(|(o, _)| *o == OP_ItemPacket);
            assert_eq!(item, what == "sell", "{what}");
        }
        assert_eq!(count_of(&mut s, id, WARES), 1);
    }

    /// At zone-in the currency list and the balances reach the client; a balance never goes below zero.
    #[tokio::test]
    async fn the_currency_list_and_balances_are_sent_and_never_negative() {
        let (mut s, id, _npc) = world();
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 40);
        s.alt_currency_zone_in(id, None).await;
        let pkts: Vec<Vec<u8>> = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_AltCurrency)
            .map(|(_, b)| b.clone())
            .collect();
        assert_eq!(u32_at(&pkts[0], 0), MODE_POPULATE);
        assert_eq!(u32_at(&pkts[0], 4), 1);
        assert_eq!(u32_at(&pkts[1], 0), MODE_UPDATE);
        assert_eq!(u32_at(&pkts[1], 76), 40);
        assert_eq!(s.add_alt_currency(id, CURRENCY, -1000).await, 0);
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 0);
        // a currency that does not exist
        assert_eq!(s.add_alt_currency(id, 99, 5).await, 0);
        assert_eq!(s.alt_currency_value(id, 99).await, 0);
    }

    /// The rows read with the zone-in's tables are older than what the client holds: loaded balances take
    /// none of them, and before the load a value already there keeps its place.
    #[tokio::test]
    async fn balances_read_at_zone_in_never_replace_those_held() {
        for (loaded, other) in [(true, None), (false, Some(&7))] {
            let (mut s, id, _npc) = world();
            let c = s.cl(id).unwrap();
            c.alt_currency_loaded = loaded;
            c.alt_currency = [(CURRENCY, 40)].into_iter().collect();
            let row = |currency_id, amount| CharacterAltCurrency {
                char_id: 1,
                currency_id,
                amount,
            };
            s.alt_currency_zone_in(id, Some(vec![row(CURRENCY, 10), row(99, 7)]))
                .await;
            let c = s.cl(id).unwrap();
            assert_eq!(c.alt_currency.get(&CURRENCY), Some(&40), "{loaded}");
            assert_eq!(c.alt_currency.get(&99), other, "{loaded}");
        }
    }

    /// Balances that could not be read are not known: nothing is added to or set over them (a change
    /// would start from 0 and be written over the stored balance), and the read is tried again.
    #[tokio::test]
    async fn a_balance_that_could_not_be_read_is_not_changed() {
        let (mut s, id, _npc) = world();
        s.cl(id).unwrap().alt_currency_loaded = false;
        assert_eq!(s.add_alt_currency(id, CURRENCY, 25).await, 0);
        s.set_alt_currency(id, CURRENCY, 7).await;
        let c = s.cl(id).unwrap();
        assert!(c.alt_currency.is_empty(), "{:?}", c.alt_currency);
        assert!(!c.alt_currency_loaded, "the read is tried again");
        assert!(
            !c.outbox.iter().any(|(o, _)| *o == OP_AltCurrency),
            "no balance was sent"
        );
    }

    /// `SendAltCurrencies` reads each currency item (icon and stack size) through `database.GetItem`: with an item source
    /// that holds only what was loaded, the zone-in list still carries the item's icon and not the 1000 of a missing item.
    #[tokio::test]
    async fn the_zone_in_list_loads_the_currency_items_for_their_icons() {
        struct Lazy {
            all: Vec<Arc<ItemData>>,
            seen: Vec<Arc<ItemData>>,
        }
        impl ItemSource for Lazy {
            fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
                self.seen.iter().find(|i| i.ID == id).cloned()
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                ids: Vec<u32>,
            ) -> crate::item_data::Fut<'a> {
                for i in self.all.iter().filter(|i| ids.contains(&{ i.ID })) {
                    self.seen.push(i.clone());
                }
                Box::pin(async { Ok(()) })
            }
        }
        let (mut s, id, _npc) = world();
        let mut currency = item(CURRENCY_ITEM, true, 0);
        currency.Icon = 1536;
        s.items.source = Box::new(Lazy {
            all: vec![Arc::new(currency)],
            seen: vec![],
        });
        s.alt_currency_zone_in(id, None).await;
        let populate = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, b)| *o == OP_AltCurrency && u32_at(b, 0) == MODE_POPULATE)
            .map(|(_, b)| b.clone())
            .unwrap();
        // opcode, count, then (currency, 1, currency, item, icon, stack size)
        assert_eq!(u32_at(&populate, 24), 1536);
    }

    /// The item source holds only what was loaded: a merchant list whose items nobody read yet must
    /// still answer with its wares (an unread list answered empty).
    #[tokio::test]
    async fn the_merchant_list_loads_its_items_first() {
        struct Lazy {
            all: Vec<Arc<ItemData>>,
            seen: Vec<Arc<ItemData>>,
        }
        impl ItemSource for Lazy {
            fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
                self.seen.iter().find(|i| i.ID == id).cloned()
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                ids: Vec<u32>,
            ) -> crate::item_data::Fut<'a> {
                for i in self.all.iter().filter(|i| ids.contains(&{ i.ID })) {
                    self.seen.push(i.clone());
                }
                Box::pin(async { Ok(()) })
            }
        }
        let (mut s, id, npc) = world();
        let all = vec![
            Arc::new(item(CURRENCY_ITEM, true, 0)),
            Arc::new(item(WARES, false, 50)),
        ];
        let seen = vec![all[0].clone()];
        s.items.source = Box::new(Lazy { all, seen });
        s.handle_alt_currency_merchant_request(id, &le(&[u32::from(npc)]))
            .await;
        let reply = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_AltCurrencyMerchantReply)
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .unwrap_or_default();
        assert!(reply.contains("|1^"), "{reply:?}");
    }

    /// client.cpp:7311: the list carries the icon and stack size of each currency's item; the item source holds only
    /// the items that were loaded, so the zone-in loads them first (the icon was 1000, the stack size 1000 without).
    #[tokio::test]
    async fn the_currency_list_carries_the_icon_of_an_item_nobody_read_yet() {
        struct Lazy {
            all: Vec<Arc<ItemData>>,
            seen: Vec<Arc<ItemData>>,
        }
        impl ItemSource for Lazy {
            fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
                self.seen.iter().find(|i| i.ID == id).cloned()
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                ids: Vec<u32>,
            ) -> crate::item_data::Fut<'a> {
                for i in self.all.iter().filter(|i| ids.contains(&{ i.ID })) {
                    self.seen.push(i.clone());
                }
                Box::pin(async { Ok(()) })
            }
        }
        let (mut s, id, _npc) = world();
        let mut d = item(CURRENCY_ITEM, true, 0);
        d.StackSize = 250;
        s.items.source = Box::new(Lazy {
            all: vec![Arc::new(d)],
            seen: vec![],
        });
        s.alt_currency_zone_in(id, None).await;
        let p = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, b)| *o == OP_AltCurrency && u32_at(b, 0) == MODE_POPULATE)
            .map(|(_, b)| b.clone())
            .unwrap();
        // entry 0: currency, 1, currency, item, icon, stack size
        assert_eq!(u32_at(&p, 8 + 16), 500 + CURRENCY_ITEM);
        assert_eq!(u32_at(&p, 8 + 20), 250);
    }

    /// The merchant list answer names the wares; one out of reach or not an alt currency merchant answers
    /// nothing.
    #[tokio::test]
    async fn the_merchant_lists_its_wares_for_those_who_are_near() {
        let (mut s, id, npc) = world();
        s.handle_alt_currency_merchant_request(id, &le(&[u32::from(npc)]))
            .await;
        let reply = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_AltCurrencyMerchantReply)
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .unwrap();
        assert!(reply.starts_with("5|1|5|1^"), "{reply}");
        assert!(reply.contains("|9100|100|0|1|"));
        s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_alt_currency_merchant_request(id, &le(&[u32::from(npc)]))
            .await;
        assert_eq!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_AltCurrencyMerchantReply)
                .count(),
            1
        );
    }

    /// A purchase costs exactly the list price and gives one item; an item off the list, a short balance and
    /// a lore conflict give nothing and cost nothing.
    #[tokio::test]
    async fn purchases_cost_the_list_price_and_nothing_is_free() {
        let (mut s, id, npc) = world();
        let m = u32::from(npc);
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 250);
        s.handle_alt_currency_purchase(id, &le(&[m, NO_WARES, 1]))
            .await;
        assert_eq!(
            s.alt_currency_value(id, CURRENCY).await,
            250,
            "not on the list"
        );
        s.handle_alt_currency_purchase(id, &le(&[m, WARES, 1]))
            .await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 150);
        assert_eq!(count_of(&mut s, id, WARES), 1);
        s.handle_alt_currency_purchase(id, &le(&[m, WARES, 1]))
            .await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 50);
        // not enough for another
        s.handle_alt_currency_purchase(id, &le(&[m, WARES, 1]))
            .await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 50);
        assert_eq!(count_of(&mut s, id, WARES), 2);
        // out of reach, a wrong size
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 500);
        s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_alt_currency_purchase(id, &le(&[m, WARES, 1]))
            .await;
        s.handle_alt_currency_purchase(id, &le(&[m, WARES])).await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 500);
        assert_eq!(count_of(&mut s, id, WARES), 2);
    }

    /// The auto-equip of a loot item (inventory.cpp:1249): an item worn into a slot that shows nothing (the
    /// range slot) still sends a wear change, of slot 255 (`uint8 != materialInvalid` is always true).
    #[tokio::test]
    async fn an_item_worn_in_a_slot_that_shows_nothing_sends_a_wear_change() {
        let (mut s, id, npc) = world();
        let mut src = DbItems::default();
        src.insert(item(CURRENCY_ITEM, true, 0));
        let mut ranged = item(WARES, false, 50);
        ranged.Slots = 1 << 11;
        ranged.Classes = 0xFFFF;
        ranged.Races = 0xFFFF;
        src.insert(ranged);
        s.items.source = Box::new(src);
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 250);
        s.cl(id).unwrap().race = 1;
        s.cl(id).unwrap().pp.race = 1;
        s.cl(id).unwrap().class_ = 1;
        s.cl(id).unwrap().outbox.clear();
        s.handle_alt_currency_purchase(id, &le(&[u32::from(npc), WARES, 1]))
            .await;
        let c = s.cl(id).unwrap();
        assert!(c.items.inv.get(11).is_some(), "worn in the range slot");
        let wear = c.outbox.iter().find(|(o, _)| *o == OP_WearChange);
        assert_eq!(wear.map(|(_, b)| *b.last().unwrap()), Some(255));
    }

    /// ClientTaskState::RewardTask's reward points: a task whose point type is an alternate currency adds that
    /// many and says so. Before, a completed task gave no reward points.
    #[tokio::test]
    async fn a_completed_task_gives_its_reward_points() {
        use crate::tasks::TaskInformation;
        let (mut s, id, _npc) = world();
        s.tasks.tasks.insert(
            31,
            TaskInformation {
                id: 31,
                reward_points: 7,
                reward_point_type: CURRENCY as i32,
                ..Default::default()
            },
        );
        s.complete_task(id, 31, (0, 0)).await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 7);
        let said = s.entity.clients[&id].outbox.iter().any(|(o, b)| {
            *o == eq_rof2::ops::OP_SpecialMesg
                && String::from_utf8_lossy(b).contains("You have received (7)")
        });
        assert!(said);
    }

    /// ClientTaskState::RecordCompletedTask: with TaskSystem:KeepOneRecordPerCompletedTask (on by default) a
    /// task done again keeps one completed record; off, each completion is kept. Before, the rule was never
    /// read and every completion stayed.
    #[tokio::test]
    async fn keep_one_record_per_completed_task() {
        use crate::tasks::TaskInformation;
        let (mut s, id, _npc) = world();
        s.tasks.tasks.insert(
            32,
            TaskInformation {
                id: 32,
                ..Default::default()
            },
        );
        let count = |s: &Server| {
            s.entity.clients[&id]
                .tasks
                .completed_tasks
                .iter()
                .filter(|t| t.task_id == 32)
                .count()
        };
        s.complete_task(id, 32, (0, 0)).await;
        s.complete_task(id, 32, (0, 0)).await;
        assert_eq!(count(&s), 1);
        s.rules
            .set("TaskSystem:KeepOneRecordPerCompletedTask", "false");
        s.complete_task(id, 32, (0, 0)).await;
        assert_eq!(count(&s), 2);
    }

    /// ClientTaskState::TaskPeriodicChecks: a quest whose duration ran out fails with Client::SendTaskFailed's
    /// packet and leaves its slot. Before, only the Task slot timed out, with a chat line.
    #[tokio::test]
    async fn a_quest_out_of_time_fails() {
        use crate::tasks::{ClientTaskInformation, TaskInformation, TaskType};
        let (mut s, id, _npc) = world();
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        s.tasks.tasks.insert(
            33,
            TaskInformation {
                id: 33,
                type_: TaskType::Quest,
                duration: 10,
                ..Default::default()
            },
        );
        s.entity.clients.get_mut(&id).unwrap().tasks.active_quests[0] = ClientTaskInformation {
            task_id: 33,
            accepted_time: 1,
            ..Default::default()
        };
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.task_periodic_checks(id).await;
        let c = &s.entity.clients[&id];
        assert!(
            c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_TaskActivityComplete)
        );
        assert_ne!(c.tasks.active_quests[0].task_id, 33);
    }

    /// ClientTaskState::CompleteTask: a task the client does not hold is not completed (nor rewarded); a held
    /// one completes through its activities. Before, any task id was recorded as completed and rewarded.
    #[tokio::test]
    async fn complete_task_needs_the_task() {
        use crate::tasks::{
            ActivityInformation, ActivityState, ClientTaskInformation, TaskInformation,
        };
        let (mut s, id, _npc) = world();
        s.tasks.tasks.insert(
            34,
            TaskInformation {
                id: 34,
                activity_count: 1,
                activities: vec![ActivityInformation {
                    goal_count: 2,
                    req_activity_id: -1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let done = |s: &Server| {
            s.entity.clients[&id]
                .tasks
                .completed_tasks
                .iter()
                .any(|t| t.task_id == 34)
        };
        s.quest_mob_set_async(id, "CompleteTask", [34.0, 0.0, 0.0, 0.0])
            .await;
        assert!(!done(&s), "not held");
        let mut t = ClientTaskInformation {
            task_id: 34,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&id).unwrap().tasks.active_task = t;
        s.quest_mob_set_async(id, "CompleteTask", [34.0, 0.0, 0.0, 0.0])
            .await;
        assert!(done(&s));
    }

    /// EVENT_TASK_UPDATE carries the activity's new done count (ClientTaskState::IncrementDoneCount) and
    /// EVENT_TASK_COMPLETE the done count and id of the activity that completed the task
    /// (DispatchEventTaskComplete). Before, the update carried the increment and the completion "0 0".
    #[tokio::test]
    async fn task_events_carry_the_done_counts() {
        use crate::tasks::{
            ActivityInformation, ActivityState, ClientTaskInformation, TaskInformation,
        };
        let (mut s, id, _npc) = world();
        let dir = std::env::temp_dir().join(format!("zz_task_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_task_update(e) e.self:Message(15, 'upd ' .. e.count .. ' ' .. e.activity_id .. ' ' .. e.task_id) end
             function event_task_complete(e) e.self:Message(15, 'done ' .. e.count .. ' ' .. e.activity_id .. ' ' .. e.task_id) end",
        )
        .unwrap();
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
        s.tasks.tasks.insert(
            35,
            TaskInformation {
                id: 35,
                activity_count: 1,
                activities: vec![ActivityInformation {
                    goal_count: 3,
                    req_activity_id: -1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let mut t = ClientTaskInformation {
            task_id: 35,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&id).unwrap().tasks.active_task = t;
        s.update_task_activity(id, 35, 0, 2).await;
        s.quest_flush().await;
        s.update_task_activity(id, 35, 0, 1).await;
        s.quest_flush().await;
        let has = |s: &Server, text: &str| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        assert!(has(&s, "upd 2 0 35"));
        assert!(has(&s, "upd 3 0 35"));
        assert!(has(&s, "done 3 0 35"));
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ClientTaskState::CancelAllTasks (Client::RemoveClientTaskState before a task reload): OP_CancelTask for the
    /// task slot, the shared slot and each held quest, and the slots empty. Before, a reload replaced the state
    /// without telling the client's task window.
    #[tokio::test]
    async fn cancel_all_tasks_clears_the_window() {
        use crate::tasks::ClientTaskInformation;
        let (mut s, id, _npc) = world();
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.tasks.active_task.task_id = 40;
        c.tasks.active_quests[2] = ClientTaskInformation {
            task_id: 41,
            ..Default::default()
        };
        c.outbox.clear();
        s.cancel_all_tasks(id);
        let c = &s.entity.clients[&id];
        let n = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_CancelTask)
            .count();
        assert_eq!(n, 3);
        assert_eq!(c.tasks.active_task.task_id, 0);
        assert!(c.tasks.active_quests.iter().all(|q| q.task_id == 0));
    }

    /// TaskManager::SendActiveTaskDescription: the first reward item's task-use link (hash 14505DC2), an
    /// alternate currency reward shown as "Name (points)" with its link, and the DoN crystals' type and points in
    /// the header and the trailer. Before, the link was empty and the type and points 0.
    #[tokio::test]
    async fn task_description_carries_the_reward_links_and_don_points() {
        use crate::tasks::TaskInformation;
        let (mut s, _id, _npc) = world();
        s.alt_currency_list = Some(vec![(7, CURRENCY_ITEM)]);
        for (id, ty, list) in [(50u32, 0, "9100"), (51, 7, ""), (52, 5, "")] {
            s.tasks.tasks.insert(
                id,
                TaskInformation {
                    id,
                    reward_id_list: list.into(),
                    reward_point_type: ty,
                    reward_points: if ty == 0 { 0 } else { 12 },
                    ..Default::default()
                },
            );
        }
        s.task_reward_links().await;
        let t = |id| s.tasks.tasks[&id].clone();
        assert!(!t(50).item_link.is_empty());
        let mut named = item(9100, false, 0);
        crate::pod::strcpy(&mut named.Name, b"Wares");
        let l = crate::inventory::item_link_task(&named, None);
        assert!(l.contains("14505DC2") && l.contains("Wares"), "{l}");
        assert!(
            t(51).reward_shown.ends_with("(12)"),
            "{}",
            t(51).reward_shown
        );
        assert!(!t(51).item_link.is_empty());
        let d = s.tasks.build_task_description(&t(52), 0, 0, false);
        // header: slot, id, open_window (1 byte), type, reward_type
        assert_eq!(u32_at(&d, 13), 5);
        // trailer: points (4) then has_reward_selection (1)
        assert_eq!(u32_at(&d, d.len() - 5), 12);
    }

    /// eq.collect_items: QuestManager::collectitems counts a stack's charges and a single item as 1 in the
    /// general slots (not the cursor), and deletes them with remove. Before, eq.collect_items did not exist.
    #[tokio::test]
    async fn collect_items_counts_and_removes_the_general_slots() {
        let (mut s, id, _npc) = world();
        let put = |s: &mut Server, slot: i16, item_id: u32, n: i16| {
            let inst =
                ItemInstance::create_base(s.get_item(item_id).unwrap(), n, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
        };
        put(&mut s, 23, CURRENCY_ITEM, 30);
        put(&mut s, 25, CURRENCY_ITEM, 12);
        put(&mut s, 33, CURRENCY_ITEM, 5);
        put(&mut s, 24, WARES, 1);
        put(&mut s, 26, WARES, 1);
        let count = |s: &Server, item: u32| {
            s.quest_mob_get(id, "CollectItemsCount", [f64::from(item), 0.0])
        };
        assert_eq!(count(&s, CURRENCY_ITEM), Some(42.0));
        assert_eq!(count(&s, WARES), Some(2.0));
        s.quest_mob_set_async(
            id,
            "CollectItemsRemove",
            [f64::from(CURRENCY_ITEM), 0.0, 0.0, 0.0],
        )
        .await;
        assert_eq!(count(&s, CURRENCY_ITEM), Some(0.0));
        let inv = &s.entity.clients[&id].items.inv;
        assert!(inv.get(33).is_some(), "the cursor is not collected");
        assert_eq!(count(&s, WARES), Some(2.0));
    }

    /// Reclaim turns items into currency and currency into items without making or losing any: asking
    /// for more than the balance gives the balance.
    #[tokio::test]
    async fn reclaiming_converts_without_making_or_losing_currency() {
        let (mut s, id, _npc) = world();
        let put = |s: &mut Server, slot: i16, n: i16| {
            let inst = ItemInstance::create_base(
                s.get_item(CURRENCY_ITEM).unwrap(),
                n,
                &mut s.items.serials,
            );
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
        };
        put(&mut s, 23, 30);
        put(&mut s, 24, 12);
        // items to currency: 42 in all
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 1]))
            .await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 42);
        assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 0, "the items are gone");
        // currency to items: 10 of 42; the total of items and currency stays 42
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 10, 0]))
            .await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 32);
        assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 10);
        // more than there is: the balance
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 1_000_000, 0]))
            .await;
        let held = count_of(&mut s, id, CURRENCY_ITEM);
        let bal = i64::from(s.alt_currency_value(id, CURRENCY).await);
        assert_eq!(held + bal, 42, "{held} + {bal}");
        // an unknown currency, a zero count
        s.handle_alt_currency_reclaim(id, &le(&[77, 0, 5, 0])).await;
        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 0]))
            .await;
        let held2 = count_of(&mut s, id, CURRENCY_ITEM);
        assert_eq!(
            held2 + i64::from(s.alt_currency_value(id, CURRENCY).await),
            42
        );
    }

    /// Selling takes the item, pays the sell back price (half the list here), never more than the stack
    /// holds; the selection answer shows the price.
    #[tokio::test]
    async fn selling_pays_the_sell_back_price_for_what_leaves() {
        let (mut s, id, npc) = world();
        let m = u32::from(npc);
        let inst = ItemInstance::create_base(s.get_item(WARES).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        let mut sel = vec![0u8; 80];
        sel[0..4].copy_from_slice(&m.to_le_bytes());
        sel[4..8].copy_from_slice(&23u32.to_le_bytes());
        s.handle_alt_currency_sell_selection(id, &sel);
        let reply = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_AltCurrencySellSelection)
            .unwrap()
            .1
            .clone();
        // (100 + 1) * 50 / 100 = 50
        assert_eq!(u32_at(&reply, 76), 50);
        s.handle_alt_currency_sell(id, &le(&[m, 23, 1, 0])).await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 50);
        assert_eq!(count_of(&mut s, id, WARES), 0);
        // the same slot again: nothing there
        s.handle_alt_currency_sell(id, &le(&[m, 23, 1, 0])).await;
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 50);
        // an item the merchant does not list, selling switched off
        let other =
            ItemInstance::create_base(s.get_item(NO_WARES).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(24, other);
        s.handle_alt_currency_sell(id, &le(&[m, 24, 1, 0])).await;
        assert_eq!(count_of(&mut s, id, NO_WARES), 1);
        let again = ItemInstance::create_base(s.get_item(WARES).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(25, again);
        s.rules.set("Merchant:EnableAltCurrencySell", "false");
        s.handle_alt_currency_sell(id, &le(&[m, 25, 1, 0])).await;
        assert_eq!(count_of(&mut s, id, WARES), 1);
        assert_eq!(s.alt_currency_value(id, CURRENCY).await, 50);
    }

    /// `Handle_OP_AltCurrencySell` (client_packet.cpp:2874): a stack sold takes its charges out with
    /// `DeleteItemInInventory(slot, charges)`, which tells the client nothing (the client took them itself).
    #[tokio::test]
    async fn selling_a_stack_does_not_send_a_delete_item_for_every_charge() {
        let (mut s, id, npc) = world();
        s.merchants
            .permanent
            .get_mut(&77)
            .unwrap()
            .push(MerchantEntry {
                merchant_id: 77,
                slot: 2,
                item: CURRENCY_ITEM,
                alt_currency_cost: 100,
                ..Default::default()
            });
        let m = u32::from(npc);
        let inst =
            ItemInstance::create_base(s.get_item(CURRENCY_ITEM).unwrap(), 10, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.cl(id).unwrap().outbox.clear();
        s.handle_alt_currency_sell(id, &le(&[m, 23, 10, 0])).await;
        assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 0);
        let out = &s.cl(id).unwrap().outbox;
        assert!(out.iter().any(|(o, _)| *o == OP_AltCurrencySell));
        assert!(out.iter().all(|(o, _)| *o != OP_DeleteItem), "{out:?}");
    }

    /// EVENT_ALT_CURRENCY_MERCHANT_BUY and _SELL reach the player script with the currency, the merchant's
    /// NPC type and merchant list, the item and the cost.
    #[tokio::test]
    async fn the_merchant_events_reach_the_player_script() {
        let (mut s, id, npc) = world();
        let dir = crate::quest_events_raised::scripts(
            &mut s,
            &[(
                "global/player.lua",
                "function event_alt_currency_merchant_buy(e)\n\
                   e.self:SetEntityVariable('buy', e.currency_id .. ':' .. e.npc_id .. ':' .. e.merchant_id .. ':' .. e.item_id .. ':' .. e.item_cost)\n\
                 end\n\
                 function event_alt_currency_merchant_sell(e)\n\
                   e.self:SetEntityVariable('sell', e.currency_id .. ':' .. e.npc_id .. ':' .. e.merchant_id .. ':' .. e.item_id .. ':' .. e.item_cost)\n\
                 end\n",
            )],
        );
        let m = u32::from(npc);
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 250);
        s.handle_alt_currency_purchase(id, &le(&[m, WARES, 1]))
            .await;
        s.quest_flush().await;
        assert_eq!(
            crate::quest_events_raised::var(&s, id, "buy").as_deref(),
            Some("5:4242:77:9100:100")
        );
        let again = ItemInstance::create_base(s.get_item(WARES).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, again);
        s.handle_alt_currency_sell(id, &le(&[m, 23, 1, 0])).await;
        s.quest_flush().await;
        assert_eq!(
            crate::quest_events_raised::var(&s, id, "sell").as_deref(),
            Some("5:4242:77:9100:50")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A balance of 150, wares at 100 and one wares item to sell.
    fn trading() -> (Server, u16, u16) {
        let (mut s, id, npc) = world();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.cl(id).unwrap().alt_currency.insert(CURRENCY, 150);
        let wares = s.get_item(WARES).unwrap();
        let inst = ItemInstance::create_base(wares, 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.inv.insert(23, inst);
        (s, id, npc)
    }

    async fn buy(s: &mut Server, id: u16, npc: u16) {
        s.handle_alt_currency_purchase(id, &le(&[u32::from(npc), WARES, 0]))
            .await;
    }

    async fn sell(s: &mut Server, id: u16, npc: u16) {
        s.handle_alt_currency_sell(id, &le(&[u32::from(npc), 23, 1, 0]))
            .await;
    }

    fn balance(s: &mut Server, id: u16) -> u32 {
        s.cl(id).unwrap().alt_currency[&CURRENCY]
    }

    /// Selling takes the whole item, so one with augments or with things in it is not bought.
    /// Before, the augments and the bag's contents were destroyed.
    #[tokio::test]
    async fn an_item_that_holds_others_is_not_sold() {
        let (mut s, id, npc) = trading();
        let held = s.get_item(CURRENCY_ITEM).unwrap();
        let held = ItemInstance::create_base(held, 1, &mut s.items.serials);
        let wares = s.cl(id).unwrap().items.inv.inv.get_mut(&23).unwrap();
        // an augment in its socket
        Arc::make_mut(&mut wares.item).AugSlotType[0] = 7;
        wares.contents.insert(0, held);
        s.cl(id).unwrap().outbox.clear();
        sell(&mut s, id, npc).await;
        assert_eq!(count_of(&mut s, id, WARES), 1);
        assert_eq!(balance(&mut s, id), 150);
        let resent = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .any(|(o, _)| *o == OP_ItemPacket);
        assert!(resent, "the client took it out of its window");
    }

    /// A bag with nothing in it and sockets with no augment are nothing to lose: the item sells.
    #[tokio::test]
    async fn an_empty_bag_and_empty_sockets_still_sell() {
        for bag in [true, false] {
            let (mut s, id, npc) = trading();
            let wares = s.cl(id).unwrap().items.inv.inv.get_mut(&23).unwrap();
            let d = Arc::make_mut(&mut wares.item);
            if bag {
                (d.ItemClass, d.BagSlots) = (1, 10);
            } else {
                d.AugSlotType[0] = 7;
            }
            sell(&mut s, id, npc).await;
            assert_eq!(count_of(&mut s, id, WARES), 0, "bag {bag}");
            assert_eq!(balance(&mut s, id), 200, "bag {bag}");
        }
    }

    /// A reload that cannot read keeps the list, so a purchase is still paid for.
    #[tokio::test]
    async fn a_failed_currency_reload_does_not_make_wares_free() {
        let (mut s, id, npc) = trading();
        s.reload_type_rest(2).await;
        for _ in 0..3 {
            buy(&mut s, id, npc).await;
        }
        assert_eq!(balance(&mut s, id), 50);
        assert_eq!(
            count_of(&mut s, id, WARES),
            2,
            "the one held and one bought"
        );
    }

    /// No list (never read), a removed currency, unread balances: nothing is bought, sold or reclaimed.
    #[tokio::test]
    async fn nothing_moves_when_the_currency_cannot_be_paid() {
        for case in ["unread list", "removed", "unread balance"] {
            let (mut s, id, npc) = trading();
            match case {
                "unread list" => s.alt_currency_list = None,
                "removed" => s.alt_currency_list = Some(vec![]),
                _ => s.cl(id).unwrap().alt_currency_loaded = false,
            }
            // a reclaim of the currency's own items would take them for nothing
            let token = s.get_item(CURRENCY_ITEM).unwrap();
            let token = ItemInstance::create_base(token, 3, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.inv.insert(24, token);
            s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 1]))
                .await;
            assert_eq!(count_of(&mut s, id, CURRENCY_ITEM), 3, "{case}: reclaimed");
            buy(&mut s, id, npc).await;
            assert_eq!(count_of(&mut s, id, WARES), 1, "{case}: bought");
            sell(&mut s, id, npc).await;
            assert_eq!(count_of(&mut s, id, WARES), 1, "{case}");
            assert_eq!(balance(&mut s, id), 150, "{case}");
            if case == "unread list" {
                assert!(s.alt_currency_list.is_none(), "an error is not cached");
            }
        }
    }

    /// The balance is a job of the save queue, behind the item's: the queue retries both through an outage.
    #[tokio::test]
    async fn a_balance_is_saved_through_the_write_queue() {
        let (mut s, id, _npc) = trading();
        let before = s.writer.submitted(9);
        s.add_alt_currency(id, CURRENCY, 5).await;
        assert_eq!(s.writer.submitted(9), before + 1);
    }

    /// The item and the balance are one transaction: when the item's write fails, the balance's does not land.
    #[tokio::test]
    async fn a_trade_whose_item_is_not_saved_does_not_save_the_balance() {
        crate::itest::with_scratch(&[("character_alt_currency", "1=0")], |db| async move {
            // no inventory table: every item write fails, as in an outage that ends before the next write
            db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("inventory")))
                .await;
            let stored = || async {
                db.raw(&format!(
                    "SELECT amount FROM {}",
                    db.t("character_alt_currency")
                ))
                .await
                .len()
            };
            for case in ["purchase", "sale", "reclaim", "withdraw"] {
                let (mut s, id, npc) = trading();
                s.writer = crate::writer::DbWriter::new(db.clone());
                s.writer.set_sync(true);
                s.db = db.clone();
                match case {
                    "purchase" => buy(&mut s, id, npc).await,
                    "sale" => sell(&mut s, id, npc).await,
                    "withdraw" => {
                        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 2, 0]))
                            .await;
                    }
                    _ => {
                        let token = s.get_item(CURRENCY_ITEM).unwrap();
                        let token = ItemInstance::create_base(token, 3, &mut s.items.serials);
                        s.cl(id).unwrap().items.inv.inv.insert(24, token);
                        s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 0, 1]))
                            .await;
                    }
                }
                let traded = (
                    balance(&mut s, id),
                    count_of(&mut s, id, WARES),
                    count_of(&mut s, id, CURRENCY_ITEM),
                );
                let want = match case {
                    "purchase" => (50, 2, 0),
                    "sale" => (200, 0, 0),
                    "withdraw" => (148, 1, 2),
                    _ => (153, 1, 0),
                };
                assert_eq!(traded, want, "{case}");
                assert_eq!(stored().await, 0, "{case}");
            }
        })
        .await;
    }

    /// The packets of the client in order, a script's message as its text.
    fn sequence(s: &mut Server, id: u16) -> Vec<String> {
        let out = std::mem::take(&mut s.cl(id).unwrap().outbox);
        out.into_iter()
            .filter_map(|(o, b)| {
                if o == OP_AltCurrency {
                    Some("balance".into())
                } else if o == OP_AltCurrencySell {
                    Some("reply".into())
                } else if o == OP_ItemPacket {
                    Some("item".into())
                } else {
                    let text = String::from_utf8_lossy(&b);
                    let at = text.find("ev:")?;
                    Some(text[at..].trim_end_matches('\0').to_string())
                }
            })
            .collect()
    }

    /// client_packet.cpp:2629-2738 and the sale above it: a script sees the new balance, and the packets
    /// come in the C++ order.
    #[tokio::test]
    async fn a_trade_tells_the_client_and_the_scripts_in_the_c_order() {
        let (mut s, id, npc) = trading();
        let say = |e: &str| {
            format!(
                "function event_{e}(e)\n e.self:Message(15, 'ev:{e} ' .. e.self:GetAlternateCurrencyValue(5))\nend\n"
            )
        };
        let script = say("alt_currency_loss")
            + &say("alt_currency_gain")
            + &say("alt_currency_merchant_sell");
        let dir = crate::quest_events_raised::scripts(&mut s, &[("global/player.lua", &script)]);
        buy(&mut s, id, npc).await;
        assert_eq!(
            sequence(&mut s, id),
            ["balance", "ev:alt_currency_loss 50", "item"]
        );
        sell(&mut s, id, npc).await;
        assert_eq!(
            sequence(&mut s, id),
            [
                "ev:alt_currency_merchant_sell 50",
                "reply",
                "balance",
                "ev:alt_currency_gain 100"
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A withdrawal that hands nothing out (a lore item already held) gives the currency back, stored too.
    #[tokio::test]
    async fn a_withdrawal_that_hands_nothing_out_keeps_the_balance() {
        crate::itest::with_scratch(&[("character_alt_currency", "1=0")], |db| async move {
            let (mut s, id, _npc) = trading();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.writer.set_sync(true);
            let mut lore = item(CURRENCY_ITEM, false, 0);
            (lore.LoreFlag, lore.LoreGroup) = (1, -1);
            let mut src = DbItems::default();
            src.insert(lore);
            s.items.source = Box::new(src);
            let held = s.get_item(CURRENCY_ITEM).unwrap();
            let held = ItemInstance::create_base(held, 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.inv.insert(24, held);
            s.handle_alt_currency_reclaim(id, &le(&[CURRENCY, 0, 2, 0]))
                .await;
            assert_eq!(balance(&mut s, id), 150);
            let rows = db
                .raw(&format!(
                    "SELECT amount FROM {} WHERE amount = 150",
                    db.t("character_alt_currency")
                ))
                .await;
            assert_eq!(rows.len(), 1);
        })
        .await;
    }
}
