//! Small client opcodes: client_packet.cpp `Handle_OP_TradeBusy`, `OP_TradeRequestAck`, `OP_OpenContainer`,
//! `OP_ItemPreviewRequest`, `OP_KeyRing`, `OP_RequestDuel`, `OP_DuelAccept`, `OP_DuelDecline` and
//! `OP_MoveMultipleItems` (inventory ctrl-click) - upstream 1d9cb5c.
//!
//! shortcut: an invalid `OP_MoveMultipleItems` is dropped (the C++ puts the client link dead); the key ring is
//! read from the `keyring` table when asked, door clicks add to it (`Doors::HandleClick`).

use eq_db_repos::tables::keyring::Keyring;
use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::{MoveItem, chat_color};
use crate::inventory_profile::{InventoryProfile, invbag, invslot};

/// `DUEL_DECLINE`, `DUEL_CONSIDERING`, `DUEL_INPROGRESS`
const DUEL_DECLINE: u32 = 1383;
const DUEL_CONSIDERING: u32 = 1385;
const DUEL_INPROGRESS: u32 = 13251;
/// `Chat::NPCQuestSay`, `Chat::LightBlue`
const NPC_QUEST_SAY: u32 = 10;
const LIGHT_BLUE: u32 = 4;
/// `EQ::invtype::typeBank`, `typeSharedBank`
const TYPE_BANK: i16 = 1;
const TYPE_SHARED_BANK: i16 = 2;

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn i16_at(d: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([d[at], d[at + 1]])
}

impl Server {
    /// `Handle_OP_TradeBusy`: TradeBusy_Struct {to_mob_id, from_mob_id, ..} (12 bytes); the other player is told
    /// "busy".
    pub(crate) fn handle_trade_busy(&mut self, d: &[u8]) {
        if d.len() != 12 {
            return;
        }
        let to = u32_at(d, 0);
        if let Some(c) = u16::try_from(to).ok().and_then(|t| self.cl(t)) {
            c.queue(OP_TradeBusy, d.to_vec());
        }
    }

    /// `Handle_OP_TradeRequestAck`: the other player agrees to trade; the trade starts (trade_pc.rs).
    pub(crate) fn handle_trade_request_ack(&mut self, id: u16, d: &[u8]) {
        self.trade_request_ack(id, d);
    }

    /// `Handle_OP_ItemPreviewRequest`: ItemPreview_Struct {itemid, ...} (80 bytes); the item as it would be
    /// serialized.
    pub(crate) fn handle_item_preview_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 80 {
            return;
        }
        let item_id = u32_at(d, 0);
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let inst =
            crate::item_instance::ItemInstance::create_base(item, 0, &mut self.items.serials);
        let Some(c) = self.cl(id) else { return };
        let b = c.items.serialize(&inst, -1);
        c.queue(OP_ItemPreviewRequest, b);
    }

    /// `Client::KeyRingCheck`
    pub(crate) async fn key_ring_check(&self, id: u16, item_id: u32) -> bool {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return false;
        };
        let call = eq_quest_lua::DataCall::KeyRingCheck {
            char_id: cid,
            item_id,
        };
        crate::data_bucket::run(&self.db, call).await.as_deref() == Some("1")
    }

    /// `Client::KeyRingAdd`: not twice, not item 0; the player is told
    pub(crate) async fn key_ring_add(&mut self, id: u16, item_id: u32) -> bool {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return false;
        };
        let call = eq_quest_lua::DataCall::KeyRingAdd {
            char_id: cid,
            item_id,
        };
        if crate::data_bucket::run(&self.db, call).await.as_deref() != Some("1") {
            return false;
        }
        let text = if self.rules.b("World:UseItemLinksForKeyRing") {
            let link = crate::inventory::item_link(self.get_item(item_id).as_deref());
            format!("Added {link} to keyring.")
        } else {
            "Added to keyring.".to_string()
        };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(LIGHT_BLUE, &text);
        }
        true
    }

    /// `Handle_OP_KeyRing`: the keys on the ring as chat lines
    pub(crate) async fn handle_key_ring(&mut self, id: u16) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let keys: Vec<Keyring> = crate::db::ok(
            self.db
                .repo::<Keyring>()
                .get_where(&mut conn, &format!("char_id = {cid} ORDER BY id"))
                .await,
            "LoadKeyring",
        );
        let mut lines = vec!["Keys on Keyring:".to_string()];
        for k in keys {
            if let Some(item) = u32::try_from(k.item_id).ok().and_then(|i| self.get_item(i)) {
                lines.push(
                    crate::pod::cstr(&item.Name)
                        .iter()
                        .map(|&b| b as char)
                        .collect(),
                );
            }
        }
        if let Some(c) = self.cl(id) {
            for l in lines {
                c.message(LIGHT_BLUE, &l);
            }
        }
    }

    /// `Handle_OP_RequestDuel`: Duel_Struct {duel_initiator, duel_target}. As the C++ reads it, the packet's
    /// first field names the player who is asked; unless that player or this one is in a duel already, both
    /// remember each other and the asked player gets the challenge.
    pub(crate) fn handle_request_duel(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let (first, second) = (u32_at(d, 0), u32_at(d, 4));
        if first == 0 || second == 0 {
            return;
        }
        let Ok(asked) = u16::try_from(first) else {
            return;
        };
        let Some((a_dueling, a_target, a_name)) = self
            .entity
            .clients
            .get(&asked)
            .map(|c| (c.dueling, c.duel_target, c.name.clone()))
        else {
            return;
        };
        let (me_dueling, me_target) = self
            .entity
            .clients
            .get(&id)
            .map_or((false, 0), |c| (c.dueling, c.duel_target));
        if id != asked && a_dueling && a_target != 0 {
            if let Some(c) = self.cl(id) {
                c.message_string_args(NPC_QUEST_SAY, DUEL_CONSIDERING, &[&a_name]);
            }
            return;
        }
        if me_dueling {
            if let Some(c) = self.cl(id) {
                c.message_string(NPC_QUEST_SAY, DUEL_INPROGRESS);
            }
            return;
        }
        if id != asked && me_target == 0 && !a_dueling && a_target == 0 {
            if let Some(c) = self.cl(id) {
                c.duel_target = asked;
                c.dueling = false;
                c.duel_asked = false;
            }
            if let Some(c) = self.cl(asked) {
                c.duel_target = id;
                c.dueling = false;
                c.duel_asked = true;
                // both fields of the packet carry the second id
                let mut out = vec![0u8; 8];
                out[0..4].copy_from_slice(&second.to_le_bytes());
                out[4..8].copy_from_slice(&second.to_le_bytes());
                c.queue(OP_RequestDuel, out);
            }
        }
    }

    /// `Handle_OP_DuelAccept`: Duel_Struct {duel_initiator, duel_target}: the target accepts, both start
    pub(crate) fn handle_duel_accept(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let (initiator, target) = (u32_at(d, 0), u32_at(d, 4));
        if initiator == 0 || target == 0 {
            return;
        }
        let (Ok(initiator16), Ok(target16)) = (u16::try_from(initiator), u16::try_from(target))
        else {
            return;
        };
        // both sides: an entity id is given out again
        if self
            .entity
            .clients
            .get(&initiator16)
            .is_none_or(|c| c.duel_target != id)
        {
            return;
        }
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        // only the player who was asked accepts (upstream takes the asker's own accept too)
        if u32::from(me.duel_target) != initiator || me.dueling || !me.duel_asked {
            return;
        }
        if target16 != id {
            return;
        }
        let mut a = vec![0u8; 8];
        a[0..4].copy_from_slice(&u32::from(id).to_le_bytes());
        a[4..8].copy_from_slice(&u32::from(id).to_le_bytes());
        if let Some(i) = self.cl(initiator16) {
            i.queue(OP_RequestDuel, a.clone());
            let mut b = a.clone();
            b[0..4].copy_from_slice(&initiator.to_le_bytes());
            i.queue(OP_DuelAccept, b.clone());
            i.dueling = true;
        }
        let mut b = a;
        b[0..4].copy_from_slice(&initiator.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_DuelAccept, b);
            c.dueling = true;
            c.duel_target = initiator16;
            c.duel_asked = false;
        }
        // IsCasting() / InterruptSpell(): both stop casting
        self.interrupt_active_spell(id);
        self.interrupt_active_spell(initiator16);
    }

    /// `Handle_OP_DuelDecline`: DuelResponse_Struct {target_id, entity_id, unknown}: the sender is free again,
    /// and the other player when their duel is with the sender
    pub(crate) fn handle_duel_decline(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            return;
        }
        let (target, entity) = (u32_at(d, 0), u32_at(d, 4));
        if target == 0 || entity == 0 {
            return;
        }
        let (Ok(target16), Ok(entity16)) = (u16::try_from(target), u16::try_from(entity)) else {
            return;
        };
        // only one of the two named ends a duel (upstream takes it from anyone)
        let other = match id {
            _ if id == target16 => entity16,
            _ if id == entity16 => target16,
            _ => return,
        };
        // the target is the entity of the second field of the C++ (GetID(target_id), GetID(entity_id))
        if !self.entity.clients.contains_key(&target16)
            || !self.entity.clients.contains_key(&entity16)
        {
            return;
        }
        // the sender's side always, as upstream (the other may have died to someone else meanwhile); the
        // other's only when it points back
        let points_back = self.cl(other).is_some_and(|c| c.duel_target == id);
        let free = [Some(id), points_back.then_some(other)];
        for who in free.into_iter().flatten() {
            if let Some(c) = self.cl(who) {
                c.duel_target = 0;
                c.dueling = false;
            }
        }
        if !points_back {
            return;
        }
        // "X has declined your challenge": to the target when the initiator declines, else to the initiator
        let (to, name) = if id == entity16 {
            (target16, entity16)
        } else {
            (entity16, target16)
        };
        let n = self
            .entity
            .clients
            .get(&name)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        if let Some(c) = self.cl(to) {
            c.message_string_args(NPC_QUEST_SAY, DUEL_DECLINE, &[&n]);
        }
    }

    /// The slot id of a place to move several items from or to: a general, bank or shared bank slot
    /// (`sub` -1), or place `sub` of the bag the character has there. None for anything else.
    fn swap_place(&self, id: u16, ty: i16, (slot, sub): (i16, i16)) -> Option<i16> {
        let (begin, end) = match ty {
            0 => (invslot::GENERAL_BEGIN, invslot::slotCursor),
            TYPE_BANK => (invslot::BANK_BEGIN, invslot::BANK_END),
            TYPE_SHARED_BANK => (invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END),
            _ => return None,
        };
        let slot = if ty == 0 {
            slot
        } else {
            slot.checked_add(begin)?
        };
        if !(begin..=end).contains(&slot) {
            return None;
        }
        if sub == -1 {
            return Some(slot);
        }
        let bag = self.entity.clients.get(&id)?.items.inv.get(slot)?;
        (bag.item.ItemClass == 1 && (0..i16::from(bag.item.BagSlots)).contains(&sub))
            .then(|| InventoryProfile::calc_slot_id2(slot, sub as u8))
    }

    /// `Handle_OP_MoveMultipleItems`: MultiMoveItem_Struct {count, moves[count]} with 36 byte moves
    /// (from slot, to slot, number in stack). Ctrl-left-click adds what is on the cursor to a bag, ctrl-right
    /// click swaps the contents of two bags.
    pub(crate) async fn handle_move_multiple_items(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let count = u32_at(d, 0) as usize;
        // a swap is between two bags: no more moves than two full ones hold
        if count == 0 || count > 2 * invbag::SLOT_COUNT as usize || d.len() != 4 + 36 * count {
            return;
        }
        // InventorySlot_Struct {Type, Unknown02, Slot, SubIndex, AugIndex, Unknown01}: 12 bytes
        struct Mv {
            from_type: i16,
            from: (i16, i16),
            to_type: i16,
            to: (i16, i16),
            stack: u32,
        }
        let moves: Vec<Mv> = (0..count)
            .map(|i| {
                let b = 4 + i * 36;
                Mv {
                    from_type: i16_at(d, b),
                    from: (i16_at(d, b + 4), i16_at(d, b + 6)),
                    to_type: i16_at(d, b + 12),
                    to: (i16_at(d, b + 16), i16_at(d, b + 18)),
                    stack: u32_at(d, b + 24),
                }
            })
            .collect();
        let slot_of = |ty: i16, (slot, sub): (i16, i16)| -> i16 {
            // a number past the slot range is no slot (the swap below refuses it, `swap_item` too)
            let slot = match ty {
                TYPE_BANK => slot.saturating_add(invslot::BANK_BEGIN),
                TYPE_SHARED_BANK => slot.saturating_add(invslot::SHARED_BANK_BEGIN),
                _ => slot,
            };
            if sub == -1 {
                slot
            } else {
                InventoryProfile::calc_slot_id2(slot, sub as u8)
            }
        };
        if !self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.character_id != 0)
        {
            return;
        }
        // the rows of the cursor bag are also those of the items queued behind it: after a move into or out of
        // it the whole cursor is written again
        let in_cursor_bag =
            |s: i16| (invbag::CURSOR_BAG_BEGIN..=invbag::CURSOR_BAG_END).contains(&s);
        let all_from_cursor = moves.iter().all(|m| m.from.0 == invslot::slotCursor);
        if all_from_cursor {
            for m in &moves {
                let from = if m.from.1 == -1 {
                    m.from.0
                } else {
                    InventoryProfile::calc_slot_id2(m.from.0, m.from.1 as u8)
                };
                let to = slot_of(m.to_type, m.to);
                let place = self.swap_place(id, m.to_type, m.to).is_some();
                let Some(c) = self.entity.clients.get(&id) else {
                    return;
                };
                let item = c.items.inv.get(from).map(|i| i.is_stackable());
                let mut mi = MoveItem {
                    from_slot: from as u16 as u32,
                    to_slot: to as u16 as u32,
                    number_in_stack: if item == Some(true) { m.stack } else { 0 },
                };
                if item.is_none() || !place {
                    // the client has moved it already, as in the swap below
                    self.cannot_move(id, "there is nothing there, or no such place");
                    self.swap_item_resync(id, &mi).await;
                    continue;
                }
                // one transaction each, as a single move's
                self.begin_transaction(id).await;
                if !self.swap_item(id, &mut mi).await {
                    self.swap_item_resync(id, &mi).await;
                }
                // the cursor bag's rows go with the move: rolled back with it
                if in_cursor_bag(from) || in_cursor_bag(to) {
                    self.inv_save(id, crate::inventory::Save::Cursor).await;
                }
                self.commit_transaction(id).await;
            }
            return;
        }
        // the swap: everything comes out first, then goes in at its new place. It rearranges what the bags,
        // the general slots and the bank hold: nothing reaches another slot (upstream puts any item anywhere).
        // All of it is checked before anything comes out, so a refused swap changes nothing
        let places: Vec<(i16, i16)> = moves
            .iter()
            .map(|m| (slot_of(m.from_type, m.from), slot_of(m.to_type, m.to)))
            .collect();
        let checked = moves.iter().all(|m| {
            self.swap_place(id, m.from_type, m.from).is_some()
                && self.swap_place(id, m.to_type, m.to).is_some()
        });
        let refused = if checked {
            self.swap_allowed(id, &places).await.err()
        } else {
            Some("that is no place in a bag, the inventory or the bank")
        };
        if let Some(why) = refused {
            // the client has moved them already: tell why and send what is really there
            self.cannot_move(id, why);
            let mut sent = std::collections::BTreeSet::new();
            for &(from, to) in &places {
                let parent = |s: i16| match InventoryProfile::calc_slot_id(s) {
                    crate::inventory_profile::INVALID_INDEX => s,
                    p => p,
                };
                if sent.insert((parent(from), parent(to))) {
                    let mi = MoveItem {
                        from_slot: from as u16 as u32,
                        to_slot: to as u16 as u32,
                        number_in_stack: 0,
                    };
                    self.swap_item_resync(id, &mi).await;
                }
            }
            return;
        }
        // as SwapItem: a trader who moves a satchel or what is in it stops trading
        if self.entity.clients.get(&id).is_some_and(|c| {
            c.bazaar.trader
                && places.iter().any(|&(from, to)| {
                    [
                        from,
                        InventoryProfile::calc_slot_id(from),
                        InventoryProfile::calc_slot_id(to),
                    ]
                    .into_iter()
                    .filter_map(|s| c.items.inv.get(s))
                    .any(|i| i.item.BagType == crate::item_data::item::BAG_TYPE_TRADERS_SATCHEL)
                })
        }) {
            self.trader_end_trader(id).await;
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    "You cannot move your Trader Satchels, or items inside them, while Trading.",
                );
            }
        }
        // the slots cleared and written again are one transaction, as a single move's
        self.begin_transaction(id).await;
        let mut taken = vec![];
        for &(from, to) in &places {
            let Some(c) = self.cl(id) else { return };
            if let Some(inst) = c.items.inv.pop_item(from) {
                taken.push((inst, from, to));
            }
        }
        for &(_, from, _) in &taken {
            // the cursor's rows are its whole queue: written again, not cleared
            let save = if from == invslot::slotCursor {
                crate::inventory::Save::Cursor
            } else {
                crate::inventory::Save::Clear(from)
            };
            self.inv_save(id, save).await;
        }
        for (inst, _, to) in taken {
            self.put_item_in_inventory(id, to, inst, false).await;
        }
        if places
            .iter()
            .any(|&(a, b)| in_cursor_bag(a) || in_cursor_bag(b))
        {
            self.inv_save(id, crate::inventory::Save::Cursor).await;
        }
        self.commit_transaction(id).await;
    }

    fn cannot_move(&mut self, id: u16, why: &str) {
        if let Some(c) = self.cl(id) {
            c.message(
                chat_color::RED,
                &format!("The items cannot be moved: {why}."),
            );
        }
    }

    /// Whether every move of a swap (`places`: from, to) can be made and may be: each source holds its own
    /// item, each target is free or emptied by the swap, no move reaches into a bag that moves itself, and
    /// the rules of a single move for the bank, the shared bank and bags hold.
    async fn swap_allowed(&mut self, id: u16, places: &[(i16, i16)]) -> Result<(), &'static str> {
        let within = |s: i16, a: i16, b: i16| (a..=b).contains(&s);
        let shared = |s: i16| {
            within(s, invslot::SHARED_BANK_BEGIN, invslot::SHARED_BANK_END)
                || within(
                    s,
                    invbag::SHARED_BANK_BAGS_BEGIN,
                    invbag::SHARED_BANK_BAGS_END,
                )
        };
        let banked = |s: i16| {
            shared(s)
                || within(s, invslot::BANK_BEGIN, invslot::BANK_END)
                || within(s, invbag::BANK_BAGS_BEGIN, invbag::BANK_BAGS_END)
        };
        // the bag places of the general, cursor, bank and shared bank slots
        let in_a_bag = |s: i16| {
            within(s, invbag::GENERAL_BAGS_BEGIN, invbag::CURSOR_BAG_END)
                || within(s, invbag::BANK_BAGS_BEGIN, invbag::BANK_BAGS_END)
                || within(
                    s,
                    invbag::SHARED_BANK_BAGS_BEGIN,
                    invbag::SHARED_BANK_BAGS_END,
                )
        };
        if places.iter().any(|&(a, b)| banked(a) || banked(b))
            && self
                .closest_banker(id)
                .is_none_or(|b| b.1 > crate::inventory::USE_NPC_RANGE2)
        {
            return Err("there is no banker near");
        }
        let fv_exempt = self.can_trade_fv_no_drop_item(id);
        let Some(c) = self.entity.clients.get(&id) else {
            return Err("you are gone");
        };
        let inv = &c.items.inv;
        let (mut from_set, mut to_set) = (
            std::collections::BTreeSet::new(),
            std::collections::BTreeSet::new(),
        );
        let once = places
            .iter()
            .all(|&(from, to)| from_set.insert(from) && to_set.insert(to));
        let mut from_shared = vec![];
        for &(from, to) in places {
            let Some(item) = inv.get(from) else {
                return Err("there is nothing to move");
            };
            let moving_bag = [from, to].into_iter().filter(|&s| in_a_bag(s)).any(|s| {
                let bag = InventoryProfile::calc_slot_id(s);
                from_set.contains(&bag) || to_set.contains(&bag)
            });
            if moving_bag
                || (inv.get(to).is_some() && !from_set.contains(&to))
                || !inv.slot_enabled(to)
            {
                return Err("a place is taken or cannot be used");
            }
            // no bag goes into a bag, and nothing NO DROP (itself or inside) into the shared bank
            if in_a_bag(to) && item.item.ItemClass == 1 {
                return Err("a bag does not go into a bag");
            }
            if shared(to) && inv.check_no_drop(from, true) && !fv_exempt {
                return Err("NO DROP items do not go into the shared bank");
            }
            if shared(from) {
                from_shared.push((from, item.clone()));
            }
        }
        if !once {
            return Err("a place is named twice");
        }
        // what leaves the shared bank is what the database has there (another character may have taken it)
        for (slot, item) in from_shared {
            let mut there = self.verify_shared(id, slot, &item).await;
            if item.is_class_bag() {
                for (&x, b) in &item.contents {
                    let bs = InventoryProfile::calc_slot_id2(slot, x);
                    there = there && self.verify_shared(id, bs, b).await;
                }
            }
            if !there {
                return Err("the shared bank has changed");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;

    fn world(n: u32) -> (Server, Vec<u16>) {
        world_on(crate::itest::dead_db(), n)
    }

    fn world_on(db: crate::db::Db, n: u32) -> (Server, Vec<u16>) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, db, vec![]);
        let mut ids = vec![];
        for i in 0..n {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 100 + i;
            c.client_state = ClientState::Connected;
            c.name = format!("Player{i}").into_bytes();
            c.items.loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let mut src = DbItems::default();
        for id in [8001u32, 8002] {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            src.insert(d);
        }
        let mut bag: ItemData = eq_rof2::pod::zeroed();
        bag.ID = 8100;
        bag.ItemClass = 1;
        bag.BagSlots = 8;
        bag.BagSize = 4;
        src.insert(bag);
        s.items.source = Box::new(src);
        (s, ids)
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// The busy answer and the request acknowledgement go to the other player only.
    #[test]
    fn trade_answers_are_relayed() {
        let (mut s, v) = world(2);
        let mut busy = le(&[u32::from(v[0]), u32::from(v[1]), 0]);
        busy.truncate(12);
        s.handle_trade_busy(&busy);
        assert_eq!(count(&mut s, v[0], OP_TradeBusy), 1);
        assert_eq!(count(&mut s, v[1], OP_TradeBusy), 0);
        // an ack nobody asked for goes nowhere; after the request it opens the trade
        s.handle_trade_request_ack(v[0], &le(&[u32::from(v[1]), u32::from(v[0])]));
        assert_eq!(count(&mut s, v[1], OP_TradeRequestAck), 0);
        s.cl(v[1]).unwrap().trade.requested = Some(v[0]);
        s.handle_trade_request_ack(v[0], &le(&[u32::from(v[1]), u32::from(v[0])]));
        assert_eq!(count(&mut s, v[1], OP_TradeRequestAck), 1);
        // nobody there, a wrong size
        s.handle_trade_busy(&le(&[999, 1, 0]));
        s.handle_trade_request_ack(v[0], &le(&[1, 2, 3]));
    }

    /// An item preview is the item serialized; an unknown item or a wrong size gives nothing.
    #[test]
    fn an_item_preview_is_the_item() {
        let (mut s, v) = world(1);
        let mut d = vec![0u8; 80];
        d[0..4].copy_from_slice(&8001u32.to_le_bytes());
        s.handle_item_preview_request(v[0], &d);
        assert_eq!(count(&mut s, v[0], OP_ItemPreviewRequest), 1);
        d[0..4].copy_from_slice(&424242u32.to_le_bytes());
        s.handle_item_preview_request(v[0], &d);
        s.handle_item_preview_request(v[0], &d[..10]);
        assert_eq!(count(&mut s, v[0], OP_ItemPreviewRequest), 1);
    }

    /// A duel: the challenge goes to the asked player and both remember each other; accepting starts it for
    /// both; a third player is told they are busy; declining frees them.
    #[test]
    fn a_duel_is_asked_accepted_and_declined() {
        let (mut s, v) = world(3);
        let (a, b, c) = (v[0], v[1], v[2]);
        // a asks b (the packet names the asked player first)
        s.handle_request_duel(a, &le(&[u32::from(b), u32::from(a)]));
        assert_eq!(count(&mut s, b, OP_RequestDuel), 1);
        assert_eq!(
            (s.cl(a).unwrap().duel_target, s.cl(b).unwrap().duel_target),
            (b, a)
        );
        // c asks b: b is considering a duel
        s.handle_request_duel(c, &le(&[u32::from(b), u32::from(c)]));
        assert_eq!(count(&mut s, b, OP_RequestDuel), 1);
        // b accepts: both are dueling and told
        s.handle_duel_accept(b, &le(&[u32::from(a), u32::from(b)]));
        assert!(s.cl(a).unwrap().dueling && s.cl(b).unwrap().dueling);
        assert_eq!(count(&mut s, a, OP_DuelAccept), 1);
        assert_eq!(count(&mut s, b, OP_DuelAccept), 1);
        // c cannot ask b now
        s.handle_request_duel(c, &le(&[u32::from(b), u32::from(c)]));
        assert_eq!(count(&mut s, b, OP_RequestDuel), 1);
        // a declines: nobody duels
        s.handle_duel_decline(a, &le(&[u32::from(b), u32::from(a), 0]));
        assert!(!s.cl(a).unwrap().dueling && !s.cl(b).unwrap().dueling);
        assert_eq!(
            (s.cl(a).unwrap().duel_target, s.cl(b).unwrap().duel_target),
            (0, 0)
        );
        // an accept nobody asked for, zero ids, a wrong size
        s.handle_duel_accept(b, &le(&[u32::from(a), u32::from(b)]));
        assert!(!s.cl(b).unwrap().dueling);
        s.handle_duel_accept(b, &le(&[0, 0]));
        s.handle_request_duel(a, &le(&[0, 0]));
        s.handle_duel_decline(a, &[0u8; 4]);
        // a dies to a third player (their side ends); b surrenders and is free, and a's new duel is left alone
        s.handle_request_duel(a, &le(&[u32::from(b), u32::from(a)]));
        s.handle_duel_accept(b, &le(&[u32::from(a), u32::from(b)]));
        (s.cl(a).unwrap().dueling, s.cl(a).unwrap().duel_target) = (true, c);
        s.handle_duel_decline(b, &le(&[u32::from(a), u32::from(b), 0]));
        assert_eq!(
            (s.cl(b).unwrap().dueling, s.cl(b).unwrap().duel_target),
            (false, 0)
        );
        assert_eq!(
            (s.cl(a).unwrap().dueling, s.cl(a).unwrap().duel_target),
            (true, c)
        );
    }

    fn mv(from: (i16, i16, i16), to: (i16, i16, i16), stack: u32) -> Vec<u8> {
        let mut b = vec![];
        for (ty, slot, sub) in [from, to] {
            b.extend(ty.to_le_bytes());
            b.extend(0i16.to_le_bytes());
            b.extend(slot.to_le_bytes());
            b.extend(sub.to_le_bytes());
            b.extend((-1i16).to_le_bytes());
            b.extend(0i16.to_le_bytes());
        }
        b.extend(stack.to_le_bytes());
        b.extend([0u8; 8]);
        b
    }

    fn give(s: &mut Server, id: u16, slot: i16, item: u32) {
        let inst = ItemInstance::create_base(s.get_item(item).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    fn at(s: &mut Server, id: u16, slot: i16) -> Option<u32> {
        s.cl(id).unwrap().items.inv.get(slot).map(|i| i.item.ID)
    }

    /// Ctrl-right-click swaps the contents of two bags: every item survives once, none is duplicated; bad
    /// packets change nothing.
    #[tokio::test]
    async fn moving_bag_contents_loses_and_duplicates_nothing() {
        let (mut s, v) = world(1);
        let id = v[0];
        give(&mut s, id, 23, 8100);
        give(&mut s, id, 24, 8100);
        let b1 = InventoryProfile::calc_slot_id2(23, 0);
        let b2 = InventoryProfile::calc_slot_id2(24, 0);
        give(&mut s, id, b1, 8001);
        give(&mut s, id, b2 + 1, 8002);
        // two moves: bag 23's first slot goes to bag 24's first slot and bag 24's second to bag 23's second
        let mut d = 2u32.to_le_bytes().to_vec();
        d.extend(mv((0, 23, 0), (0, 24, 0), 1));
        d.extend(mv((0, 24, 1), (0, 23, 1), 1));
        s.handle_move_multiple_items(id, &d).await;
        assert_eq!(at(&mut s, id, b1), None);
        assert_eq!(at(&mut s, id, b2), Some(8001));
        assert_eq!(at(&mut s, id, b2 + 1), None);
        assert_eq!(at(&mut s, id, b1 + 1), Some(8002));
        // a move from an empty slot puts back what it already took
        let mut bad = 2u32.to_le_bytes().to_vec();
        bad.extend(mv((0, 24, 0), (0, 23, 3), 1));
        bad.extend(mv((0, 24, 5), (0, 23, 4), 1));
        s.handle_move_multiple_items(id, &bad).await;
        assert_eq!(at(&mut s, id, b2), Some(8001), "restored");
        assert_eq!(at(&mut s, id, b1 + 3), None);
        // a target that is taken: nothing moves, nothing is lost
        give(&mut s, id, 25, 8001);
        let mut taken = 1u32.to_le_bytes().to_vec();
        taken.extend(mv((0, 25, -1), (0, 24, -1), 1));
        give(&mut s, id, 26, 8002);
        let mut taken2 = 2u32.to_le_bytes().to_vec();
        taken2.extend(mv((0, 25, -1), (0, 26, -1), 1));
        taken2.extend(mv((0, 26, -1), (0, 25, -1), 1));
        s.handle_move_multiple_items(id, &taken).await;
        assert_eq!(at(&mut s, id, 25), Some(8001));
        assert_eq!(at(&mut s, id, 24), Some(8100));
        s.handle_move_multiple_items(id, &taken2).await;
        assert_eq!(
            (at(&mut s, id, 25), at(&mut s, id, 26)),
            (Some(8002), Some(8001)),
            "a real swap"
        );
        // a size that does not match the count, an empty list
        s.handle_move_multiple_items(id, &[5, 0, 0, 0, 1]).await;
        s.handle_move_multiple_items(id, &0u32.to_le_bytes()).await;
    }

    /// The tribute slots are filled by the server: a client moves nothing into or out of them.
    #[tokio::test]
    async fn a_client_moves_nothing_into_the_tribute_slots() {
        let (mut s, v) = world(1);
        let id = v[0];
        s.cl(id).unwrap().character_id = 1;
        give(&mut s, id, 23, 8001);
        for to in [invslot::TRIBUTE_BEGIN, invslot::GUILD_TRIBUTE_BEGIN] {
            let d: Vec<u8> = [23u32, to as u32, 0]
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect();
            s.handle_move_item(id, &d).await;
            assert_eq!(at(&mut s, id, 23), Some(8001), "{to}");
            assert_eq!(at(&mut s, id, to), None);
        }
    }

    /// OP_MoveMultipleItems rearranges bags, general slots and the bank: nothing reaches an equipment slot.
    #[tokio::test]
    async fn moving_many_items_reaches_no_equipment_slot() {
        let (mut s, v) = world(1);
        let id = v[0];
        s.cl(id).unwrap().character_id = 1;
        give(&mut s, id, 23, 8100);
        give(&mut s, id, 25, 8001);
        let in_bag = InventoryProfile::calc_slot_id2(23, 0);
        give(&mut s, id, in_bag, 8002);
        // a general slot and a bag's content, each to an equipment slot
        for from in [(0, 25, -1), (0, 23, 0)] {
            let mut d = 1u32.to_le_bytes().to_vec();
            d.extend(mv(from, (0, 17, -1), 1));
            s.handle_move_multiple_items(id, &d).await;
        }
        assert_eq!(at(&mut s, id, 17), None);
        assert_eq!(at(&mut s, id, 25), Some(8001));
        assert_eq!(at(&mut s, id, in_bag), Some(8002));
        // a slot number past the i16 range is nothing
        let mut d = 1u32.to_le_bytes().to_vec();
        d.extend(mv((1, i16::MAX, -1), (2, i16::MAX, -1), 1));
        s.handle_move_multiple_items(id, &d).await;
    }

    /// A banker `away` units from the player.
    fn banker(s: &mut Server, away: f32) {
        let n = crate::npc_types::NpcType {
            class_: 40,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(n),
            0,
            [away, 0.0, 0.0, 0.0],
            None,
        ));
    }

    /// type, slot and sub slot of one end of a move
    type End = (i16, i16, i16);

    fn many(moves: &[(End, End)]) -> Vec<u8> {
        let mut d = (moves.len() as u32).to_le_bytes().to_vec();
        for &(from, to) in moves {
            d.extend(mv(from, to, 1));
        }
        d
    }

    /// Everything the player has, by slot: top slots, bag contents and the cursor queue.
    fn held(s: &mut Server, id: u16) -> Vec<(i16, u32)> {
        let inv = &s.cl(id).unwrap().items.inv;
        let mut v = vec![];
        for (slot, i) in inv.top_items() {
            v.push((slot, i.item.ID));
            v.extend(
                i.contents
                    .iter()
                    .map(|(x, c)| (slot * 100 + i16::from(*x), c.item.ID)),
            );
        }
        v.extend(
            inv.cursor
                .iter()
                .enumerate()
                .map(|(n, i)| (-1 - n as i16, i.item.ID)),
        );
        v.sort_unstable();
        v
    }

    /// NO DROP and attuned items do not reach the shared bank through OP_MoveMultipleItems, alone or in a bag;
    /// with World:FVNoDropFlag 1 an item the rule frees does, as with a single move.
    #[tokio::test]
    async fn moving_many_items_puts_nothing_no_drop_into_the_shared_bank() {
        let (mut s, v) = world(1);
        let id = v[0];
        banker(&mut s, 10.0);
        let mut no_drop: ItemData = eq_rof2::pod::zeroed();
        no_drop.ID = 8003;
        let inst = ItemInstance::create_base(std::sync::Arc::new(no_drop), 1, &mut s.items.serials);
        give(&mut s, id, 23, 8100);
        s.cl(id)
            .unwrap()
            .items
            .inv
            .put_item(InventoryProfile::calc_slot_id2(23, 0), inst);
        give(&mut s, id, 24, 8001);
        s.cl(id).unwrap().items.inv.get_mut(24).unwrap().attuned = true;
        let before = held(&mut s, id);
        for slot in [23, 24] {
            let d = many(&[((0, slot, -1), (2, 0, -1))]);
            s.handle_move_multiple_items(id, &d).await;
            assert_eq!(held(&mut s, id), before, "slot {slot}");
        }
        // FV rules: an item whose FVNoDrop is 0 may be traded, NO DROP or not
        s.rules.set("World:FVNoDropFlag", "1");
        s.cl(id).unwrap().items.inv.fv_no_drop_rule = 1;
        let d = many(&[((0, 23, 0), (2, 0, -1))]);
        s.handle_move_multiple_items(id, &d).await;
        assert_eq!(at(&mut s, id, invslot::SHARED_BANK_BEGIN), Some(8003));
    }

    /// A swap that cannot be made whole moves nothing and loses nothing, and the client is sent the slots again.
    #[tokio::test]
    async fn a_refused_swap_of_many_items_loses_nothing() {
        let (mut s, v) = world(1);
        let id = v[0];
        give(&mut s, id, 23, 8100);
        give(&mut s, id, InventoryProfile::calc_slot_id2(23, 0), 8001);
        give(&mut s, id, 25, 8002);
        give(&mut s, id, 26, 8001);
        for n in [8001, 8002, 8001] {
            let item = s.get_item(n).unwrap();
            let inst = ItemInstance::create_base(item, 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(inst);
        }
        let before = held(&mut s, id);
        let cases: [&[(End, End)]; 7] = [
            // a bag's content and the bag, onto a taken slot
            &[((0, 23, 0), (0, 27, -1)), ((0, 23, -1), (0, 26, -1))],
            // into a bag that moves away
            &[((0, 23, -1), (0, 27, -1)), ((0, 25, -1), (0, 23, 1))],
            // from a bag that moves away
            &[((0, 23, -1), (0, 27, -1)), ((0, 23, 0), (0, 28, -1))],
            // the cursor, onto a taken slot (with a second move: all from the cursor is the other kind)
            &[((0, 33, -1), (0, 26, -1)), ((0, 25, -1), (0, 27, -1))],
            // the same source twice
            &[((0, 25, -1), (0, 27, -1)), ((0, 25, -1), (0, 28, -1))],
            // ctrl-left-click: to a place that is worn, and from a place that holds nothing
            &[((0, 33, -1), (0, 13, -1))],
            &[((0, 33, 5), (0, 27, -1))],
        ];
        for (n, moves) in cases.iter().enumerate() {
            s.cl(id).unwrap().outbox.clear();
            s.handle_move_multiple_items(id, &many(moves)).await;
            assert_eq!(held(&mut s, id), before, "case {n}");
            let said: String = s
                .cl(id)
                .unwrap()
                .outbox
                .iter()
                .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
                .collect();
            assert!(said.contains("cannot be moved"), "case {n}: {said}");
        }
    }

    /// The bank is moved in only next to a banker, and only what the database has leaves the shared bank.
    #[tokio::test]
    async fn moving_many_bank_items_needs_the_banker_and_a_true_shared_bank() {
        let (mut s, v) = world(1);
        let id = v[0];
        give(&mut s, id, 23, 8001);
        banker(&mut s, 300.0);
        s.handle_move_multiple_items(id, &many(&[((0, 23, -1), (1, 0, -1))]))
            .await;
        assert_eq!(at(&mut s, id, 23), Some(8001), "300 units is too far");
        banker(&mut s, 100.0);
        s.handle_move_multiple_items(id, &many(&[((0, 23, -1), (1, 0, -1))]))
            .await;
        assert_eq!(at(&mut s, id, invslot::BANK_BEGIN), Some(8001));
        // a shared bank item the database does not know (the test has none) stays where it is
        give(&mut s, id, invslot::SHARED_BANK_BEGIN, 8002);
        s.handle_move_multiple_items(id, &many(&[((2, 0, -1), (0, 24, -1))]))
            .await;
        assert_eq!(at(&mut s, id, 24), None);
        assert_eq!(at(&mut s, id, invslot::SHARED_BANK_BEGIN), Some(8002));
    }

    /// As `SwapItem`: a trader who takes something out of a satchel with the multi-move stops trading.
    #[tokio::test]
    async fn a_multi_move_out_of_a_satchel_ends_trading() {
        let (mut s, v) = world(1);
        let id = v[0];
        let mut satchel: ItemData = eq_rof2::pod::zeroed();
        (satchel.ID, satchel.ItemClass, satchel.BagSlots) = (8200, 1, 8);
        satchel.BagType = crate::item_data::item::BAG_TYPE_TRADERS_SATCHEL;
        let bag = ItemInstance::create_base(std::sync::Arc::new(satchel), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, bag);
        give(&mut s, id, InventoryProfile::calc_slot_id2(23, 0), 8001);
        s.cl(id).unwrap().bazaar.trader = true;
        s.handle_move_multiple_items(id, &many(&[((0, 23, 0), (0, 25, -1))]))
            .await;
        assert_eq!(at(&mut s, id, 25), Some(8001));
        assert!(!s.cl(id).unwrap().bazaar.trader);
    }

    /// OP_MoveMultipleItems writes what it moved: out of the cursor bag (an item queued behind the bag shares
    /// its rows and stays), out of a shared bank bag, and each move or swap as one transaction.
    #[tokio::test]
    async fn moving_many_items_writes_rows_that_hold_what_the_player_has() {
        use mysql_async::prelude::Queryable;
        let tables = [
            ("inventory", ""),
            ("sharedbank", ""),
            ("character_data", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, v) = world_on(db.clone(), 1);
            let id = v[0];
            banker(&mut s, 10.0);
            s.cl(id).unwrap().account_id = 7;
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {} (id, account_id, name) VALUES (100, 7, 'Player0')",
                db.t("character_data")
            ))
            .await
            .unwrap();
            let shared = invslot::SHARED_BANK_BEGIN;
            let cursor = invslot::slotCursor;
            let sub = InventoryProfile::calc_slot_id2;
            // a bag of two on the cursor with an item queued behind it, an empty bag, a bag in the shared bank
            let bag = ItemInstance::create_base(s.get_item(8100).unwrap(), 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(bag);
            let queued = ItemInstance::create_base(s.get_item(8001).unwrap(), 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(queued);
            give(&mut s, id, sub(cursor, 0), 8001);
            give(&mut s, id, sub(cursor, 1), 8002);
            give(&mut s, id, 23, 8100);
            give(&mut s, id, shared, 8100);
            give(&mut s, id, sub(shared, 0), 8002);
            give(&mut s, id, sub(shared, 1), 8001);
            for save in [crate::inventory::Save::Slot(23), crate::inventory::Save::Slot(shared), crate::inventory::Save::Cursor] {
                s.inv_save(id, save).await;
            }
            macro_rules! rows {
                ($t:literal) => {{
                    s.writer.flush_all().await.unwrap();
                    let r: Vec<(i16, u32)> = c
                        .query(format!("SELECT slot_id, item_id FROM {} ORDER BY slot_id", db.t($t)))
                        .await
                        .unwrap();
                    r
                }};
            }
            let cb = |n| sub(cursor, n);

            // a swap: out of place 1 of the cursor bag and out of the shared bank bag
            let d = many(&[((0, cursor, 1), (0, 23, 0)), ((2, 0, 0), (0, 23, 1))]);
            s.handle_move_multiple_items(id, &d).await;
            let mut want = vec![(23, 8100), (sub(23, 0), 8002), (sub(23, 1), 8002), (cursor, 8100), (cb(0), 8001), (cb(1), 8001)];
            want.sort_unstable();
            assert_eq!(rows!("inventory"), want);
            assert_eq!(rows!("sharedbank"), [(shared, 8100), (sub(shared, 1), 8001)]);

            // ctrl-left-click out of the cursor bag
            s.handle_move_multiple_items(id, &many(&[((0, cursor, 0), (0, 23, 2))])).await;
            want.retain(|r| r.0 != cb(0));
            want.push((sub(23, 2), 8001));
            want.sort_unstable();
            assert_eq!(rows!("inventory"), want);

            // a write that fails takes back the whole swap, and the whole ctrl-left-click move
            c.query_drop(format!(
                "CREATE TRIGGER {t}_fail BEFORE INSERT ON {t} FOR EACH ROW \
                 IF NEW.slot_id IN ({}, 26, 27) THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'boom'; END IF",
                sub(23, 3),
                t = db.t("inventory"),
            ))
            .await
            .unwrap();
            s.handle_move_multiple_items(id, &many(&[((2, 0, 1), (0, 23, 3))])).await;
            assert_eq!(rows!("inventory"), want);
            assert_eq!(rows!("sharedbank"), [(shared, 8100), (sub(shared, 1), 8001)]);
            // out of the cursor bag: the item's row stays where it was
            give(&mut s, id, cb(2), 8002);
            s.inv_save(id, crate::inventory::Save::Cursor).await;
            let mut held = want.clone();
            held.push((cb(2), 8002));
            held.sort_unstable();
            assert_eq!(rows!("inventory"), held);
            s.handle_move_multiple_items(id, &many(&[((0, cursor, 2), (0, 27, -1))])).await;
            assert_eq!(rows!("inventory"), held);
            s.handle_move_multiple_items(id, &many(&[((0, cursor, -1), (0, 26, -1))])).await;
            assert_eq!(rows!("inventory"), held);
        })
        .await;
    }
}
