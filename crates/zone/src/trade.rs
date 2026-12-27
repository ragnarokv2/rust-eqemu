//! Giving items and coin to an NPC (zone/trading.cpp, the NPC half of Client::Handle_OP_TradeRequest,
//! Handle_OP_TradeAcceptClick, Handle_OP_CancelTrade, Client::OPMoveCoin and Client::FinishTrade):
//! the trade window, the items the client put in trade slots 3000-3003 and the coin, and the
//! EVENT_TRADE the quest script gets. The items are popped from the trade slots and kept in
//! `Server::handin_items` while the quest engine runs the hand-in (eq-quest-lua `handin.rs`:
//! CheckHandin / ReturnHandinItems and the catch-all return of `Items:AlwaysReturnHandins`); what
//! the hand-in gives back goes onto the cursor, the rest is gone.
//!
//! Trades between two players are in `trade_pc.rs`; this file keeps the `TradeState` both use.
//!
//! A bot of the client takes what it is given in `bot/trade.rs`. A pet equips what it is handed (`pet_takes_items`). `eq.handin` /
//! multiquest is eq-quest-lua's, task hand-ins are `update_tasks_on_deliver` (`UpdateTasksOnDeliver`), the trade
//! logs and the NPC_HANDIN player event are `pe_handin`, and `OP_MoveCoin` converts between different coin types, from the
//! inventory too (`handle_move_coin`).

use eq_rof2::ops::{
    OP_CancelTrade, OP_FinishTrade, OP_FinishWindow, OP_FinishWindow2, OP_TradeRequestAck,
};

use crate::Server;
use crate::inventory::Save;
use crate::inventory_profile::invslot;
use crate::item_instance::ItemInstance;
use crate::log;
use crate::quest::{HostAction, TradeData};
use crate::tasks::TaskActivityType;

/// invslot::TRADE_NPC_END
const TRADE_NPC_END: i16 = 3003;

/// Trade::state (TradeNone, Trading, TradeAccepted, TradeCompleting)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TradePhase {
    #[default]
    None,
    Trading,
    Accepted,
    Completing,
}

/// Client::trade (the Trade class)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeState {
    /// entity id of the NPC or the player we are trading with
    pub with: Option<u16>,
    /// player trades: whether each side has clicked accept
    pub phase: TradePhase,
    /// player trades: the player we sent OP_TradeRequest to (only that player's OP_TradeRequestAck
    /// opens a trade; the C++ trusts any ack)
    pub requested: Option<u16>,
    /// player trades: the trade slot contents as of the last change the partner was shown
    /// (`trade_pc::offer`); the trade only completes if they are still the same
    pub seen: Vec<(i16, u32, i16)>,
    /// coin put in the window: copper, silver, gold, platinum
    pub coin: [u32; 4],
    /// the NPC went away: items still in the trade slots go back to the inventory (quest_flush)
    pub return_items: bool,
}

impl Server {
    /// Handle_OP_TradeRequest (to an NPC): TradeRequest_Struct {to_mob_id, from_mob_id}; the NPC
    /// answers with OP_TradeRequestAck unless it is fighting.
    pub async fn handle_trade_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_TradeRequest, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        let to = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as u16;
        let from = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        if self.entity.clients.contains_key(&to) {
            self.trade_request_client(id, to, d).await;
            return;
        }
        // an untargetable (body type 11) mob is ignored
        if self.entity.npcs.get(&to).is_none_or(|n| n.bodytype == 11) {
            return;
        }
        self.common_break_invisible(id);
        // a fighting NPC does not trade
        if self.entity.npcs.get(&to).is_none_or(|n| n.is_engaged()) {
            return;
        }
        // A request to the NPC the window is already open with (the client sends one for each item
        // dropped on the NPC) keeps what is in the window: Trade::Start leaves the items in the trade
        // slots. A trade open with someone else gives its coin and items back first.
        let open_with = self.cl(id).and_then(|c| c.trade.with);
        if open_with != Some(to) {
            if open_with.is_some() {
                self.trade_cancel_for(id, true).await;
            }
            let Some(c) = self.cl(id) else { return };
            c.trade = TradeState {
                with: Some(to),
                phase: TradePhase::Trading,
                ..Default::default()
            };
        }
        // Trade::Start(to_mob_id): the NPC's own trade is with the asker from now on, after the trade too
        if let Some(n) = self.entity.npcs.get_mut(&to) {
            n.trade_with = Some(id);
        }
        let Some(c) = self.cl(id) else { return };
        // TradeRequest_Struct {to_mob_id, from_mob_id}: the ack goes back the other way round, to the
        // asker from the NPC. (Sent as the request was, a RoF2 client does not open its give window.)
        let mut b = from.to_le_bytes().to_vec();
        b.extend(u32::from(to).to_le_bytes());
        c.queue(OP_TradeRequestAck, b);
    }

    /// Handle_OP_MoveCoin / `Client::OPMoveCoin`: MoveCoin_Struct {from_slot, to_slot, cointype1,
    /// cointype2, amount}; slots -1 destroy, 0 cursor, 1 inventory, 2 bank, 3 trade window (or the parcel
    /// window with no trade partner), 4 shared bank (platinum only; with `Character:SharedBankPlat` it is the
    /// account's, without the rule the player is warned that it is destroyed). The RoF2 client takes coin onto
    /// the cursor first (1 -> 0) and drops it on the NPC from there (0 -> 3).
    pub async fn handle_move_coin(&mut self, id: u16, d: &[u8]) {
        if d.len() != 20 {
            log!(
                Error,
                "Wrong size on OP_MoveCoin. Got: [{}], Expected: [20]",
                d.len()
            );
            return;
        }
        let w = |i: usize| i32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        let (from, to, t1, t2, amount) = (w(0), w(4), w(8) as usize, w(12) as usize, w(16));
        // a malicious packet; a coin type is 0 copper .. 3 platinum
        if amount < 0 || t1 > 3 || t2 > 3 {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let trader = c.trade.with;
        // no trade partner: the coin goes to the parcel window
        if trader.is_none() && to == 3 {
            self.parcel_move_coin(id, from, to, t1, t2, amount);
            self.save_coin(id).await;
            return;
        }
        if (from == 2 || to == 2 || from == 4 || to == 4)
            && !self
                .closest_banker(id)
                .is_some_and(|(_, dist)| dist <= crate::inventory::USE_NPC_RANGE2)
        {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        // the source: the cursor, the purse or the bank (the trade window cannot give coin back)
        let Some(have) = coin_get(&c.pp, from, t1) else {
            return;
        };
        // "don't allow them to go into negatives", and the conversion between coin types
        let value = [1u64, 10, 100, 1000];
        let take = u64::try_from(have).unwrap_or(0).min(amount as u64);
        let add = take * value[t1] / value[t2];
        let take = add * value[t2] / value[t1];
        // the destination has to take all of it, else nothing moves (-1 destroys, as the client asked)
        if to != -1 {
            let held = match to {
                3 if trader.is_some() => Some(i64::from(c.trade.coin[t2])),
                _ => coin_get(&c.pp, to, t2).map(i64::from),
            };
            if held.is_none_or(|h| i128::from(h) + i128::from(add) > i128::from(i32::MAX)) {
                c.send_money_update();
                return;
            }
        }
        coin_set(&mut c.pp, from, t1, have - take as i32);
        let (cid, account) = (c.character_id, c.account_id);
        match to {
            0..=2 | 4 => {
                if let Some(cur) = coin_get(&c.pp, to, t2)
                    && let Some(sum) = cur.checked_add(add as i32)
                    && add as i32 >= 0
                {
                    coin_set(&mut c.pp, to, t2, sum);
                }
            }
            3 if trader.is_some() => {
                if let Some(sum) = c.trade.coin[t2].checked_add(add as u32) {
                    c.trade.coin[t2] = sum;
                }
                self.trade_coin_added(id, t2, add as u32);
            }
            _ => {}
        }
        // the shared bank: with Character:SharedBankPlat the account's platinum changes by what left or came
        // (only when the move had a destination, as upstream); without the rule the player is warned
        let mut saved = false;
        let has_bucket =
            matches!(to, 0..=2) || (to == 3 && trader.is_some()) || (to == 4 && t2 == 3);
        if has_bucket && (from == 4 || to == 4) {
            if self.rules.b("Character:SharedBankPlat") {
                let change = match (from == 4, to == 4) {
                    (true, true) => 0,
                    (true, false) => -(take as i64),
                    _ => add as i64,
                };
                if change != 0 {
                    // the purse and the shared platinum change in one transaction
                    let pp = self.cl(id).map(|c| std::sync::Arc::new(*c.pp));
                    if let Some(pp) = pp {
                        // one id for every run of this move
                        let move_id = rand::random();
                        self.writer
                            .submit(cid, move |db| {
                                let mut pp = Box::new(*pp);
                                async move {
                                    db.save_character_currency_and_shared_platinum(
                                        cid, &mut pp, account, change, move_id,
                                    )
                                    .await
                                }
                            })
                            .await;
                        saved = true;
                    }
                }
            } else {
                const WARNING: &str = "SHARED BANK IS DISABLED AND YOUR PLATINUM WILL BE DESTROYED IF YOU PUT IT HERE!";
                if let Some(c) = self.cl(id) {
                    c.message(
                        crate::inventory::chat_color::RED,
                        &format!("::: WARNING! ::: {WARNING}"),
                    );
                }
                self.send_popup(
                    id,
                    "Shared Bank Warning",
                    &format!("<c \"#F62217\">::: WARNING! :::<br>{WARNING}</c>"),
                );
            }
        }
        // client_process.cpp:1609: OPMoveCoin ends with `SaveCurrency()` and sends no OP_MoneyUpdate (the client
        // moved the coin itself). The differential run (DIFF_DEATH.md) saw the extra packet from this zone only.
        if !saved {
            self.save_coin(id).await;
        }
    }

    /// Client::SaveCurrency: part of the held transaction when there is one (written on its own it would
    /// land before the items, and a later held row would override it)
    pub(crate) async fn save_coin(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, pp, items) = (c.character_id, c.saved_pp(), c.items.loaded);
        if items && self.saves_held(cid) {
            self.hold_coin(id);
        } else {
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }

    /// Handle_OP_TradeAcceptClick for an NPC: OP_FinishTrade, then FinishTrade(npc).
    pub async fn handle_trade_accept_click(&mut self, id: u16, d: &[u8]) {
        let Some(c) = self.cl(id) else { return };
        let Some(npc) = c.trade.with else { return };
        if self.entity.clients.contains_key(&npc) {
            self.trade_accept_clients(id, npc, d).await;
            return;
        }
        // a bot of the client: the state is `TradeAccepted` (client_packet.cpp:15431), OP_FinishTrade, then
        // Bot::FinishTrade, then Trade::Reset
        if self.entity.npcs.get(&npc).is_some_and(|n| n.bot.is_some()) {
            if let Some(c) = self.cl(id) {
                c.trade.phase = TradePhase::Accepted;
                c.queue(OP_FinishTrade, vec![]);
            }
            self.bot_finish_trade(npc, id, crate::bot::trade::BotTradeType::ClientNormal, -1)
                .await;
            // what the bot did not take goes back: coin (upstream's Trade::Reset drops it) and an item whose
            // row did not save
            let left = self.cl(id).is_some_and(|c| {
                c.trade.coin != [0; 4]
                    || (invslot::TRADE_BEGIN..=invslot::TRADE_END)
                        .any(|s| c.items.inv.get(s).is_some())
            });
            if left {
                self.trade_cancel_for(id, false).await;
            }
            if let Some(c) = self.cl(id) {
                c.trade = TradeState::default();
            }
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let coin = c.trade.coin;
        c.trade = TradeState::default();
        c.queue(OP_FinishTrade, vec![]);
        let cid = c.character_id;
        // what the NPC takes and what it pays are one transaction: a lost write keeps both as they were
        self.hold_pay(cid);
        // the saved cursor counted the window's coin until now
        if coin != [0; 4] {
            self.save_coin(id).await;
        }
        self.npc_hand_in(id, npc, coin).await;
        self.commit_pay(cid).await;
    }

    /// FinishTrade(npc), inside the transaction `handle_trade_accept_click` holds open
    async fn npc_hand_in(&mut self, id: u16, npc: u16, coin: [u32; 4]) {
        // take ownership of all trade slot items; the instances wait in `handin_items` for the
        // hand-in to give back what the NPC does not use
        let mut items = vec![];
        let mut insts = vec![];
        let npc_type = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        for slot in invslot::TRADE_BEGIN..=TRADE_NPC_END {
            let Some(c) = self.cl(id) else { return };
            let n = (slot - invslot::TRADE_BEGIN) as u8;
            if let Some(mut inst) = c.items.inv.pop_item(slot) {
                self.handin_note(&mut inst, npc_type);
                items.push(Some(crate::item_scripts::item_info(&inst)));
                insts.push((n, inst));
                self.inv_save(id, Save::Clear(slot)).await;
            } else {
                items.push(None);
            }
        }
        if !self.entity.npcs.contains_key(&npc) {
            return;
        }
        let mut trade = TradeData {
            items,
            copper: coin[0],
            silver: coin[1],
            gold: coin[2],
            platinum: coin[3],
        };
        self.update_tasks_on_deliver(id, npc, &mut trade, &mut insts)
            .await;
        self.pet_takes_items(id, npc, &mut trade, &mut insts);
        // trading.cpp:605: the NPC turns to who handed it something, unless dead (appearance 3)
        if self
            .entity
            .npcs
            .get(&npc)
            .is_some_and(|n| n.appearance != 3)
        {
            self.quest_mob_op(npc, eq_quest_lua::MobOp::FaceTarget(Some(id as _)));
        }
        // CheckAggro: an NPC in combat does not take the hand-in either (it never got here)
        let given: Vec<crate::player_events_more::HandinItem> = insts
            .iter()
            .map(|(n, i)| crate::player_events_more::HandinItem::new(*n, i))
            .collect();
        self.handin_items.insert(id, insts);
        // trading.cpp:620: coin given before the event (a deliver step's reward and what its events gave) is not a
        // return of this hand-in's, so it is paid out before the note is cleared
        self.quest_flush().await;
        let now = self.handin_client(id);
        self.handin_money_noted.remove(&now);
        self.handin_items_noted.retain(|(c, _)| *c != now);
        if self.quests.is_some() {
            // EVENT_TRADE, then the catch-all ReturnHandinItems (both in the quest engine)
            let handed = trade.clone();
            self.quest_event_trade(npc, now, trade);
            // a dead script thread answers nothing: without this the hand-in would be dropped
            if self.quests.as_ref().is_some_and(|q| q.dead()) {
                let now = self.handin_client(id);
                self.trade_return_all(npc, now, &handed);
            }
        } else if self.rules.b("Items:AlwaysReturnHandins") {
            // no quest engine: nothing has EVENT_TRADE, so the whole hand-in goes back
            self.trade_return_all(npc, now, &trade);
        }
        self.quest_flush().await;
        // what the hand-in kept is gone; what is not left was given back
        let id = self.handin_client(id);
        self.handin_moved.clear();
        let mut kept = Vec::new();
        for (slot, inst) in self.handin_items.remove(&id).unwrap_or_default() {
            kept.push(slot);
            self.give_back_contents(id, inst).await;
        }
        let returned: Vec<u8> = given
            .iter()
            .map(|h| h.slot)
            .filter(|s| !kept.contains(s))
            .collect();
        let back = self.handin_coin_back.remove(&id).unwrap_or([0; 4]);
        self.pe_handin(id, npc, &given, &returned, coin, back);
    }

    /// Unlike the C++, what was in a container that an NPC used up is given back: to the inventory, else the
    /// cursor. Augments go with their item, as in the C++.
    pub(crate) async fn give_back_contents(&mut self, id: u16, inst: ItemInstance) {
        if !inst.is_class_bag() {
            return;
        }
        for content in inst.contents.into_values() {
            let Some(content) = self.handin_take(content) else {
                continue;
            };
            let Some(c) = self.cl(id) else { return };
            let slot = c.items.inv.find_empty_slot_for_trade_item(
                &content,
                invslot::GENERAL_BEGIN,
                crate::inventory_profile::invbag::SLOT_BEGIN as u8,
            );
            self.put_item_in_inventory(id, slot, content, true).await;
        }
    }

    /// A handed-in item and what is in it: what `handin_take` lets out again. Each gets a serial number of its
    /// own first, so no two entries are the same one.
    pub(crate) fn handin_note(&mut self, inst: &mut ItemInstance, npc_type: u32) {
        inst.serial_number = self.items.serials.next_serial();
        let n = if inst.is_stackable() {
            i32::from(inst.charges.max(1))
        } else {
            1
        };
        self.handin_left.insert(inst.serial_number, (n, npc_type));
        for content in inst.contents.values_mut() {
            self.handin_note(content, npc_type);
        }
    }

    /// A handed-in item on its way back to a player (the hand-in's return, the contents of a used-up bag, or a
    /// script's PushItemOnCursor / PutItemInInventory): no more of it than was handed in, None when all of it
    /// has gone back. It gets a new serial number. An item that was not handed in passes unchanged. The C++ has
    /// no such limit, so a script that pushes what it did not claim doubles it there.
    pub(crate) fn handin_take(&mut self, inst: ItemInstance) -> Option<ItemInstance> {
        self.handin_draw(inst, false)
    }

    /// `handin_take` for what a script pushes: says in the log what the limit dropped or shortened.
    pub(crate) fn handin_take_pushed(&mut self, inst: ItemInstance) -> Option<ItemInstance> {
        self.handin_draw(inst, true)
    }

    /// Whether the item, or something in it, is one that was handed in.
    pub(crate) fn handin_holds(&self, inst: &ItemInstance) -> bool {
        self.handin_left.contains_key(&inst.serial_number)
            || inst.contents.values().any(|c| self.handin_holds(c))
    }

    fn handin_draw(&mut self, mut inst: ItemInstance, pushed: bool) -> Option<ItemInstance> {
        if let Some((left, npc_type)) = self.handin_left.get_mut(&inst.serial_number) {
            let asked = i32::from(inst.charges.max(1));
            let given = if inst.is_stackable() {
                asked.min(*left)
            } else {
                i32::from(*left > 0)
            };
            let wanted = if inst.is_stackable() { asked } else { 1 };
            if pushed && given < wanted {
                let item = inst.item.ID;
                crate::log!(
                    Quests,
                    "hand-in limit: NPC {npc_type} item {item} asked {wanted} given {given}"
                );
            }
            if *left == 0 {
                return None;
            }
            let n = if inst.is_stackable() {
                let n = i32::from(inst.charges.max(1)).min(*left);
                inst.charges = inst.charges.min(n as i16);
                n
            } else {
                1
            };
            *left -= n;
            inst.serial_number = self.items.serials.next_serial();
        }
        inst.contents = std::mem::take(&mut inst.contents)
            .into_iter()
            .filter_map(|(i, c)| Some((i, self.handin_draw(c, pushed)?)))
            .collect();
        Some(inst)
    }

    /// A client with a hand-in in progress has a new entity id: what is kept for it moves there.
    pub(crate) fn handin_rekey(&mut self, old: u16, new: u16) {
        let Some(items) = self.handin_items.remove(&old) else {
            return;
        };
        self.handin_items.insert(new, items);
        if let Some(c) = self.handin_coin_back.remove(&old) {
            self.handin_coin_back.insert(new, c);
        }
        if self.handin_money_noted.remove(&old) {
            self.handin_money_noted.insert(new);
        }
        self.handin_items_noted = std::mem::take(&mut self.handin_items_noted)
            .into_iter()
            .map(|(c, item)| (if c == old { new } else { c }, item))
            .collect();
        self.handin_moved.insert(old, new);
    }

    /// The entity id a hand-in's client has now.
    pub(crate) fn handin_client(&self, mut id: u16) -> u16 {
        while let Some(&new) = self.handin_moved.get(&id) {
            id = new;
        }
        id
    }

    /// FinishTrade to a client's or a charmed pet without EVENT_TRADE: the pet equips what
    /// `NPC::CanPetTakeItem` allows, a bag's contents one by one; the rest goes back with the hand-in.
    /// Unlike the C++, a bag whose contents the pet refuses is kept (the C++ gives the bag and loses them).
    fn pet_takes_items(
        &mut self,
        owner: u16,
        npc: u16,
        trade: &mut TradeData,
        insts: &mut Vec<(u8, ItemInstance)>,
    ) {
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let is_pet = n
            .pet
            .as_ref()
            .is_some_and(|p| !p.owner_npc || p.pet_type == crate::pets::pet_type::CHARMED);
        if !is_pet {
            return;
        }
        if let Some(q) = self.quests.as_ref() {
            let type_id = n.npc_type.npc_id;
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            self.snap_add(&mut snap, u32::from(owner));
            if q.npc_has_trade(type_id, snap) {
                return;
            }
        }
        let no_drop_ok = self.rules.b("Pets:CanTakeNoDrop");
        let mut said: Vec<&str> = vec![];
        let mut can_take = |inst: &ItemInstance| {
            let it = &inst.item;
            // IsPetUsable (its misc test compares ItemClass with ItemTypeMisc, 11, as the C++ does)
            let usable = it.ItemClass == crate::item_data::item::ITEM_CLASS_BAG
                || (it.ItemClass == 11 && it.Slots != 0)
                || matches!(it.ItemType, 0..=4 | 8 | 10 | 29 | 45);
            let refusal = if inst.attuned {
                "I cannot equip attuned items, master."
            } else if !(no_drop_ok || it.NoDrop != 0 || it.NoRent == 0) {
                "I cannot equip no-drop items, master."
            } else if it.QuestItemFlag != 0 {
                "I cannot equip quest items, master."
            } else if !usable {
                "I cannot equip that item, master."
            } else {
                return true;
            };
            said.push(refusal);
            false
        };
        let mut given: Vec<ItemInstance> = vec![];
        let mut i = 0;
        while i < insts.len() {
            let inst = &mut insts[i].1;
            if !can_take(inst) {
                i += 1;
                continue;
            }
            if inst.is_class_bag() && inst.item.BagSlots > 0 {
                let mut keep_bag = false;
                let slots: Vec<u8> = inst.contents.keys().copied().collect();
                for b in slots.into_iter().filter(|&b| b < inst.item.BagSlots) {
                    if can_take(&inst.contents[&b]) {
                        given.extend(inst.contents.remove(&b));
                    } else {
                        keep_bag = true;
                    }
                }
                if keep_bag {
                    i += 1;
                    continue;
                }
            }
            let (slot, inst) = insts.remove(i);
            trade.items[usize::from(slot)] = None;
            given.push(inst);
        }
        let name = String::from_utf8_lossy(&self.clean_name(npc)).to_string();
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            for m in said {
                c.message(crate::pets::PET_RESPONSE, &format!("{name} says '{m}'"));
            }
        }
        for inst in given {
            let augs: [u32; 6] = std::array::from_fn(|a| {
                if inst.is_class_common() {
                    inst.contents.get(&(a as u8)).map_or(0, |x| x.id())
                } else {
                    0
                }
            });
            let Some(n) = self.entity.npcs.get_mut(&npc) else {
                return;
            };
            crate::loot::npc_add_item(n, &inst.item, inst.charges.max(0) as u16, true, augs);
            let slot = n.loot_items.last().map_or(-1, |l| l.equip_slot);
            let owned = n.pet.is_some();
            let w = pet_wear_change(npc, &inst.item, slot, owned);
            self.entity
                .queue_clients(Some(npc), false, eq_rof2::ops::OP_WearChange, &w);
            self.npc_update_light(npc);
        }
    }

    /// `ClientTaskState::UpdateTasksOnDeliver` (before EVENT_TRADE): the coin counts for the GiveCash
    /// activities, each item for the Deliver ones. An NPC without EVENT_TRADE keeps what a task took
    /// (`RemoveTaskDeliveredItems`); a quest NPC still sees the whole hand-in, each item with what a task
    /// took of it (`SetTaskDeliveredCount`).
    async fn update_tasks_on_deliver(
        &mut self,
        id: u16,
        npc: u16,
        trade: &mut TradeData,
        insts: &mut Vec<(u8, ItemInstance)>,
    ) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let cash = trade.copper + trade.silver * 10 + trade.gold * 100 + trade.platinum * 1000;
        if cash != 0 {
            self.update_tasks_on_npc(id, npc, TaskActivityType::GiveCash, 0, cash as i32)
                .await;
        }
        let mut taken = vec![];
        for (n, it) in trade.items.iter().enumerate() {
            let Some(it) = it else { continue };
            let count = if it.stackable { it.charges } else { 1 };
            let d = self
                .update_tasks_on_npc(id, npc, TaskActivityType::Deliver, it.id, count)
                .await;
            if d > 0 {
                taken.push((n, d, count));
            }
        }
        if taken.is_empty() {
            return;
        }
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let type_id = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        self.snap_add(&mut snap, u32::from(id));
        if q.npc_has_trade(type_id, snap) {
            for (n, d, _) in taken {
                if let Some(ext) = trade.items[n].as_mut().and_then(|i| i.ext.as_mut()) {
                    ext.task_delivered_count = d;
                }
                if let Some((_, inst)) = insts.iter_mut().find(|(s, _)| usize::from(*s) == n) {
                    inst.task_delivered_count = d;
                }
            }
            return;
        }
        for (n, d, count) in taken {
            if d >= count {
                trade.items[n] = None;
                if let Some(at) = insts.iter().position(|(s, _)| usize::from(*s) == n) {
                    let (_, inst) = insts.remove(at);
                    self.give_back_contents(id, inst).await;
                }
            } else if let Some(it) = trade.items[n].as_mut() {
                it.charges -= d;
                if let Some((_, inst)) = insts.iter_mut().find(|(s, _)| usize::from(*s) == n) {
                    inst.charges -= d as i16;
                }
            }
        }
    }

    /// ReturnHandinItems for a hand-in no script saw: every item and the coin, and the NPC says so.
    fn trade_return_all(&mut self, npc: u16, id: u16, trade: &TradeData) {
        let items: Vec<(u8, Option<i32>)> = trade
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| i.is_some())
            .map(|(n, _)| (n as u8, None))
            .collect();
        let any_coin = trade.copper > 0 || trade.silver > 0 || trade.gold > 0 || trade.platinum > 0;
        if items.is_empty() && !any_coin {
            return;
        }
        let has_items = !items.is_empty();
        self.quest_pending
            .push(crate::quest::Action::Do(HostAction::ReturnHandin {
                npc: u32::from(npc),
                client: u32::from(id),
                items,
                copper: trade.copper,
                silver: trade.silver,
                gold: trade.gold,
                platinum: trade.platinum,
            }));
        // coin alone: handin_return says it, if it pays
        if has_items {
            self.say_no_need(npc, id);
        }
    }

    fn say_no_need(&mut self, npc: u16, id: u16) {
        let name = self.mob_clean_name(id);
        // Mob::Say (mob.cpp:5027): a dialogue window with Chat:QuestDialogueUsesDialogueWindow
        self.quest_apply(vec![crate::quest::Action::Say(
            u32::from(npc),
            format!("I have no need for this {name}, you can have it back."),
        )]);
    }

    /// `HostAction::ReturnHandin`: the kept trade slot items onto the cursor (a stackable one
    /// with the count the hand-in left, `charges`) and the coin into the purse, unless the note says
    /// coin was already given (`NPC::ReturnHandinItems`, npc.cpp). The script thread says the NPC's line
    /// when items go back; for coin alone it is said here, once the coin is paid.
    // shortcut: a multi-quest NPC's bucket (eq-quest-lua) has already dropped coin the note keeps back here
    pub(crate) async fn handin_return(
        &mut self,
        npc: u16,
        client: u16,
        items: Vec<(u8, Option<i32>)>,
        coin: crate::loot::Coin,
    ) {
        let client = self.handin_client(client);
        let coin_alone = items.is_empty();
        // NPC::ReturnHandinItems (npc.cpp): one of them already given back means no item goes back
        // shortcut: the NPC's line was already said by the script thread
        let given_back = self.handin_items.get(&client).is_some_and(|kept| {
            kept.iter().any(|(slot, inst)| {
                items.iter().any(|(s, _)| s == slot)
                    && self.handin_items_noted.contains(&(client, inst.id()))
            })
        });
        for (slot, charges) in items.into_iter().filter(|_| !given_back) {
            let Some(kept) = self.handin_items.get_mut(&client) else {
                break;
            };
            let Some(pos) = kept.iter().position(|(s, _)| *s == slot) else {
                continue;
            };
            let (_, mut inst) = kept.remove(pos);
            if let Some(ch) = charges {
                inst.charges = ch as i16;
            }
            if let Some(inst) = self.handin_take(inst) {
                self.push_item_on_cursor(client, inst, true).await;
            }
        }
        if (coin.copper > 0 || coin.silver > 0 || coin.gold > 0 || coin.platinum > 0)
            && !self.handin_money_noted.contains(&client)
        {
            let b = self.handin_coin_back.entry(client).or_default();
            b[0] += coin.copper;
            b[1] += coin.silver;
            b[2] += coin.gold;
            b[3] += coin.platinum;
            self.add_money_to_pp(client, coin).await;
            if coin_alone {
                self.say_no_need(npc, client);
            }
        }
    }

    /// Handle_OP_CancelTrade: CancelTrade_Struct {fromid, action} back to the client, and the
    /// items and coin return to the inventory.
    pub async fn handle_cancel_trade(&mut self, id: u16, d: &[u8]) {
        let with = self.cl(id).and_then(|c| c.trade.with);
        if with.is_some_and(|w| self.entity.clients.contains_key(&w)) && d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_CancelTrade, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        let had_trade = with.is_some();
        let action = if d.len() == 8 {
            u32::from_le_bytes([d[4], d[5], d[6], d[7]])
        } else {
            0
        };
        self.trade_cancel_action = action;
        self.trade_cancel_for(id, true).await;
        self.trade_cancel_action = 0;
        // The answer to a cancel of the partner's: in the C++ this side's trade is still open when it arrives,
        // so the cancel is forwarded to the canceller, who is told once more (and its windows are closed below
        // for this side too).
        if !had_trade {
            let owed = self
                .cl(id)
                .and_then(|c| c.trade_cancel_echo.take())
                .filter(|(x, _)| {
                    self.entity
                        .clients
                        .get(x)
                        .is_some_and(|o| o.trade.with.is_none())
                });
            if let Some((x, _)) = owed {
                let mut b = u32::from(x).to_le_bytes().to_vec();
                b.extend(action.to_le_bytes());
                if let Some(o) = self.cl(x) {
                    o.queue(OP_CancelTrade, b);
                }
            }
        }
        if self.rules.b("Parcel:EnableParcelMerchants") {
            self.do_parcel_cancel(id).await;
            if let Some(c) = self.cl(id) {
                c.parcel.engaged = false;
            }
        }
        // end_trade1 / end_trade2: whoever sends OP_CancelTrade (the canceller, and the partner whose
        // client answers the forwarded cancel with its own) is told to close its window. Without them
        // the RoF2 client keeps a trade open on its side: it then answers every later request with
        // OP_TradeBusy, and its own drops are ignored.
        if let Some(c) = self.cl(id) {
            c.queue(OP_FinishWindow, vec![]);
            c.queue(OP_FinishWindow2, vec![]);
        }
    }

    /// A player dies in a trade: both sides are returned as `Client::OnDisconnect` does, and the partner is told with an
    /// `OP_CancelTrade` as well. (Upstream has no trade handling in `Death`; the return is a guard and the notice
    /// keeps the partner's window from staying open on a trade the server forgot.)
    pub(crate) async fn trade_cancel_for_death(&mut self, id: u16) {
        let partner = self.cl(id).and_then(|c| c.trade.with);
        match partner.filter(|p| self.entity.clients.contains_key(p)) {
            Some(p) => self.trade_cancel_clients(id, p, true).await,
            None => self.trade_cancel_for(id, false).await,
        }
    }

    /// Cancel an open NPC trade: the coin and items return to the player. Also for a player who
    /// disconnects, zones or dies with the window open (the coin would otherwise be gone for good).
    pub(crate) async fn trade_cancel_for(&mut self, id: u16, notify: bool) {
        let Some(c) = self.cl(id) else { return };
        let Some(npc) = c.trade.with else { return };
        if self.entity.clients.contains_key(&npc) {
            self.trade_cancel_clients(id, npc, notify).await;
            return;
        }
        let action = self.trade_cancel_action;
        let Some(c) = self.cl(id) else { return };
        let coin = c.trade.coin;
        c.trade = TradeState::default();
        refund_coin(&mut c.pp, coin);
        if notify {
            // the client's own packet with the NPC as the sender (0 where the server cancels)
            let mut b = u32::from(npc).to_le_bytes().to_vec();
            b.extend(action.to_le_bytes());
            c.queue(OP_CancelTrade, b);
        }
        // `FinishTrade(this)` is `AddMoneyToPP(trade cp.., true)` (trading.cpp:330, client_packet.cpp:4341): the client is
        // sent its purse after the cancel, coin or not
        send_purse(c);
        self.save_coin(id).await;
        self.trade_return_items(id).await;
    }

    /// The NPC left the zone mid-trade (called from `clear_combat_target`): FinishTrade(this) and
    /// Reset for the client's side. The items go back at the next `quest_flush` (they need the database).
    pub(crate) fn trade_npc_removed(&mut self, npc: u16) {
        for c in self.entity.clients.values_mut() {
            if c.trade.with != Some(npc) {
                continue;
            }
            let coin = c.trade.coin;
            refund_coin(&mut c.pp, coin);
            c.trade = TradeState {
                return_items: true,
                ..Default::default()
            };
            let mut b = u32::from(npc).to_le_bytes().to_vec();
            b.extend(0u32.to_le_bytes());
            c.queue(OP_CancelTrade, b);
            send_purse(c);
        }
    }

    /// `Mob::~Mob` (mob.cpp:565-571): the client the NPC last opened a give window with (`trade->With()`) gets
    /// `FinishTrade(itself)` and a reset; with no trade open that is `AddMoneyToPP(0, 0, 0, 0, true)`, an OP_MoneyUpdate.
    /// (A trade still open with this NPC is `trade_npc_removed`'s.)
    /// Fixed vs C++: a trade open with someone else is left alone (the C++ gives the client's side back and resets
    /// it under the partner).
    pub(crate) fn trade_partner_npc_gone(&mut self, npc: u16) {
        let Some(cid) = self.entity.npcs.get(&npc).and_then(|n| n.trade_with) else {
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&cid)
            && c.trade.with.is_none()
        {
            send_purse(c);
        }
    }

    /// Trade slot items back into the inventory for every client whose trade was cut short.
    pub(crate) async fn trade_flush_returns(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter_mut()
            .filter_map(|(id, c)| std::mem::take(&mut c.trade.return_items).then_some(*id))
            .collect();
        for id in ids {
            self.trade_return_items(id).await;
            // FinishTrade's AddMoneyToPP saves the coin that came back (trade_npc_removed)
            self.save_coin(id).await;
        }
    }

    /// Client::ResetTrade's item half: each trade slot back to a free slot, the cursor when there is none.
    /// Fixed vs C++: Client::DropInst (no room: the item dropped on the ground as an object, a NODROP item
    /// deleted) is not copied; the cursor keeps the item, so nothing the player owned is lost.
    pub(crate) async fn trade_return_items(&mut self, id: u16) {
        for slot in invslot::TRADE_BEGIN..=invslot::TRADE_END {
            let Some(c) = self.cl(id) else { return };
            let Some(inst) = c.items.inv.pop_item(slot) else {
                continue;
            };
            let is_arrow = inst.item.ItemType == crate::item_data::item::ITEM_TYPE_ARROW;
            let free =
                c.items
                    .inv
                    .find_free_slot(inst.is_class_bag(), true, inst.item.Size, is_arrow);
            self.return_trade_item(id, slot, free, inst, true).await;
        }
    }

    /// The item popped from trade slot `from` goes to `to`: its new row and the slot's clear are one
    /// transaction, so a crash leaves it in one of the two.
    pub(crate) async fn return_trade_item(
        &mut self,
        id: u16,
        from: i16,
        to: i16,
        inst: ItemInstance,
        client_update: bool,
    ) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        // this can run inside a hand-in's transaction (another player's return): that one is set aside, not dropped
        let outer = (
            std::mem::take(&mut self.items.tx_ops),
            self.items.tx_open,
            self.items.tx_only,
        );
        self.hold_inventory_saves();
        // ResetTrade / FinishTrade(this) show each item where it went (`SendItemPacket`, trading.cpp:309)
        self.put_item_in_inventory(id, to, inst, client_update)
            .await;
        self.inv_save(id, Save::Clear(from)).await;
        let ops = self.take_held_saves(true);
        self.submit_held_saves(cid, ops).await;
        (self.items.tx_ops, self.items.tx_open, self.items.tx_only) = outer;
    }
}

impl crate::client::Client {
    /// The profile as it is saved: coin in a trade window is its owner's until it changes hands, so it is
    /// written as coin on their cursor (the purse is saved without it, as upstream).
    pub(crate) fn saved_pp(&self) -> Box<crate::structs::emu::PlayerProfile_Struct> {
        let mut pp = self.pp.clone();
        park_coin(&mut pp, self.trade.coin);
        pp
    }

    /// The purse, as the columns copper, silver, gold, platinum.
    pub(crate) fn purse(&self) -> [i32; 4] {
        let pp = &self.pp;
        [pp.copper, pp.silver, pp.gold, pp.platinum]
    }
}

/// The window's coin onto the cursor of a profile about to be saved.
pub(crate) fn park_coin(pp: &mut crate::structs::emu::PlayerProfile_Struct, coin: [u32; 4]) {
    pp.copper_cursor = pp.copper_cursor.saturating_add_unsigned(coin[0]);
    pp.silver_cursor = pp.silver_cursor.saturating_add_unsigned(coin[1]);
    pp.gold_cursor = pp.gold_cursor.saturating_add_unsigned(coin[2]);
    pp.platinum_cursor = pp.platinum_cursor.saturating_add_unsigned(coin[3]);
}

/// The window's coin back into the purse, which holds no more than `i32::MAX` of a type.
fn refund_coin(pp: &mut crate::structs::emu::PlayerProfile_Struct, coin: [u32; 4]) {
    pp.copper = pp.copper.saturating_add_unsigned(coin[0]);
    pp.silver = pp.silver.saturating_add_unsigned(coin[1]);
    pp.gold = pp.gold.saturating_add_unsigned(coin[2]);
    pp.platinum = pp.platinum.saturating_add_unsigned(coin[3]);
}

/// (For a pet: `owned` is the `GetOwner()` of the secondary slot test; an NPC's own dual wield roll is not made.)
/// The `OP_WearChange` of `NPC::AddLootDrop(.., wear_change = true)` (loot.cpp:326-333, 436-505) for an item worn in
/// inventory slot `slot` (-1: not worn): the material is the item's model number (`IDFile` after the two letters) when it
/// has no material or goes in a hand, else its material; no tint, no hero forge model. The packet goes out even when no
/// texture slot fits (a bag, a ring): then it is the zero struct (slot 0, material 0).
pub(crate) fn pet_wear_change(
    npc: u16,
    item: &crate::item_data::ItemData,
    slot: i16,
    owned: bool,
) -> Vec<u8> {
    // ItemData::IsType1HWeapon: 1H slashing (0), 1H piercing (2), 1H blunt (3), martial (45)
    let one_hand = matches!(item.ItemType, 0 | 2 | 3 | 45);
    // textures: 0 head, 1 chest, 2 arms, 3 wrist, 4 hands, 5 legs, 6 feet, 7 primary, 8 secondary
    let texture = match slot {
        13 => Some(7),
        14 if (owned || item.Damage == 0)
            && (one_hand || item.ItemType == 8 || item.ItemType == 29) =>
        {
            Some(8)
        }
        2 => Some(0),
        17 => Some(1),
        7 => Some(2),
        9 | 10 => Some(3),
        12 => Some(4),
        18 => Some(5),
        19 => Some(6),
        _ => None,
    };
    let mut w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::zeroed();
    w.spawn_id = npc;
    if let Some(t) = texture {
        let hands = item.Slots & ((1 << 13) | (1 << 14)) != 0;
        w.material = if item.Material == 0 || hands {
            let file = crate::pod::cstr(&item.IDFile);
            file.get(2..)
                .and_then(|f| std::str::from_utf8(f).ok())
                .map_or(0, crate::strings::to_unsigned_int)
        } else {
            u32::from(item.Material)
        };
        w.wear_slot_id = t;
    }
    eq_rof2::pod::bytes(&w).to_vec()
}

/// `Client::SendMoneyUpdate` (client.cpp:2975): the purse as it is now.
fn send_purse(c: &mut crate::client::Client) {
    let mut b = vec![];
    for v in [c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper] {
        b.extend(v.to_le_bytes());
    }
    c.queue(eq_rof2::ops::OP_MoneyUpdate, b);
}

/// A coin counter of the profile by `MoveCoin_Struct` slot (0 cursor, 1 purse, 2 bank) and type
/// (0 copper .. 3 platinum).
fn coin_get(pp: &crate::structs::emu::PlayerProfile_Struct, slot: i32, t: usize) -> Option<i32> {
    Some(match (slot, t) {
        (0, 0) => pp.copper_cursor,
        (0, 1) => pp.silver_cursor,
        (0, 2) => pp.gold_cursor,
        (0, 3) => pp.platinum_cursor,
        (1, 0) => pp.copper,
        (1, 1) => pp.silver,
        (1, 2) => pp.gold,
        (1, 3) => pp.platinum,
        (2, 0) => pp.copper_bank,
        (2, 1) => pp.silver_bank,
        (2, 2) => pp.gold_bank,
        (2, 3) => pp.platinum_bank,
        // "there's only platinum here"
        (4, 3) => pp.platinum_shared,
        _ => return None,
    })
}

fn coin_set(pp: &mut crate::structs::emu::PlayerProfile_Struct, slot: i32, t: usize, v: i32) {
    match (slot, t) {
        (0, 0) => pp.copper_cursor = v,
        (0, 1) => pp.silver_cursor = v,
        (0, 2) => pp.gold_cursor = v,
        (0, 3) => pp.platinum_cursor = v,
        (1, 0) => pp.copper = v,
        (1, 1) => pp.silver = v,
        (1, 2) => pp.gold = v,
        (1, 3) => pp.platinum = v,
        (2, 0) => pp.copper_bank = v,
        (2, 1) => pp.silver_bank = v,
        (2, 2) => pp.gold_bank = v,
        (2, 3) => pp.platinum_bank = v,
        (4, 3) => pp.platinum_shared = v,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use eq_rof2::ops::{OP_FinishTrade, OP_TradeRequestAck};

    use crate::client::{Client, ClientState, ConnState};
    use crate::inventory_profile::invslot;
    use crate::item_data::item::ITEM_CLASS_BAG;
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::quest::Quests;
    use crate::trade::TradeState;
    use crate::{Server, itest};

    fn script_dir(script: &str) -> PathBuf {
        // one directory per call: tests with the same script text run in parallel in this process,
        // and a shared directory let one test's remove_dir_all race another's create (the CI flake)
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zz_trade_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("testzone")).unwrap();
        std::fs::write(dir.join("testzone").join("Trade_Tester.lua"), script).unwrap();
        dir
    }

    /// A server with a client (id returned), an NPC type 100 "Trade_Tester" (entity id returned) and
    /// the quest engine over `script`.
    fn setup(script: &str) -> (Server, u16, u16) {
        let (s, c, n, _) = setup_in(script);
        (s, c, n)
    }

    fn setup_in(script: &str) -> (Server, u16, u16, PathBuf) {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Giver".to_vec();
        c.level = 5;
        c.pp.platinum = 10;
        let cid = s.entity.add_client(c);
        let t = NpcType {
            npc_id: 100,
            name: "Trade_Tester".into(),
            max_hp: 100,
            current_hp: 100,
            level: 5,
            ..Default::default()
        };
        let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        npc.id = 500;
        s.entity.npcs.insert(500, npc.into());
        let dir = script_dir(script);
        s.quests = Some(Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            HashMap::new(),
            (1, 0, "Test".into()),
            None,
        ));
        (s, cid, 500, dir)
    }

    fn texts(s: &mut Server, id: u16) -> String {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .outbox
            .iter()
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect::<Vec<_>>()
            .join("|")
    }

    fn item(id: u32) -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn handing_items_and_coin_to_an_npc_raises_event_trade() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.other:Message(15, "got " .. e.trade.item1:GetID() .. " plat " .. e.trade.platinum .. " " .. tostring(e.trade.item2.null))
end"#,
        );
        // OP_TradeRequest: the NPC acks
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, d)| *op == OP_TradeRequestAck
                    && d[..4] == u32::from(cid).to_le_bytes()
                    && d[4..8] == u32::from(nid).to_le_bytes())
        );
        // the client puts an item in trade slot 3000 and 3 platinum in the window
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        let mut coin = vec![];
        for v in [1i32, 3, 3, 3, 3] {
            coin.extend(v.to_le_bytes());
        }
        s.handle_move_coin(cid, &coin).await;
        assert_eq!(
            (
                { s.entity.clients[&cid].pp.platinum },
                s.entity.clients[&cid].trade.coin[3]
            ),
            (7, 3)
        );
        s.handle_trade_accept_click(cid, &[]).await;
        let c = &s.entity.clients[&cid];
        assert!(c.outbox.iter().any(|(op, _)| *op == OP_FinishTrade));
        assert!(
            c.items.inv.get(3000).is_none(),
            "the item left the trade slot"
        );
        assert_eq!(c.trade, TradeState::default());
        assert!(
            texts(&mut s, cid).contains("got 1234 plat 3 true"),
            "{}",
            texts(&mut s, cid)
        );
        // the script used none of it: FinishTrade's ReturnHandinItems gives it all back
        // (Items:AlwaysReturnHandins), the item onto the cursor and the coin into the purse
        let c = &s.entity.clients[&cid];
        assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(1234));
        assert_eq!({ c.pp.platinum }, 10);
        assert!(s.handin_items.is_empty());
        assert!(
            texts(&mut s, cid).contains("I have no need for this Giver, you can have it back."),
            "{}",
            texts(&mut s, cid)
        );
    }

    /// The RoF2 client takes coin onto the cursor (1 -> 0) and drops it on the NPC from there (0 -> 3):
    /// the coin reaches the hand-in, and 5000pp does not come straight back.
    #[tokio::test(flavor = "current_thread")]
    async fn coin_dropped_from_the_cursor_reaches_the_npc() {
        let (mut s, cid, nid) =
            setup("function event_trade(e) e.other:Message(15, 'plat ' .. e.trade.platinum) end");
        s.cl(cid).unwrap().pp.platinum = 5000;
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        let mv = |from: i32, to: i32| -> Vec<u8> {
            [from, to, 3, 3, 5000]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        s.handle_move_coin(cid, &mv(1, 0)).await;
        let c = &s.entity.clients[&cid];
        assert_eq!(({ c.pp.platinum }, { c.pp.platinum_cursor }), (0, 5000));
        // client_process.cpp:1609: OPMoveCoin ends with SaveCurrency(), no OP_MoneyUpdate (the client moved the coin)
        assert!(
            !c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_MoneyUpdate),
            "no money update after a coin move"
        );
        s.handle_move_coin(cid, &mv(0, 3)).await;
        let c = &s.entity.clients[&cid];
        assert_eq!(({ c.pp.platinum_cursor }, c.trade.coin[3]), (0, 5000));
        s.handle_trade_accept_click(cid, &[]).await;
        assert!(
            texts(&mut s, cid).contains("plat 5000"),
            "{}",
            texts(&mut s, cid)
        );
    }

    /// A Deliver task activity advances on a hand-in. A quest NPC (EVENT_TRADE) still sees the item, an
    /// NPC without one keeps it, as UpdateTasksOnDeliver does; what was in a container it keeps is given back.
    /// Before, that was destroyed, the script read a delivered count of 0, and the NPC did not turn to the player.
    #[tokio::test(flavor = "current_thread")]
    async fn a_hand_in_advances_a_deliver_task_step() {
        use crate::tasks::{ActivityInformation, TaskActivityType, TaskInformation, TaskType};
        for (script, kept) in [
            (
                "function event_trade(e) e.other:Message(15, 'delivered ' .. e.trade.item1:GetTaskDeliveredCount()) end",
                false,
            ),
            ("function event_say(e) end", true),
        ] {
            let (mut s, cid, nid) = setup(script);
            s.tasks.tasks.insert(
                7,
                TaskInformation {
                    id: 7,
                    type_: TaskType::Quest,
                    title: "T".into(),
                    activity_count: 1,
                    activities: vec![ActivityInformation {
                        activity_type: TaskActivityType::Deliver,
                        goal_count: 1,
                        item_id_list: "1234".into(),
                        npc_match_list: "100".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            s.accept_task(cid, 7, nid, false).await;
            s.cl(cid).unwrap().position = s.entity.npcs[&nid].position;
            s.cl(cid).unwrap().position[0] += 10.0;
            let mut req = u32::from(nid).to_le_bytes().to_vec();
            req.extend(u32::from(cid).to_le_bytes());
            s.handle_trade_request(cid, &req).await;
            let mut bag = class_bag(1234);
            bag.contents.insert(0, item(555));
            s.cl(cid).unwrap().items.inv.put_item(3000, bag);
            s.handle_trade_accept_click(cid, &[]).await;
            assert!(
                !s.entity.npcs[&nid].mv.commands.is_empty(),
                "the NPC did not turn to the player"
            );
            if !kept {
                let said = texts(&mut s, cid);
                assert!(said.contains("delivered 1"), "{said}");
            }
            let c = &s.entity.clients[&cid];
            let loose = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                .filter(|&slot| c.items.inv.get(slot).is_some_and(|i| i.id() == 555))
                .count();
            assert_eq!(loose, usize::from(kept), "{script}");
            let done = c.tasks.get_task(7).map_or(-1, |t| t.activity[0].done_count);
            let completed = c.tasks.completed_tasks.iter().any(|t| t.task_id == 7);
            assert!(
                done == 1 || completed,
                "the step did not advance ({script})"
            );
            assert_eq!(
                c.items.inv.cursor_item().is_none(),
                kept,
                "item kept? ({script})"
            );
        }
    }

    /// A task's coin reward given while the hand-in runs is Client::AddMoneyToPP, so ReturnHandinItems keeps the coin
    /// handed in (task_client_state.cpp:1081); a reward given before EVENT_TRADE, or after the script's own return, does
    /// not. Before, the coin came back with the reward in every case.
    #[tokio::test(flavor = "current_thread")]
    async fn a_task_reward_during_a_hand_in_keeps_the_coin() {
        use crate::tasks::{ActivityInformation, TaskActivityType, TaskInformation, TaskType};
        let step = "e.other:UpdateTaskActivity(7, 0, 1)";
        let cases = [
            (TaskActivityType::Kill, step.to_string(), 12),
            (
                TaskActivityType::Kill,
                format!("e.self:ReturnHandinItems(e.other) {step}"),
                15,
            ),
            // a deliver step: done before the script runs
            (TaskActivityType::Deliver, String::new(), 15),
        ];
        for (activity_type, body, platinum) in cases {
            let (mut s, cid, nid) = setup(&format!("function event_trade(e) {body} end"));
            s.tasks.tasks.insert(
                7,
                TaskInformation {
                    id: 7,
                    type_: TaskType::Quest,
                    title: "T".into(),
                    cash_reward: 5000,
                    activity_count: 1,
                    activities: vec![ActivityInformation {
                        activity_type,
                        goal_count: 1,
                        item_id_list: "1234".into(),
                        npc_match_list: "100".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            s.accept_task(cid, 7, nid, false).await;
            let mut req = u32::from(nid).to_le_bytes().to_vec();
            req.extend(u32::from(cid).to_le_bytes());
            s.handle_trade_request(cid, &req).await;
            s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
            for (from, to) in [(1u32, 0u32), (0, 3)] {
                let mv: Vec<u8> = [from, to, 3, 3, 3]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                s.handle_move_coin(cid, &mv).await;
            }
            s.handle_trade_accept_click(cid, &[]).await;
            assert_eq!({ s.entity.clients[&cid].pp.platinum }, platinum, "{body}");
        }
    }

    /// Hands `platinum` to the NPC through the trade window.
    async fn hand_platinum(s: &mut Server, cid: u16, nid: u16, platinum: u32) {
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        for (from, to) in [(1u32, 0u32), (0, 3)] {
            let mv: Vec<u8> = [from, to, 3, 3, platinum]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            s.handle_move_coin(cid, &mv).await;
        }
        s.handle_trade_accept_click(cid, &[]).await;
    }

    /// Before, without a script engine the note of the first hand-in's return ate the second one's coin.
    #[tokio::test(flavor = "current_thread")]
    async fn without_a_script_engine_every_hand_in_returns_its_coin() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        s.quests = None;
        for _ in 0..2 {
            hand_platinum(&mut s, cid, nid, 3).await;
            assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        }
    }

    /// Mob::Say (mob.cpp:5027). Before, the line for coin given back stayed in chat with the dialogue window on.
    #[tokio::test(flavor = "current_thread")]
    async fn the_coin_return_line_uses_the_dialogue_window() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        s.rules.set("Chat:QuestDialogueUsesDialogueWindow", "true");
        let c = s.cl(cid).unwrap();
        c.data_loaded = true;
        c.combat.target = Some(nid);
        hand_platinum(&mut s, cid, nid, 3).await;
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        );
    }

    /// `Mob::Say` picks who targets the speaker when it says the line. Before, a line kept queued for a speaker that
    /// left was looked up after the targets were cleared, and nobody got the window.
    #[tokio::test(flavor = "current_thread")]
    async fn a_queued_line_of_a_speaker_that_left_keeps_its_listeners() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        s.rules.set("Chat:QuestDialogueUsesDialogueWindow", "true");
        let c = s.cl(cid).unwrap();
        c.data_loaded = true;
        c.combat.target = Some(nid);
        s.quest_pending
            .push(crate::quest::Action::Say(u32::from(nid), "farewell".into()));
        s.remove_entity(nid, None);
        s.quest_flush().await;
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        );
    }

    /// `NPC::Death` says the lines of EVENT_DEATH and EVENT_DEATH_COMPLETE in that order. Before, a line of the dead
    /// NPC skipped the queue its earlier line waited in.
    #[tokio::test(flavor = "current_thread")]
    async fn the_lines_of_a_dead_npc_keep_their_order() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        let p = s.entity.npcs[&nid].position;
        let say = |id: u16, t: &str| crate::quest::Action::Say(u32::from(id), t.into());
        // a line waiting behind a spawn, then the dying NPC's own
        s.quest_pending.push(say(cid, "alpha"));
        s.quest_pending.push(say(nid, "bravo"));
        s.remove_entity(nid, None);
        s.quest_prox.departed = Some((nid, "Orc".into(), [p[0], p[1], p[2]]));
        s.quest_apply(vec![say(nid, "charlie")]);
        s.quest_prox.departed = None;
        s.quest_flush().await;
        let heard: Vec<&str> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter_map(|(_, b)| {
                ["alpha", "bravo", "charlie"]
                    .into_iter()
                    .find(|w| b.windows(w.len()).any(|x| x == w.as_bytes()))
            })
            .collect();
        assert_eq!(heard, ["alpha", "bravo", "charlie"]);
    }

    /// QuestManager::givecash (questmgr.cpp:1420). Before, a call for no coin cleared the hand-in's note.
    #[tokio::test(flavor = "current_thread")]
    async fn give_cash_of_nothing_leaves_the_note() {
        let (mut s, cid, _nid) = setup("function event_trade(e) end");
        s.handin_money_noted.insert(cid);
        s.quest_pending.push(crate::quest::Action::Do(
            eq_quest_lua::HostAction::GiveCash {
                client: u32::from(cid),
                copper: 0,
                silver: 0,
                gold: 0,
                platinum: 0,
            },
        ));
        s.quest_flush().await;
        assert!(s.handin_money_noted.contains(&cid));
    }

    /// EVENT_TASK_COMPLETE runs at once upstream, so coin its script gives during a hand-in keeps the handed coin; a
    /// script's own return before the step still pays both. Before, the handed coin came back as well.
    #[tokio::test(flavor = "current_thread")]
    async fn coin_from_an_event_raised_in_a_hand_in_keeps_the_handed_coin() {
        use crate::tasks::{ActivityInformation, TaskActivityType, TaskInformation, TaskType};
        let step = "e.other:UpdateTaskActivity(7, 0, 1)";
        for (body, platinum) in [
            (step.to_string(), 9),
            (format!("e.self:ReturnHandinItems(e.other) {step}"), 12),
        ] {
            let (mut s, cid, nid, dir) = setup_in(&format!("function event_trade(e) {body} end"));
            std::fs::write(
                dir.join("testzone").join("player_v0.lua"),
                "function event_task_complete(e) e.self:AddPlatinum(2) end",
            )
            .unwrap();
            s.tasks.tasks.insert(
                7,
                TaskInformation {
                    id: 7,
                    type_: TaskType::Quest,
                    title: "T".into(),
                    activity_count: 1,
                    activities: vec![ActivityInformation {
                        activity_type: TaskActivityType::Kill,
                        goal_count: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
            s.accept_task(cid, 7, nid, false).await;
            hand_platinum(&mut s, cid, nid, 3).await;
            assert_eq!({ s.entity.clients[&cid].pp.platinum }, platinum, "{body}");
        }
    }

    /// A script thread that panics (during EVENT_TRADE, or before the hand-in) gives everything back. Before,
    /// every hand-in from then on lost its items and coin until the zone restarted.
    #[tokio::test(flavor = "current_thread")]
    async fn a_dead_script_thread_returns_the_hand_in() {
        let (mut s, cid, nid, dir) = setup_in("function event_trade(e) die() end");
        s.quests = Some(Quests::start_with(
            vec![dir],
            vec![],
            "testzone",
            0,
            vec![],
            HashMap::new(),
            (1, 0, "Test".into()),
            Some(Arc::new(|lua: &eq_quest_lua::mlua::Lua, _: &_| {
                use eq_quest_lua::mlua;
                let die = lua.create_function(|_, ()| -> mlua::Result<()> { panic!("test") });
                lua.globals().set("die", die.unwrap()).unwrap();
            })),
            None,
            None,
        ));
        for item_id in [1234, 1235] {
            s.cl(cid).unwrap().items.inv.put_item(3000, item(item_id));
            hand_platinum(&mut s, cid, nid, 3).await;
            let c = &s.entity.clients[&cid];
            assert_eq!({ c.pp.platinum }, 10, "{item_id}");
            assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(item_id));
            assert!(c.items.inv.get(3000).is_none() && s.handin_items.is_empty());
            // the next pass looks at its own item
            s.cl(cid)
                .unwrap()
                .items
                .inv
                .pop_item(crate::inventory_profile::invslot::slotCursor);
        }
    }

    /// The script thread can panic serving anything, not only an event: here a reload. Before, the zone did not
    /// notice, and the next hand-in lost its items and coin.
    #[tokio::test(flavor = "current_thread")]
    async fn a_script_thread_lost_in_a_reload_returns_the_next_hand_in() {
        let (mut s, cid, nid, dir) = setup_in("function event_trade(e) end");
        let loaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = loaded.clone();
        s.quests = Some(Quests::start_with(
            vec![dir],
            vec![],
            "testzone",
            0,
            vec![],
            HashMap::new(),
            (1, 0, "Test".into()),
            Some(Arc::new(move |_: &eq_quest_lua::mlua::Lua, _: &_| {
                assert!(
                    !seen.swap(true, std::sync::atomic::Ordering::SeqCst),
                    "reload"
                );
            })),
            None,
            None,
        ));
        let q = s.quests.as_ref().unwrap();
        q.reload(false);
        // the thread is still unwinding when the reply channel closes: let it finish
        std::thread::sleep(std::time::Duration::from_millis(100));
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        hand_platinum(&mut s, cid, nid, 3).await;
        let c = &s.entity.clients[&cid];
        assert_eq!({ c.pp.platinum }, 10);
        assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(1234));
    }

    /// A player killed by the script during their own hand-in has a new entity id; NPC::ReturnHandinItems holds the
    /// client (npc.cpp:4611). Before, the items and coin vanished.
    #[tokio::test(flavor = "current_thread")]
    async fn a_player_killed_during_a_hand_in_still_gets_it_back() {
        let (mut s, cid, nid) =
            setup("function event_trade(e) e.other:Damage(e.self, 100000, 0, 4) end");
        s.rules.set("Character:LeaveNakedCorpses", "true");
        s.cl(cid).unwrap().current_hp = 1;
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        hand_platinum(&mut s, cid, nid, 3).await;
        assert!(!s.entity.clients.contains_key(&cid), "died and was rekeyed");
        let c = s.entity.clients.values().next().unwrap();
        assert_eq!({ c.pp.platinum }, 10);
        assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(1234));
        assert!(s.handin_items.is_empty() && s.handin_coin_back.is_empty());
    }

    /// Client::SummonItem notes what it gives (inventory.cpp:658): a task reward of the item handed in is that item
    /// given back, so ReturnHandinItems gives no item. Before, the player got both.
    #[tokio::test(flavor = "current_thread")]
    async fn a_task_item_reward_during_a_hand_in_counts_as_the_item_returned() {
        use crate::tasks::{ActivityInformation, TaskActivityType, TaskInformation, TaskType};
        let (mut s, cid, nid) =
            setup("function event_trade(e) e.other:UpdateTaskActivity(7, 0, 1) end");
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        d.Classes = 0xffff;
        d.Races = 0xffff;
        let mut src = crate::item_data::DbItems::default();
        src.insert(d);
        s.items.source = Box::new(src);
        s.tasks.tasks.insert(
            7,
            TaskInformation {
                id: 7,
                type_: TaskType::Quest,
                title: "T".into(),
                reward_id_list: "1234".into(),
                reward_method: crate::tasks::TaskMethodType::SingleId,
                activity_count: 1,
                activities: vec![ActivityInformation {
                    activity_type: TaskActivityType::Kill,
                    goal_count: 1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        s.accept_task(cid, 7, nid, false).await;
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        hand_platinum(&mut s, cid, nid, 3).await;
        let slot = crate::inventory_profile::invslot::slotCursor;
        let c = &s.entity.clients[&cid];
        // the reward in the first general slot, and no handed item on the cursor
        assert_eq!(c.items.inv.get(23).map(|i| i.id()), Some(1234));
        assert!(c.items.inv.get(slot).is_none(), "nothing else");
    }

    /// Hot reload in the middle of a hand-in: the window is open when the script changes, the
    /// accepted trade runs the new script and the items are returned as usual.
    #[tokio::test(flavor = "current_thread")]
    async fn a_reload_while_the_trade_window_is_open_uses_the_new_script() {
        let (mut s, cid, nid, dir) = setup_in("function event_trade(e) e.self:Say('old') end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        std::fs::write(
            dir.join("testzone").join("Trade_Tester.lua"),
            "function event_trade(e) e.self:Say('new') e.self:ReturnHandinItems(e.other) end",
        )
        .unwrap();
        let _ = s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
        s.handle_trade_accept_click(cid, &[]).await;
        let t = texts(&mut s, cid);
        assert!(t.contains("new") && !t.contains("old"), "{t}");
        let c = &s.entity.clients[&cid];
        assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(1234));
        assert!(s.handin_items.is_empty());
        assert_eq!(c.trade, TradeState::default());
    }

    /// EVENT_CRYSTAL_GAIN / _LOSS reach a player script from the script's own crystal calls (and a reclaim says so).
    #[tokio::test(flavor = "current_thread")]
    async fn crystal_events_reach_the_player_script() {
        let (mut s, cid, _nid, dir) = setup_in("function event_trade(e) end");
        std::fs::write(
            dir.join("testzone").join("player_v0.lua"),
            "function event_crystal_gain(e) e.self:Message(15, 'gain ' .. e.ebon_amount .. ' ' .. e.radiant_amount .. ' ' .. tostring(e.is_reclaim)) end
function event_crystal_loss(e) e.self:Message(15, 'loss ' .. e.ebon_amount .. ' ' .. e.radiant_amount .. ' ' .. tostring(e.is_reclaim)) end",
        )
        .unwrap();
        let _ = s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
        s.quest_mob_set_async(cid, "AddEbonCrystals", [4.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(cid, "RemoveRadiantCrystals", [2.0, 0.0, 0.0, 0.0])
            .await;
        s.add_crystals(cid, 0, 3, true).await;
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("gain 4 0 false"), "{t}");
        assert!(t.contains("loss 0 2 false"), "{t}");
        assert!(t.contains("gain 0 3 true"), "{t}");
    }

    /// A command nobody knows goes to EVENT_COMMAND; a script that answers keeps the "not recognized" line away.
    #[tokio::test(flavor = "current_thread")]
    async fn an_unknown_command_goes_to_the_player_script() {
        let (mut s, cid, _nid, dir) = setup_in("function event_trade(e) end");
        std::fs::write(
            dir.join("testzone").join("player_v0.lua"),
            "function event_command(e)
  e.self:Message(15, 'cmd ' .. e.command .. ' ' .. #e.args .. ' ' .. tostring(e.args[2]))
  return e.command == 'frob' and 1 or 0
end",
        )
        .unwrap();
        let _ = s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
        s.command_not_found(cid, b"#frob one two", false).await;
        s.command_not_found(cid, b"#other", false).await;
        let t = texts(&mut s, cid);
        assert!(t.contains("cmd frob 2 two"), "{t}");
        assert!(t.contains("cmd other 0 nil"), "{t}");
        assert!(
            !t.contains("Command '#frob one two' not recognized."),
            "{t}"
        );
        assert!(t.contains("Command '#other' not recognized."), "{t}");
    }

    /// Before, a tree that only MENTIONED "command" anywhere in a script (a comment, a plugin) sent every unknown
    /// command to EVENT_COMMAND, which no file defines: a say handler never saw `#vault_deposit` (PlayerHasQuestSub
    /// asks for the function).
    #[tokio::test(flavor = "current_thread")]
    async fn an_unknown_command_reaches_the_say_handler_when_no_script_has_event_command() {
        let (mut s, cid, _nid, dir) = setup_in("function event_trade(e) end");
        std::fs::write(
            dir.join("testzone").join("player_v0.lua"),
            "-- the client's command channel
function event_say(e)
  e.self:Message(15, 'say ' .. e.message)
  return 1
end",
        )
        .unwrap();
        let _ = s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
        s.command_not_found(cid, b"#vault_deposit", false).await;
        let t = texts(&mut s, cid);
        assert!(t.contains("say #vault_deposit"), "{t}");
        assert!(!t.contains("not recognized"), "{t}");
    }

    /// GetItem(slotCursor) is the queue's front; the items behind it have no slot a script can ask for.
    #[tokio::test(flavor = "current_thread")]
    async fn a_script_sees_the_front_of_the_cursor_queue() {
        let (mut s, cid, _nid, dir) = setup_in("function event_trade(e) end");
        std::fs::write(
            dir.join("testzone").join("player_v0.lua"),
            "function event_say(e)
  e.self:Message(15, 'cursor ' .. e.self:GetItemIDAt(33))
  return 1
end",
        )
        .unwrap();
        let _ = s.server_reload(crate::hot_reload::kind::QUESTS, None).await;
        let c = s.entity.clients.get_mut(&cid).unwrap();
        for id in [1001, 1002, 1003] {
            c.items.inv.push_cursor(item(id));
        }
        s.command_not_found(cid, b"#front", false).await;
        let t = texts(&mut s, cid);
        assert!(t.contains("cursor 1001"), "{t}");
    }

    async fn hand(s: &mut Server, cid: u16, nid: u16, slots: &[(i16, u32)]) {
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        for &(slot, id) in slots {
            s.cl(cid).unwrap().items.inv.put_item(slot, item(id));
        }
        s.handle_trade_accept_click(cid, &[]).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn check_handin_keeps_the_wanted_item_and_returns_the_other() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  local items = {}
  for x = 1, 4 do
    local inst = e.trade["item" .. x]
    if inst.valid then items[x] = inst end
  end
  if e.self:CheckHandin(e.other, {}, {[1234] = 1}, items) then
    e.self:Say("thank you")
  end
  e.self:ReturnHandinItems(e.other)
end"#,
        );
        hand(&mut s, cid, nid, &[(3000, 999), (3002, 1234)]).await;
        let c = &s.entity.clients[&cid];
        let cursor: Vec<u32> = c.items.inv.cursor.iter().map(|i| i.id()).collect();
        assert_eq!(cursor, vec![999], "1234 was taken, 999 came back");
        assert!(s.handin_items.is_empty());
        let t = texts(&mut s, cid);
        assert!(t.contains("thank you"), "{t}");
        assert!(t.contains("I have no need for this Giver"), "{t}");
    }

    /// A filled container that the hand-in uses up (taken, banked by a multiquest NPC, or the script summons a
    /// fresh one) gives its contents back once, augments and charges with them. Before, they were destroyed with it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_used_up_container_gives_its_contents_back() {
        let take = "e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1})";
        // a multiquest NPC banks the bag: the rest of the requirement is not there
        let bank = "e.self:CheckHandin(e.other, {}, {[1234] = 1, [2] = 1}, {e.trade.item1})";
        for (check, multi, full) in [
            (take, false, false),
            (take, false, true),
            (bank, true, false),
            ("", false, false),
        ] {
            let (mut s, cid, nid) = setup(&format!(
                "function event_trade(e)\n{check}\ne.self:ReturnHandinItems(e.other)\nend"
            ));
            if multi {
                s.quest_mob_set(nid, "MultiQuestEnable", [0.0; 4]);
            }
            let general = invslot::GENERAL_BEGIN..=invslot::GENERAL_END;
            if full {
                for slot in general.clone() {
                    s.cl(cid).unwrap().items.inv.put_item(slot, item(9));
                }
            }
            let mut bag = class_bag(1234);
            let mut content = item(555);
            content.charges = 3;
            content.contents.insert(0, item(777));
            bag.contents.insert(0, content);
            hand_item(&mut s, cid, nid, bag).await;

            let inv = &s.entity.clients[&cid].items.inv;
            let mut found = vec![];
            for slot in general.clone().chain([invslot::slotCursor]) {
                if let Some(i) = inv.get(slot).filter(|i| i.id() != 9) {
                    found.push((slot, i.clone()));
                }
            }
            assert_eq!(found.len(), 1, "{check}");
            let (slot, got) = &found[0];
            assert_eq!(
                *slot == invslot::slotCursor,
                full || check.is_empty(),
                "{check}"
            );
            // nothing consumed it: the bag itself comes back, still filled
            let content = if check.is_empty() {
                assert_eq!(got.id(), 1234);
                &got.contents[&0]
            } else {
                got
            };
            assert_eq!((content.id(), content.charges), (555, 3), "{check}");
            assert_eq!(content.contents[&0].id(), 777);
            assert_eq!(inv.cursor.len(), usize::from(*slot == invslot::slotCursor));
        }
    }

    /// The augments of an item that the hand-in uses up are used up with it, as in the C++. Before, they were
    /// given back as if the item were a container.
    #[tokio::test(flavor = "current_thread")]
    async fn a_used_up_item_keeps_its_augments() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1})
end"#,
        );
        let mut sword = item(1234);
        sword.contents.insert(0, item(777));
        hand_item(&mut s, cid, nid, sword).await;
        let inv = &s.entity.clients[&cid].items.inv;
        assert!(inv.cursor.is_empty());
        assert!(
            (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).all(|slot| inv.get(slot).is_none())
        );
    }

    /// The charges of 1234 the client holds, on the cursor and in the general slots.
    fn held(s: &Server, cid: u16) -> Vec<ItemInstance> {
        let inv = &s.entity.clients[&cid].items.inv;
        inv.cursor
            .iter()
            .chain((invslot::GENERAL_BEGIN..=invslot::GENERAL_END).filter_map(|slot| inv.get(slot)))
            .filter(|i| i.id() == 1234)
            .cloned()
            .collect()
    }

    /// Client::PushItemOnCursor (lua_client.cpp:1586) is not a SummonItem: nothing is noted in
    /// m_external_handin_items_returned, so what is left of a claimed stack still comes back. Before, the pushed
    /// one held the other 4 back and they were destroyed.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pushed_item_does_not_hold_the_rest_of_a_stack_back() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1})
  local one = e.trade.item1:Clone()
  one:SetCharges(1)
  e.other:PushItemOnCursor(one)
  e.self:ReturnHandinItems(e.other)
end"#,
        );
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        d.Stackable = 1;
        d.StackSize = 20;
        let mut stack = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        stack.charges = 5;
        hand_item(&mut s, cid, nid, stack).await;
        let charges: i16 = held(&s, cid).iter().map(|i| i.charges).sum();
        assert_eq!(charges, 5);
    }

    /// The pushed instance is the one that was handed in: augment of socket 6 and custom data with it, and the
    /// other item of the same id comes back too. Before, a new item was made from the id and the other was kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pushed_item_is_the_instance_itself() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1, e.trade.item2})
  e.other:PushItemOnCursor(e.trade.item1)
  e.self:ReturnHandinItems(e.other)
end"#,
        );
        let mut first = item(1234);
        first.contents.insert(5, item(777));
        first.custom_data.insert("maker".into(), "zz".into());
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        let inv = &mut s.cl(cid).unwrap().items.inv;
        inv.put_item(3000, first.clone());
        inv.put_item(3001, item(1234));
        s.handle_trade_accept_click(cid, &[]).await;
        let got = held(&s, cid);
        assert_eq!(got.len(), 2);
        let back = got
            .iter()
            .find(|i| i.contents.contains_key(&5))
            .expect("the augmented one");
        assert_eq!(back.contents[&5].id(), 777);
        assert_eq!(back.custom_data, first.custom_data);
    }

    /// inventory.cpp:658: a SummonItem of a handed-in id does hold the return back.
    #[tokio::test(flavor = "current_thread")]
    async fn a_summoned_item_still_holds_the_return_back() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1, e.trade.item2})
  e.other:SummonItem(1234)
  e.self:ReturnHandinItems(e.other)
end"#,
        );
        let mut items = crate::item_data::DbItems::default();
        items.insert(*item(1234).item);
        s.items.source = Box::new(items);
        hand(&mut s, cid, nid, &[(3000, 1234), (3001, 1234)]).await;
        assert_eq!(held(&s, cid).len(), 1, "only the summoned one");
    }

    /// Every item of `id` the client holds, bags included, on the cursor and in the general slots.
    fn count(s: &Server, cid: u16, id: u32) -> usize {
        fn of(i: &ItemInstance, id: u32) -> usize {
            usize::from(i.id() == id) + i.contents.values().map(|c| of(c, id)).sum::<usize>()
        }
        let inv = &s.entity.clients[&cid].items.inv;
        inv.cursor
            .iter()
            .chain((invslot::GENERAL_BEGIN..=invslot::GENERAL_END).filter_map(|slot| inv.get(slot)))
            .map(|i| of(i, id))
            .sum()
    }

    /// Hands a bag (900) holding one 777 to the NPC with `script`: (bags, 777s) the client has afterwards.
    async fn hand_bag(script: &str) -> (usize, usize) {
        let (mut s, cid, nid) = setup(script);
        let mut bag = class_bag(900);
        bag.contents.insert(0, item(777));
        hand_item(&mut s, cid, nid, bag).await;
        (count(&s, cid, 900), count(&s, cid, 777))
    }

    /// The contents of a handed-in bag go back once, and a pushed item is not returned as well (the C++ doubles
    /// it). Before, the pushed bag held the contents that were given back loose too, and a push of an unclaimed
    /// item was followed by the return of the same one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_handed_in_item_goes_back_once() {
        let claim = "e.self:CheckHandin(e.other, {}, {[900] = 1}, {e.trade.item1})";
        let push = "e.other:PushItemOnCursor(e.trade.item1)";
        for (body, bags) in [
            (format!("{claim}\n{push}"), 1),
            (push.to_string(), 1),
            (format!("{push}\n{push}"), 1),
            (claim.to_string(), 0),
        ] {
            let script =
                format!("function event_trade(e)\n{body}\ne.self:ReturnHandinItems(e.other)\nend");
            assert_eq!(hand_bag(&script).await, (bags, 1), "{body}");
        }
    }

    /// A whole stack pushed after 1 of it was claimed: the 5 handed in, not 9.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pushed_stack_is_not_returned_on_top() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[1234] = 1}, {e.trade.item1})
  e.other:PushItemOnCursor(e.trade.item1)
  e.self:ReturnHandinItems(e.other)
end"#,
        );
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        d.Stackable = 1;
        d.StackSize = 20;
        let mut stack = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        stack.charges = 5;
        hand_item(&mut s, cid, nid, stack).await;
        let charges: i16 = held(&s, cid).iter().map(|i| i.charges).sum();
        assert_eq!(charges, 5);
    }

    /// The raw inventory calls change memory only (`InventoryProfile::PutItem` / `PushCursor`): the saved return
    /// still happens. Before, they used up the hand-in and the return gave nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_raw_inventory_push_does_not_use_up_the_handin() {
        for push in [
            "e.other:GetInventory():PushCursor(e.trade.item1)",
            "e.other:GetInventory():PutItem(23, e.trade.item1)",
        ] {
            let script =
                format!("function event_trade(e)\n{push}\ne.self:ReturnHandinItems(e.other)\nend");
            assert_eq!(hand_bag(&script).await, (2, 2), "{push}");
        }
    }

    /// A push to a client whose death gave it a new id (it left a corpse) reaches it, and only once. Before, it went to
    /// the dead id and the claimed item was lost.
    #[tokio::test(flavor = "current_thread")]
    async fn a_push_after_a_kill_reaches_the_client() {
        for push in ["PushItemOnCursor(", "PutItemInInventory(23, "] {
            let script = format!(
                "function event_trade(e)\n\
                 e.self:CheckHandin(e.other, {{}}, {{[900] = 1}}, {{e.trade.item1}})\n\
                 e.other:Kill()\ne.other:{push}e.trade.item1)\n\
                 e.self:ReturnHandinItems(e.other)\nend"
            );
            let (mut s, cid, nid) = setup(&script);
            s.rules.set("Character:LeaveNakedCorpses", "true");
            hand_item(&mut s, cid, nid, class_bag(900)).await;
            let new = *s.entity.clients.keys().next().unwrap();
            assert_ne!(new, cid);
            assert_eq!(count(&s, new, 900), 1, "{push}");
        }
    }

    /// A push into a slot that takes nothing, or to a client that just died, leaves the item for the return.
    /// Before, the hand-in was used up first and the item was gone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_push_that_cannot_land_leaves_the_item_to_the_return() {
        let empty_bag_slot = crate::inventory_profile::invbag::GENERAL_BAGS_BEGIN;
        for push in [
            format!("e.other:PutItemInInventory({empty_bag_slot}, e.trade.item1)"),
            "e.other:PutItemInInventory(9999, e.trade.item1)".to_string(),
            "e.other:Kill()\ne.other:PushItemOnCursor(e.trade.item1)".to_string(),
        ] {
            let script =
                format!("function event_trade(e)\n{push}\ne.self:ReturnHandinItems(e.other)\nend");
            assert_eq!(hand_bag(&script).await, (1, 1), "{push}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_push_after_the_return_gives_nothing() {
        let script = "function event_trade(e)\ne.self:ReturnHandinItems(e.other)\n\
                      e.other:PushItemOnCursor(e.trade.item1)\nend";
        assert_eq!(hand_bag(script).await, (1, 1));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_augmented_item_in_a_bag_comes_back_with_its_augment() {
        let (mut s, cid, nid) =
            setup("function event_trade(e) e.other:PushItemOnCursor(e.trade.item1) end");
        let mut augmented = item(777);
        augmented.put_augment(0, item(778));
        let mut bag = class_bag(900);
        bag.contents.insert(0, augmented);
        hand_item(&mut s, cid, nid, bag).await;
        let back = s.entity.clients[&cid].items.inv.cursor.front().unwrap();
        assert_eq!(back.contents[&0].augment_ids()[0], 778);
    }

    /// An item kept by the script and pushed from a timer, twice: once.
    #[tokio::test(flavor = "current_thread")]
    async fn a_stored_item_pushed_from_a_timer_comes_back_once() {
        let (mut s, cid, nid) = setup(
            r#"function event_trade(e)
  e.self:CheckHandin(e.other, {}, {[900] = 1}, {e.trade.item1})
  kept = e.trade.item1
  eq.set_timer("later", 60)
end
function event_timer(e)
  eq.stop_timer(e.timer)
  for c in eq.get_entity_list():GetClientList().entries do
    c:PushItemOnCursor(kept)
    c:PushItemOnCursor(kept)
  end
end"#,
        );
        hand_item(&mut s, cid, nid, class_bag(900)).await;
        assert_eq!(count(&s, cid, 900), 0);
        std::thread::sleep(std::time::Duration::from_millis(80));
        s.quest_process().await;
        assert_eq!(count(&s, cid, 900), 1);
    }

    fn class_bag(id: u32) -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.ItemClass = ITEM_CLASS_BAG;
        d.BagSlots = 8;
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default())
    }

    async fn hand_item(s: &mut Server, cid: u16, nid: u16, inst: ItemInstance) {
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.cl(cid).unwrap().items.inv.put_item(3000, inst);
        s.handle_trade_accept_click(cid, &[]).await;
    }

    /// NPC_HANDIN's is_quest_handin is HasQuestSub(npc, EVENT_TRADE): false for an NPC whose script has no
    /// event_trade, true for one that has. Before, it was true whenever a quest engine ran.
    #[tokio::test(flavor = "current_thread")]
    async fn a_handin_is_a_quest_handin_only_with_event_trade() {
        use crate::player_events::kind;
        use rust_queryserv::events::{self, PlayerEvents};
        for (script, quest) in [
            ("function event_say(e) end", false),
            (
                "function event_trade(e) e.self:ReturnHandinItems(e.other) end",
                true,
            ),
        ] {
            let (mut s, cid, nid) = setup(script);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let (link, mut rx) = crate::servertalk::test_link();
            s.world = link;
            let mut p = PlayerEvents::new();
            p.settings[kind::NPC_HANDIN as usize].event_enabled = 1;
            s.pe_settings_from_qs(&events::settings_packet(&p.settings));
            hand(&mut s, cid, nid, &[(3000, 999)]).await;
            let mut body = None;
            while let Ok(f) = rx.try_recv() {
                if let Some((crate::servertalk::OP_PLAYER_EVENT, d)) =
                    eq_servertalk::parse_message(&f[5..])
                {
                    let e = events::decode_player_event(d).unwrap();
                    body = Some(String::from_utf8(e.event_data).unwrap());
                }
            }
            let body = body.expect("an NPC_HANDIN event");
            assert!(
                body.contains(&format!("\"is_quest_handin\":{quest}")),
                "{body}"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn without_a_quest_engine_the_npc_gives_it_all_back() {
        let (mut s, cid, nid) = setup("");
        s.quests = None;
        hand(&mut s, cid, nid, &[(3001, 777)]).await;
        let c = &s.entity.clients[&cid];
        assert_eq!(c.items.inv.cursor_item().map(|i| i.id()), Some(777));
        assert!(c.items.inv.get(3001).is_none());

        // the rule off: what is handed in is gone
        let (mut s, cid, nid) = setup("");
        s.quests = None;
        s.rules.set("Items:AlwaysReturnHandins", "false");
        hand(&mut s, cid, nid, &[(3001, 777)]).await;
        assert!(s.entity.clients[&cid].items.inv.cursor_item().is_none());
    }

    /// FinishTrade to a pet (NPC::CanPetTakeItem): a weapon is equipped, a quest item and a misc item are
    /// refused with the pet's words and come back. Before, a pet took nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pet_equips_a_weapon_and_refuses_a_quest_item() {
        let (mut s, cid, nid) = setup("");
        s.quests = None;
        s.entity.npcs.get_mut(&nid).unwrap().pet =
            Some(crate::pets::PetState::new(cid, Vec::new(), 0, 0, 0));
        let made = |id: u32, f: &dyn Fn(&mut eq_rof2::structs::emu::ItemData)| {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.NoDrop = 1;
            f(&mut d);
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default())
        };
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        let inv = &mut s.cl(cid).unwrap().items.inv;
        inv.put_item(3000, made(11, &|d| d.Slots = 1 << 13));
        inv.put_item(3001, made(12, &|d| d.QuestItemFlag = 1));
        inv.put_item(3002, made(13, &|d| d.ItemType = 11));
        s.handle_trade_accept_click(cid, &[]).await;
        let n = &s.entity.npcs[&nid];
        let loot: Vec<(u32, i16)> = n
            .loot_items
            .iter()
            .map(|l| (l.item_id, l.equip_slot))
            .collect();
        assert_eq!(loot, vec![(11, 13)]);
        let c = &s.entity.clients[&cid];
        let mut back: Vec<u32> = c.items.inv.cursor.iter().map(|i| i.id()).collect();
        back.sort();
        assert_eq!(back, vec![12, 13]);
        let t = texts(&mut s, cid);
        assert!(
            t.contains("says 'I cannot equip quest items, master.'"),
            "{t}"
        );
        assert!(
            t.contains("says 'I cannot equip that item, master.'"),
            "{t}"
        );
    }

    /// The wear change of an item a pet is given (`NPC::AddLootDrop`, loot.cpp:326-333, 436-505): armour with no material shows
    /// its model number (`IDFile` "IT63" is 63), a bag or a ring shows nothing but is announced all the same, and a held
    /// item is its model number even when it has a material.
    #[test]
    fn a_pets_wear_change_has_the_model_number_of_an_item_with_no_material() {
        let item = |f: &dyn Fn(&mut eq_rof2::structs::emu::ItemData)| {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            f(&mut d);
            d
        };
        let parse = |w: Vec<u8>| {
            let w: eq_rof2::structs::emu::WearChange_Struct =
                eq_rof2::pod::read(&w).expect("a wear change");
            ({ w.spawn_id }, { w.material }, w.wear_slot_id)
        };
        let chest = item(&|d| {
            d.Slots = 1 << 17;
            for (i, b) in b"IT63".iter().enumerate() {
                d.IDFile[i] = *b as i8;
            }
        });
        assert_eq!(
            parse(super::pet_wear_change(9, &chest, 17, true)),
            (9, 63, 1)
        );
        let with_material = item(&|d| {
            d.Slots = 1 << 17;
            d.Material = 5;
            for (i, b) in b"IT63".iter().enumerate() {
                d.IDFile[i] = *b as i8;
            }
        });
        assert_eq!(
            parse(super::pet_wear_change(9, &with_material, 17, true)),
            (9, 5, 1)
        );
        let sword = item(&|d| {
            d.Slots = 1 << 13;
            d.Material = 5;
            for (i, b) in b"IT97".iter().enumerate() {
                d.IDFile[i] = *b as i8;
            }
        });
        assert_eq!(
            parse(super::pet_wear_change(9, &sword, 13, true)),
            (9, 97, 7)
        );
        // no slot (a bag, an item the pet could not fit): the zero struct, still sent
        let bag = item(&|d| d.ItemClass = 1);
        assert_eq!(parse(super::pet_wear_change(9, &bag, -1, true)), (9, 0, 0));
    }

    // A RoF2 client asks again for each item dropped on the NPC: the window stays as it is
    // (Trade::Start keeps the items of the trade slots), and each request is acked to the asker from
    // the NPC. Reported from a live server: items could not be given to NPCs.
    #[tokio::test(flavor = "current_thread")]
    async fn a_second_request_to_the_same_npc_keeps_the_items_in_the_window() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.cl(cid).unwrap().items.inv.put_item(3000, item(1234));
        s.handle_trade_request(cid, &req).await;
        let c = &s.entity.clients[&cid];
        let acks: Vec<&Vec<u8>> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_TradeRequestAck)
            .map(|(_, d)| d)
            .collect();
        let mut want = u32::from(cid).to_le_bytes().to_vec();
        want.extend(u32::from(nid).to_le_bytes());
        assert_eq!(acks, vec![&want, &want]);
        assert!(
            !c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_CancelTrade)
        );
        assert_eq!(c.trade.with, Some(nid));
        assert!(c.items.inv.get(3000).is_some());
    }

    /// FinishTrade(with) when the NPC leaves mid-trade: the coin in the window comes back and is saved
    /// (AddMoneyToPP's SaveCurrency). Before, it came back in memory only, lost to a crash before the next save.
    #[tokio::test(flavor = "current_thread")]
    async fn coin_back_from_an_npc_that_left_is_saved() {
        let (mut s, cid, nid) = setup("function event_say(e) end");
        let c = s.cl(cid).unwrap();
        c.trade.with = Some(nid);
        c.trade.coin = [0, 0, 0, 3];
        c.pp.platinum = 7;
        let char_id = c.character_id;
        let n0 = s.writer.submitted(char_id);
        s.trade_npc_removed(nid);
        s.trade_flush_returns().await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        assert_eq!(s.writer.submitted(char_id) - n0, 1, "the coin was saved");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_fighting_npc_does_not_trade_and_cancel_returns_the_coin() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .hate
            .add(cid, 10, 0);
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        assert!(s.entity.clients[&cid].outbox.is_empty());
        // no window: coin does not move
        let mut coin = vec![];
        for v in [1i32, 3, 3, 3, 3] {
            coin.extend(v.to_le_bytes());
        }
        s.handle_move_coin(cid, &coin).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        // a calm NPC: the window opens, coin goes in, cancel gives it back
        s.entity.npcs.get_mut(&nid).unwrap().combat.hate.remove(cid);
        s.handle_trade_request(cid, &req).await;
        s.handle_move_coin(cid, &coin).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 7);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.handle_cancel_trade(cid, &[0; 8]).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        assert_eq!(s.entity.clients[&cid].trade, TradeState::default());
        // FinishTrade(this) is AddMoneyToPP(.., true): the purse goes to the client, once
        let purse: Vec<&Vec<u8>> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_MoneyUpdate)
            .map(|(_, b)| b)
            .collect();
        assert_eq!(purse.len(), 1);
        assert_eq!(purse[0][..4], 10i32.to_le_bytes());
    }

    /// `Client::ResetTrade` / `FinishTrade(this)` (trading.cpp:309) send each returned item. Before, it went back
    /// server side only, and the player did not see it until the next zone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_cancelled_trade_sends_the_returned_item_to_the_client() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        let c = s.entity.clients.get_mut(&cid).unwrap();
        c.items
            .inv
            .put_item(crate::inventory_profile::invslot::TRADE_BEGIN, item(1001));
        c.outbox.clear();
        s.handle_cancel_trade(cid, &[0; 8]).await;
        let c = &s.entity.clients[&cid];
        assert!(
            c.items
                .inv
                .get(crate::inventory_profile::invslot::TRADE_BEGIN)
                .is_none()
        );
        assert!(
            c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_ItemPacket)
        );
    }

    /// An item's way back out of the window is one transaction: its new row and the trade slot's clear. Before,
    /// they were two saves, and a crash between them left the item in both.
    #[tokio::test(flavor = "current_thread")]
    async fn a_returned_trade_item_is_one_save() {
        let (mut s, cid, _) = setup("function event_trade(e) end");
        let c = s.entity.clients.get_mut(&cid).unwrap();
        c.items.loaded = true;
        c.character_id = 9;
        c.items
            .inv
            .put_item(crate::inventory_profile::invslot::TRADE_BEGIN, item(1001));
        let before = s.writer.submitted(9);
        s.trade_return_items(cid).await;
        assert_eq!(s.writer.submitted(9) - before, 1);
    }

    /// The login recovery of an unfinished trade (`BulkSendInventoryItems`) is that one save too.
    #[tokio::test(flavor = "current_thread")]
    async fn an_unfinished_trade_is_recovered_in_one_save() {
        let (mut s, cid, _) = setup("function event_trade(e) end");
        let c = s.entity.clients.get_mut(&cid).unwrap();
        c.items.loaded = true;
        c.character_id = 9;
        c.items
            .inv
            .put_item(crate::inventory_profile::invslot::TRADE_BEGIN, item(1001));
        s.zone_in_no_rent.insert(cid, false);
        let before = s.writer.submitted(9);
        s.bulk_send_inventory_items(cid).await;
        assert_eq!(s.writer.submitted(9) - before, 1);
    }

    /// Coin in the window past what the purse's i32 holds: the refund stops at the top. Before, the amount was
    /// cast to a negative one and taken off the purse.
    #[tokio::test(flavor = "current_thread")]
    async fn a_refund_over_two_billion_copper_does_not_turn_negative() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.entity.clients.get_mut(&cid).unwrap().trade.coin[0] = 3_000_000_000;
        s.handle_cancel_trade(cid, &[0; 8]).await;
        assert_eq!({ s.entity.clients[&cid].pp.copper }, i32::MAX);
    }

    fn move_coin(from: i32, to: i32, amount: i32) -> Vec<u8> {
        [from, to, 3, 3, amount]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// The shared bank holds platinum only: other coin sent there stays in the purse (the C++ takes it and puts
    /// it nowhere).
    #[tokio::test(flavor = "current_thread")]
    async fn gold_for_the_shared_bank_stays_in_the_purse() {
        let (mut s, cid, nid) = setup("function event_say(e) end");
        s.entity.npcs.get_mut(&nid).unwrap().class_ = 40;
        s.entity.clients.get_mut(&cid).unwrap().pp.gold = 9;
        let packet: Vec<u8> = [1i32, 4, 2, 2, 5]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_move_coin(cid, &packet).await;
        let pp = &s.entity.clients[&cid].pp;
        assert_eq!(({ pp.gold }, { pp.platinum_shared }), (9, 0));
    }

    /// OP_MoveCoin slot 4, the shared bank (platinum only), next to a banker. Without `Character:SharedBankPlat`
    /// the platinum is in the bucket for this session and the player is warned by a message and a window;
    /// before, a deposit took the platinum and put it nowhere, with no word, and a withdrawal did nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn shared_bank_platinum_goes_in_and_out_with_a_warning() {
        let (mut s, cid, nid) = setup("function event_say(e) end");
        s.entity.clients.get_mut(&cid).unwrap().pp.platinum_cursor = 5;
        let coins = |s: &Server| {
            let pp = &s.entity.clients[&cid].pp;
            ({ pp.platinum_cursor }, { pp.platinum_shared })
        };
        // no banker: nothing moves
        s.handle_move_coin(cid, &move_coin(0, 4, 5)).await;
        assert_eq!(coins(&s), (5, 0));
        s.entity.npcs.get_mut(&nid).unwrap().class_ = 40;
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.handle_move_coin(cid, &move_coin(0, 4, 5)).await;
        assert_eq!(coins(&s), (0, 5));
        let c = &s.entity.clients[&cid];
        assert!(
            c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_OnLevelMessage),
            "the warning window"
        );
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(23).any(|w| w == b"SHARED BANK IS DISABLED")),
            "the warning"
        );
        s.handle_move_coin(cid, &move_coin(4, 0, 2)).await;
        assert_eq!(coins(&s), (2, 3));
        // not more than is there
        s.handle_move_coin(cid, &move_coin(4, 0, 9)).await;
        assert_eq!(coins(&s), (5, 0));
    }

    /// With `Character:SharedBankPlat` the account's `sharedplat` follows each move.
    #[tokio::test]
    async fn shared_bank_platinum_is_written_to_the_account() {
        crate::itest::with_scratch(
            &[
                ("account", ""),
                ("character_currency", ""),
                ("data_buckets", ""),
            ],
            |db| async move {
                db.raw(&format!(
                    "INSERT INTO {} (id, name, sharedplat) VALUES (5, 'zzshared', 10)",
                    db.t("account")
                ))
                .await;
                let (mut s, _) = itest::server(0, db.clone(), vec![]);
                s.rules.set("Character:SharedBankPlat", "true");
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = ClientState::Connected;
                c.conn_state = ConnState::ClientConnectFinished;
                c.character_id = 77;
                c.account_id = 5;
                c.pp.platinum_cursor = 5;
                c.pp.platinum_shared = 10;
                let cid = s.entity.add_client(c);
                let mut banker = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
                banker.class_ = 40;
                s.add_npc(banker);
                s.handle_move_coin(cid, &move_coin(0, 4, 5)).await;
                s.writer.flush(77).await.unwrap();
                assert_eq!(db.shared_platinum(5).await, 15);
                s.handle_move_coin(cid, &move_coin(4, 0, 12)).await;
                s.writer.flush(77).await.unwrap();
                assert_eq!(db.shared_platinum(5).await, 3);
                let pp = &s.entity.clients[&cid].pp;
                assert_eq!(({ pp.platinum_cursor }, { pp.platinum_shared }), (12, 3));
                assert!(
                    !s.entity.clients[&cid]
                        .outbox
                        .iter()
                        .any(|(o, _)| *o == eq_rof2::ops::OP_OnLevelMessage),
                    "no warning under the rule"
                );
            },
        )
        .await;
    }

    /// F-TRD-1: coin in the trade window comes back when the player leaves with it open.
    #[tokio::test(flavor = "current_thread")]
    async fn coin_in_the_trade_window_returns_when_the_client_disconnects() {
        let (mut s, cid, nid) = setup("function event_trade(e) end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        let mut coin = vec![];
        for v in [1i32, 3, 3, 3, 4] {
            coin.extend(v.to_le_bytes());
        }
        s.handle_move_coin(cid, &coin).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 6);
        s.on_disconnect(cid, false).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        assert_eq!(s.entity.clients[&cid].trade, TradeState::default());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn hp_events_and_signals_run_once() {
        let (mut s, cid, nid) = setup(
            r#"function event_spawn(e) eq.set_next_hp_event(60) end
function event_hp(e) e.self:Say("hp event " .. e.hp_event) eq.signal(100, 7) end
function event_signal(e) e.self:Say("signal " .. e.signal) end"#,
        );
        s.quest_event_npc(crate::quest::Event::Spawn, nid, None, "", 0, &[]);
        s.quest_flush().await;
        assert_eq!(s.entity.npcs[&nid].next_hp_event, 60);
        // 70 percent: nothing; 50 percent: the event, then the signal it sent
        s.entity.npcs.get_mut(&nid).unwrap().current_hp = 70;
        s.npc_hp_events(nid);
        s.quest_flush().await;
        assert!(!texts(&mut s, cid).contains("hp event"));
        s.entity.npcs.get_mut(&nid).unwrap().current_hp = 50;
        s.npc_hp_events(nid);
        s.quest_flush().await;
        // the signal waits for the next QuestManager::Process pass
        assert!(!texts(&mut s, cid).contains("signal 7"));
        s.quest_process().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("hp event 60") && t.contains("signal 7"), "{t}");
        assert_eq!(s.entity.npcs[&nid].next_hp_event, -1);
        s.npc_hp_events(nid);
        s.quest_flush().await;
        assert_eq!(texts(&mut s, cid).matches("hp event").count(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn removing_the_npc_mid_trade_resets_the_window_and_the_reused_id_is_clean() {
        let (mut s, cid, nid) =
            setup("function event_trade(e) e.other:Message(15, 'handed in') end");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.cl(cid).unwrap().items.inv.put_item(3000, item(77));
        let mut coin = vec![];
        for v in [1i32, 3, 3, 3, 2] {
            coin.extend(v.to_le_bytes());
        }
        s.handle_move_coin(cid, &coin).await;
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 8);
        // the NPC leaves the zone: coin back, window closed, the item returns on the next flush
        s.remove_npc(nid);
        assert_eq!({ s.entity.clients[&cid].pp.platinum }, 10);
        assert_eq!(s.entity.clients[&cid].trade.with, None);
        s.quest_flush().await;
        let c = &s.entity.clients[&cid];
        assert!(c.items.inv.get(3000).is_none());
        assert!(
            c.items
                .inv
                .top_items()
                .any(|(slot, i)| slot != 3000 && i.id() == 77)
        );
        assert_eq!(c.trade, TradeState::default());
        // another NPC takes the id: accepting a trade that was never opened does nothing to it
        let t = NpcType {
            npc_id: 100,
            name: "Trade_Tester".into(),
            max_hp: 9,
            current_hp: 9,
            ..Default::default()
        };
        let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        npc.id = nid;
        s.entity.npcs.insert(nid, npc.into());
        s.cl(cid).unwrap().outbox.clear();
        s.handle_trade_accept_click(cid, &[]).await;
        assert!(s.entity.clients[&cid].outbox.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_npc_traded_with_before_sends_the_purse_when_it_leaves() {
        let (mut s, cid, nid) = setup("");
        let mut req = u32::from(nid).to_le_bytes().to_vec();
        req.extend(u32::from(cid).to_le_bytes());
        s.handle_trade_request(cid, &req).await;
        s.handle_cancel_trade(cid, &[]).await;
        assert_eq!(s.entity.clients[&cid].trade.with, None);
        s.cl(cid).unwrap().outbox.clear();
        // Mob::~Mob: FinishTrade on the client the NPC's trade is still with
        s.remove_npc(nid);
        let updates = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MoneyUpdate)
            .count();
        assert_eq!(updates, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn spawn2_gives_the_script_the_npc_it_makes() {
        let (mut s, cid, nid) = setup(
            r#"function event_signal(e)
  local a = eq.spawn2(300, 0, 0, 1, 2, 3, 0)
  local b = eq.unique_spawn(301, 0, 0, 4, 5, 6, 0)
  local c = eq.unique_spawn(301, 0, 0, 7, 8, 9, 0)
  local d = eq.unique_spawn(100, 0, 0, 0, 0, 0, 0)
  e.self:Say("ids " .. a:GetID() .. " " .. b:GetID() .. " " .. c:GetID() .. " " .. d:GetID())
end"#,
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "testzone", 0, 0,
        ));
        for id in [300, 301] {
            let t = NpcType {
                npc_id: id,
                name: format!("Made_{id}"),
                max_hp: 10,
                current_hp: 10,
                level: 1,
                ..Default::default()
            };
            s.zone
                .as_mut()
                .unwrap()
                .spawns
                .npctable
                .insert(id, Arc::new(t));
        }
        s.quest_event_npc(crate::quest::Event::Signal, nid, None, "1", 0, &[]);
        s.quest_flush().await;
        let made = |t: u32| -> Vec<u16> {
            s.entity
                .npcs
                .values()
                .filter(|n| n.npc_type.npc_id == t)
                .map(|n| n.id)
                .collect()
        };
        let (a, b) = (made(300), made(301));
        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 1, "the second unique_spawn hands back the first");
        assert!(s.entity.reserved.lock().unwrap().is_empty());
        assert!(!s.entity.free_ids.contains(&a[0]) && !s.entity.free_ids.contains(&b[0]));
        let want = format!("ids {} {} {} {nid}", a[0], b[0], b[0]);
        assert!(
            texts(&mut s, cid).contains(&want),
            "{want}: {}",
            texts(&mut s, cid)
        );
        // the next entity does not take an id that was handed out
        let next = s.entity.get_free_id();
        assert!(next != a[0] && next != b[0]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn inventory_augments_and_faction_are_read_live() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  local c = e.other
  local it = c:GetInventory():GetItem(13)
  c:Message(15, "inv " .. it:GetID() .. " " .. it:GetAugment(1):GetID() .. " "
    .. tostring(it:GetAugment(0).valid) .. " " .. tostring(c:GetInventory():GetItem(14).valid)
    .. " fac " .. c:GetFactionLevel(c:CharacterID(), 0, 1, 1, 1, 5000, e.self) .. " "
    .. c:GetFactionLevel(1, 0, 1, 1, 1, 5000, nil))
end"#,
        );
        let mut sword = item(1234);
        sword.contents.insert(1, item(555));
        s.cl(cid).unwrap().items.inv.put_item(13, sword);
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "testzone", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        // the NPC is the client's pet: amiable to its owner whatever the faction
        s.entity.npcs.get_mut(&nid).unwrap().pet =
            Some(crate::pets::PetState::new(cid, Vec::new(), 0, 0, 0));
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        // no faction data and no NPC: indifferent
        let want = "inv 1234 555 false false fac 4 5";
        assert!(texts(&mut s, cid).contains(want), "{}", texts(&mut s, cid));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_signal_with_a_wait_reaches_every_npc_of_the_type_when_due() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e) eq.signal(100, 3, 60000) eq.signal(100, 4) end
function event_signal(e) e.self:Say("signal " .. e.signal .. " from " .. e.self:GetID()) end"#,
        );
        // a second NPC of the same type
        let mut twin = Npc::new(s.entity.npcs[&nid].npc_type.clone(), 0, [0.0; 4], None);
        twin.id = 501;
        s.entity.npcs.insert(501, twin.into());
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        s.quest_process().await;
        let t = texts(&mut s, cid);
        assert!(
            t.contains(&format!("signal 4 from {nid}")) && t.contains("signal 4 from 501"),
            "{t}"
        );
        assert!(!t.contains("signal 3"), "{t}");
        assert_eq!(s.signal_timers.len(), 1);
        // its time comes
        s.signal_timers[0].0 = std::time::Instant::now();
        s.quest_process().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("signal 3 from 501"), "{t}");
        assert!(s.signal_timers.is_empty());
    }

    /// `Spawn2::SpawnConditionChanged` with an on-change action from `DoSignalMin` (10) up: the NPC of the
    /// spawn point gets EVENT_SIGNAL with the action less 10.
    #[tokio::test(flavor = "current_thread")]
    async fn a_spawn_condition_signal_reaches_the_script_of_the_spawn_point_s_npc() {
        let (mut s, cid, nid) =
            setup(r#"function event_signal(e) e.self:Say("condition signal " .. e.signal) end"#);
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        let mut r = crate::random::Scripted::new(&[]);
        let mut sp =
            crate::spawn2::Spawn2::new(1, 2, [0.0; 4], 10, 0, 1, 0, false, 0, 0, true, 0, &mut r);
        sp.condition_id = 4;
        sp.condition_min_value = 1;
        sp.npc = Some(nid);
        z.spawns.spawn2_list.push(sp);
        s.zone = Some(z);
        s.spawn_condition_changed(crate::spawn2::ConditionChange {
            cond: crate::spawn2::SpawnCondition {
                condition_id: 4,
                value: 1,
                on_change: 17,
            },
            old_value: 0,
        })
        .await;
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("condition signal 7"), "{t}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn has_skill_needs_the_skill_and_a_cap_for_the_class() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  e.other:Message(15, "skills " .. tostring(e.other:HasSkill(0)) .. tostring(e.other:HasSkill(1))
    .. tostring(e.other:HasSkill(2)))
end"#,
        );
        s.cl(cid).unwrap().class_ = 1;
        let class = 1;
        let max = s.rules.i("Character:MaxLevel").clamp(1, 255) as u8;
        // skill 0 capped at `Character:MaxLevel` (`CanHaveSkill` reads that level), skill 1 not
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((class, max, 0), 5);
        {
            let c = s.cl(cid).unwrap();
            c.pp.skills[0] = 3;
            c.pp.skills[1] = 3;
            // skill 2 is capped for a rogue only: the character is a warrior and a rogue
            c.pp.skills[2] = 3;
            c.class_mask = (1 << 1) | (1 << 9);
        }
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((9, max, 2), 5);
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("skills truefalsetrue"), "{t}");
    }

    #[tokio::test]
    async fn skills_money_and_facing_reach_the_client_and_npc() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  e.other:AddMoneyToPP(1, 0, 0, 0)
  e.other:Message(15, "took " .. tostring(e.other:TakeMoneyFromPP(1000)) .. " "
    .. tostring(e.other:TakeMoneyFromPP(10)))
  e.other:SetSkill(3, 42)
  e.self:FaceTarget(e.other)
end"#,
        );
        {
            let c = s.cl(cid).unwrap();
            (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper) = (1, 0, 0, 5);
            c.position = [10.0, 0.0, 0.0, 0.0];
        }
        s.entity.npcs.get_mut(&nid).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        // the add is applied after the event, so the second take only sees the 5 copper left
        assert!(t.contains("took true false"), "{t}");
        let c = s.cl(cid).unwrap();
        assert_eq!(
            (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper),
            (0, 0, 0, 6)
        );
        let skills = c.pp.skills;
        assert_eq!(skills[3], 42);
        let n = s.entity.npcs.get(&nid).unwrap();
        assert!(
            matches!(
                n.mv.commands.back(),
                Some(crate::movement::Cmd::Rotate {
                    mode: crate::movement::Mode::Walking,
                    ..
                })
            ),
            "{:?}",
            n.mv.commands
        );
    }

    #[tokio::test]
    async fn quest_popups_carry_id_buttons_and_duration() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  eq.popup("Title", "Text", 9, 1, 5)
end"#,
        );
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        let c = s.cl(cid).unwrap();
        let p = c
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
            .map(|(_, b)| b.clone())
            .expect("popup");
        let u = |o: usize| u32::from_le_bytes(p[o..o + 4].try_into().unwrap());
        assert_eq!(&p[..6], b"Title\0");
        assert_eq!(&p[128..133], b"Text\0");
        // Buttons, Duration (ms), PopupID, NegativeID
        assert_eq!((u(4224), u(4228), u(4232), u(4236)), (1, 5000, 9, 0));
    }

    #[tokio::test]
    async fn line_of_sight_uses_the_zone_map() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  e.other:Message(15, "los " .. tostring(e.self:CheckLoS(e.other)) .. " "
    .. tostring(e.self:CheckLoSToLoc(-10, 0, 0)) .. " " .. tostring(e.self:CheckLoSToLoc(10, 0, 0, 2)))
end"#,
        );
        let say = |s: &mut Server| {
            s.quest_event_npc(
                crate::quest::Event::Say,
                nid,
                Some(eq_quest_lua::EntRef::client(u32::from(cid))),
                "hi",
                0,
                &[],
            )
        };
        s.cl(cid).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&nid).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        if s.zone.is_none() {
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
        }
        // no map: everything is seen (LOS_DEFAULT_CAN_SEE)
        s.zone.as_mut().unwrap().spawns.map = None;
        say(&mut s);
        s.quest_flush().await;
        assert!(texts(&mut s, cid).contains("los true true true"));
        s.cl(cid).unwrap().outbox.clear();
        // a v1 map with one wall at x = 5 (two triangles across y and z)
        let mut b = 0x0100_0000u32.to_le_bytes().to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        for tri in [
            [
                [5.0f32, -50.0, -50.0],
                [5.0, 50.0, -50.0],
                [5.0, 50.0, 50.0],
            ],
            [[5.0, -50.0, -50.0], [5.0, 50.0, 50.0], [5.0, -50.0, 50.0]],
        ] {
            for v in tri.iter().flatten() {
                b.extend(v.to_le_bytes());
            }
            b.extend([0u8; 16]);
        }
        s.zone.as_mut().unwrap().spawns.map = Some(eq_map::map::Map::from_bytes(&b).unwrap());
        say(&mut s);
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        assert!(t.contains("los false true false"), "{t}");
    }

    #[tokio::test]
    async fn ldon_points_and_wins_reach_the_profile() {
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  eq.add_ldon_points(1, 10)
  eq.add_ldon_win(2)
  e.other:Message(15, "ldon " .. e.other:GetLDoNPointsTheme(1) .. " " .. e.other:GetLDoNWins())
end"#,
        );
        {
            let c = s.cl(cid).unwrap();
            c.pp.ldon_points_guk = 5;
            c.pp.ldon_points_available = 5;
            c.pp.ldon_wins_mir = 1;
        }
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        // the reads see the profile as it was: the changes are applied after the event
        let t = texts(&mut s, cid);
        assert!(t.contains("ldon 5 1"), "{t}");
        let c = s.cl(cid).unwrap();
        let (guk, avail, mir) = (
            c.pp.ldon_points_guk,
            c.pp.ldon_points_available,
            c.pp.ldon_wins_mir,
        );
        assert_eq!((guk, avail, mir), (15, 15, 2));
    }

    #[tokio::test]
    async fn a_buried_corpse_in_the_zone_is_depopped() {
        use crate::death::Corpse;
        use crate::player_corpse::PlayerCorpseData;
        let (mut s, _cid, _nid) = setup("");
        let mut p = PlayerCorpseData::for_test(42, b"Owner");
        p.db_id = 900;
        let corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: Some(p),
        };
        let id = s.add_player_corpse(corpse, None);
        // another corpse id: this one stays
        s.quest_do(eq_quest_lua::HostAction::DepopBuriedCorpse {
            char_id: 42,
            corpse_id: 901,
        })
        .await;
        assert!(!s.entity.corpses[&id].loot.depop);
        s.quest_do(eq_quest_lua::HostAction::DepopBuriedCorpse {
            char_id: 42,
            corpse_id: 900,
        })
        .await;
        assert!(s.entity.corpses[&id].loot.depop);
        // the next Process removes it
        assert!(s.process_player_corpse(id).await);
    }

    #[tokio::test]
    async fn scripts_see_the_zone_corpses() {
        use crate::death::Corpse;
        use crate::player_corpse::PlayerCorpseData;
        let (mut s, cid, nid) = setup(
            r#"function event_say(e)
  local l = eq.get_entity_list()
  local out = ""
  for c in l:GetCorpseList().entries do
    out = out .. c:GetName() .. "=" .. tostring(c:IsPlayerCorpse()) .. ";"
  end
  e.other:Message(15, "corpses " .. out)
end"#,
        );
        let mk = |player: bool| Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: player.then(|| PlayerCorpseData::for_test(42, b"Owner")),
        };
        let p = s.add_player_corpse(mk(true), None);
        let pname = crate::pod::cstr(&s.entity.corpses[&p].spawn.spawn.name);
        let pname = String::from_utf8_lossy(&pname).into_owned();
        s.quest_event_npc(
            crate::quest::Event::Say,
            nid,
            Some(eq_quest_lua::EntRef::client(u32::from(cid))),
            "hi",
            0,
            &[],
        );
        s.quest_flush().await;
        let t = texts(&mut s, cid);
        assert!(t.contains(&format!("corpses {pname}=true;")), "{t}");
    }

    #[tokio::test]
    async fn event_tick_runs_every_six_seconds_and_delete_removes_a_corpse() {
        let (mut s, cid, nid) = setup(
            r#"local n = 0
function event_tick(e)
  n = n + 1
  e.self:Shout("tick " .. n)
end"#,
        );
        let start = crate::timer::current_time();
        s.entity.npcs.get_mut(&nid).unwrap().quest_tic = crate::timer::Timer::new(6000);
        crate::timer::set_for_test(start + 5000);
        s.process_npc_tick_events().await;
        s.quest_flush().await;
        assert!(!texts(&mut s, cid).contains("tick"));
        crate::timer::set_for_test(start + 6001);
        s.process_npc_tick_events().await;
        s.quest_flush().await;
        assert!(texts(&mut s, cid).contains("tick 1"));
        s.cl(cid).unwrap().outbox.clear();
        crate::timer::set_for_test(start + 12_002);
        s.process_npc_tick_events().await;
        s.quest_flush().await;
        assert!(texts(&mut s, cid).contains("tick 2"));

        // Corpse:Delete: the corpse depops (an NPC corpse here: no rows)
        use crate::death::Corpse;
        let corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(600_000),
            loot: crate::corpse::CorpseLoot::empty(20, 0),
            player: None,
        };
        let id = s.add_player_corpse(corpse, None);
        s.quest_do(eq_quest_lua::HostAction::CorpseDelete {
            corpse: u32::from(id),
        })
        .await;
        s.process_corpses().await;
        assert!(!s.entity.corpses.contains_key(&id));
    }

    /// client_process.cpp:1609: a coin move into the give window of an NPC saves the purse and sends nothing back
    /// (the client moved the coin itself). Before, this zone answered with an OP_MoneyUpdate of its own.
    #[tokio::test]
    async fn moving_coin_into_an_npcs_give_window_sends_no_money_update() {
        let (mut s, cid, npc) = setup("");
        s.entity.clients.get_mut(&cid).unwrap().trade.with = Some(npc);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        // MoveCoin_Struct {from_slot 1 (the purse), to_slot 3 (the window), cointype1 3, cointype2 3, amount 4}
        let mut d = vec![];
        for v in [1i32, 3, 3, 3, 4] {
            d.extend(v.to_le_bytes());
        }
        s.handle_move_coin(cid, &d).await;
        let c = &s.entity.clients[&cid];
        assert_eq!(({ c.pp.platinum }, c.trade.coin[3]), (6, 4));
        assert!(
            c.outbox
                .iter()
                .all(|(op, _)| *op != eq_rof2::ops::OP_MoneyUpdate),
            "{:?}",
            c.outbox.iter().map(|(op, _)| *op).collect::<Vec<_>>()
        );
    }
}
