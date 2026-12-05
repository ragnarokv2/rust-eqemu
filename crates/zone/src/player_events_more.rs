//! Player event bodies with nested lists (common/events/player_events.h): the trade between two players and the
//! hand-in to an NPC. Field order is the C++ struct's, as in player_events.rs.

use crate::Server;
use crate::item_instance::ItemInstance;
use crate::player_events::{body, kind};
use serde_json::Value;

fn js(s: &str) -> String {
    Value::from(s).to_string()
}

fn item_name(inst: &ItemInstance) -> String {
    eq_db_repos::latin1_decode(&crate::pod::cstr(&{ inst.item.Name }))
}

fn aug_name(inst: &ItemInstance, i: u8) -> String {
    inst.augment(i).map(item_name).unwrap_or_default()
}

/// A `body` whose values are already JSON text (nested objects and arrays)
fn raw(fields: &[(&str, String)]) -> String {
    let v: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}:{v}", js(k)))
        .collect();
    format!("{{{}}}", v.join(","))
}

/// `PlayerEvent::TradeItemEntry` (its cereal `save`: augments only when set, `in_bag` only when true)
fn trade_entry(slot: i32, inst: &ItemInstance, in_bag: bool) -> String {
    let mut f: Vec<(&str, Value)> =
        vec![("slot", slot.into()), ("item_id", { inst.item.ID }.into())];
    const IDS: [&str; 6] = [
        "augment_1_id",
        "augment_2_id",
        "augment_3_id",
        "augment_4_id",
        "augment_5_id",
        "augment_6_id",
    ];
    const NAMES: [&str; 6] = [
        "augment_1_name",
        "augment_2_name",
        "augment_3_name",
        "augment_4_name",
        "augment_5_name",
        "augment_6_name",
    ];
    for i in 0..6u8 {
        let id = inst.augment(i).map_or(0, |a| a.item.ID);
        if id != 0 {
            f.push((IDS[i as usize], id.into()));
        }
        let n = aug_name(inst, i);
        if !n.is_empty() {
            f.push((NAMES[i as usize], n.into()));
        }
    }
    f.push(("item_name", item_name(inst).into()));
    f.push(("charges", (inst.charges as u16).into()));
    if in_bag {
        f.push(("in_bag", true.into()));
    }
    body(&f)
}

fn money(platinum: u32, gold: u32, silver: u32, copper: u32) -> String {
    format!("{{\"platinum\":{platinum},\"gold\":{gold},\"silver\":{silver},\"copper\":{copper}}}")
}

/// One item a player gave an NPC (`PlayerEvent::HandinEntry`)
#[derive(Clone)]
pub struct HandinItem {
    pub slot: u8,
    json: String,
}

impl HandinItem {
    pub fn new(slot: u8, inst: &ItemInstance) -> HandinItem {
        let ids: Vec<String> = (0..6u8)
            .map(|i| inst.augment(i).map_or(0, |a| a.item.ID).to_string())
            .collect();
        let names: Vec<String> = (0..6u8).map(|i| js(&aug_name(inst, i))).collect();
        let json = raw(&[
            ("item_id", { inst.item.ID }.to_string()),
            ("item_name", js(&item_name(inst))),
            ("augment_ids", format!("[{}]", ids.join(","))),
            ("augment_names", format!("[{}]", names.join(","))),
            ("charges", (inst.charges.max(1) as u16).to_string()),
            ("attuned", inst.attuned.to_string()),
        ]);
        HandinItem { slot, json }
    }
}

impl Server {
    /// `Client::PlayerTradeEventLog(a's trade, b's trade)`: sent once for each side, as the C++ does.
    #[inline(never)]
    pub fn pe_trade(&mut self, a: u16, b: u16) {
        if !self.pe_enabled(kind::TRADE) {
            return;
        }
        let side = |s: &Server, id: u16| -> (u32, String, [u32; 4], String) {
            let Some(c) = s.entity.clients.get(&id) else {
                return (0, String::new(), [0; 4], "[]".into());
            };
            let mut items = vec![];
            for slot in crate::inventory_profile::invslot::TRADE_BEGIN
                ..=crate::inventory_profile::invslot::TRADE_END
            {
                let Some(i) = c.items.inv.get(slot) else {
                    continue;
                };
                items.push(trade_entry(i32::from(slot), i, false));
                if i.is_class_bag() {
                    for (idx, bi) in &i.contents {
                        items.push(trade_entry(i32::from(*idx), bi, true));
                    }
                }
            }
            (
                c.character_id,
                eq_db_repos::latin1_decode(&crate::npc::remove_numbers(&c.name)),
                c.trade.coin,
                format!("[{}]", items.join(",")),
            )
        };
        let (ida, na, ca, ia) = side(self, a);
        let (idb, nb, cb, ib) = side(self, b);
        // coin is [copper, silver, gold, platinum]
        let data = raw(&[
            ("character_1_id", ida.to_string()),
            ("character_1_name", js(&na)),
            ("character_2_id", idb.to_string()),
            ("character_2_name", js(&nb)),
            ("character_1_give_money", money(ca[3], ca[2], ca[1], ca[0])),
            ("character_2_give_money", money(cb[3], cb[2], cb[1], cb[0])),
            ("character_1_give_items", ia),
            ("character_2_give_items", ib),
        ]);
        self.record_player_event(a, kind::TRADE, data.clone());
        self.record_player_event(b, kind::TRADE, data);
    }

    /// `Client::BuyTraderItem`: TRADER_PURCHASE for the buyer and TRADER_SELL for the trader
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn pe_trader_sale(
        &mut self,
        buyer: u16,
        trader: u16,
        buy: &ItemInstance,
        price: u32,
        quantity: u32,
        charges: i32,
    ) {
        let (pk, sk) = (kind::TRADER_PURCHASE, kind::TRADER_SELL);
        if !self.pe_enabled(pk) && !self.pe_enabled(sk) {
            return;
        }
        let (bid, bname, bbal) =
            self.entity
                .clients
                .get(&buyer)
                .map_or((0, String::new(), 0), |c| {
                    (
                        c.character_id,
                        eq_db_repos::latin1_decode(&crate::npc::remove_numbers(&c.name)),
                        c.get_carried_money(),
                    )
                });
        let (tid, tname, tbal) =
            self.entity
                .clients
                .get(&trader)
                .map_or((0, String::new(), 0), |c| {
                    (
                        c.character_id,
                        eq_db_repos::latin1_decode(&crate::npc::remove_numbers(&c.name)),
                        c.get_carried_money(),
                    )
                });
        let total = u64::from(price) * u64::from(quantity);
        let mk =
            |who_id: u32, who_name: &str, who_key: &'static str, id_key: &'static str, bal: u64| {
                let mut f: Vec<(&str, Value)> = vec![("item_id", { buy.item.ID }.into())];
                crate::player_events::push_augments(&mut f, buy);
                f.push(("item_name", item_name(buy).into()));
                f.push((id_key, who_id.into()));
                f.push((who_key, who_name.into()));
                f.push(("price", price.into()));
                f.push(("quantity", quantity.into()));
                f.push(("charges", charges.into()));
                f.push(("total_cost", total.into()));
                f.push(("player_money_balance", bal.into()));
                body(&f)
            };
        if self.pe_enabled(pk) {
            let d = mk(tid, &tname, "trader_name", "trader_id", bbal);
            self.record_player_event(buyer, pk, d);
        }
        if self.pe_enabled(sk) {
            let d = mk(bid, &bname, "buyer_name", "buyer_id", tbal);
            self.record_player_event(trader, sk, d);
        }
    }

    /// PARCEL_SEND (`to` set) or PARCEL_RETRIEVE: one event for the parcel and one for each item in its bag.
    /// A row is (item id, augment ids, quantity); the augment ids are left out when 0.
    #[inline(never)]
    pub fn pe_parcel(
        &mut self,
        id: u16,
        to: Option<&str>,
        from: &str,
        sent: i64,
        rows: &[(u32, [u32; 6], u32)],
    ) {
        let k = if to.is_some() {
            kind::PARCEL_SEND
        } else {
            kind::PARCEL_RETRIEVE
        };
        if !self.pe_enabled(k) {
            return;
        }
        const AUG: [&str; 6] = [
            "augment_1_id",
            "augment_2_id",
            "augment_3_id",
            "augment_4_id",
            "augment_5_id",
            "augment_6_id",
        ];
        for (item, augs, qty) in rows {
            let mut f: Vec<(&str, Value)> = vec![("item_id", (*item).into())];
            for (i, a) in augs.iter().enumerate() {
                if *a != 0 {
                    f.push((AUG[i], (*a).into()));
                }
            }
            f.push(("quantity", (*qty).into()));
            f.push(("from_player_name", from.into()));
            if let Some(t) = to {
                f.push(("to_player_name", t.into()));
            }
            f.push(("sent_date", (sent as u32).into()));
            self.record_player_event(id, k, body(&f));
        }
    }

    /// GUILD_TRIBUTE_DONATE_ITEM (charges and `attuned` are left at 0 by the C++, so they are not written)
    #[inline(never)]
    pub fn pe_guild_tribute_item(&mut self, id: u16, inst: &ItemInstance, favor: u32) {
        if !self.pe_enabled(kind::GUILD_TRIBUTE_DONATE_ITEM) {
            return;
        }
        let mut f: Vec<(&str, Value)> = vec![("item_id", { inst.item.ID }.into())];
        crate::player_events::push_augments(&mut f, inst);
        f.push(("guild_favor", favor.into()));
        self.record_player_event(id, kind::GUILD_TRIBUTE_DONATE_ITEM, body(&f));
    }

    /// GUILD_TRIBUTE_DONATE_PLAT
    #[inline(never)]
    pub fn pe_guild_tribute_plat(&mut self, id: u16, plat: u32, favor: u32) {
        let data = crate::pe_body!("plat" => plat, "guild_favor" => favor);
        self.record_player_event(id, kind::GUILD_TRIBUTE_DONATE_PLAT, data);
    }

    /// GUILD_BANK_DEPOSIT / WITHDRAWAL / MOVE_TO_BANK_AREA (`GuildBankTransaction`; `permission` stays 0)
    #[inline(never)]
    pub fn pe_guild_bank(
        &mut self,
        id: u16,
        event: i32,
        row: &eq_db_repos::tables::guild_bank::GuildBank,
        quantity: u32,
    ) {
        if !self.pe_enabled(event) {
            return;
        }
        let guild = self.entity.clients.get(&id).map_or(0, |c| c.guild_id);
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let mut f: Vec<(&str, Value)> = vec![
            ("char_id", cid.into()),
            ("guild_id", guild.into()),
            ("item_id", row.item_id.into()),
        ];
        const K: [&str; 6] = [
            "aug_slot_one",
            "aug_slot_two",
            "aug_slot_three",
            "aug_slot_four",
            "aug_slot_five",
            "aug_slot_six",
        ];
        let augs = [
            row.augment_one_id,
            row.augment_two_id,
            row.augment_three_id,
            row.augment_four_id,
            row.augment_five_id,
            row.augment_six_id,
        ];
        for (i, a) in augs.iter().enumerate() {
            if *a != 0 {
                f.push((K[i], (*a).into()));
            }
        }
        f.push(("quantity", quantity.into()));
        f.push(("permission", 0u32.into()));
        self.record_player_event(id, event, body(&f));
    }

    /// EVOLVE_ITEM (`EvolvingItemsManager::LoadPlayerEvent`)
    #[inline(never)]
    pub fn pe_evolve(&mut self, id: u16, status: &str, inst: &ItemInstance) {
        if !self.pe_enabled(kind::EVOLVE_ITEM) {
            return;
        }
        let data = crate::pe_body!(
            "status" => status,
            "item_id" => { inst.item.ID },
            "unique_id" => inst.evolving.id,
            "item_name" => item_name(inst),
            "level" => u32::from({ inst.item.EvolvingLevel }),
            "progression" => inst.evolving.progression,
        );
        self.record_player_event(id, kind::EVOLVE_ITEM, data);
    }

    /// BARTER_TRANSACTION of a sale in one zone: the compensation items are multiplied by the quantity sold
    #[inline(never)]
    pub fn pe_barter(&mut self, id: u16, status: &str, s: &eq_rof2::cereal::SellItem) {
        if !self.pe_enabled(kind::BARTER_TRANSACTION) {
            return;
        }
        let name = |b: &[u8]| {
            eq_db_repos::latin1_decode(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
        };
        let trade: Vec<(u32, u32, u32, String)> = s
            .trade_items
            .iter()
            .map(|t| {
                (
                    t.item_id,
                    t.item_quantity.wrapping_mul(s.seller_quantity),
                    t.item_icon,
                    name(&t.item_name),
                )
            })
            .collect();
        self.pe_barter_raw(
            id,
            status,
            s.item_id,
            s.seller_quantity,
            &name(&s.item_name),
            &trade,
            &name(&s.buyer_name),
            &name(&s.seller_name),
            u64::from(s.item_cost) * u64::from(s.seller_quantity),
        );
    }

    /// BARTER_TRANSACTION from its parts (a sale between two zones knows less than the one-zone sale)
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn pe_barter_raw(
        &mut self,
        id: u16,
        status: &str,
        item_id: u32,
        quantity: u32,
        item_name: &str,
        trade: &[(u32, u32, u32, String)],
        buyer: &str,
        seller: &str,
        total: u64,
    ) {
        if !self.pe_enabled(kind::BARTER_TRANSACTION) {
            return;
        }
        let trade: Vec<String> = trade
            .iter()
            .map(|(i, q, icon, n)| {
                raw(&[
                    ("item_id", i.to_string()),
                    ("item_quantity", q.to_string()),
                    ("item_icon", icon.to_string()),
                    ("item_name", js(n)),
                ])
            })
            .collect();
        let data = raw(&[
            ("status", js(status)),
            ("item_id", item_id.to_string()),
            ("item_quantity", quantity.to_string()),
            ("item_name", js(item_name)),
            ("trade_items", format!("[{}]", trade.join(","))),
            ("buyer_name", js(buyer)),
            ("seller_name", js(seller)),
            ("total_cost", total.to_string()),
        ]);
        self.record_player_event(id, kind::BARTER_TRANSACTION, data);
    }
    /// BARTER_TRANSACTION of the seller's side of a sale between two zones (no compensation items)
    #[inline(never)]
    pub fn pe_barter_escrow(
        &mut self,
        id: u16,
        status: &str,
        sale: (&[u8], u32, u32),
        buyer: &[u8],
        total: u64,
    ) {
        if !self.pe_enabled(kind::BARTER_TRANSACTION) {
            return;
        }
        let (seller, item_id, quantity) = sale;
        let name = self
            .get_item(item_id)
            .map(|i| crate::item_data::ItemDataExt::name(&*i).to_string())
            .unwrap_or_default();
        self.pe_barter_raw(
            id,
            status,
            item_id,
            quantity,
            &name,
            &[],
            &eq_db_repos::latin1_decode(buyer),
            &eq_db_repos::latin1_decode(seller),
            total,
        );
    }

    /// TRADER_PURCHASE of a purchase by parcel from the search window
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub fn pe_trader_parcel_purchase(
        &mut self,
        id: u16,
        buy: &ItemInstance,
        trader_id: u32,
        trader_name: &str,
        price: u32,
        quantity: u32,
        charges: i32,
        total: u64,
    ) {
        if !self.pe_enabled(kind::TRADER_PURCHASE) {
            return;
        }
        let bal = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.get_carried_money());
        let mut f: Vec<(&str, Value)> = vec![("item_id", { buy.item.ID }.into())];
        crate::player_events::push_augments(&mut f, buy);
        f.push(("item_name", item_name(buy).into()));
        f.push(("trader_id", trader_id.into()));
        f.push(("trader_name", trader_name.into()));
        f.push(("price", price.into()));
        f.push(("quantity", quantity.into()));
        f.push(("charges", charges.into()));
        f.push(("total_cost", total.into()));
        f.push(("player_money_balance", bal.into()));
        self.record_player_event(id, kind::TRADER_PURCHASE, body(&f));
    }

    /// `Client::RecordKilledNPCEvent` for each member of the raid, group or the client that got the experience:
    /// KILLED_NPC always, KILLED_NAMED_NPC for a `#` name that is not a raid target, KILLED_RAID_NPC for a raid target.
    #[inline(never)]
    pub fn pe_killed_npc(&mut self, n: &crate::npc::Npc, winner: u16) {
        let raid = n.npc_type.raid_target;
        let named = n.name.contains(&b'#') && !raid;
        let kinds = [
            (kind::KILLED_NPC, true),
            (kind::KILLED_NAMED_NPC, named),
            (kind::KILLED_RAID_NPC, raid),
        ];
        if !kinds.iter().any(|(k, c)| *c && self.pe_enabled(*k)) {
            return;
        }
        let name = eq_db_repos::latin1_decode(&crate::npc::remove_numbers(&n.name));
        let r = &n.combat_record;
        let data = crate::pe_body!(
            "npc_id" => n.npc_type.npc_id,
            "npc_name" => name,
            "combat_time_seconds" => r.time_in_combat() as u32,
            "total_damage_per_second_taken" => r.damage_per_second() as u64,
            "total_heal_per_second_taken" => r.heal_per_second() as u64,
        );
        for m in self.raid_group_or_self_clients(winner) {
            for (k, check) in kinds {
                if check && self.pe_enabled(k) {
                    self.record_player_event(m, k, data.clone());
                }
            }
        }
    }

    /// `NPC::ReturnHandinItems`' NPC_HANDIN event: what the player gave, what came back. Not recorded
    /// when nothing was handed in.
    #[inline(never)]
    pub fn pe_handin(
        &mut self,
        id: u16,
        npc: u16,
        given: &[HandinItem],
        returned_slots: &[u8],
        coin_in: [u32; 4],
        coin_back: [u32; 4],
    ) {
        if !self.pe_enabled(kind::NPC_HANDIN) {
            return;
        }
        let any_coin = coin_in.iter().any(|&c| c > 0);
        if given.is_empty() && !any_coin {
            return;
        }
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let npc_id = n.npc_type.npc_id;
        let name = eq_db_repos::latin1_decode(&self.clean_name(npc));
        // HasQuestSub(npc_type_id, EVENT_TRADE)
        let is_quest_handin = self.quests.as_ref().is_some_and(|q| {
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            self.snap_add(&mut snap, u32::from(id));
            q.npc_has_trade(npc_id, snap)
        });
        let list = |f: &dyn Fn(&HandinItem) -> bool| {
            let v: Vec<&str> = given
                .iter()
                .filter(|h| f(h))
                .map(|h| h.json.as_str())
                .collect();
            format!("[{}]", v.join(","))
        };
        let coin = |c: [u32; 4]| {
            // HandinMoney: copper, silver, gold, platinum
            format!(
                "{{\"copper\":{},\"silver\":{},\"gold\":{},\"platinum\":{}}}",
                c[0], c[1], c[2], c[3]
            )
        };
        let data = raw(&[
            ("npc_id", npc_id.to_string()),
            ("npc_name", js(&name)),
            ("handin_items", list(&|_| true)),
            ("handin_money", coin(coin_in)),
            ("return_items", list(&|h| returned_slots.contains(&h.slot))),
            ("return_money", coin(coin_back)),
            ("is_quest_handin", is_quest_handin.to_string()),
        ]);
        self.record_player_event(id, kind::NPC_HANDIN, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_bodies_keep_the_cpp_field_order() {
        let r = raw(&[("a", "1".into()), ("b", "[2,3]".into()), ("c", js("x\"y"))]);
        assert_eq!(r, r#"{"a":1,"b":[2,3],"c":"x\"y"}"#);
        assert_eq!(
            money(1, 2, 3, 4),
            r#"{"platinum":1,"gold":2,"silver":3,"copper":4}"#
        );
    }

    #[test]
    fn a_handin_entry_lists_six_augment_slots_and_at_least_one_charge() {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9;
        crate::pod::strcpy(&mut d.Name, b"Orb");
        let inst = ItemInstance::create_base(
            std::sync::Arc::new(d),
            0,
            &mut crate::item_instance::Serials::default(),
        );
        let h = HandinItem::new(2, &inst);
        assert_eq!(
            h.json,
            r#"{"item_id":9,"item_name":"Orb","augment_ids":[0,0,0,0,0,0],"augment_names":["","","","","",""],"charges":1,"attuned":false}"#
        );
        let t = trade_entry(3, &inst, true);
        assert_eq!(
            t,
            r#"{"slot":3,"item_id":9,"item_name":"Orb","charges":0,"in_bag":true}"#
        );
    }
}
