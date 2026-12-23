//! Personal tribute: zone/tribute.cpp (`Client::ToggleTribute`, `DoTributeUpdate`, `SendTributeTimer`,
//! `ChangeTributeSettings`, `SendTributeDetails`, `TributeItem`, `TributeMoney`, `AddTributePoints`) and the
//! client_packet.cpp handlers `Handle_OP_OpenTributeMaster`, `OP_TributeItem`, `OP_TributeMoney`,
//! `OP_SelectTribute`, `OP_TributeToggle`, `OP_TributeUpdate`, `OP_TributeNPC` - upstream 1d9cb5c.
//!
//! The active tribute puts one item per chosen tribute in the tribute slots (400-404); the bonus path
//! (`bonuses.rs`) counts them like worn items without the equip check (`AddItemBonuses(is_tribute)`).
//! The timer runs on `Client::tribute_timer`: it re-activates (and re-charges) the tribute every ten minutes.
//! The guild tribute window is `guild_tribute.rs`.

use eq_rof2::ops::*;

use crate::inventory::{USE_NPC_RANGE2, packet_type};
use crate::inventory_profile::invslot;
use crate::live_opcodes::{MAX_TRIBUTE_TIERS, TributeData};
use crate::{Server, log};

/// `TRIBUTE_NONE`
pub const TRIBUTE_NONE: u32 = 0xFFFF_FFFF;
/// `Tribute_duration` (features.h): ten minutes in ms
pub const TRIBUTE_DURATION: u32 = 600_000;
/// `Class::TributeMaster`
pub const CLASS_TRIBUTE_MASTER: u8 = 63;
/// `EQ::invtype::TRIBUTE_SIZE`
pub const TRIBUTE_SIZE: usize = 5;
/// `Chat::Red`
const CHAT_RED: u32 = 13;

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// Why an item is not taken for favor, personal or guild: the augments in it would be destroyed with it (the
/// C++ takes it, tribute.cpp:216 and client_packet.cpp:17170).
pub(crate) fn tribute_refusal(inst: &crate::item_instance::ItemInstance) -> Option<&'static str> {
    inst.is_augmented()
        .then_some("You cannot tribute an augmented item.")
}

impl Server {
    /// One tribute of the table (the list is read once, by the first request).
    async fn tribute_by_id(&mut self, id: u32) -> Option<TributeData> {
        self.tribute_list()
            .await
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    /// The tribute master the client may deal with: an NPC of that class within `USE_NPC_RANGE2`.
    fn tribute_master_in_reach(&self, id: u16, master: u32, class: u8) -> bool {
        let (Some(c), Some(n)) = (
            self.entity.clients.get(&id),
            u16::try_from(master)
                .ok()
                .and_then(|m| self.entity.npcs.get(&m)),
        ) else {
            return false;
        };
        let d: [f32; 3] = std::array::from_fn(|i| c.position[i] - n.position[i]);
        n.class_ == class && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= USE_NPC_RANGE2
    }

    /// Client::ToggleTribute
    pub async fn toggle_tribute(&mut self, id: u16, enabled: bool) {
        if enabled {
            let list: Vec<TributeData> = self.tribute_list().await.to_vec();
            let Some(c) = self.cl(id) else { return };
            // make sure they have enough points to be activating this
            let (level, mut cost) = (u32::from(c.level), 0u32);
            let mut too_low = false;
            for r in 0..TRIBUTE_SIZE {
                let tid = c.pp.tributes[r].tribute;
                if tid == TRIBUTE_NONE {
                    continue;
                }
                let Some(d) = list.iter().find(|t| t.id == tid) else {
                    continue;
                };
                if c.pp.tributes[r].tier as usize >= MAX_TRIBUTE_TIERS {
                    c.pp.tributes[r].tier = 0; // sanity check
                    continue;
                }
                // a tier the table does not have is a zero tier in the C++ array
                let (tl, tc, _) = d
                    .tiers
                    .get(c.pp.tributes[r].tier as usize)
                    .copied()
                    .unwrap_or((0, 0, 0));
                if level < tl {
                    c.message(0, "You are not high enough level to activate this tribute!");
                    too_low = true;
                    continue;
                }
                cost += tc;
            }
            if too_low {
                // each one of those calls ToggleTribute(false) on the way
                Box::pin(self.toggle_tribute(id, false)).await;
            }
            let Some(c) = self.cl(id) else { return };
            if cost > c.pp.tribute_points {
                c.message(
                    CHAT_RED,
                    "You do not have enough tribute points to activate your tribute!",
                );
                Box::pin(self.toggle_tribute(id, false)).await;
                return;
            }
            self.add_tribute_points(id, -(cost as i32));
            let Some(c) = self.cl(id) else { return };
            // they just paid for a full duration
            c.pp.tribute_time_remaining = TRIBUTE_DURATION;
            c.tribute_timer.start(TRIBUTE_DURATION);
            c.pp.tribute_active = 1;
        } else {
            let Some(c) = self.cl(id) else { return };
            c.pp.tribute_active = 0;
            c.tribute_timer.disable();
        }
        Box::pin(self.do_tribute_update(id)).await;
    }

    /// Client::DoTributeUpdate
    pub async fn do_tribute_update(&mut self, id: u16) {
        let list: Vec<TributeData> = self.tribute_list().await.to_vec();
        let Some(c) = self.cl(id) else { return };
        // TributeInfo_Struct: active, tributes[5], tiers[5], tribute_master_id
        let mut p = u32::from(c.pp.tribute_active != 0).to_le_bytes().to_vec();
        let mut tiers = vec![];
        for t in { c.pp.tributes } {
            if t.tribute != TRIBUTE_NONE {
                p.extend(t.tribute.to_le_bytes());
                tiers.extend(t.tier.to_le_bytes());
            } else {
                p.extend(TRIBUTE_NONE.to_le_bytes());
                tiers.extend(0u32.to_le_bytes());
            }
        }
        p.extend(tiers);
        p.extend(c.tribute_master_id.to_le_bytes());
        c.queue(OP_TributeUpdate, p);
        self.send_tribute_timer(id);
        let active = self.cl(id).is_some_and(|c| c.pp.tribute_active != 0);
        for r in 0..TRIBUTE_SIZE {
            let slot = invslot::TRIBUTE_BEGIN + r as i16;
            let Some(c) = self.cl(id) else { return };
            let held = c.items.inv.get(slot).is_some();
            let t = c.pp.tributes[r];
            // the item of the chosen tier, when the tribute is active and the choice is valid
            let item_id = if !active || t.tribute == TRIBUTE_NONE {
                None
            } else if t.tier as usize >= MAX_TRIBUTE_TIERS {
                c.pp.tributes[r].tier = 0; // sanity check
                None
            } else {
                list.iter()
                    .find(|d| d.id == t.tribute)
                    .map(|d| d.tiers.get(t.tier as usize).map_or(0, |x| x.2))
            };
            let Some(item_id) = item_id else {
                if held {
                    self.delete_item_in_inventory(id, slot, 0, true, true).await;
                }
                continue;
            };
            // summon the item for them
            self.load_items(vec![item_id]).await;
            let Some(item) = self.get_item(item_id) else {
                continue;
            };
            let inst =
                crate::item_instance::ItemInstance::create_base(item, 1, &mut self.items.serials);
            let Some(c) = self.cl(id) else { return };
            c.items.inv.put_item(slot, inst.clone());
            self.send_item_packet(id, slot, &inst, packet_type::TRIBUTE_ITEM);
        }
        // CalcBonuses
        let (data, rules) = (&self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.calc_bonuses(data, rules);
        }
    }

    /// Client::SendTributeTimer: the time left, or the full duration while inactive
    pub fn send_tribute_timer(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let left = if c.pp.tribute_active != 0 {
            c.pp.tribute_time_remaining
        } else {
            TRIBUTE_DURATION
        };
        c.queue(OP_TributeTimer, left.to_le_bytes().to_vec());
    }

    /// Client::ChangeTributeSettings
    async fn change_tribute_settings(&mut self, id: u16, d: &[u8]) {
        let list: Vec<TributeData> = self.tribute_list().await.to_vec();
        let Some(c) = self.cl(id) else { return };
        let mut chosen = c.pp.tributes;
        for (r, slot) in chosen.iter_mut().enumerate() {
            slot.tribute = TRIBUTE_NONE;
            let tid = u32_at(d, 4 + r * 4);
            if tid == TRIBUTE_NONE {
                continue;
            }
            let Some(t) = list.iter().find(|t| t.id == tid) else {
                continue; // print a cheater warning?
            };
            let tier = u32_at(d, 4 + TRIBUTE_SIZE * 4 + r * 4);
            // a valid tier (`tier_count` is the number of levels the table has)
            if tier as usize >= t.tiers.len() {
                continue;
            }
            slot.tribute = tid;
            slot.tier = tier;
        }
        c.pp.tributes = chosen;
        self.do_tribute_update(id).await;
    }

    /// Client::SendTributeDetails
    async fn send_tribute_details(&mut self, id: u16, client_id: u32, tribute_id: u32) {
        let Some(t) = self.tribute_by_id(tribute_id).await else {
            log!(Error, "Details request for invalid tribute [{tribute_id}]");
            return;
        };
        let mut p = client_id.to_le_bytes().to_vec();
        p.extend(tribute_id.to_le_bytes());
        p.extend(t.description.as_bytes());
        p.push(0);
        if let Some(c) = self.cl(id) {
            c.queue(OP_SelectTribute, p);
        }
    }

    /// Client::AddTributePoints
    pub fn add_tribute_points(&mut self, id: u16, amount: i32) {
        let Some(c) = self.cl(id) else { return };
        c.pp.tribute_points = c.pp.tribute_points.wrapping_add_signed(amount);
        // career only tracks points earned, not spent
        if amount > 0 {
            c.pp.career_tribute_points += amount as u32;
        }
        // TributePoint_Struct {tribute_points, unknown, career_tribute_points, unknown}
        let mut p = c.pp.tribute_points.to_le_bytes().to_vec();
        p.extend(0u32.to_le_bytes());
        p.extend(c.pp.career_tribute_points.to_le_bytes());
        p.extend(0u32.to_le_bytes());
        c.queue(OP_TributePointUpdate, p);
    }

    /// Client::TributeItem: the points it was worth
    async fn tribute_item(&mut self, id: u16, slot: i16, mut quantity: u32) -> i32 {
        let Some(c) = self.cl(id) else { return 0 };
        // a bag would go with everything in it
        let Some(inst) = c.items.inv.get(slot).filter(|i| !i.is_class_bag()) else {
            return 0;
        };
        if let Some(why) = tribute_refusal(inst) {
            c.message(CHAT_RED, why);
            return 0;
        }
        // what it is worth
        let mut pts = inst.item.Favor as i32;
        if pts < 1 {
            c.message(CHAT_RED, "This item is worthless for favor.");
            return 0;
        }
        // make sure they have enough of them, and take it from the inventory
        if inst.is_stackable() {
            if quantity == 0 || i64::from(inst.charges) < i64::from(quantity) {
                return 0;
            }
            self.delete_item_in_inventory(id, slot, quantity as i16, true, true)
                .await;
        } else {
            quantity = 1;
            self.delete_item_in_inventory(id, slot, 0, true, true).await;
        }
        pts = pts.saturating_mul(quantity as i32);
        self.add_tribute_points(id, pts);
        pts
    }

    /// Client::TributeMoney: the points it was worth
    fn tribute_money(&mut self, id: u16, platinum: u32) -> i32 {
        let Some(c) = self.cl(id) else { return 0 };
        if platinum == 0 || i32::try_from(platinum).is_err() {
            return 0;
        }
        if !c.take_money_from_pp(u64::from(platinum) * 1000, true) {
            c.message(CHAT_RED, "You do not have that much money!");
            return 0;
        }
        self.add_tribute_points(id, platinum as i32);
        platinum as i32
    }

    /// Handle_OP_OpenTributeMaster (OP_OpenGuildTributeMaster is `guild_tribute.rs`)
    pub async fn handle_open_tribute_master(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Error,
                "Error in OP_OpenTributeMaster. Expected size of: 12, but got: {}",
                d.len()
            );
            return;
        }
        let master = u32_at(d, 4);
        let mut reply = d.to_vec();
        if self.tribute_master_in_reach(id, master, CLASS_TRIBUTE_MASTER) {
            reply[8..12].copy_from_slice(&1u32.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_OpenTributeMaster, reply);
                c.tribute_master_id = master;
            }
            self.do_tribute_update(id).await;
        } else {
            reply[8..12].copy_from_slice(&0u32.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_OpenTributeMaster, reply);
            }
        }
    }

    /// Handle_OP_TributeItem: {slot, quantity, tribute_master_id, tribute_points}
    pub async fn handle_tribute_item(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Error,
                "Error in OP_TributeItem. Expected size of: 12, but got: {}",
                d.len()
            );
            return;
        }
        let master = u32_at(d, 8);
        if let Some(c) = self.cl(id) {
            c.tribute_master_id = master;
        }
        if !self.tribute_master_in_reach(id, master, CLASS_TRIBUTE_MASTER) {
            return;
        }
        let Ok(slot) = i16::try_from(u32_at(d, 0)) else {
            return;
        };
        let pts = self.tribute_item(id, slot, u32_at(d, 4)).await;
        if pts > 0 {
            // the item is gone and the points are earned: both are written now
            Box::pin(self.client_save(id, 0)).await;
        }
        let mut reply = d.to_vec();
        reply[12..16].copy_from_slice(&pts.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_TributeItem, reply);
        }
    }

    /// Handle_OP_TributeMoney: {platinum, tribute_master_id, tribute_points}
    pub async fn handle_tribute_money(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Error,
                "Error in OP_TributeMoney. Expected size of: 12, but got: {}",
                d.len()
            );
            return;
        }
        let master = u32_at(d, 4);
        if let Some(c) = self.cl(id) {
            c.tribute_master_id = master;
        }
        if !self.tribute_master_in_reach(id, master, CLASS_TRIBUTE_MASTER) {
            return;
        }
        let pts = self.tribute_money(id, u32_at(d, 0));
        if pts > 0 {
            Box::pin(self.client_save(id, 0)).await;
        }
        let mut reply = d.to_vec();
        reply[8..12].copy_from_slice(&pts.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_TributeMoney, reply);
        }
    }

    /// Handle_OP_SelectTribute
    pub async fn handle_select_tribute(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(Error, "Invalid size on OP_SelectTribute packet");
            return;
        }
        self.send_tribute_details(id, u32_at(d, 0), u32_at(d, 4))
            .await;
    }

    /// Handle_OP_TributeToggle
    pub async fn handle_tribute_toggle(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(Error, "Invalid size on OP_TributeToggle packet");
            return;
        }
        self.toggle_tribute(id, u32_at(d, 0) != 0).await;
    }

    /// Handle_OP_TributeUpdate
    pub async fn handle_tribute_update(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 + TRIBUTE_SIZE * 8 + 4 {
            log!(Error, "Invalid size on OP_TributeUpdate packet");
            return;
        }
        self.change_tribute_settings(id, d).await;
    }

    /// `tribute_timer.Check()` in the client process: the ten minutes are up, pay for the next ten.
    pub async fn tribute_timer_tick(&mut self, id: u16) {
        if self.cl(id).is_some_and(|c| c.tribute_timer.check()) {
            self.toggle_tribute(id, true).await;
        }
    }

    /// The zone-in part of Client::CompleteConnect ("Tribute Packets") and the save of
    /// `tribute_time_remaining` (Client::Save).
    pub async fn tribute_zone_in(&mut self, id: u16) {
        self.do_tribute_update(id).await;
        if let Some(c) = self.cl(id)
            && c.pp.tribute_active != 0
        {
            // restart the tribute timer where we left off
            let left = c.pp.tribute_time_remaining;
            c.tribute_timer.start(left);
        }
    }
}

impl crate::client::Client {
    /// Client::Save: the timer's rest, or "off" (0xFFFFFFFF, inactive) when it is not running
    pub fn tribute_save_state(&mut self) {
        if self.tribute_timer.enabled() {
            self.pp.tribute_time_remaining = self.tribute_timer.remaining();
        } else {
            self.pp.tribute_time_remaining = 0xFFFF_FFFF;
            self.pp.tribute_active = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::Client;
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn item(id: u32, hp: i32, favor: u32, stack: bool) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.HP = hp;
        d.Favor = favor;
        if stack {
            d.Stackable = 1;
            d.StackSize = 20;
        }
        d
    }

    /// A client next to a tribute master, with two tributes (tribute 1 has a tier for level 40).
    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 7;
        c.race = 1;
        c.class_ = 1;
        c.level = 30;
        c.pp.tributes = [crate::structs::emu::Tribute_Struct {
            tribute: TRIBUTE_NONE,
            tier: 0,
        }; 5];
        c.pp.tribute_time_remaining = 0xFFFF_FFFF;
        let id = s.entity.add_client(c);
        let mut n = Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        n.class_ = CLASS_TRIBUTE_MASTER;
        let master = s.add_npc(n);
        let mut src = DbItems::default();
        src.insert(item(9001, 25, 0, false));
        src.insert(item(9002, 60, 0, false));
        src.insert(item(9003, 7, 0, false));
        src.insert(item(5000, 0, 3, true));
        src.insert(item(5001, 0, 0, false));
        s.items.source = Box::new(src);
        let td = |id, name: &str, tiers: Vec<(u32, u32, u32)>| TributeData {
            id,
            unknown: tiers.len() as u32,
            name: name.into(),
            description: format!("about {name}"),
            is_guild: false,
            tiers,
        };
        s.tributes = Some(vec![
            td(1, "one", vec![(1, 10, 9001), (40, 30, 9002)]),
            td(2, "two", vec![(1, 5, 9003)]),
        ]);
        (s, id, master)
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// The window opens next to a tribute master (and answers 0 anywhere else).
    #[tokio::test]
    async fn the_tribute_master_window_needs_a_master_in_reach() {
        let (mut s, id, master) = world();
        s.handle_open_tribute_master(id, &le(&[u32::from(id), u32::from(master), 0]))
            .await;
        let r = sent(&mut s, id, OP_OpenTributeMaster);
        assert_eq!(u32_at(&r[0], 8), 1);
        assert_eq!(s.entity.clients[&id].tribute_master_id, u32::from(master));
        assert_eq!(sent(&mut s, id, OP_TributeUpdate).len(), 1);
        assert_eq!(
            u32_at(&sent(&mut s, id, OP_TributeTimer)[0], 0),
            TRIBUTE_DURATION
        );
        s.entity.npcs.get_mut(&master).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_open_tribute_master(id, &le(&[u32::from(id), u32::from(master), 0]))
            .await;
        assert_eq!(u32_at(&sent(&mut s, id, OP_OpenTributeMaster)[1], 8), 0);
    }

    /// Money buys one point per platinum, stacks one per favor and count; worthless items stay.
    #[tokio::test]
    async fn donations_become_points() {
        let (mut s, id, master) = world();
        let m = u32::from(master);
        s.cl(id).unwrap().pp.platinum = 10;
        s.handle_tribute_money(id, &le(&[4, m, 0])).await;
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 4);
        assert_eq!({ s.entity.clients[&id].pp.platinum }, 6);
        assert_eq!(u32_at(&sent(&mut s, id, OP_TributeMoney)[0], 8), 4);
        s.handle_tribute_money(id, &le(&[50, m, 0])).await;
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 4);
        // 5 of a stack of 5 at 3 each
        let inst = ItemInstance::create_base(s.get_item(5000).unwrap(), 5, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.handle_tribute_item(id, &le(&[23, 9, m, 0])).await;
        assert_eq!(
            { s.entity.clients[&id].pp.tribute_points },
            4,
            "not that many"
        );
        s.handle_tribute_item(id, &le(&[23, 5, m, 0])).await;
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 19);
        assert_eq!({ s.entity.clients[&id].pp.career_tribute_points }, 19);
        assert!(s.entity.clients[&id].items.inv.get(23).is_none());
        let inst = ItemInstance::create_base(s.get_item(5001).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(24, inst);
        s.handle_tribute_item(id, &le(&[24, 1, m, 0])).await;
        assert!(s.entity.clients[&id].items.inv.get(24).is_some());
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 19);
        // a master out of reach: nothing
        s.entity.npcs.get_mut(&master).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.handle_tribute_money(id, &le(&[1, m, 0])).await;
        assert_eq!({ s.entity.clients[&id].pp.platinum }, 6);
    }

    /// An augmented item is not taken: the augments in it would be destroyed with it. Before, all of it went
    /// for the item's favor.
    #[tokio::test]
    async fn an_augmented_item_is_not_tributed() {
        let (mut s, id, master) = world();
        let mut sword =
            ItemInstance::create_base(s.get_item(5000).unwrap(), 1, &mut s.items.serials);
        let aug = ItemInstance::create_base(s.get_item(5001).unwrap(), 1, &mut s.items.serials);
        sword.put_augment(0, aug);
        s.cl(id).unwrap().items.inv.put_item(23, sword);
        s.handle_tribute_item(id, &le(&[23, 1, u32::from(master), 0]))
            .await;
        assert!(s.entity.clients[&id].items.inv.get(23).is_some());
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 0);
    }

    fn choose(t: &[u32; 5], tiers: &[u32; 5]) -> Vec<u8> {
        let mut v = le(&[0]);
        v.extend(le(t));
        v.extend(le(tiers));
        v.extend(le(&[0xFFFF_FFFF]));
        v
    }

    /// Choosing tributes keeps only valid ones; turning them on pays, summons the items, starts the timer
    /// and the items count for bonuses; the ten minutes pay again; off takes the items away.
    #[tokio::test]
    async fn an_active_tribute_pays_summons_items_and_adds_bonuses() {
        let (mut s, id, _master) = world();
        let none = TRIBUTE_NONE;
        // tribute 1 and 2, an unknown tribute, tribute 1 with a tier it does not have
        s.handle_tribute_update(id, &choose(&[1, 2, 77, 1, none], &[0, 0, 0, 5, 0]))
            .await;
        let t = s.entity.clients[&id].pp.tributes;
        assert_eq!((t[0].tribute, t[1].tribute), (1, 2));
        assert_eq!((t[2].tribute, t[3].tribute), (none, none));
        // not enough points
        s.handle_tribute_toggle(id, &le(&[1])).await;
        assert_eq!({ s.entity.clients[&id].pp.tribute_active }, 0);
        // 15 points to pay: 10 + 5
        s.cl(id).unwrap().pp.tribute_points = 20;
        s.handle_tribute_toggle(id, &le(&[1])).await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.tribute_active }, 1);
        assert_eq!({ c.pp.tribute_points }, 5);
        assert!(c.tribute_timer.enabled());
        let first = c.items.inv.get(invslot::TRIBUTE_BEGIN).map(|i| i.id());
        let second = c.items.inv.get(invslot::TRIBUTE_BEGIN + 1).map(|i| i.id());
        assert_eq!((first, second), (Some(9001), Some(9003)));
        let hp = crate::bonuses::ItemBonuses::calc(c, &s.rules).hp;
        assert_eq!(hp, 25 + 7, "no equip check for tribute items");
        let ip = sent(&mut s, id, OP_ItemPacket);
        assert!(ip.iter().any(|p| u32_at(p, 0) == 0x6C));
        // ten minutes later it is paid again
        s.cl(id).unwrap().pp.tribute_points = 20;
        crate::timer::set_for_test(10_000 + TRIBUTE_DURATION + 1);
        s.tribute_timer_tick(id).await;
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 5);
        // tier 2 of tribute 1 needs level 40
        s.handle_tribute_update(id, &choose(&[1, none, none, none, none], &[1, 0, 0, 0, 0]))
            .await;
        s.cl(id).unwrap().pp.tribute_points = 100;
        s.handle_tribute_toggle(id, &le(&[1])).await;
        // kept C++ quirk: the level check says so and switches the tribute off, then the activation
        // goes on without charging that tribute and switches it on again
        let told = sent(&mut s, id, OP_SpecialMesg)
            .iter()
            .any(|p| String::from_utf8_lossy(p).contains("not high enough level"));
        assert!(told);
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, 100);
        // off: the items go
        s.handle_tribute_update(id, &choose(&[1, none, none, none, none], &[0, 0, 0, 0, 0]))
            .await;
        s.handle_tribute_toggle(id, &le(&[0])).await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.tribute_active }, 0);
        assert!(!c.tribute_timer.enabled());
        assert!(c.items.inv.get(invslot::TRIBUTE_BEGIN).is_none());
        assert_eq!(crate::bonuses::ItemBonuses::calc(c, &s.rules).hp, 0);
    }

    /// OP_SelectTribute answers with the description; the save keeps the timer rest.
    #[tokio::test]
    async fn details_and_the_saved_timer() {
        let (mut s, id, _master) = world();
        s.handle_select_tribute(id, &le(&[5, 2, 0xE3])).await;
        let r = sent(&mut s, id, OP_SelectTribute);
        assert_eq!(u32_at(&r[0], 4), 2);
        assert_eq!(&r[0][8..], b"about two\0");
        s.handle_select_tribute(id, &le(&[5, 99, 0])).await;
        assert_eq!(
            sent(&mut s, id, OP_SelectTribute).len(),
            1,
            "unknown: nothing"
        );
        let c = s.cl(id).unwrap();
        c.tribute_save_state();
        assert_eq!({ c.pp.tribute_time_remaining }, 0xFFFF_FFFF);
        c.pp.tribute_active = 1;
        c.tribute_timer.start(600_000);
        crate::timer::set_for_test(10_000 + 1_000);
        c.tribute_save_state();
        assert!({ c.pp.tribute_time_remaining } <= 600_000);
        assert!({ c.pp.tribute_time_remaining } >= 590_000);
    }

    /// A zero count, a count past the stack, a bag, a slot that is no slot and an amount that overflows give
    /// no points and take nothing.
    #[tokio::test]
    async fn hostile_donations_give_nothing() {
        let (mut s, id, master) = world();
        let m = u32::from(master);
        let mut src = DbItems::default();
        src.insert(item(5000, 0, 3, true));
        src.insert(item(5002, 0, 2_000_000_000, false));
        let mut bag = item(5003, 0, 9, false);
        bag.ItemClass = 1;
        src.insert(bag);
        s.items.source = Box::new(src);
        let put_item = |s: &mut Server, slot: i16, item: u32, charges: i16| {
            let inst =
                ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
        };
        put_item(&mut s, 23, 5000, 5);
        s.handle_tribute_item(id, &le(&[23, 0, m, 0])).await;
        s.handle_tribute_item(id, &le(&[23, 6, m, 0])).await;
        s.handle_tribute_item(id, &le(&[0x1_0017, 1, m, 0])).await;
        assert_eq!(
            s.entity.clients[&id].items.inv.get(23).map(|i| i.charges),
            Some(5)
        );
        // a bag keeps its contents
        put_item(&mut s, 24, 5003, 1);
        s.handle_tribute_item(id, &le(&[24, 1, m, 0])).await;
        assert!(s.entity.clients[&id].items.inv.get(24).is_some());
        // a worth that would wrap the points: they stop at the top
        put_item(&mut s, 25, 5002, 1);
        s.handle_tribute_item(id, &le(&[25, 1, m, 0])).await;
        assert!({ s.entity.clients[&id].pp.tribute_points } < 0x8000_0000);
        let before = { s.entity.clients[&id].pp.tribute_points };
        // money: none, zero, more than an i32
        s.cl(id).unwrap().pp.platinum = 10;
        s.handle_tribute_money(id, &le(&[0, m, 0])).await;
        s.handle_tribute_money(id, &le(&[3_000_000_000, m, 0]))
            .await;
        s.handle_tribute_money(id, &le(&[11, m, 0])).await;
        assert_eq!({ s.entity.clients[&id].pp.platinum }, 10);
        assert_eq!({ s.entity.clients[&id].pp.tribute_points }, before);
    }
}
