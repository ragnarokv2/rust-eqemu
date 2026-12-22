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
use crate::inventory_profile::{InventoryProfile, invslot};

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
            }
            if let Some(c) = self.cl(asked) {
                c.duel_target = id;
                c.dueling = false;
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
        if !self.entity.clients.contains_key(&initiator16) {
            return;
        }
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        if u32::from(me.duel_target) != initiator || me.dueling {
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
        }
        // IsCasting() / InterruptSpell(): both stop casting
        self.interrupt_active_spell(id);
        self.interrupt_active_spell(initiator16);
    }

    /// `Handle_OP_DuelDecline`: DuelResponse_Struct {target_id, entity_id, unknown}: both are free again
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
        // the target is the entity of the second field of the C++ (GetID(target_id), GetID(entity_id))
        if !self.entity.clients.contains_key(&target16)
            || !self.entity.clients.contains_key(&entity16)
        {
            return;
        }
        for who in [target16, entity16] {
            if let Some(c) = self.cl(who) {
                c.duel_target = 0;
                c.dueling = false;
            }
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

    /// `Handle_OP_MoveMultipleItems`: MultiMoveItem_Struct {count, moves[count]} with 36 byte moves
    /// (from slot, to slot, number in stack). Ctrl-left-click adds what is on the cursor to a bag, ctrl-right
    /// click swaps the contents of two bags.
    pub(crate) async fn handle_move_multiple_items(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let count = u32_at(d, 0) as usize;
        if count == 0 || d.len() != 4 + 36 * count {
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
            let slot = match ty {
                TYPE_BANK => slot + invslot::BANK_BEGIN,
                TYPE_SHARED_BANK => slot + invslot::SHARED_BANK_BEGIN,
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
        let all_from_cursor = moves.iter().all(|m| m.from.0 == invslot::slotCursor);
        if all_from_cursor {
            for m in &moves {
                let from = if m.from.1 == -1 {
                    m.from.0
                } else {
                    InventoryProfile::calc_slot_id2(m.from.0, m.from.1 as u8)
                };
                let to = slot_of(m.to_type, m.to);
                let Some(c) = self.entity.clients.get(&id) else {
                    return;
                };
                let Some(item) = c.items.inv.get(from) else {
                    return;
                };
                let mut mi = MoveItem {
                    from_slot: from as u16 as u32,
                    to_slot: to as u16 as u32,
                    number_in_stack: if item.is_stackable() { m.stack } else { 0 },
                };
                if !self.swap_item(id, &mut mi).await {
                    self.swap_item_resync(id, &mi).await;
                }
            }
            return;
        }
        // the swap: everything comes out first, then goes in at its new place
        let mut taken = vec![];
        for m in &moves {
            let from = slot_of(m.from_type, m.from);
            let to = slot_of(m.to_type, m.to);
            let Some(c) = self.cl(id) else { return };
            match c.items.inv.pop_item(from) {
                Some(inst) => taken.push((inst, from, to)),
                None => {
                    // put back what was taken so nothing is lost
                    for (inst, from, _) in taken.into_iter().rev() {
                        if let Some(c) = self.cl(id) {
                            c.items.inv.restore(from, inst);
                        }
                    }
                    return;
                }
            }
        }
        // a target that is taken (or named twice), or not a slot at all, would destroy what is there:
        // everything goes back instead
        let blocked = {
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            let mut seen = vec![];
            // the swap moves what is in bags: it checks no class, race or level and attunes nothing, so a
            // worn slot is no end of it (the C++ does not check)
            let worn = |s: &i16| (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(s);
            taken.iter().any(|(_, from, to)| {
                let dup = seen.contains(to);
                seen.push(*to);
                dup || worn(from)
                    || worn(to)
                    || c.items.inv.get(*to).is_some()
                    || !c.items.inv.slot_enabled(*to)
                    || !c.items.inv.has_room_at(*to)
            })
        };
        if blocked {
            for (inst, from, _) in taken.into_iter().rev() {
                if let Some(c) = self.cl(id) {
                    c.items.inv.restore(from, inst);
                }
            }
            return;
        }
        for (_, from, _) in &taken {
            self.inv_save(id, crate::inventory::Save::Clear(*from))
                .await;
        }
        for (inst, _, to) in taken {
            self.put_item_in_inventory(id, to, inst, false).await;
        }
        let _ = chat_color::WHITE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;

    fn world(n: u32) -> (Server, Vec<u16>) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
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

    /// The swap checks no class, race or level and attunes nothing: it neither puts on nor takes off.
    #[tokio::test]
    async fn the_multi_move_swap_does_not_touch_worn_slots() {
        let (mut s, v) = world(1);
        let id = v[0];
        give(&mut s, id, 23, 8001);
        give(&mut s, id, 17, 8002);
        for (from, to) in [(23, 13), (17, 24)] {
            let mut d = 1u32.to_le_bytes().to_vec();
            d.extend(mv((0, from, -1), (0, to, -1), 1));
            s.handle_move_multiple_items(id, &d).await;
        }
        assert_eq!((at(&mut s, id, 13), at(&mut s, id, 23)), (None, Some(8001)));
        assert_eq!((at(&mut s, id, 17), at(&mut s, id, 24)), (Some(8002), None));
    }

    /// A refused move that had taken two items off the cursor puts both back, in their order.
    #[tokio::test]
    async fn a_refused_multi_move_puts_the_cursor_back_whole() {
        let (mut s, v) = world(1);
        let id = v[0];
        give(&mut s, id, 23, 8100);
        for item in [8001u32, 8002] {
            let inst =
                ItemInstance::create_base(s.get_item(item).unwrap(), 1, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.push_cursor(inst);
        }
        // the third target is named twice
        let mut d = 3u32.to_le_bytes().to_vec();
        d.extend(mv((0, 33, -1), (0, 25, -1), 1));
        d.extend(mv((0, 33, -1), (0, 26, -1), 1));
        d.extend(mv((0, 23, -1), (0, 26, -1), 1));
        s.handle_move_multiple_items(id, &d).await;
        let cursor: Vec<u32> = s
            .cl(id)
            .unwrap()
            .items
            .inv
            .cursor
            .iter()
            .map(|i| i.id())
            .collect();
        assert_eq!(cursor, [8001, 8002]);
        assert_eq!(at(&mut s, id, 23), Some(8100));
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
}
