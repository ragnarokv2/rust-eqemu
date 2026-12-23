//! `Bot::FinishTrade` and `Bot::PerformTradeWithClient` (zone/bot.cpp:4266-4890): what the owner of a bot gives it,
//! from the trade window (slots 3000-3007) or from the cursor (`^inventorygive`): each item goes to the first
//! slot it fits (in the order of the slots, or the slot asked for), what was there comes back to the owner, and
//! the bot's stats are worked out again.
//!
//! Each item moves with its row in one transaction (`bot_move_item`). Done: the bot
//! quest events are raised (`EVENT_TRADE` takes the items no slot takes when a bot script has it, `EVENT_EQUIP_ITEM_BOT`,
//! `EVENT_UNEQUIP_ITEM_BOT`). Not done: the partial stack rule that upstream marks as not implemented, and
//! `m_inv.PopItem` keeping the instance (the instance a bot returns is the one it holds).

use super::db;
use crate::Server;
use crate::inventory::{InvOp, item_link_inst};
use crate::inventory_profile::{InventoryProfile, invaug, invbag, invslot};
use crate::item_instance::ItemInstance;

/// `INVALID_INDEX`, `invslot::SLOT_INVALID`
const INVALID: i16 = -1;
/// `Chat::White`, `Chat::Yellow`
const WHITE: u32 = 0;
const YELLOW: u32 = 15;
/// `EQ::item::ItemTypeAugmentation`, `ItemType1HSlash` ..., `ItemTypeShield`
const TYPE_AUGMENTATION: u8 = 54;
const TYPE_1H_SLASH: u8 = 0;
const TYPE_2H_SLASH: u8 = 1;
const TYPE_1H_PIERCING: u8 = 2;
const TYPE_1H_BLUNT: u8 = 3;
const TYPE_2H_BLUNT: u8 = 4;
const TYPE_SHIELD: u8 = 8;
const TYPE_2H_PIERCING: u8 = 35;
const TYPE_MARTIAL: u8 = 45;
/// `ItemData::IsType2HWeapon`, `IsType1HWeapon`
fn is_2h(t: u8) -> bool {
    matches!(t, TYPE_2H_SLASH | TYPE_2H_BLUNT | TYPE_2H_PIERCING)
}
fn is_1h(t: u8) -> bool {
    matches!(
        t,
        TYPE_1H_BLUNT | TYPE_1H_SLASH | TYPE_1H_PIERCING | TYPE_MARTIAL
    )
}

// A unit test's failed write: `bot_move_item` writes nothing for (bot slot, is it a save to the bot).
#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_MOVE: std::cell::Cell<Option<(i16, bool)>> = const { std::cell::Cell::new(None) };
}

/// `Bot::BotTradeType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotTradeType {
    /// the trade window
    ClientNormal,
    /// the cursor (`^inventorygive`)
    ClientNoDropNoTrade,
}

struct ClientTrade {
    inst: ItemInstance,
    from_client_slot: i16,
    to_bot_slot: i16,
}

struct ClientReturn {
    inst: ItemInstance,
    from_bot_slot: i16,
    to_client_slot: i16,
}

impl Server {
    /// `Bot::FinishTrade(client, trade_type, chosen_slot)`
    pub(crate) async fn bot_finish_trade(
        &mut self,
        bot: u16,
        client: u16,
        trade_type: BotTradeType,
        chosen_slot: i16,
    ) {
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        // `GetOwner() != client`, a tradeskill object, `trade->state == Trading`. The C++ resets the caller's side only;
        // here both sides are given back, so a partner is told that its window is closed
        let with_player = c
            .trade
            .with
            .is_some_and(|w| self.entity.clients.contains_key(&w));
        if owner != Some(client)
            || self.tradeskills.objects.contains_key(&client)
            || c.trade.phase == crate::trade::TradePhase::Trading
        {
            self.trade_cancel_for(client, with_player).await;
            return;
        }
        match trade_type {
            BotTradeType::ClientNormal => {
                self.bot_perform_trade_with_client(
                    bot,
                    invslot::TRADE_BEGIN,
                    invslot::TRADE_END,
                    client,
                    INVALID,
                )
                .await;
            }
            BotTradeType::ClientNoDropNoTrade => {
                self.bot_perform_trade_with_client(
                    bot,
                    invslot::slotCursor,
                    invslot::slotCursor,
                    client,
                    chosen_slot,
                )
                .await;
            }
        }
    }

    /// `CalcBotStats(client->GetBotOption(Client::booStatsUpdate))`
    fn bot_recalc_for(&mut self, bot: u16, client: u16) {
        let cid = self
            .entity
            .clients
            .get(&client)
            .map_or(0, |c| c.character_id);
        let text = self.bot_commands.owner_opts.get(&(cid, 1)) == Some(&true);
        self.bot_calc_bot_stats(bot, text);
    }

    /// An item between the owner's inventory and the bot's slot, written as one transaction
    /// (`db::move_item`) behind the owner's queued saves; `owner` is the owner's side of it. False: nothing
    /// was written and the caller moves nothing.
    pub(crate) async fn bot_move_item(
        &mut self,
        client: u16,
        bot_id: u32,
        bot_slot: i16,
        bot_item: Option<&ItemInstance>,
        owner: impl FnOnce(&InventoryProfile) -> InvOp,
    ) -> bool {
        let entity = self.bot_by_bot_id(bot_id);
        let closed = entity
            .and_then(|b| self.entity.npcs.get(&b))
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.closed_slots.contains(&bot_slot));
        if closed {
            return false;
        }
        #[cfg(test)]
        if FAIL_MOVE.get() == Some((bot_slot, bot_item.is_some())) {
            return false;
        }
        let Some(c) = self.entity.clients.get(&client) else {
            return false;
        };
        // `lock_character` drops the queued saves; this write goes past the queue
        if self.writer.is_locked(c.character_id) {
            return false;
        }
        #[cfg(test)]
        if self.db.is_none() {
            return true; // a unit test's database: nothing to write
        }
        if !c.items.loaded {
            return false;
        }
        let (cid, op) = (c.character_id, owner(&c.items.inv));
        // not written (or a save lost): the move would land before them, or on top of what they never wrote
        if self.writer.flush_at(cid, "bot_move_item").await.is_err() {
            return false;
        }
        let item = bot_item.map_or_else(
            || entity.map_or(0, |b| self.bot_item_by_slot(b, bot_slot)),
            |i| i.id(),
        );
        match db::move_item(
            &self.db,
            bot_id,
            bot_slot as u32,
            bot_item,
            Some((cid, &op)),
        )
        .await
        {
            db::Moved::Yes => true,
            db::Moved::No => false,
            db::Moved::Unknown => {
                if let Some(b) = entity
                    .and_then(|b| self.entity.npcs.get_mut(&b))
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.closed_slots.push(bot_slot);
                }
                crate::log!(
                    Error,
                    "Bot item write unknown: character [{cid}] bot [{bot_id}] slot [{bot_slot}] item [{item}]: no reply to the COMMIT and the row cannot be read. Check the character's and the bot's rows"
                );
                false
            }
        }
    }

    fn client_msg(&mut self, client: u16, color: u32, text: &str) {
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.message(color, text);
        }
    }

    /// `Bot::PerformTradeWithClient(begin_slot_id, end_slot_id, client, chosen_slot)`
    pub(crate) async fn bot_perform_trade_with_client(
        &mut self,
        bot: u16,
        begin: i16,
        end: i16,
        client: u16,
        chosen_slot: i16,
    ) {
        let bot_equip_order: Vec<i16> = if chosen_slot != INVALID {
            vec![chosen_slot]
        } else {
            (0..=invslot::EQUIPMENT_END).collect()
        };
        let Some((owner, bot_id, class, level, base_race, name)) =
            self.entity.npcs.get(&bot).and_then(|n| {
                let b = n.bot.as_deref()?;
                Some((
                    b.owner,
                    b.bot_id,
                    n.class_,
                    n.level,
                    b.base_race,
                    eq_db_repos::latin1_decode(&n.name),
                ))
            })
        else {
            return;
        };
        if owner != Some(client) {
            self.client_msg(
                client,
                WHITE,
                "You are not the owner of this bot, the trade has been cancelled.",
            );
            self.trade_cancel_for(client, false).await;
            return;
        }
        let cancel_text = |text: &str| text.to_string();
        let illegal = if begin != invslot::TRADE_BEGIN && begin != invslot::slotCursor {
            Some(
                "Trade request processing from illegal 'begin' slot, the trade has been cancelled.",
            )
        } else if end != invslot::TRADE_END && end != invslot::slotCursor {
            Some("Trade request processing from illegal 'end' slot, the trade has been cancelled.")
        } else if (begin == invslot::slotCursor) != (end == invslot::slotCursor) {
            Some("Trade request processing illegal slot range, the trade has been cancelled.")
        } else if end < begin {
            Some("Trade request processing in reverse slot order, the trade has been cancelled.")
        } else {
            None
        };
        if let Some(t) = illegal {
            self.client_msg(client, WHITE, &cancel_text(t));
            self.trade_cancel_for(client, false).await;
            return;
        }
        let client_engaged = self
            .entity
            .clients
            .get(&client)
            .is_some_and(|c| c.vitals.aggro_count > 0);
        let bot_engaged = self.entity.npcs.get(&bot).is_some_and(|n| n.is_engaged());
        if client_engaged || bot_engaged {
            self.client_msg(
                client,
                YELLOW,
                "You may not perform a trade while engaged, the trade has been cancelled!",
            );
            self.trade_cancel_for(client, false).await;
            return;
        }

        let mut client_trade: Vec<ClientTrade> = vec![];
        let mut client_return: Vec<ClientReturn> = vec![];
        // EVENT_TRADE of a bot script takes over the items the bot cannot use (it returns them itself)
        let trade_event_exists = self
            .quests
            .as_ref()
            .is_some_and(|q| q.bot_has_sub(crate::quest::Event::Trade));
        let mut event_trade: Vec<ClientTrade> = vec![];
        let fv = self.rules.i("World:FVNoDropFlag");
        let stack_min = self.rules.i("Bots:StackSizeMin");
        let any_class_gear = self.rules.b("Bots:AllowBotEquipAnyClassGear");
        let any_race_gear = self.rules.b("Bots:AllowBotEquipAnyRaceGear");

        // pre-checks for incoming illegal transfers
        for trade_index in begin..=end {
            let Some(inst) = self
                .entity
                .clients
                .get(&client)
                .and_then(|c| c.items.inv.get(trade_index).cloned())
            else {
                continue;
            };
            let link = item_link_inst(&inst);
            if trade_index != invslot::slotCursor && !inst.is_droppable(true, fv) {
                crate::log!(
                    Error,
                    "trade hack detected by [{}] with [{name}].",
                    self.name_of(client)
                );
                self.client_msg(
                    client,
                    WHITE,
                    "Trade hack detected, the trade has been cancelled.",
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
            if stack_min != -1 {
                if inst.is_stackable() && i32::from(inst.charges) < stack_min {
                    if trade_event_exists {
                        event_trade.push(ClientTrade {
                            inst,
                            from_client_slot: trade_index,
                            to_bot_slot: INVALID,
                        });
                        continue;
                    }
                    self.client_msg(
                        client,
                        YELLOW,
                        &format!(
                            "{link} is too small of a stack, you need atleast {stack_min}, the trade has been cancelled!"
                        ),
                    );
                    self.trade_cancel_for(client, false).await;
                    return;
                }
            } else if inst.is_stackable() && inst.charges < inst.item.StackSize {
                self.client_msg(
                    client,
                    YELLOW,
                    &format!(
                        "{link} is only a partially stacked item, the trade has been cancelled!"
                    ),
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
            for m in 0..invaug::SOCKET_COUNT {
                let Some(aug) = inst.augment(m as u8) else {
                    continue;
                };
                if !self.bot_check_lore_conflict(bot, &aug.item) {
                    continue;
                }
                let alink = item_link_inst(aug);
                self.client_msg(
                    client,
                    YELLOW,
                    &format!("{name} already has {alink}, the trade has been cancelled!"),
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
            if self.bot_check_lore_conflict(bot, &inst.item) {
                if trade_event_exists {
                    event_trade.push(ClientTrade {
                        inst,
                        from_client_slot: trade_index,
                        to_bot_slot: INVALID,
                    });
                    continue;
                }
                self.client_msg(
                    client,
                    YELLOW,
                    &format!("This bot already has {link}, the trade has been cancelled!"),
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
            if !inst.is_class_common() {
                if trade_event_exists {
                    event_trade.push(ClientTrade {
                        inst,
                        from_client_slot: trade_index,
                        to_bot_slot: INVALID,
                    });
                    continue;
                }
                self.trade_cancel_for(client, false).await;
                return;
            }
            // ItemInstance::IsClassEquipable / IsRaceEquipable: never for an item with no slot
            let class_ok = inst.item.Slots != 0
                && u32::from(crate::item_data::player_class_bit(u16::from(class)))
                    & inst.item.Classes
                    != 0;
            let race_ok = inst.item.Slots != 0
                && u32::from(crate::item_data::player_race_bit(base_race)) & inst.item.Races != 0;
            if (!class_ok && !any_class_gear)
                || level < inst.item.ReqLevel
                || (!race_ok && !any_race_gear)
            {
                if trade_event_exists {
                    event_trade.push(ClientTrade {
                        inst,
                        from_client_slot: trade_index,
                        to_bot_slot: INVALID,
                    });
                    continue;
                }
                self.trade_cancel_for(client, false).await;
                return;
            }
            client_trade.push(ClientTrade {
                inst,
                from_client_slot: trade_index,
                to_bot_slot: INVALID,
            });
        }

        // check for incoming lore hacks
        for t in &client_trade {
            if t.inst.item.LoreFlag == 0 {
                continue;
            }
            for o in &client_trade {
                if o.from_client_slot == t.from_client_slot || o.inst.item.LoreFlag == 0 {
                    continue;
                }
                if (t.inst.item.LoreGroup == -1 && o.inst.item.ID == t.inst.item.ID)
                    || (t.inst.item.LoreGroup > 0 && o.inst.item.LoreGroup == t.inst.item.LoreGroup)
                {
                    crate::log!(
                        Error,
                        "trade hack detected by [{}] with [{name}].",
                        self.name_of(client)
                    );
                    self.client_msg(
                        client,
                        WHITE,
                        "Trade hack detected, the trade has been cancelled.",
                    );
                    self.trade_cancel_for(client, false).await;
                    return;
                }
            }
        }

        // find equipment slots
        let can_dual_wield =
            i32::from(self.bot_max_skill(eq_formulas::mob::skill::DUAL_WIELD, class, level)) > 0;
        let mut melee_2h_weapon = false;
        let mut melee_secondary = false;
        const STAGE_EMPTY: u8 = 1;
        const STAGE_REPLACEABLE: u8 = 2;
        for stage in STAGE_EMPTY..=STAGE_REPLACEABLE {
            for ti in 0..client_trade.len() {
                if client_trade[ti].to_bot_slot != INVALID {
                    continue;
                }
                let inst = client_trade[ti].inst.clone();
                for &index in &bot_equip_order {
                    if inst.item.Slots & (1u32 << index) == 0 {
                        continue;
                    }
                    if inst.item.ItemType == TYPE_AUGMENTATION {
                        continue;
                    }
                    if stage != STAGE_REPLACEABLE && self.bot_item(bot, index).is_some() {
                        continue;
                    }
                    let slot_taken = client_trade.iter().enumerate().any(|(oi, o)| {
                        oi != ti
                            && o.from_client_slot != client_trade[ti].from_client_slot
                            && o.to_bot_slot == index
                    });
                    if slot_taken {
                        continue;
                    }
                    if index == invslot::slotPrimary {
                        if is_2h(inst.item.ItemType) {
                            if melee_secondary {
                                continue;
                            }
                            melee_2h_weapon = true;
                            if let Some(w) = self.bot_worn_instance(bot, invslot::slotSecondary) {
                                client_return.push(ClientReturn {
                                    inst: w,
                                    from_bot_slot: invslot::slotSecondary,
                                    to_client_slot: INVALID,
                                });
                            }
                        }
                    } else if index == invslot::slotSecondary {
                        if melee_2h_weapon {
                            continue;
                        }
                        if (can_dual_wield && is_1h(inst.item.ItemType))
                            || inst.item.ItemType == TYPE_SHIELD
                            || !inst.is_weapon()
                        {
                            melee_secondary = true;
                            if let Some(w) = self.bot_worn_instance(bot, invslot::slotPrimary)
                                && is_2h(w.item.ItemType)
                            {
                                client_return.push(ClientReturn {
                                    inst: w,
                                    from_bot_slot: invslot::slotPrimary,
                                    to_client_slot: INVALID,
                                });
                            }
                        } else {
                            continue;
                        }
                    }
                    client_trade[ti].to_bot_slot = index;
                    if let Some(w) = self.bot_worn_instance(bot, index) {
                        client_return.push(ClientReturn {
                            inst: w,
                            from_bot_slot: index,
                            to_client_slot: INVALID,
                        });
                    }
                    break;
                }
            }
        }

        // move unassignable items from the trade list to the event list (a bot script takes them) or the return list
        let mut keep = vec![];
        for t in client_trade {
            if t.to_bot_slot == INVALID && trade_event_exists {
                event_trade.push(t);
            } else if t.to_bot_slot == INVALID {
                client_return.push(ClientReturn {
                    inst: t.inst,
                    from_bot_slot: t.from_client_slot,
                    to_client_slot: INVALID,
                });
            } else {
                keep.push(t);
            }
        }
        let client_trade = keep;

        // out-going return checks for the client
        for ri in 0..client_return.len() {
            let inst = client_return[ri].inst.clone();
            let link = item_link_inst(&inst);
            let conflict =
                self.entity.clients.get(&client).is_some_and(|c| {
                    crate::inventory::check_lore_conflict(&c.items.inv, &inst.item)
                });
            if conflict {
                self.client_msg(
                    client,
                    YELLOW,
                    &format!("You already have {link}, the trade has been cancelled!"),
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
            if client_return[ri].from_bot_slot == invslot::slotCursor {
                client_return[ri].to_client_slot = invslot::slotCursor;
            } else {
                let mut general = invslot::GENERAL_BEGIN;
                let mut bag = invbag::SLOT_BEGIN as u8;
                loop {
                    // an empty slot: the C++ puts a returned stack over the owner's part stack and destroys it
                    let test = self.entity.clients.get(&client).map_or(INVALID, |c| {
                        c.items
                            .inv
                            .find_empty_slot_for_trade_item(&inst, general, bag)
                    });
                    if test == INVALID {
                        break;
                    }
                    let taken = client_return.iter().enumerate().any(|(oi, o)| {
                        oi != ri
                            && o.from_bot_slot != client_return[ri].from_bot_slot
                            && o.to_client_slot == test
                            && test != invslot::slotCursor
                    });
                    if taken {
                        if (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).contains(&test) {
                            general += 1;
                            bag = invbag::SLOT_BEGIN as u8;
                        } else {
                            general = InventoryProfile::calc_slot_id(test);
                            bag = InventoryProfile::calc_bag_idx(test) + 1;
                            if i16::from(bag) >= invbag::SLOT_COUNT {
                                general += 1;
                                bag = invbag::SLOT_BEGIN as u8;
                            }
                        }
                        continue;
                    }
                    client_return[ri].to_client_slot = test;
                    break;
                }
            }
            if client_return[ri].to_client_slot == INVALID {
                self.client_msg(
                    client,
                    YELLOW,
                    "You do not have room to complete this trade, the trade has been cancelled!",
                );
                self.trade_cancel_for(client, false).await;
                return;
            }
        }

        // perform the actual trades: the returns first
        let mut taken_off = false;
        for r in client_return {
            if r.from_bot_slot == invslot::slotCursor {
                // a failed trade return: no movement
            } else if (invslot::TRADE_BEGIN..=invslot::TRADE_END).contains(&r.from_bot_slot) {
                let popped = self
                    .entity
                    .clients
                    .get_mut(&client)
                    .and_then(|c| c.items.inv.pop_item(r.from_bot_slot));
                if let Some(inst) = popped {
                    self.return_trade_item(client, r.from_bot_slot, r.to_client_slot, inst, true)
                        .await;
                }
            } else {
                // a successful trade return: the bot's item (m_inv.PopItem)
                let popped = self.bot_worn_instance(bot, r.from_bot_slot);
                if let Some(back) = &popped
                    && !self
                        .bot_move_item(client, bot_id, r.from_bot_slot, None, |inv| {
                            if r.to_client_slot == invslot::slotCursor {
                                let mut cursor = inv.cursor.clone();
                                cursor.push_back(back.clone());
                                InvOp::Cursor(cursor)
                            } else {
                                InvOp::Slot(r.to_client_slot, Some(back.clone()))
                            }
                        })
                        .await
                {
                    // the bot keeps it, so nothing more goes into the bot's slots
                    self.bot_owner_message(
                        bot,
                        &format!(
                            "Failed to delete item by slot from slot {}.",
                            r.from_bot_slot
                        ),
                    );
                    if taken_off {
                        self.bot_recalc_for(bot, client);
                    }
                    self.trade_cancel_for(client, false).await;
                    return;
                }
                taken_off |= popped.is_some();
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.worn.retain(|w| w.slot != r.from_bot_slot);
                }
                self.bot_remove_equip_item(bot, r.from_bot_slot);
                if let Some(back) = &popped {
                    self.bot_item_event(
                        bot,
                        crate::quest::Event::UnequipItemBot,
                        back,
                        r.from_bot_slot,
                    );
                }
                if let Some(back) = popped {
                    self.bot_owner_message(
                        bot,
                        &format!("I have returned {}.", item_link_inst(&back)),
                    );
                    self.put_item_in_inventory(client, r.to_client_slot, back, true)
                        .await;
                }
            }
        }

        // the trades now go in as empty slot inserts
        let mut accepted = 0;
        // the slots of items whose row did not save: theirs to keep, also from the script below
        let mut kept = vec![];
        for t in client_trade {
            // attuned in a worn slot when it can be, and the row says so (upstream writes the unattuned item and
            // attunes it again at the load)
            let mut inst = t.inst.clone();
            if (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&t.to_bot_slot)
                && inst.item.Attuneable != 0
            {
                inst.attuned = true;
            }
            let saved = self
                .bot_move_item(client, bot_id, t.to_bot_slot, Some(&inst), |inv| {
                    if t.from_client_slot == invslot::slotCursor {
                        InvOp::Cursor(inv.cursor.iter().skip(1).cloned().collect())
                    } else {
                        InvOp::Slot(t.from_client_slot, None)
                    }
                })
                .await;
            if !saved {
                // the item stays with the owner (the C++ takes it, and it is then nowhere)
                self.bot_owner_message(
                    bot,
                    &format!("Failed to save item by slot to slot {}.", t.to_bot_slot),
                );
                kept.push(t.from_client_slot);
                continue;
            }
            accepted += 1;
            self.bot_owner_message(
                bot,
                &format!("I have accepted {}.", item_link_inst(&t.inst)),
            );
            self.bot_put_item(bot, t.to_bot_slot, &inst);
            self.bot_add_equip_item(bot, t.to_bot_slot, inst.id());
            self.bot_item_event(bot, crate::quest::Event::EquipItemBot, &inst, t.to_bot_slot);
            self.delete_item_in_inventory(
                client,
                t.from_client_slot,
                0,
                t.from_client_slot == invslot::slotCursor,
                true,
            )
            .await;
        }
        // `if (accepted_count)` upstream, where a return always comes with one; here a save can have failed
        if accepted > 0 || taken_off {
            self.bot_recalc_for(bot, client);
        }
        if !event_trade.is_empty() {
            // the items of the trade slots (the cursor for ^inventorygive), null where empty, go to the script and
            // are taken from the client
            let range: Vec<i16> = if begin == invslot::slotCursor {
                vec![invslot::slotCursor]
            } else {
                (invslot::TRADE_BEGIN..=invslot::TRADE_END).collect()
            };
            let mut items = vec![];
            let npc_type = self.entity.npcs.get(&bot).map_or(0, |n| n.npc_type.npc_id);
            for i in range {
                let inst = self
                    .entity
                    .clients
                    .get(&client)
                    .filter(|_| !kept.contains(&i))
                    .and_then(|c| c.items.inv.get(i).cloned());
                let inst = inst.map(|mut inst| {
                    self.handin_note(&mut inst, npc_type);
                    inst
                });
                items.push(inst.as_ref().map(crate::item_scripts::item_info));
                if let Some(inst) = inst {
                    self.delete_item_in_inventory(client, i, 0, i == invslot::slotCursor, true)
                        .await;
                    self.give_back_contents(client, inst).await;
                }
            }
            self.quest_event_bot_items(
                crate::quest::Event::Trade,
                bot,
                Some(eq_quest_lua::EntRef::client(u32::from(client))),
                "",
                0,
                items,
            );
            self.bot_calc_bot_stats(bot, false);
        }
    }

    /// `parse->EventBot(EVENT_EQUIP_ITEM_BOT / EVENT_UNEQUIP_ITEM_BOT, bot, nullptr, "<quantity> <slot>", item id,
    /// &{item})`
    pub(crate) fn bot_item_event(
        &mut self,
        bot: u16,
        event: crate::quest::Event,
        inst: &ItemInstance,
        slot: i16,
    ) {
        let qty = if inst.is_stackable() {
            i32::from(inst.charges)
        } else {
            1
        };
        self.quest_event_bot_items(
            event,
            bot,
            None,
            &format!("{qty} {slot}"),
            inst.id(),
            vec![Some(crate::item_scripts::item_info(inst))],
        );
    }
}
