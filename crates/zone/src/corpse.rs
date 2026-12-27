//! NPC corpses and their looting: the NPC parts of zone/corpse.cpp (Corpse::Corpse(NPC*),
//! Process, MakeLootRequestPackets, LootCorpseItem, EndLoot), the loot handlers of
//! zone/client_packet.cpp (OP_LootRequest, OP_LootItem, OP_EndLootRequest) and the loot parts of
//! zone/inventory.cpp (PutLootInInventory, AutoPutLootInInventory, TryStacking, MoveItemCharges)
//! and zone/client.cpp (AddMoneyToPP).
//!
//! The coin is taken when the corpse is opened (OP_MoneyOnCorpse is only a server reply on
//! current clients). Player corpses, group/raid loot permission (`corpse_group_raid_looters`), consent
//! (player_corpse.rs), GM lock, PVP loot, quest/zone loot events, tasks, player event logs and adventure are
//! handled below, and an auto-split looter's group shares the coin. Not ported:
//! dynamic zones, `CalcBonuses` and wear changes after taking a worn item.

use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::{InvOp, Save, check_lore_conflict, packet_type};
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile, invslot};
use crate::item_data::item;
use crate::item_instance::ItemInstance;
use crate::log;
use crate::loot::{Coin, LootItem};
use crate::npc::Npc;
use crate::player_corpse::delete_corpse_item_row;
use crate::rules::Rules;
use crate::timer::Timer;

/// MAX_LOOTERS
pub const MAX_LOOTERS: usize = 72;
/// EQ::invslot::CORPSE_BEGIN / CORPSE_END (RoF2)
pub const CORPSE_BEGIN: i16 = 23;
pub const CORPSE_END: i16 = 56;

/// string_ids.h
const LOOT_LORE_ERROR: u32 = 371;
/// You are not allowed to loot the item: %1.
const LOOT_NOT_ALLOWED: u32 = 3562;
const LOOTED_MESSAGE: u32 = 467;
/// --%1 has looted a %2--
const OTHER_LOOTED_MESSAGE: u32 = 466;
/// The default of Corpse::SendLootReqErrorPacket
const NOT_AT_THIS_TIME: u8 = 2;

/// ItemTypeAugmentation
const ITEM_TYPE_AUGMENTATION: u8 = 54;

/// Strings::Commify of an unsigned number
fn commify(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Strings::Money(platinum, gold, silver, copper) with commas
pub(crate) fn money(c: Coin) -> String {
    let names = [" platinum", " gold", " silver", " copper"];
    let parts: Vec<String> = [c.platinum, c.gold, c.silver, c.copper]
        .into_iter()
        .zip(names)
        .filter(|(v, _)| *v > 0)
        .map(|(v, n)| format!("{}{n}", commify(v)))
        .collect();
    match parts.len() {
        0 => "0 copper".into(),
        1 => parts[0].clone(),
        2 => format!("{} and {}", parts[0], parts[1]),
        n => format!("{}, and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

/// LootResponse
mod response {
    pub const SOMEONE_ELSE: u8 = 0;
    pub const NORMAL: u8 = 1;
    pub const NOT_AT_THIS_TIME: u8 = 2;
    pub const TOO_FAR: u8 = 5;
    pub const LOOT_ALL: u8 = 6;
}

/// LootRequestType (the order matters: `< GMAllowed` is Forbidden and GMPeek)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LootRequestType {
    Forbidden,
    GmPeek,
    GmAllowed,
    SelfLoot,
    AllowedPve,
    /// a PVP killer's rights on a player corpse: everything, one item, or the one reward item
    AllowedPvpAll,
    AllowedPvpSingle,
    AllowedPvpDefined,
}

/// What an NPC corpse holds and who may take it (the NPC half of `Corpse`).
pub struct CorpseLoot {
    pub npc_type_id: u32,
    pub level: u8,
    /// Mob's identity of the dead, as at its death: the base values scripts read. An NPC's race is not its model.
    pub race: u16,
    pub gender: u8,
    pub texture: u8,
    pub helmtexture: u8,
    pub size: f32,
    /// race and gender of an illusion on the corpse (`Corpse::Corpse(Client*)` replaying the illusion buffs)
    pub illusion: Option<(u16, u8)>,
    pub items: Vec<LootItem>,
    pub coin: Coin,
    pub allowed_looters: [u32; MAX_LOOTERS],
    /// m_being_looted_by_entity_id
    pub being_looted_by: Option<u16>,
    /// who was looting last: its EndLootRequest still counts after the cooldown unlocked the corpse
    pub last_looter: Option<u16>,
    pub request_type: LootRequestType,
    /// m_player_kill_item: 0 none, -1 anything, 1 one item, above 1 the reward item id (PVP kills)
    pub player_kill_item: i32,
    /// m_corpse_delay_timer (CorpseUnlockTimer); when it fires everyone may loot
    delay: Timer,
    /// m_loot_cooldown_timer (10 ms)
    cooldown: Timer,
    /// m_player_corpse_depop (Delete/DepopNPCCorpse): the next Process removes the corpse
    pub depop: bool,
    /// m_is_locked of a corpse without a player record (an NPC's; a player corpse keeps it in its record): a
    /// non-GM is refused its loot (`Corpse::Lock`)
    pub locked: bool,
}

/// npcDecayTimes_Struct from the `variables` rows `decaytime <min> <max>` (ZoneDatabase::GetDecayTimes):
/// (minlvl, maxlvl, seconds), in varname order, at most 100.
pub fn decay_times(vars: &std::collections::HashMap<String, String>) -> Vec<(i32, i32, i32)> {
    let mut names: Vec<&String> = vars.keys().filter(|k| k.starts_with("decaytime")).collect();
    names.sort();
    names
        .into_iter()
        .take(100)
        .map(|k| {
            let mut words = k.split_whitespace().skip(1);
            let min = words.next().map_or(0, crate::strings::to_int);
            let max = words.next().map_or(0, crate::strings::to_int);
            let secs = crate::strings::to_int(&vars[k]).min(24 * 60 * 60);
            (min, max, secs)
        })
        .collect()
}

impl CorpseLoot {
    /// A corpse with nothing on it yet (a player's): `unlock_ms` is NPC:CorpseUnlockTimer.
    pub fn empty(level: u8, unlock_ms: u32) -> CorpseLoot {
        CorpseLoot {
            npc_type_id: 0,
            level,
            race: 0,
            gender: 0,
            texture: 0,
            helmtexture: 0,
            size: 0.0,
            illusion: None,
            items: Vec::new(),
            coin: Coin::default(),
            allowed_looters: [0; MAX_LOOTERS],
            being_looted_by: None,
            last_looter: None,
            request_type: LootRequestType::Forbidden,
            player_kill_item: 0,
            delay: Timer::new(unlock_ms),
            cooldown: Timer::new(10),
            depop: false,
            locked: false,
        }
    }

    /// Corpse::Corpse(NPC*, LootItems*, ...): takes the NPC's loot and coin. Returns the corpse
    /// state and its decay time in ms.
    pub fn from_npc(n: &mut Npc, rules: &Rules, times: &[(i32, i32, i32)]) -> (CorpseLoot, u32) {
        let mut decay = if n.level > 54 {
            rules.i("NPC:MajorNPCCorpseDecayTime")
        } else {
            rules.i("NPC:MinorNPCCorpseDecayTime")
        };
        let items = std::mem::take(&mut n.loot_items);
        let coin = n.loot_coin;
        let level = i32::from(n.level);
        if let Some(&(_, _, secs)) = times.iter().find(|t| (t.0..=t.1).contains(&level)) {
            decay = secs.saturating_mul(1000);
        }
        let c = CorpseLoot {
            npc_type_id: n.npc_type.npc_id,
            level: n.level,
            race: n.race,
            gender: n.gender,
            texture: n.texture,
            helmtexture: n.helmtexture,
            size: n.size,
            illusion: None,
            items,
            coin,
            allowed_looters: [0; MAX_LOOTERS],
            being_looted_by: None,
            last_looter: None,
            request_type: LootRequestType::Forbidden,
            player_kill_item: 0,
            delay: Timer::new(rules.i("NPC:CorpseUnlockTimer").max(0) as u32),
            cooldown: Timer::new(10),
            depop: false,
            locked: false,
        };
        if c.is_empty() {
            decay = rules.i("NPC:EmptyNPCCorpseDecayTime").saturating_add(1000);
        }
        (c, decay.max(1) as u32)
    }

    /// Corpse::ResetDecayTimer: the decay time of the corpse's level (the minor or major NPC rule), a player corpse's
    /// rule, an empty NPC corpse's rule + 1 second, or the `decaytime` row of the level.
    pub fn reset_decay_ms(&self, rules: &Rules, times: &[(i32, i32, i32)], player: bool) -> u32 {
        let level = i32::from(self.level);
        let mut decay = if level > 54 {
            rules.i("NPC:MajorNPCCorpseDecayTime")
        } else {
            rules.i("NPC:MinorNPCCorpseDecayTime")
        };
        if player {
            decay = rules.i("Character:CorpseDecayTime");
        } else if self.is_empty() {
            decay = rules.i("NPC:EmptyNPCCorpseDecayTime").saturating_add(1000);
        } else if let Some(&(_, _, secs)) = times.iter().find(|t| (t.0..=t.1).contains(&level)) {
            decay = secs.saturating_mul(1000);
        }
        decay.max(1) as u32
    }

    /// Corpse::IsEmpty
    pub fn is_empty(&self) -> bool {
        self.coin.is_empty() && self.items.is_empty()
    }

    /// Corpse::CanPlayerLoot: nobody is listed, or the character is
    pub fn can_player_loot(&self, character_id: u32) -> bool {
        let listed = self.allowed_looters.iter().filter(|&&l| l != 0).count();
        self.allowed_looters.contains(&character_id) || listed == 0
    }

    /// Corpse::AllowPlayerLoot
    pub fn allow_player_loot(&mut self, slot: usize, character_id: u32) {
        if slot < MAX_LOOTERS {
            self.allowed_looters[slot] = character_id;
        }
    }

    /// Corpse::RemoveItem(lootslot)
    pub fn remove_item(&mut self, lootslot: u16) {
        if lootslot == 0xFFFF {
            return;
        }
        if let Some(i) = self.items.iter().position(|i| i.lootslot == lootslot) {
            self.items.remove(i);
        }
    }

    /// The corpse half of Corpse::Process before decay: false = remove the corpse.
    pub fn process(&mut self) -> bool {
        if self.depop {
            return false;
        }
        if self.delay.check() {
            self.allowed_looters = [0; MAX_LOOTERS];
            self.delay.disable();
        }
        true
    }
}

/// Corpse::SendEndLootErrorPacket
fn end_loot_error(s: &mut Server, id: u16) {
    if let Some(c) = s.cl(id) {
        c.queue(OP_LootComplete, vec![]);
    }
}

/// Corpse::SendLootReqErrorPacket
fn loot_req_error(s: &mut Server, id: u16, response: u8) {
    if let Some(c) = s.cl(id) {
        let mut b = vec![response, 0x5a, 0x40, 0];
        b.extend([0u8; 16]);
        c.queue(OP_MoneyOnCorpse, b);
    }
}

/// The OP_MoneyOnCorpse reply of MakeLootRequestPackets
fn money_packet(coin: Coin, unknown1: u8, unknown2: u8) -> Vec<u8> {
    let mut b = vec![response::NORMAL, unknown1, unknown2, 0];
    for v in [coin.platinum, coin.gold, coin.silver, coin.copper] {
        b.extend(v.to_le_bytes());
    }
    b
}

/// The corpse slots a client has: GeneralBitmask | CursorBitmask | (EquipmentBitmask << 34).
fn corpse_bitmask(possessions: u64) -> u64 {
    const EQUIPMENT: u64 = 0x7F_FFFF;
    const GENERAL: u64 = 0x1_FF80_0000;
    const CURSOR: u64 = 0x2_0000_0000;
    (possessions & (GENERAL | CURSOR)) | ((possessions & EQUIPMENT) << 34)
}

impl Server {
    /// Client::Handle_OP_LootRequest
    pub(crate) async fn handle_loot_request(&mut self, id: u16, d: &[u8]) {
        let Ok(raw) = <[u8; 4]>::try_from(d) else {
            log!(
                Error,
                "Wrong size: OP_LootRequest, size={}, expected 4",
                d.len()
            );
            return;
        };
        let corpse = u32::from_le_bytes(raw) as u16;
        if !self.entity.corpses.contains_key(&corpse) {
            let known =
                self.entity.clients.contains_key(&corpse) || self.entity.npcs.contains_key(&corpse);
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    if known {
                        "Error: OP_LootRequest: Corpse not a corpse?"
                    } else {
                        "Error: OP_LootRequest: Corpse not found (ent = 0)"
                    },
                );
            }
            loot_req_error(self, id, NOT_AT_THIS_TIME);
            return;
        }
        if let Some(m) = self.hooks.clone().can_loot_corpse(self, id, corpse) {
            if let Some(c) = self.cl(id) {
                c.message(crate::inventory::chat_color::RED, m);
            }
            loot_req_error(self, id, NOT_AT_THIS_TIME);
            return;
        }
        if let Some(m) = self.hooks.clone().corpse_loot_check(self, id, corpse).await {
            if let Some(c) = self.cl(id) {
                c.message(crate::inventory::chat_color::RED, &m);
            }
            loot_req_error(self, id, NOT_AT_THIS_TIME);
            return;
        }
        self.make_loot_request_packets(id, corpse, d).await;
    }

    /// Corpse::MakeLootRequestPackets (NPC corpse)
    pub(crate) async fn make_loot_request_packets(&mut self, id: u16, corpse: u16, app: &[u8]) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, pos, gm, admin) = (me.character_id, me.position, me.get_gm(), me.admin);
        let possessions = me.items.inv.lookup.possessions;
        let looter_gone = self
            .entity
            .corpses
            .get(&corpse)
            .and_then(|c| c.loot.being_looted_by)
            .is_some_and(|l| !self.entity.clients.contains_key(&l));
        let Some(cp) = self.entity.corpses.get_mut(&corpse) else {
            return;
        };
        if cp.loot.depop {
            loot_req_error(self, id, response::SOMEONE_ELSE);
            return;
        }
        if cp.player.as_ref().map_or(cp.loot.locked, |p| p.locked)
            && admin < crate::chat::STATUS_GM_ADMIN
        {
            loot_req_error(self, id, response::SOMEONE_ELSE);
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "Error: Corpse locked by GM.",
                );
            }
            return;
        }
        // a new corpse that still waits for the database is written as it was at the death: nothing
        // leaves it until then
        if cp
            .player
            .as_ref()
            .is_some_and(|p| p.queued.is_some() || p.death_save.is_some())
        {
            loot_req_error(self, id, response::SOMEONE_ELSE);
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "This corpse is not saved yet: try again later.",
                );
            }
            return;
        }
        if looter_gone {
            cp.loot.being_looted_by = None;
        }
        let (dx, dy) = (pos[0] - cp.position[0], pos[1] - cp.position[1]);
        if dx * dx + dy * dy > 625.0 {
            loot_req_error(self, id, response::TOO_FAR);
            return;
        }
        if cp.loot.being_looted_by.is_some_and(|l| l != id) {
            loot_req_error(self, id, response::SOMEONE_ELSE);
            return;
        }
        cp.loot.request_type = LootRequestType::Forbidden;
        let mut messages: Vec<(u32, String)> = vec![];
        if gm {
            if admin >= crate::chat::STATUS_GM_ADMIN {
                cp.loot.request_type = LootRequestType::GmAllowed;
                messages.push((
                    crate::inventory::chat_color::WHITE,
                    "Your GM Status allows you to loot any items on this corpse.".into(),
                ));
            } else {
                cp.loot.request_type = LootRequestType::GmPeek;
                messages.push((
                    crate::inventory::chat_color::WHITE,
                    "Your GM flag allows you to look at the items on this corpse.".into(),
                ));
            }
        } else if let Some(p) = &cp.player {
            // a player corpse: its owner, or a PVP killer's group by the reward rule
            if p.character_id == cid {
                cp.loot.request_type = LootRequestType::SelfLoot;
            } else if cp.loot.can_player_loot(cid) {
                cp.loot.request_type = match cp.loot.player_kill_item {
                    -1 => LootRequestType::AllowedPvpAll,
                    1 => LootRequestType::AllowedPvpSingle,
                    i if i > 1 => LootRequestType::AllowedPvpDefined,
                    _ => LootRequestType::Forbidden,
                };
            }
        } else if cp.loot.can_player_loot(cid) {
            cp.loot.request_type = LootRequestType::AllowedPve;
        }
        if cp.loot.request_type == LootRequestType::Forbidden {
            loot_req_error(self, id, response::NOT_AT_THIS_TIME);
            return;
        }
        cp.loot.being_looted_by = Some(id);
        cp.loot.last_looter = Some(id);
        let kind = cp.loot.request_type;
        let coin = cp.loot.coin;
        let peek = matches!(kind, LootRequestType::GmPeek | LootRequestType::GmAllowed);
        if peek {
            messages.push((
                crate::inventory::chat_color::YELLOW,
                if coin.is_empty() {
                    "This corpse contains no money.".to_string()
                } else {
                    format!("This corpse contains {}.", money(coin))
                },
            ));
        } else {
            cp.loot.coin = Coin::default();
            // RemoveCash
            if let Some(p) = cp.player.as_mut() {
                p.changed = true;
            }
        }
        let player_corpse = cp.player.is_some();
        let owner = cp.player.as_ref().map(|p| (p.character_id, p.db_id));
        // the items get corpse slots in list order
        let mask = corpse_bitmask(possessions);
        let mut loot_slot = CORPSE_BEGIN;
        let mut sends: Vec<(i16, LootItem)> = vec![];
        let kill_item = cp.loot.player_kill_item;
        for i in cp.loot.items.iter_mut() {
            if kind == LootRequestType::AllowedPvpDefined {
                break;
            }
            i.lootslot = 0xFFFF;
            while loot_slot <= CORPSE_END && (1u64 << loot_slot) & mask == 0 {
                loot_slot += 1;
            }
            if loot_slot > CORPSE_END {
                continue;
            }
            // a PVP killer with the one-item rule sees the first item only
            if player_corpse
                && kind == LootRequestType::AllowedPvpSingle
                && loot_slot != CORPSE_BEGIN
            {
                continue;
            }
            // a player corpse lists what the player carried; bag contents go with their bag
            if player_corpse
                && !(invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END).contains(&i.equip_slot)
            {
                continue;
            }
            sends.push((loot_slot, i.clone()));
            i.lootslot = loot_slot as u16;
            loot_slot += 1;
        }
        // an NPC corpse opened by a grouped looter with /autosplit on: the group shares the coin
        let split = !peek
            && !player_corpse
            && self.entity.clients.get(&id).is_some_and(|c| {
                c.pp.autosplit != 0
                    && self
                        .groups
                        .get_group_by_client_name(&String::from_utf8_lossy(&c.name))
                        .is_some()
            });
        if let Some(c) = self.cl(id) {
            for (t, m) in messages {
                c.message(t, &m);
            }
            let packet = if peek || split {
                money_packet(Coin::default(), 0x42, 0xef)
            } else {
                money_packet(coin, 0x42, 0xef)
            };
            c.queue(OP_MoneyOnCorpse, packet);
        }
        if split {
            let c = [coin.copper, coin.silver, coin.gold, coin.platinum];
            self.quest_group_split_money(id, c).await;
        } else if !peek && !coin.is_empty() {
            // corpse.cpp:1298 `c->AddMoneyToPP(c, s, g, p)`: update_client defaults to false, the client has the coin
            // from the OP_MoneyOnCorpse above
            let purse = self
                .entity
                .clients
                .get(&id)
                .filter(|c| c.currency_loaded && c.items.loaded)
                .map(|c| c.purse());
            self.hold_pay(cid);
            self.add_money_to_pp_update(id, coin, false).await;
            // a corpse row loses the coin in the transaction that adds it to the looter's purse
            if let Some((_, row @ 1..)) = owner
                && let Some(before) = purse
            {
                // never dropped as late: the corpse's own save zeroes the row after it. So it carries
                // the change, not the purse row
                self.items.tx_ops.clear();
                self.hold_coin_change(id, before);
                let t = self.db.t("character_corpses");
                let sql = format!(
                    "UPDATE {t} SET copper = 0, silver = 0, gold = 0, platinum = 0 WHERE id = {row}"
                );
                self.hold_op(cid, InvOp::Sql(sql));
                self.items.moving = true;
            }
            Box::pin(self.commit_pay(cid)).await;
            self.items.moving = false;
            // the corpse's own save comes after it
            if let Some((owner, _)) = owner {
                self.writer.order(cid, owner).await;
            }
        }
        if kind == LootRequestType::AllowedPvpDefined {
            // the reward item, made fresh, in the first corpse slot
            match self.get_item(kill_item as u32) {
                Some(item) => {
                    let inst = ItemInstance::create_base(
                        item.clone(),
                        item.MaxCharges,
                        &mut self.items.serials,
                    );
                    self.send_item_packet(id, CORPSE_BEGIN, &inst, packet_type::LOOT);
                }
                None => {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            crate::inventory::chat_color::RED,
                            &format!("PlayerKillItem (id: {kill_item}) could not be found!"),
                        );
                    }
                }
            }
            if let Some(c) = self.cl(id) {
                c.queue(OP_LootRequest, app.to_vec());
            }
            if player_corpse {
                self.save_player_corpse(corpse).await;
            }
            return;
        }
        for (slot, li) in sends {
            let Some(inst) = self.create_loot_item(&li) else {
                continue;
            };
            self.send_item_packet(id, slot, &inst, packet_type::LOOT);
        }
        if let Some(c) = self.cl(id) {
            // Disgrace: the client needs the request sent back
            c.queue(OP_LootRequest, app.to_vec());
            // 'Loot All' (SoD and later)
            let mut b = vec![response::LOOT_ALL, 0x5a, 0x40, 0];
            b.extend([0u8; 16]);
            c.queue(OP_MoneyOnCorpse, b);
        }
        if player_corpse {
            // Corpse::Save after the coin left it
            self.save_player_corpse(corpse).await;
        }
    }

    /// Client::Handle_OP_LootItem -> Corpse::LootCorpseItem (NPC corpse)
    pub(crate) async fn handle_loot_item(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Error,
                "Wrong size: OP_LootItem, size=[{}], expected [16]",
                d.len()
            );
            return;
        }
        let lootee = u32::from_le_bytes(d[0..4].try_into().unwrap()) as u16;
        let slot_id = u16::from_le_bytes(d[8..10].try_into().unwrap());
        if slot_id == 0xFFFF {
            // the 'not offered' marker: no item sits in a slot the client was never shown
            end_loot_error(self, id);
            return;
        }
        let auto_loot = i32::from_le_bytes(d[12..16].try_into().unwrap());
        if !self.entity.corpses.contains_key(&lootee) {
            if self.entity.clients.contains_key(&lootee) || self.entity.npcs.contains_key(&lootee) {
                end_loot_error(self, id);
            } else if let Some(c) = self.cl(id) {
                c.queue(OP_LootComplete, vec![]);
            }
            return;
        }
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let cursor_empty = me.items.inv.cursor_empty();
        let admin = me.admin;
        let Some(cp) = self.entity.corpses.get_mut(&lootee) else {
            return;
        };
        let ack = |s: &mut Server| {
            if let Some(c) = s.cl(id) {
                c.queue(OP_LootItem, d.to_vec());
            }
        };
        // every early exit of the C++: echo the request, end the loot, unlock for others
        let reset = |s: &mut Server, unlock: bool| {
            ack(s);
            end_loot_error(s, id);
            if unlock
                && let Some(cp) = s.entity.corpses.get_mut(&lootee)
                && cp.loot.being_looted_by == Some(id)
            {
                cp.loot.being_looted_by = None;
            }
        };
        if cp.loot.request_type < LootRequestType::GmAllowed {
            reset(self, true);
            return;
        }
        // a corpse locked by a script (or a GM) is not looted by a non-GM
        if cp.player.as_ref().map_or(cp.loot.locked, |p| p.locked)
            && admin < crate::chat::STATUS_GM_ADMIN
        {
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "Error: Corpse locked by GM.",
                );
            }
            reset(self, true);
            return;
        }
        // a player who is not looting does not use up the looter's cooldown (upstream checks it first)
        if cp.loot.being_looted_by != Some(id) {
            reset(self, false);
            return;
        }
        if !cp.loot.cooldown.check() {
            reset(self, true);
            return;
        }
        if self.rules.b("Character:CheckCursorEmptyWhenLooting") && !cursor_empty {
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "You may not loot an item while you have an item on your cursor.",
                );
            }
            reset(self, true);
            return;
        }
        let Some(cp) = self.entity.corpses.get(&lootee) else {
            return;
        };
        let kill_item = cp.loot.player_kill_item;
        let pvp_looter = cp.player.as_ref().is_some_and(|p| {
            Some(p.character_id) != self.entity.clients.get(&id).map(|c| c.character_id)
        });
        // a PVP killer whose reward was taken
        if pvp_looter && kill_item == 0 {
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    "Error: You cannot loot any more items from this corpse.",
                );
            }
            reset(self, true);
            return;
        }
        let found = cp
            .loot
            .items
            .iter()
            .find(|i| i.lootslot == slot_id)
            .cloned();
        let player_db_id = cp.player.as_ref().map(|p| p.db_id);
        let (found, made) = if kill_item > 1 {
            // the reward item: made fresh, nothing leaves the corpse
            let made = self.get_item(kill_item as u32).map(|item| {
                let charges = item.MaxCharges;
                ItemInstance::create_base(item, charges, &mut self.items.serials)
            });
            (None, made)
        } else {
            (
                found.clone(),
                found.as_ref().and_then(|li| self.create_loot_item(li)),
            )
        };
        let (li, Some(mut inst)) = (
            found.unwrap_or_else(|| LootItem {
                lootslot: 0xFFFF,
                ..Default::default()
            }),
            made,
        ) else {
            end_loot_error(self, id);
            return;
        };
        let reward = kill_item > 1;
        // Corpse::GetItem(lootslot, bag_item_data): a bag takes what the corpse holds in it
        let mut bag_items: Vec<LootItem> = vec![];
        if !reward
            && kill_item.abs() != 1
            && player_db_id.is_some()
            && InventoryProfile::supports_containers(li.equip_slot)
        {
            let start = InventoryProfile::calc_slot_id2(li.equip_slot, 0);
            let all: Vec<LootItem> = self
                .entity
                .corpses
                .get(&lootee)
                .map(|c| c.loot.items.clone())
                .unwrap_or_default();
            for b in all
                .into_iter()
                .filter(|b| b.equip_slot >= start && b.equip_slot < start + 200)
            {
                if let Some(sub) = self.create_loot_item(&b) {
                    inst.put((b.equip_slot - start) as u8, sub);
                }
                bag_items.push(b);
            }
        }
        let item = inst.item.clone();
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let conflict = check_lore_conflict(&me.items.inv, &item)
            || (0..6u8).any(|i| {
                inst.augment(i)
                    .is_some_and(|a| check_lore_conflict(&me.items.inv, &a.item))
            });
        if conflict {
            if let Some(c) = self.cl(id) {
                c.message_string(crate::inventory::chat_color::WHITE, LOOT_LORE_ERROR);
            }
            reset(self, true);
            return;
        }
        // EVENT_LOOT: the player's script, then the item's own; a non-zero return echoes the
        // request with auto_loot -1 and leaves the item on the corpse
        let corpse_name = self
            .entity
            .corpses
            .get(&lootee)
            .map_or(String::new(), |cp| {
                String::from_utf8_lossy(&crate::npc::remove_numbers(&crate::pod::cstr(
                    &cp.spawn.spawn.name,
                )))
                .into_owned()
            });
        let loot_data = format!("{} {} {corpse_name} {lootee}", inst.id(), inst.charges);
        let info = crate::item_scripts::item_info(&inst);
        let corpse_ref = eq_quest_lua::EntRef::corpse(u32::from(lootee));
        // dynamic zones may prevent looting by non-members or based on lockouts
        let npc_type_id = self
            .entity
            .corpses
            .get(&lootee)
            .filter(|cp| cp.player.is_none())
            .map(|cp| cp.loot.npc_type_id);
        let dz_denied = match npc_type_id {
            Some(t) => !self.dz_can_client_loot_corpse(id, t, lootee).await,
            None => false,
        };
        if dz_denied && let Some(c) = self.cl(id) {
            let name = crate::pod::cstr(&inst.item.Name);
            c.message_string_args(
                crate::inventory::chat_color::LOOT,
                LOOT_NOT_ALLOWED,
                &[&name],
            );
        }
        // EVENT_LOOT_ZONE of the zone controller NPC first, then the player's EVENT_LOOT
        let controller_stops = self.zone_controller_loot(id, &loot_data, info.clone(), corpse_ref);
        let mut prevent_loot = self.quest_event_player_ex(
            crate::quest::Event::Loot,
            id,
            &loot_data,
            0,
            Some(info),
            Some(corpse_ref),
        ) != 0
            || controller_stops
            || dz_denied;
        // EVENT_LOOT_ZONE: the zone script
        if self.quest_event_zone(
            crate::quest::Event::LootZone,
            &loot_data,
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(eq_quest_lua::EntRef::client(u32::from(id))),
                corpse: Some(corpse_ref),
                item: Some(crate::item_scripts::item_info(&inst)),
                ..Default::default()
            },
        ) != 0
        {
            prevent_loot = true;
        }
        if self.quest_item_has_sub(&inst, crate::quest::Event::Loot)
            && self
                .quest_event_item_with(
                    id,
                    &inst,
                    crate::quest::Event::Loot,
                    &loot_data,
                    0,
                    Some(corpse_ref),
                )
                .0
                != 0
        {
            prevent_loot = true;
        }
        if prevent_loot {
            let mut echo = d.to_vec();
            echo[12..16].copy_from_slice(&(-1i32).to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_LootItem, echo);
            }
            return;
        }
        // safe to ACK now
        ack(self);
        if player_db_id.is_none() {
            self.pe_loot(id, lootee, &inst);
            self.check_item_discoverability(id, item.ID).await;
            self.adventure_item_looted(item.ID);
        }
        // ItemInstance::SetRecastTimestamp from the character's recast table
        if item.RecastDelay != 0 {
            let cid = self.cl(id).map_or(0, |c| c.character_id);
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
        // first add it to the looter
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // a player corpse's row goes in the transaction that saves the looter's item
        let corpse_row = player_db_id.filter(|&d| d != 0 && !reward);
        if corpse_row.is_some() {
            self.hold_pay(cid);
        }
        if auto_loot > 0 {
            if !self
                .auto_put_loot_in_inventory(id, &mut inst, true, true)
                .await
            {
                self.put_loot_in_inventory(id, invslot::slotCursor, inst.clone())
                    .await;
            }
        } else {
            self.put_loot_in_inventory(id, invslot::slotCursor, inst.clone())
                .await;
        }
        // remove it from the corpse (the database first for a player corpse)
        if let Some(db_id) = corpse_row {
            let gone: Vec<(i16, u32)> = std::iter::once((li.equip_slot, li.item_id))
                .chain(bag_items.iter().map(|b| (b.equip_slot, b.item_id)))
                .collect();
            if let Some(p) = self
                .entity
                .corpses
                .get_mut(&lootee)
                .and_then(|c| c.player.as_mut())
            {
                p.looted.extend(&gone);
            }
            // an inventory that never loaded is not saved, so the row keeps the item
            let saved = self.cl(id).is_some_and(|c| c.items.loaded);
            for (equip_slot, item_id) in gone.into_iter().filter(|_| saved) {
                let sql = delete_corpse_item_row(&self.db, db_id, equip_slot, item_id);
                self.hold_op(cid, InvOp::Sql(sql));
            }
            Box::pin(self.commit_pay(cid)).await;
        }
        if let Some(cp) = self.entity.corpses.get_mut(&lootee) {
            // the reward is taken once (-1 keeps the whole corpse open)
            if kill_item != -1 {
                cp.loot.player_kill_item = 0;
            }
            if !reward {
                cp.loot.remove_item(li.lootslot);
            }
            for b in &bag_items {
                if let Some(i) = cp
                    .loot
                    .items
                    .iter()
                    .position(|i| i.equip_slot == b.equip_slot && i.item_id == b.item_id)
                {
                    cp.loot.items.remove(i);
                }
            }
            if let Some(p) = cp.player.as_mut() {
                p.changed = true;
            }
        }
        if !reward {
            self.corpse_slot_wear_change(lootee, li.equip_slot);
        }
        let link: Vec<u8> = crate::inventory::item_link_inst(&inst)
            .chars()
            .map(|c| c as u32 as u8)
            .collect();
        if let Some(c) = self.cl(id) {
            c.message_string_args(crate::inventory::chat_color::LOOT, LOOTED_MESSAGE, &[&link]);
        }
        if player_db_id.is_none() {
            self.tell_party_of_loot(id, &link);
            let count = if inst.is_stackable() {
                i32::from(inst.charges)
            } else {
                1
            };
            self.handle_task_loot(id, lootee, li.item_id, count).await;
        }
        // SendItemLink (OP_ItemLinkText) has no RoF2 opcode
    }

    /// The end of `Corpse::LootCorpseItem` for an NPC's corpse: `Group::GroupMessageString`, else
    /// `Raid::RaidMessageString`: the looter's group, else its raid, in the zone reads
    /// "--<name> has looted a <item>--".
    pub(crate) fn tell_party_of_loot(&mut self, id: u16, link: &[u8]) {
        let name = self.name_of(id);
        let others: Vec<u16> = {
            let in_zone = |n: &str| self.entity.by_name(n.as_bytes()).filter(|&m| m != id);
            if let Some(g) = self.groups.get_group_by_client_name(&name) {
                g.members.iter().filter_map(|m| in_zone(&m.name)).collect()
            } else if let Some(r) = self.raids.by_member(&name) {
                r.members.iter().filter_map(|m| in_zone(&m.name)).collect()
            } else {
                vec![]
            }
        };
        for other in others {
            if let Some(c) = self.cl(other) {
                c.message_string_args(
                    crate::inventory::chat_color::LOOT,
                    OTHER_LOOTED_MESSAGE,
                    &[name.as_bytes(), link],
                );
            }
        }
    }

    /// Client::Handle_OP_EndLootRequest -> Corpse::EndLoot
    pub(crate) async fn handle_end_loot_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Error,
                "Wrong size: OP_EndLootRequest, size={}, expected 4",
                d.len()
            );
            return;
        }
        let corpse = u16::from_le_bytes([d[0], d[1]]);
        let Some(cp) = self.entity.corpses.get_mut(&corpse) else {
            let known =
                self.entity.clients.contains_key(&corpse) || self.entity.npcs.contains_key(&corpse);
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    if known {
                        "Error: OP_EndLootRequest: Corpse not found (!entity->IsCorpse())"
                    } else {
                        "Error: OP_EndLootRequest: Corpse not found (ent = 0)"
                    },
                );
            }
            if known {
                loot_req_error(self, id, NOT_AT_THIS_TIME);
            } else {
                end_loot_error(self, id);
            }
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_LootComplete, vec![]);
        }
        // only the looter ends the looting (upstream takes it from anyone, and deletes an emptied player corpse)
        let looter = cp.loot.being_looted_by.or(cp.loot.last_looter);
        if looter != Some(id) {
            return;
        }
        cp.loot.being_looted_by = None;
        let (empty, player) = (cp.loot.is_empty(), cp.player.is_some());
        if player {
            // EndLoot: an emptied player corpse is deleted, else saved. One with an item row still
            // there (the looter's save is not written) is kept, and comes back with that item.
            if empty && !self.corpse_keeps_items(id, corpse).await {
                self.delete_player_corpse(corpse).await;
            } else {
                self.save_player_corpse(corpse).await;
                if let Some(c) = self.entity.corpses.get_mut(&corpse) {
                    c.loot.depop |= empty;
                }
            }
        } else if empty {
            cp.loot.depop = true;
        }
    }

    /// Client::AddMoneyToPP(copper, silver, gold, platinum, true): each denomination only grows while it stays
    /// positive. (The C++ default is `update_client = false`: a caller that leaves it out there uses
    /// `add_money_to_pp_update(.., false)`.)
    pub async fn add_money_to_pp(&mut self, id: u16, coin: Coin) {
        self.add_money_to_pp_update(id, coin, true).await;
    }

    /// Client::AddMoneyToPP(copper, silver, gold, platinum, update_client)
    pub async fn add_money_to_pp_update(&mut self, id: u16, coin: Coin, update_client: bool) {
        // every AddMoneyToPP overwrites the hand-in's note (client.cpp:2961-2967). `#givemoney`, which a script
        // can send inside a hand-in, notes it too; the other callers of `Client::add_money_to_pp` do not run in one
        if coin.copper > 0 || coin.silver > 0 || coin.gold > 0 || coin.platinum > 0 {
            self.handin_money_noted.insert(id);
        } else {
            self.handin_money_noted.remove(&id);
        }
        let Some(c) = self.cl(id) else { return };
        fn add(have: &mut i32, add: u32) {
            let new_value = (*have as u32).wrapping_add(add) as i32;
            if new_value >= 0 && new_value > *have {
                *have = new_value;
            }
        }
        let (mut plat, mut gold, mut silver, mut copper) =
            (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper);
        add(&mut plat, coin.platinum);
        add(&mut gold, coin.gold);
        add(&mut silver, coin.silver);
        add(&mut copper, coin.copper);
        c.pp.platinum = plat;
        c.pp.gold = gold;
        c.pp.silver = silver;
        c.pp.copper = copper;
        if update_client {
            let mut b = vec![];
            for v in [plat, gold, silver, copper] {
                b.extend(v.to_le_bytes());
            }
            c.queue(OP_MoneyUpdate, b);
        }
        // RecalcWeight: nothing to do, RoF2 coin has no weight (`current_weight`)
        if c.currency_loaded {
            self.save_coin(id).await;
        }
    }

    /// Client::PutLootInInventory (a looted item has no bag contents on an NPC corpse)
    pub(crate) async fn put_loot_in_inventory(
        &mut self,
        id: u16,
        slot: i16,
        mut inst: ItemInstance,
    ) {
        let Some(cl) = self.cl(id) else { return };
        let cursor_empty = cl.items.inv.cursor_empty();
        self.evolve_loot_checks(id, slot, &mut inst).await;
        let Some(cl) = self.cl(id) else { return };
        if slot == invslot::slotCursor {
            cl.items.inv.push_cursor(inst.clone());
            self.inv_save(id, Save::Cursor).await;
        } else {
            cl.items.inv.put_item(slot, inst.clone());
            self.inv_save(id, Save::Inst(&inst, slot)).await;
        }
        // later cursor items reach an RoF+ client through the cursor buffer
        if !(slot == invslot::slotCursor && !cursor_empty) {
            self.send_item_packet(id, slot, &inst, packet_type::TRADE);
        }
        // CalcBonuses (inventory.cpp:1152)
        self.recalculate_bonuses(id);
    }

    /// Client::MoveItemCharges: the stack at `to_slot` takes what fits of `from`.
    async fn move_item_charges(&mut self, id: u16, from: &mut ItemInstance, to_slot: i16) {
        let Some(cl) = self.cl(id) else { return };
        let Some(tmp) = cl.items.inv.get_mut(to_slot) else {
            return;
        };
        let stack = tmp.item.StackSize;
        if tmp.charges < stack {
            let left = stack - tmp.charges;
            let moved = from.charges.min(left);
            tmp.charges += moved;
            from.charges -= moved;
            let tmp = tmp.clone();
            self.send_item_packet(id, to_slot, &tmp, packet_type::TRADE);
            if to_slot == invslot::slotCursor {
                self.inv_save(id, Save::Cursor).await;
            } else {
                self.inv_save(id, Save::Slot(to_slot)).await;
            }
        }
    }

    /// Client::TryStacking(item, ItemPacketTrade, try_worn, try_cursor)
    pub(crate) async fn try_stacking(
        &mut self,
        id: u16,
        inst: &mut ItemInstance,
        try_worn: bool,
        try_cursor: bool,
    ) -> bool {
        let stack = inst.item.StackSize;
        if !inst.is_stackable() || inst.charges >= stack {
            return false;
        }
        let item_id = inst.id();
        let Some(cl) = self.cl(id) else { return false };
        let inv = &cl.items.inv;
        let open = |slot: i16| {
            inv.get(slot)
                .is_some_and(|t| t.id() == item_id && t.charges < t.item.StackSize)
        };
        let possessions = inv.lookup.possessions;
        let mut target = None;
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            if (1u64 << i) & possessions != 0 && open(i) {
                target = Some(i);
                break;
            }
        }
        if target.is_none() {
            'bags: for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
                if (1u64 << i) & possessions == 0 {
                    continue;
                }
                for j in 0..=(crate::inventory_profile::invbag::SLOT_END as u8) {
                    let slot = InventoryProfile::calc_slot_id2(i, j);
                    if open(slot) {
                        target = Some(slot);
                        break 'bags;
                    }
                }
            }
        }
        let Some(slot) = target else { return false };
        self.move_item_charges(id, inst, slot).await;
        if inst.charges != 0 {
            // we didn't get them all
            return Box::pin(self.auto_put_loot_in_inventory(id, inst, try_worn, try_cursor)).await;
        }
        true
    }

    /// Client::AutoPutLootInInventory (a looted item has no bag contents on an NPC corpse)
    pub(crate) async fn auto_put_loot_in_inventory(
        &mut self,
        id: u16,
        inst: &mut ItemInstance,
        try_worn: bool,
        try_cursor: bool,
    ) -> bool {
        // #1: try to auto equip
        let Some(cl) = self.entity.clients.get(&id) else {
            return false;
        };
        if try_worn
            && inst.is_equipable_by(cl.pp.race as u16, u16::from(cl.class_), cl.class_mask)
            && inst.item.ReqLevel <= cl.level
            && (inst.item.Attuneable == 0 || inst.attuned)
            && inst.item.ItemType != ITEM_TYPE_AUGMENTATION
        {
            let dual = crate::combat::can_dual_wield(cl, &self.combat_data, &self.rules);
            let inv = &cl.items.inv;
            let instrument = |t: u8| (23..=26).contains(&t);
            let mut slot = None;
            for i in invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END {
                if (1u64 << i) & inv.lookup.possessions == 0 || inv.get(i).is_some() {
                    continue;
                }
                let primary = inv.get(invslot::slotPrimary);
                let secondary = inv.get(invslot::slotSecondary);
                if i == invslot::slotPrimary
                    && inst.is_weapon()
                    && matches!(inst.item.ItemType, 1 | 4 | 35)
                    && secondary.is_some()
                {
                    continue;
                }
                if i == invslot::slotPrimary
                    && secondary.is_some_and(|s| instrument(s.item.ItemType))
                {
                    log!(
                        Inventory,
                        "Cannot equip a primary item with an instrument already in the secondary."
                    );
                    continue;
                }
                if i == invslot::slotSecondary
                    && let Some(p) = primary
                {
                    if instrument(inst.item.ItemType) {
                        continue;
                    }
                    if matches!(p.item.ItemType, 1 | 4 | 35) {
                        continue;
                    }
                }
                if i == invslot::slotSecondary && inst.is_weapon() && !dual {
                    continue;
                }
                if inst.is_equipable_slot(i) {
                    slot = Some(i);
                    break;
                }
            }
            if let Some(i) = slot {
                self.put_loot_in_inventory(id, i, inst.clone()).await;
                // `worn_slot_material != EQ::textures::materialInvalid` compares a uint8 (255) with an int8 (-1):
                // always true, so a slot that shows nothing sends a wear change of slot 255 too (once: the look cache)
                let m = InventoryProfile::calc_material_from_slot(i);
                self.send_wear_change(id, usize::from(m));
                if self.quest_item_has_sub(inst, crate::quest::Event::EquipItem) {
                    self.quest_event_item(id, inst, crate::quest::Event::EquipItem, "", i as u32);
                }
                return true;
            }
        }
        // #2: stackable item?
        if inst.is_stackable() && self.try_stacking(id, inst, try_worn, try_cursor).await {
            return true;
        }
        // #3: put it in inventory
        let is_arrow = inst.item.ItemType == item::ITEM_TYPE_ARROW;
        let Some(cl) = self.cl(id) else { return false };
        let slot =
            cl.items
                .inv
                .find_free_slot(inst.is_class_bag(), try_cursor, inst.item.Size, is_arrow);
        if slot != INVALID_INDEX {
            self.put_loot_in_inventory(id, slot, inst.clone()).await;
            return true;
        }
        false
    }
}

impl Server {
    /// SharedDatabase::CreateItem(item, charges, augments, attuned, custom data, ornaments) for a
    /// loot entry; None when the item is not loaded.
    fn create_loot_item(&mut self, li: &LootItem) -> Option<ItemInstance> {
        let item = self.get_item(li.item_id)?;
        let aug_items: Vec<_> = li.augs.iter().map(|&a| self.get_item(a)).collect();
        let serials = &mut self.items.serials;
        let mut inst = ItemInstance::create_base(item, li.charges as i16, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        inst.attuned = li.attuned;
        inst.set_custom_data_string(&li.custom_data);
        inst.ornament_icon = li.ornament_icon;
        inst.ornament_idfile = li.ornament_idfile;
        inst.ornament_hero_model = li.ornament_hero_model;
        Some(inst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    fn npc(level: u8) -> Npc {
        let t = NpcType {
            npc_id: 7,
            level,
            ..NpcType::default()
        };
        Npc::new(Arc::new(t), 0, [0.0; 4], None)
    }

    fn with_item(n: &mut Npc) {
        n.loot_items.push(LootItem::new(1001));
    }

    #[test]
    fn decay_comes_from_the_level_rule_the_variables_table_and_emptiness() {
        let rules = Rules::default();
        // an NPC with loot: Minor below 55, Major from 55
        let mut n = npc(10);
        with_item(&mut n);
        let (c, ms) = CorpseLoot::from_npc(&mut n, &rules, &[]);
        assert_eq!(ms, 450_000);
        assert_eq!(c.items.len(), 1);
        assert!(n.loot_items.is_empty(), "the corpse took the list");
        let mut n = npc(55);
        with_item(&mut n);
        assert_eq!(CorpseLoot::from_npc(&mut n, &rules, &[]).1, 1_500_000);
        // a `decaytime` row for the level wins
        let mut n = npc(10);
        with_item(&mut n);
        assert_eq!(
            CorpseLoot::from_npc(&mut n, &rules, &[(1, 20, 60)]).1,
            60_000
        );
        // nothing on it: EmptyNPCCorpseDecayTime + 1000
        let mut n = npc(10);
        assert_eq!(CorpseLoot::from_npc(&mut n, &rules, &[(1, 20, 60)]).1, 1000);
        // coin counts as loot
        let mut n = npc(10);
        n.loot_coin = Coin::from_copper(5);
        assert_eq!(CorpseLoot::from_npc(&mut n, &rules, &[]).1, 450_000);
    }

    #[test]
    fn decay_times_read_the_decaytime_variables() {
        let vars: std::collections::HashMap<String, String> = [
            ("decaytime 1 25", "30"),
            ("decaytime 26 100", "999999"),
            ("other", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(decay_times(&vars), [(1, 25, 30), (26, 100, 86_400)]);
    }

    /// The others of the looter's group in the zone read who looted what (before: nobody); a raid
    /// reads it when the looter has no group; the looter and a stranger do not.
    #[test]
    fn the_group_or_the_raid_reads_who_looted_what() {
        use crate::client::{Client, ClientState, ConnState};
        use eq_rof2::ops::OP_FormattedMessage;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for name in ["Aay", "Bee", "Cee"] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.character_id = ids.len() as u32 + 1;
            ids.push(s.entity.add_client(c));
        }
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        // (string id, colour) of the formatted messages a client got
        let told = |s: &mut Server, id: u16| -> Vec<(u32, u32)> {
            std::mem::take(&mut s.cl(id).unwrap().outbox)
                .iter()
                .filter(|(op, _)| *op == OP_FormattedMessage)
                .map(|(_, d)| {
                    (
                        u32::from_le_bytes(d[4..8].try_into().unwrap()),
                        u32::from_le_bytes(d[8..12].try_into().unwrap()),
                    )
                })
                .collect()
        };
        s.tell_party_of_loot(a, b"a rusty dagger");
        assert!(told(&mut s, b).is_empty(), "no group, no raid");
        let mut g = crate::groups::Group::new(1, "Aay".into());
        for (i, n) in ["Aay", "Bee", "Away"].iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        s.tell_party_of_loot(a, b"a rusty dagger");
        let loot = crate::inventory::chat_color::LOOT;
        assert_eq!(told(&mut s, b), vec![(OTHER_LOOTED_MESSAGE, loot)]);
        assert!(told(&mut s, a).is_empty() && told(&mut s, c).is_empty());
        // a raid without a group: everybody else of the raid in the zone
        s.groups.groups.clear();
        let mut r = crate::raids::Raid::new(2, "Aay");
        for (n, group) in [("Aay", 0), ("Cee", 1)] {
            r.members.push(crate::raids::RaidMember {
                name: n.into(),
                group,
                ..Default::default()
            });
        }
        s.raids.raids.insert(2, r);
        s.tell_party_of_loot(a, b"a rusty dagger");
        assert_eq!(told(&mut s, c), vec![(OTHER_LOOTED_MESSAGE, loot)]);
        assert!(told(&mut s, b).is_empty());
    }

    #[test]
    fn only_listed_characters_may_loot_until_the_unlock_timer() {
        let rules = Rules::default();
        let mut n = npc(10);
        let (mut c, _) = CorpseLoot::from_npc(&mut n, &rules, &[]);
        assert!(c.can_player_loot(5), "nobody listed: anyone");
        c.allow_player_loot(0, 77);
        assert!(c.can_player_loot(77));
        assert!(!c.can_player_loot(5));
        c.allow_player_loot(MAX_LOOTERS, 5);
        assert!(!c.can_player_loot(5), "slot out of range is ignored");
        c.allowed_looters = [0; MAX_LOOTERS];
        assert!(c.can_player_loot(5));
        // the unlock timer lets everyone loot (the rights list is cleared)
        c.allow_player_loot(1, 88);
        assert!(!c.can_player_loot(5));
        c.delay.start(1);
        crate::timer::set_for_test(10_000);
        assert!(c.process());
        assert!(c.can_player_loot(5));
    }

    #[test]
    fn money_text_and_corpse_slots_match_the_cpp() {
        assert_eq!(money(Coin::default()), "0 copper");
        assert_eq!(money(Coin::from_copper(4)), "4 copper");
        assert_eq!(money(Coin::from_copper(14)), "1 silver and 4 copper");
        assert_eq!(
            money(Coin {
                platinum: 1234,
                gold: 2,
                silver: 0,
                copper: 4
            }),
            "1,234 platinum, 2 gold, and 4 copper"
        );
        // the RoF2 possessions give corpse slots 23..=56 (general, cursor, worn at 34 + slot)
        let mask = corpse_bitmask(0x0000_0002_FFFF_FFFF);
        assert_eq!(mask & (1 << 23), 1 << 23);
        assert_eq!(mask & (1 << 33), 1 << 33);
        assert_eq!(mask & (1 << 34), 1 << 34);
        assert_eq!(mask >> 57, 0);
    }

    #[test]
    fn removing_an_item_by_loot_slot_leaves_the_rest() {
        let mut n = npc(10);
        let rules = Rules::default();
        with_item(&mut n);
        n.loot_items.push(LootItem::new(1002));
        let (mut c, _) = CorpseLoot::from_npc(&mut n, &rules, &[]);
        c.items[0].lootslot = 23;
        c.items[1].lootslot = 24;
        c.remove_item(0xFFFF);
        assert_eq!(c.items.len(), 2);
        c.remove_item(23);
        assert_eq!(c.items.len(), 1);
        assert_eq!(c.items[0].item_id, 1002);
        c.remove_item(24);
        assert!(c.is_empty());
        c.depop = true;
        assert!(!c.process());
    }

    fn looted_corpse() -> (Server, u16, u16) {
        crate::timer::set_for_test(1_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut client = |cid| {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = cid;
            s.entity.add_client(c)
        };
        let (looter, other) = (client(1), client(2));
        let mut loot = CorpseLoot::empty(0, 0);
        loot.being_looted_by = Some(looter);
        loot.last_looter = Some(looter);
        loot.request_type = LootRequestType::GmAllowed;
        s.entity.corpses.insert(
            700,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(600_000),
                loot,
                player: None,
            },
        );
        crate::timer::set_for_test(2_000);
        (s, looter, other)
    }

    /// The loot cooldown (which the C++ also answers by unlocking) is not used up by a player who is not
    /// looting.
    #[tokio::test]
    async fn a_stranger_does_not_use_up_the_loot_cooldown() {
        let (mut s, _, other) = looted_corpse();
        let mut p = [0u8; 16];
        p[0..4].copy_from_slice(&700u32.to_le_bytes());
        s.handle_loot_item(other, &p).await;
        assert!(
            s.entity
                .corpses
                .get_mut(&700)
                .unwrap()
                .loot
                .cooldown
                .check()
        );
    }

    /// A second click on the last item meets the cooldown, which unlocks the corpse (upstream): the looter's
    /// EndLootRequest still removes the emptied corpse, a stranger's does not.
    #[tokio::test]
    async fn the_last_looter_ends_an_unlocked_looting() {
        let (mut s, looter, other) = looted_corpse();
        s.entity.corpses.get_mut(&700).unwrap().loot.being_looted_by = None;
        s.handle_end_loot_request(other, &700u32.to_le_bytes())
            .await;
        assert!(!s.entity.corpses[&700].loot.depop);
        s.handle_end_loot_request(looter, &700u32.to_le_bytes())
            .await;
        assert!(s.entity.corpses[&700].loot.depop);
    }

    /// Only an NPC's corpse gives a collect adventure its item (`Corpse::LootCorpseItem`). Before, taking it
    /// back from a player's corpse counted again.
    #[tokio::test]
    async fn a_player_corpse_does_not_count_for_a_collect_adventure() {
        use crate::item_data::{Fut, ItemData, ItemSource};
        struct One(std::sync::Arc<ItemData>);
        impl ItemSource for One {
            fn get_item(&self, id: u32) -> Option<std::sync::Arc<ItemData>> {
                (id == self.0.ID).then(|| self.0.clone())
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                _: Vec<u32>,
            ) -> Fut<'a> {
                Box::pin(async { Ok(()) })
            }
        }
        for (player, count) in [(true, 0u32), (false, 1)] {
            let (mut s, looter, _) = looted_corpse();
            let mut item: ItemData = eq_rof2::pod::zeroed();
            item.ID = 1001;
            s.items.source = Box::new(One(std::sync::Arc::new(item)));
            s.entity.clients.get_mut(&looter).unwrap().items.loaded = true;
            // count 0 of 5, type collect, data_id the item
            let mut adv = vec![0u8; 18];
            adv[6..10].copy_from_slice(&5u32.to_le_bytes());
            adv[10..14].copy_from_slice(&3u32.to_le_bytes());
            adv[14..18].copy_from_slice(&1001u32.to_le_bytes());
            s.adv_data = Some(adv);
            let c = s.entity.corpses.get_mut(&700).unwrap();
            c.player = player.then(|| crate::player_corpse::PlayerCorpseData::for_test(1, b"x"));
            c.loot.items.push(crate::loot::LootItem {
                item_id: 1001,
                lootslot: 23,
                charges: 1,
                ..Default::default()
            });
            let mut p = [0u8; 16];
            p[0..4].copy_from_slice(&700u32.to_le_bytes());
            p[8..10].copy_from_slice(&23u16.to_le_bytes());
            s.handle_loot_item(looter, &p).await;
            let got = &s.adv_data.as_ref().unwrap()[2..6];
            assert_eq!(got, count.to_le_bytes(), "player corpse: {player}");
        }
    }
}
