//! The zone side of LDoN adventures: client_packet.cpp `Handle_OP_AdventureInfoRequest`,
//! `AdventureRequest`, `LDoNButton`, `LeaveAdventure`, `AdventureStatsRequest`,
//! `AdventureLeaderboardRequest`, `AdventureMerchantRequest/Purchase/Sell`, client.cpp
//! (`NewAdventure`, `SendAdventureDetails`, `SendAdventureCount`, `ClearCurrentAdventure`,
//! `AdventureFinish`), worldserver.cpp (the ServerOP_Adventure* cases), zone.cpp
//! (`DoAdventureCountIncrease`, `DoAdventureAssassinationCountIncrease`, `DoAdventureActions`,
//! `LoadAdventureFlavor`), the kill, loot and rescue hooks of attack.cpp / corpse.cpp and the
//! adventure door of doors.cpp - upstream 1d9cb5c.
//!
//! Not ported: the Discord merchant's
//! PVP stat window update. The rescue NPC's hail (`CheckLDoNHail`) and its completion check are `check_ldon_hail`
//! and `rescue_npc_tic`, the keyring entry of the adventure door item is `adventure_door_click`, EVENT_LDON_POINTS_*
//! is ldon.rs.
//! Fixed against the upstream (which carries on to give the item): a purchase short of PVP points or crystals
//! stops after the message. A themed LDoN shortfall only warns and the total pays, as upstream.

use std::collections::HashMap;

use crate::log;
use eq_rof2::ops::*;

use crate::Server;
use crate::inventory::{USE_NPC_RANGE2, chat_color};
use crate::inventory_profile::invslot;
use crate::item_instance::ItemInstance;
use crate::servertalk::*;

/// `AdventureObjective`
const ADVENTURE_ASSASSINATE: i32 = 1;
const ADVENTURE_KILL: i32 = 2;
const ADVENTURE_COLLECT: i32 = 3;
const ADVENTURE_RESCUE: i32 = 4;
/// `Class::` of the merchants
const CLASS_DISCORD_MERCHANT: u8 = 59;
const CLASS_ADVENTURE_MERCHANT: u8 = 61;
const CLASS_NORRATHS_KEEPERS_MERCHANT: u8 = 67;
const CLASS_DARK_REIGN_MERCHANT: u8 = 68;
/// `PTimerTypes::pTimerStartAdventureTimer`
const PTIMER_START_ADVENTURE: u32 = 1;
/// `DUNGEON_SEALED`, `ADVENTURE_ENTRY_FAILED`
const DUNGEON_SEALED: u32 = 5141;
const ADVENTURE_DOOR_ERROR: u32 = 5141;
/// the pending timers last 8 s (the C++ `Timer(8000)`)
const PENDING_MS: u32 = 8000;

fn le(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn name_of(d: &[u8], at: usize) -> Vec<u8> {
    d.get(at..at + 64)
        .map(|b| b.iter().take_while(|c| **c != 0).copied().collect())
        .unwrap_or_default()
}

fn put(buf: &mut [u8], at: usize, s: &[u8], max: usize) {
    let n = s.len().min(max - 1);
    buf[at..at + n].copy_from_slice(&s[..n]);
}

fn now() -> u64 {
    crate::timer::current_time64()
}

/// A deadline `ms` from now (0 is "none")
fn deadline(ms: u32) -> u64 {
    now() + u64::from(ms)
}

fn pending(until: u64) -> bool {
    until > now()
}

/// The most items a collect adventure scatters over the NPCs of its zone.
const MAX_COLLECT_LOOT: i64 = 10_000;

/// What a client knows of its adventure: the data world sent (`adv_data`), the adventure it was offered
/// (`adv_requested_*`) and the pending request timers.
#[derive(Clone, Debug, Default)]
pub struct AdventureClient {
    /// ServerSendAdventureData_Struct (+ finished adventures)
    pub data: Option<Vec<u8>>,
    pub requested_id: u32,
    pub requested_theme: u32,
    pub requested_members: Vec<u8>,
    pub requested_count: u32,
    pub request_until: u64,
    pub create_until: u64,
    pub leave_until: u64,
    pub door_until: u64,
    pub stats_until: u64,
    pub leaderboard_until: u64,
}

impl AdventureClient {
    /// `Client::IsOnAdventure`: the data names a zone in
    pub fn is_on_adventure(&self) -> bool {
        self.data.as_ref().is_some_and(|d| le(d, 604) != 0)
    }
}

/// `Database::GetAdventureStats`: the character's `adventure_stats` row (None: none, or the read failed)
pub(crate) async fn load_adventure_stats(
    db: &crate::db::Db,
    cid: u32,
) -> Option<eq_db_repos::tables::adventure_stats::AdventureStats> {
    use eq_db_repos::tables::adventure_stats::AdventureStats;
    crate::db::ok(
        async {
            let mut c = db.conn().await?;
            db.repo::<AdventureStats>()
                .get_where(&mut c, &format!("player_id = {cid}"))
                .await
        }
        .await,
        "GetAdventureStats",
    )
    .into_iter()
    .next()
}

/// The LDoN wins and losses of an `adventure_stats` row in the profile (the zone-in load and the stats request)
pub(crate) fn apply_adventure_stats(
    pp: &mut crate::structs::emu::PlayerProfile_Struct,
    s: &eq_db_repos::tables::adventure_stats::AdventureStats,
) {
    pp.ldon_wins_guk = s.guk_wins as i32;
    pp.ldon_wins_mir = s.mir_wins as i32;
    pp.ldon_wins_mmc = s.mmc_wins as i32;
    pp.ldon_wins_ruj = s.ruj_wins as i32;
    pp.ldon_wins_tak = s.tak_wins as i32;
    pp.ldon_losses_guk = s.guk_losses as i32;
    pp.ldon_losses_mir = s.mir_losses as i32;
    pp.ldon_losses_mmc = s.mmc_losses as i32;
    pp.ldon_losses_ruj = s.ruj_losses as i32;
    pp.ldon_losses_tak = s.tak_losses as i32;
}

impl Server {
    /// `Zone::LoadAdventureFlavor`
    pub(crate) async fn load_adventure_flavor(&mut self) {
        use eq_db_repos::tables::adventure_template_entry_flavor::AdventureTemplateEntryFlavor;
        let db = &self.db;
        let rows = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<AdventureTemplateEntryFlavor>()
                    .get_where(&mut c, "1 = 1")
                    .await
            }
            .await,
            "LoadAdventureFlavor",
        );
        self.adv_flavor = rows
            .into_iter()
            .map(|r| (r.id, r.text))
            .collect::<HashMap<_, _>>();
    }

    fn adv_world_send(&mut self, op: u16, d: &[u8]) {
        self.world.send(op, d);
    }

    fn adv_error(&mut self, id: u16, text: &str) {
        let mut p = vec![0u8; text.len() + 2];
        p[..text.len()].copy_from_slice(text.as_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_AdventureInfo, p);
        }
    }

    /// `Handle_OP_AdventureInfoRequest`: the NPC's flavor text (or the default) goes back
    pub(crate) fn handle_adventure_info_request(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let Some(template) = self
            .entity
            .npcs
            .get(&(le(d, 0) as u16))
            .map(|n| n.npc_type.adventure_template)
        else {
            return;
        };
        let text = match self.adv_flavor.get(&template) {
            Some(t) => t.clone(),
            None if template != 0 => {
                "Choose your difficulty and preferred adventure type.".to_string()
            }
            None => return,
        };
        self.adv_error(id, &text);
    }

    /// `Handle_OP_AdventureRequest`: AdventureRequest_Struct {risk, entity_id, type}
    pub(crate) fn handle_adventure_request(&mut self, id: u16, d: &[u8]) {
        if d.len() < 12 {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.adventure.is_on_adventure() || pending(c.adventure.request_until) {
            return;
        }
        if !c
            .ptimers
            .expired(PTIMER_START_ADVENTURE, false, crate::unix_now() as u32)
        {
            return;
        }
        let name = String::from_utf8_lossy(&c.name).to_string();
        let leader = c.name.clone();
        let members: Vec<String> = if let Some(r) = self.raids.by_member(&name) {
            r.members.iter().map(|m| m.name.clone()).collect()
        } else if let Some(g) = self.groups.get_group_by_client_name(&name) {
            g.members.iter().map(|m| m.name.clone()).collect()
        } else {
            return;
        };
        let (min, max) = (
            self.rules.i("Adventure:MinNumberForGroup") as usize,
            self.rules.i("Adventure:MaxNumberForGroup") as usize,
        );
        if members.len() < min || members.len() > max {
            return;
        }
        let Some(template) = self
            .entity
            .npcs
            .get(&(le(d, 4) as u16))
            .map(|n| n.npc_type.adventure_template)
        else {
            return;
        };
        let mut p = vec![0u8; 71 + 64 * members.len()];
        put(&mut p, 0, &leader, 64);
        p[64..68].copy_from_slice(&template.to_le_bytes());
        p[68] = le(d, 8) as u8;
        p[69] = le(d, 0) as u8;
        p[70] = members.len() as u8;
        for (i, m) in members.iter().enumerate() {
            put(&mut p, 71 + 64 * i, m.as_bytes(), 64);
        }
        self.adv_world_send(OP_ADVENTURE_REQUEST, &p);
        if let Some(c) = self.cl(id) {
            c.ptimers
                .start(PTIMER_START_ADVENTURE, 5, crate::unix_now() as u32);
        }
    }

    /// `Handle_OP_LDoNButton`: the leader's yes (or no) to the adventure that was offered
    pub(crate) fn handle_ldon_button(&mut self, id: u16, d: &[u8]) {
        let Some(&yes) = d.first() else { return };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if pending(c.adventure.create_until) || c.adventure.is_on_adventure() {
            return;
        }
        // a yes with no offer to answer is not passed on (the C++ asks world to create adventure 0)
        if yes == 1 && c.adventure.requested_count == 0 {
            return;
        }
        if yes == 1 {
            let a = &c.adventure;
            let mut p = vec![0u8; 76 + 64 * a.requested_count as usize];
            put(&mut p, 0, &c.name, 64);
            p[64..68].copy_from_slice(&a.requested_theme.to_le_bytes());
            p[68..72].copy_from_slice(&a.requested_id.to_le_bytes());
            p[72..76].copy_from_slice(&a.requested_count.to_le_bytes());
            let m = &a.requested_members;
            let n = m.len().min(p.len() - 76);
            p[76..76 + n].copy_from_slice(&m[..n]);
            c.adventure.create_until = deadline(PENDING_MS);
            clear_requested(&mut c.adventure);
            self.adv_world_send(OP_ADVENTURE_REQUEST_CREATE, &p);
        } else {
            clear_requested(&mut c.adventure);
        }
    }

    /// `Handle_OP_LeaveAdventure` / `Client::LeaveAdventure`
    pub(crate) fn handle_leave_adventure(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if !c.adventure.is_on_adventure() || pending(c.adventure.leave_until) {
            return;
        }
        c.adventure.leave_until = deadline(PENDING_MS);
        let mut p = vec![0u8; 64];
        put(&mut p, 0, &c.name, 64);
        self.adv_world_send(OP_ADVENTURE_LEAVE, &p);
    }

    /// `Handle_OP_AdventureLeaderboardRequest`: AdventureLeaderboardRequest_Struct {type, theme, risk}
    pub(crate) fn handle_adventure_leaderboard_request(&mut self, id: u16, d: &[u8]) {
        if d.len() < 12 {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if pending(c.adventure.leaderboard_until) {
            return;
        }
        c.adventure.leaderboard_until = deadline(4000);
        let mut p = vec![0u8; 65];
        put(&mut p, 0, &c.name, 64);
        // uint32 arithmetic of the C++: it wraps, only the low byte is sent
        p[64] = (1u32
            .wrapping_add(le(d, 4).wrapping_mul(2))
            .wrapping_add(le(d, 0))) as u8;
        self.adv_world_send(OP_ADVENTURE_LEADERBOARD, &p);
    }

    /// `Handle_OP_AdventureStatsRequest`: the character's wins and losses, from the database
    /// (`Database::GetAdventureStats`)
    pub(crate) async fn handle_adventure_stats_request(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if pending(c.adventure.stats_until) {
            return;
        }
        c.adventure.stats_until = deadline(8000);
        let cid = c.character_id;
        let row = load_adventure_stats(&self.db, cid).await;
        let mut p = vec![0u8; 96];
        if let Some(s) = row {
            let wins = [s.guk_wins, s.mir_wins, s.mmc_wins, s.ruj_wins, s.tak_wins];
            let losses = [
                s.guk_losses,
                s.mir_losses,
                s.mmc_losses,
                s.ruj_losses,
                s.tak_losses,
            ];
            p[0..4].copy_from_slice(&wins.iter().sum::<u32>().to_le_bytes());
            p[24..28].copy_from_slice(&losses.iter().sum::<u32>().to_le_bytes());
            for i in 0..5 {
                p[4 + 4 * i..8 + 4 * i].copy_from_slice(&wins[i].to_le_bytes());
                p[28 + 4 * i..32 + 4 * i].copy_from_slice(&losses[i].to_le_bytes());
            }
            if let Some(c) = self.cl(id) {
                apply_adventure_stats(&mut c.pp, &s);
            }
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_AdventureStatsReply, p);
        }
    }

    // ---- the adventure merchants ----

    /// the merchant NPC a request names: an adventure, Discord, Norrath's Keepers or Dark Reign merchant in
    /// reach of the client
    fn adv_merchant(&self, id: u16, npc: u32, allowed: &[u8]) -> Option<(u16, u32, i32)> {
        let n = self.entity.npcs.get(&(npc as u16))?;
        if !allowed.contains(&n.class_) {
            return None;
        }
        let c = self.entity.clients.get(&id)?;
        let d = (0..3)
            .map(|i| (c.position[i] - n.position[i]).powi(2))
            .sum::<f32>();
        if d > USE_NPC_RANGE2 {
            return None;
        }
        Some((
            npc as u16,
            n.npc_type.merchanttype,
            self.primary_faction_of(npc as u16),
        ))
    }

    /// what the merchant offers this client (level and faction), as items
    async fn adv_wares(
        &mut self,
        id: u16,
        merchant: u32,
        faction: i32,
    ) -> Vec<std::sync::Arc<crate::item_data::ItemData>> {
        // the C++ has every item in shared memory; this zone reads them when asked
        let ids = self.merchants.permanent.get(&merchant);
        let ids = ids.map(|l| l.iter().map(|e| e.item).collect());
        self.load_items(ids.unwrap_or_default()).await;
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let modded = (faction != 0).then(|| {
            let m = crate::faction::client_faction_mob(c, faction, false);
            self.rules
                .f()
                .mod_character_faction_level(&m, self.combat_data.factions.get(&faction))
        });
        self.merchants
            .permanent
            .get(&merchant)
            .map(|l| {
                l.iter()
                    .filter(|e| c.level >= e.level_required)
                    .filter(|e| modded.is_none_or(|m| m >= i32::from(e.faction_required)))
                    .filter_map(|e| self.get_item(e.item))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// the theme of an item's `LDoNTheme` bits (0 when it has none or more than the five)
    fn item_theme(bits: u32) -> u32 {
        if bits > 16 {
            0
        } else if bits & 16 != 0 {
            crate::ldon::theme::TAK
        } else if bits & 8 != 0 {
            crate::ldon::theme::RUJ
        } else if bits & 4 != 0 {
            crate::ldon::theme::MMC
        } else if bits & 2 != 0 {
            crate::ldon::theme::MIR
        } else if bits & 1 != 0 {
            crate::ldon::theme::GUK
        } else {
            0
        }
    }

    /// `Handle_OP_AdventureMerchantRequest`: AdventureMerchant_Struct {Type, entity_id}
    pub(crate) async fn handle_adventure_merchant_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let all = [
            CLASS_ADVENTURE_MERCHANT,
            CLASS_DISCORD_MERCHANT,
            CLASS_NORRATHS_KEEPERS_MERCHANT,
            CLASS_DARK_REIGN_MERCHANT,
        ];
        // IsMerchantOpen is asked before the distance
        let npc = u16::try_from(le(d, 4)).unwrap_or(u16::MAX);
        let closed = self
            .entity
            .npcs
            .get(&npc)
            .is_some_and(|n| all.contains(&n.npc_type.class_) && !n.merchant_open);
        if closed {
            // MERCHANT_CLOSED_ONE..THREE
            let sid = 1199 + self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 2)) as u32;
            self.pet_say_close(npc, sid, &[]);
            return;
        }
        let Some((_, merchant, faction)) = self.adv_merchant(id, le(d, 4), &all) else {
            return;
        };
        let wares = self.adv_wares(id, merchant, faction).await;
        let mut text = String::new();
        for item in &wares {
            let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
            text += &format!(
                "^{name}|{}|{}|{}|{}|{}|{}|{}",
                { item.ID },
                item.LDoNPrice as i32,
                Self::item_theme(item.LDoNTheme),
                u8::from(item.Stackable != 0),
                u8::from(item.LoreFlag != 0),
                { item.Races },
                { item.Classes }
            );
        }
        // upstream sizes the packet at the text + 2 and copies the text with strn0cpy at the text's own size:
        // the last character (of the last ware's classes) is lost and two NULs end it
        let len = text.len();
        text.pop();
        let mut p = vec![wares.len() as u8];
        p.extend_from_slice(text.as_bytes());
        p.resize(len + 2, 0);
        if let Some(c) = self.cl(id) {
            c.queue(OP_AdventureMerchantResponse, p);
        }
    }

    fn adv_message(&mut self, id: u16, color: u32, text: &str) {
        if let Some(c) = self.cl(id) {
            c.message(color, text);
        }
    }

    /// `Handle_OP_AdventureMerchantPurchase`: Adventure_Purchase_Struct {Type, npcid, itemid, variable}
    pub(crate) async fn handle_adventure_merchant_purchase(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            return;
        }
        let (kind, npc, item_id) = (le(d, 0), le(d, 4), le(d, 8));
        let all = [
            CLASS_ADVENTURE_MERCHANT,
            CLASS_DISCORD_MERCHANT,
            CLASS_NORRATHS_KEEPERS_MERCHANT,
            CLASS_DARK_REIGN_MERCHANT,
        ];
        let Some((_, merchant, faction)) = self.adv_merchant(id, npc, &all) else {
            return;
        };
        let Some(item) = self
            .adv_wares(id, merchant, faction)
            .await
            .into_iter()
            .find(|i| i.ID == item_id)
        else {
            self.adv_message(
                id,
                chat_color::RED,
                "Error: The item you purchased does not exist!",
            );
            return;
        };
        let cost = item.LDoNPrice as i32;
        if cost < 0 {
            self.adv_message(id, chat_color::RED, "This item cannot be bought.");
            return;
        }
        let cost = cost as u32;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (have, what) = match kind {
            1 => {
                if c.pp.ldon_points_available < cost as i32 {
                    self.adv_message(id, chat_color::RED, "You cannot afford that item.");
                    return;
                }
                // the theme's own points are asked for too, but only asked (below)
                let (theme, points) = match Self::item_theme(item.LDoNTheme) {
                    crate::ldon::theme::TAK => ("Takish-Hiz", c.pp.ldon_points_tak),
                    crate::ldon::theme::RUJ => ("Rujarkian Hills", c.pp.ldon_points_ruj),
                    crate::ldon::theme::MMC => ("Mistmoore Catacombs", c.pp.ldon_points_mmc),
                    crate::ldon::theme::MIR => ("Miragul's Menagerie", c.pp.ldon_points_mir),
                    crate::ldon::theme::GUK => ("Deepest Guk", c.pp.ldon_points_guk),
                    _ => ("", c.pp.ldon_points_available),
                };
                (
                    points.max(0) as u32,
                    format!("{theme} Point{}", if cost != 1 { "s" } else { "" }),
                )
            }
            2 => (
                c.pp.PVPCurrentPoints,
                format!("PVP Point{}", if cost != 1 { "s" } else { "" }),
            ),
            4 => (c.pp.currentRadCrystals, "Radiant Crystals".to_string()),
            5 => (c.pp.currentEbonCrystals, "Ebon Crystals".to_string()),
            _ => {
                self.adv_message(id, chat_color::RED, "Unknown Adventure Merchant Type.");
                return;
            }
        };
        if have < cost {
            self.adv_message(
                id,
                chat_color::RED,
                &format!("You need at least {cost} {what} to purchase this item."),
            );
            // as upstream, a theme that is short only says so: the total pays. The other currencies stop
            // here (upstream takes them below zero)
            if kind != 1 {
                return;
            }
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &item))
        {
            let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
            self.adv_message(
                id,
                chat_color::YELLOW,
                &format!("You already have a lore {name} ({}) in your inventory.", {
                    item.ID
                }),
            );
            return;
        }
        // paid before the item is made
        match kind {
            1 => {
                if !self.update_ldon_points(id, 6, -(cost as i32)) {
                    return;
                }
            }
            2 => {
                if let Some(c) = self.cl(id) {
                    c.pp.PVPCurrentPoints -= cost;
                }
            }
            4 | 5 => self.adv_set_crystals(id, kind == 5, have - cost).await,
            _ => {}
        }
        let charges = if item.MaxCharges != 0 {
            item.MaxCharges
        } else {
            1
        };
        self.check_item_discoverability(id, { item.ID }).await;
        let mut inst = ItemInstance::new(item.clone(), charges, &mut self.items.serials);
        if !self
            .auto_put_loot_in_inventory(id, &mut inst, true, true)
            .await
        {
            self.put_loot_in_inventory(id, invslot::slotCursor, inst)
                .await;
        }
        self.client_save(id, 1).await;
    }

    /// `Client::SetEbonCrystals` / `SetRadiantCrystals`: the count, saved and sent
    async fn adv_set_crystals(&mut self, id: u16, ebon: bool, value: u32) {
        let Some(c) = self.cl(id) else { return };
        if ebon {
            c.pp.currentEbonCrystals = value;
        } else {
            c.pp.currentRadCrystals = value;
        }
        let mut p = vec![];
        for v in [
            c.pp.currentRadCrystals,
            c.pp.currentEbonCrystals,
            c.pp.careerRadCrystals,
            c.pp.careerEbonCrystals,
        ] {
            p.extend(v.to_le_bytes());
        }
        let (cid, loaded, pp) = (c.character_id, c.currency_loaded, c.saved_pp());
        c.queue(OP_CrystalCountUpdate, p);
        if loaded {
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }

    /// `Handle_OP_AdventureMerchantSell`: Adventure_Sell_Struct {unknown, npcid, slot, charges, sell_price}
    pub(crate) async fn handle_adventure_merchant_sell(&mut self, id: u16, d: &[u8]) {
        if d.len() != 20 {
            return;
        }
        let (npc, slot, charges) = (le(d, 4), le(d, 8) as i32 as i16, le(d, 12) as i32);
        let sells = [
            CLASS_ADVENTURE_MERCHANT,
            CLASS_NORRATHS_KEEPERS_MERCHANT,
            CLASS_DARK_REIGN_MERCHANT,
        ];
        let Some(vendor) = self
            .entity
            .npcs
            .get(&(npc as u16))
            .filter(|n| sells.contains(&n.class_))
        else {
            self.adv_message(id, chat_color::RED, "Vendor was not found.");
            return;
        };
        let class_ = vendor.class_;
        if self.adv_merchant(id, npc, &sells).is_none() {
            self.adv_message(id, chat_color::RED, "Vendor is out of range.");
            return;
        }
        // only what the client carries loose: a general slot, a slot of a bag, the cursor; not a trade window,
        // the bank or a worn slot, and not a bag with something in it or an augmented item (what it holds
        // would go with it)
        let sellable_slot = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).contains(&slot)
            || (crate::inventory_profile::invbag::GENERAL_BAGS_BEGIN
                ..=crate::inventory_profile::invbag::GENERAL_BAGS_END)
                .contains(&slot)
            || slot == invslot::slotCursor;
        let Some((item, stackable, held)) = self
            .entity
            .clients
            .get(&id)
            .filter(|_| sellable_slot)
            .and_then(|c| c.items.inv.get(slot).map(|i| (c, i)))
            .filter(|(c, i)| {
                let child_in_use = i.is_class_bag()
                    && slot <= invslot::GENERAL_END
                    && (0..i.item.BagSlots).any(|j| {
                        c.items
                            .inv
                            .get(
                                crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, 0)
                                    .wrapping_add(j as i16),
                            )
                            .is_some()
                    });
                !i.is_augmented() && i.contents.is_empty() && !child_in_use
            })
            .map(|(_, i)| (i.item.clone(), i.is_stackable(), i.charges))
        else {
            self.adv_message(id, chat_color::RED, "Found no item at that slot.");
            return;
        };
        if item.LDoNSold == 0 || item.LDoNPrice == 0 {
            self.adv_message(id, chat_color::RED, "The merchant does not want that item.");
            return;
        }
        // (price + 1) * sell back rate / 100, at most the price itself
        let list = i64::from(item.LDoNPrice);
        let mut price =
            (((list + 1) * i64::from(item.LDoNSellBackRate as i32)) / 100).clamp(0, list) as u32;
        if price == 0 {
            self.adv_message(id, chat_color::RED, "The merchant does not want that item.");
            return;
        }
        let mut sold = charges;
        if stackable {
            if i32::from(held) < sold {
                sold = i32::from(held);
            }
            if sold <= 0 {
                self.adv_message(id, chat_color::RED, "Charge mismatch error.");
                return;
            }
            // a stack was bought as one purchase for its MaxCharges charges: it sells back at that price for
            // that many, so that buying and selling a stack over again makes nothing
            let per_stack = u64::from(item.MaxCharges.max(1) as u16);
            price = (u64::from(price) * sold as u64 / per_stack).min(u64::from(u32::MAX)) as u32;
            if price == 0 {
                self.adv_message(id, chat_color::RED, "The merchant does not want that item.");
                return;
            }
        }
        // the whole price must fit the currency before the item goes: a purse at its limit would take the
        // item and credit nothing
        let room = self.cl(id).map_or(0, |c| match class_ {
            CLASS_ADVENTURE_MERCHANT => {
                i64::from(i32::MAX) - i64::from(c.pp.ldon_points_available.max(0))
            }
            CLASS_NORRATHS_KEEPERS_MERCHANT => {
                i64::from(u32::MAX) - i64::from(c.pp.currentRadCrystals)
            }
            CLASS_DARK_REIGN_MERCHANT => i64::from(u32::MAX) - i64::from(c.pp.currentEbonCrystals),
            _ => 0,
        });
        if i64::from(price) > room {
            self.adv_message(id, chat_color::RED, "You cannot carry that many points.");
            return;
        }
        if stackable {
            self.delete_item_in_inventory(id, slot, sold as i16, true, true)
                .await;
        } else {
            self.delete_item_in_inventory(id, slot, 0, true, true).await;
        }
        let mut p = vec![0u8; 20];
        p[0..4].copy_from_slice(&1u32.to_le_bytes());
        p[8..12].copy_from_slice(&u32::from(slot as u16).to_le_bytes());
        p[12..16].copy_from_slice(&(sold as u32).to_le_bytes());
        p[16..20].copy_from_slice(&price.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_AdventureMerchantSell, p);
        }
        match class_ {
            CLASS_ADVENTURE_MERCHANT => {
                self.update_ldon_points(id, 6, price as i32);
            }
            CLASS_NORRATHS_KEEPERS_MERCHANT => {
                let v = self.cl(id).map_or(0, |c| c.pp.currentRadCrystals);
                self.adv_set_crystals(id, false, v.saturating_add(price))
                    .await;
            }
            CLASS_DARK_REIGN_MERCHANT => {
                let v = self.cl(id).map_or(0, |c| c.pp.currentEbonCrystals);
                self.adv_set_crystals(id, true, v.saturating_add(price))
                    .await;
            }
            _ => {}
        }
        self.client_save(id, 1).await;
    }

    // ---- what world sends ----

    /// the ServerOP_Adventure* cases of `ZoneServer::HandleMessage` (zone/worldserver.cpp)
    pub(crate) async fn world_adventure(&mut self, op: u16, d: &[u8]) {
        let who = |s: &Server, at: usize| s.entity.by_name(&name_of(d, at));
        match op {
            OP_ADVENTURE_REQUEST_ACCEPT => {
                let Some(id) = who(self, 0) else { return };
                if d.len() < 588 {
                    return;
                }
                let text = name_of(d, 64);
                let count = le(d, 584);
                let members = d
                    .get(588..588 + 64 * count as usize)
                    .unwrap_or(&[])
                    .to_vec();
                let mut p = vec![0u8; text.len() + 2];
                p[..text.len()].copy_from_slice(&text);
                if let Some(c) = self.cl(id) {
                    c.queue(OP_AdventureDetails, p);
                    let a = &mut c.adventure;
                    a.requested_id = le(d, 580);
                    a.requested_theme = le(d, 576);
                    a.requested_count = (members.len() / 64) as u32;
                    a.requested_members = members;
                    a.request_until = 0;
                }
            }
            OP_ADVENTURE_REQUEST_DENY => {
                let Some(id) = who(self, 0) else { return };
                let reason = String::from_utf8_lossy(&name_of(d, 64)).to_string();
                self.adv_error(id, &reason);
                if let Some(c) = self.cl(id) {
                    c.adventure.request_until = 0;
                }
            }
            OP_ADVENTURE_CREATE_DENY => {
                let Some(id) = who(self, 0) else { return };
                if let Some(c) = self.cl(id) {
                    clear_requested(&mut c.adventure);
                    c.adventure.create_until = 0;
                }
            }
            OP_ADVENTURE_DATA => {
                let Some(id) = who(self, 0) else { return };
                if d.len() < 618 {
                    return;
                }
                if let Some(c) = self.cl(id) {
                    clear_requested(&mut c.adventure);
                    c.adventure.create_until = 0;
                    c.adventure.data = Some(d.to_vec());
                }
                self.send_adventure_details(id);
            }
            OP_ADVENTURE_DATA_CLEAR => {
                let Some(id) = who(self, 0) else { return };
                if self
                    .cl(id)
                    .is_some_and(|c| c.adventure.data.take().is_some())
                {
                    self.adv_error(id, "You are not currently assigned to an adventure.");
                }
            }
            OP_ADVENTURE_CLICK_DOOR_REPLY => {
                let Some(id) = who(self, 0) else { return };
                if d.len() < 88 {
                    return;
                }
                if let Some(c) = self.cl(id) {
                    c.adventure.door_until = 0;
                }
                let f = |at: usize| f32::from_bits(le(d, at));
                self.move_pc(id, le(d, 64), le(d, 68), [f(72), f(76), f(80), f(84)]);
            }
            OP_ADVENTURE_CLICK_DOOR_ERROR => {
                let Some(id) = who(self, 0) else { return };
                if let Some(c) = self.cl(id) {
                    c.adventure.door_until = 0;
                    c.message_string(chat_color::RED, ADVENTURE_DOOR_ERROR);
                }
            }
            OP_ADVENTURE_LEAVE_REPLY => {
                let Some(id) = who(self, 0) else { return };
                if let Some(c) = self.cl(id) {
                    c.adventure.leave_until = 0;
                }
                self.clear_current_adventure(id);
            }
            OP_ADVENTURE_LEAVE_DENY => {
                let Some(id) = who(self, 0) else { return };
                if let Some(c) = self.cl(id) {
                    c.adventure.leave_until = 0;
                    c.message(
                        chat_color::RED,
                        "You cannot leave this adventure at this time.",
                    );
                }
            }
            OP_ADVENTURE_COUNT_UPDATE => {
                let Some(id) = who(self, 0) else { return };
                self.send_adventure_count(id, le(d, 64), le(d, 68));
            }
            OP_ADVENTURE_ZONE_DATA => {
                if d.len() >= 54 {
                    self.adv_data = Some(d.to_vec());
                    self.do_adventure_actions().await;
                }
            }
            OP_ADVENTURE_FINISH => {
                if d.len() < 73 {
                    return;
                }
                let (win, points, theme) = (d[64] != 0, le(d, 65) as i32, le(d, 69));
                // world has dropped the result once sent (upstream loses it when the player is not here). A client that
                // is still loading does not count: its profile is read later and it is not saved yet
                let loaded = |id: &u16| {
                    let c = self.entity.clients.get(id);
                    c.is_some_and(|c| c.client_data_loaded)
                };
                let Some(id) = who(self, 0).filter(loaded) else {
                    let name = String::from_utf8_lossy(&name_of(d, 0)).into_owned();
                    log!(
                        Info,
                        "Adventure result of {name} ({points} points, theme {theme}) back to world"
                    );
                    self.adv_world_send(OP_ADVENTURE_FINISH, d);
                    return;
                };
                self.update_ldon_points(id, theme, points);
                self.client_save(id, 1).await;
                let mut p = vec![0u8; 8];
                p[0..4].copy_from_slice(&u32::from(win).to_le_bytes());
                p[4..8].copy_from_slice(&(points as u32).to_le_bytes());
                if let Some(c) = self.cl(id) {
                    c.queue(OP_AdventureFinish, p);
                }
            }
            OP_CZ_LDON_UPDATE => self.cz_ldon_update(d).await,
            OP_WW_LDON_UPDATE => self.ww_ldon_update(d).await,
            OP_ADVENTURE_LEADERBOARD => {
                let Some(id) = who(self, 0) else { return };
                if d.len() < 64 + 7220 {
                    return;
                }
                if let Some(c) = self.cl(id) {
                    c.queue(OP_AdventureLeaderboardReply, d[64..64 + 7220].to_vec());
                }
            }
            _ => {}
        }
    }

    /// `Client::SendAdventureCount`
    pub(crate) fn send_adventure_count(&mut self, id: u16, count: u32, total: u32) {
        let mut p = count.to_le_bytes().to_vec();
        p.extend(total.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_AdventureUpdate, p);
        }
    }

    /// `Client::SendAdventureDetails`: AdventureRequestResponse_Struct (2084 bytes)
    pub(crate) fn send_adventure_details(&mut self, id: u16) {
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; 2084];
        let Some(ad) = c.adventure.data.clone() else {
            c.queue(OP_AdventureData, p);
            return;
        };
        p[0..4].copy_from_slice(&0xBFC4_0100u32.to_le_bytes());
        let text = name_of(&ad, 64);
        put(&mut p, 4, &text, 2048);
        let (time_to_enter, time_left) = (le(&ad, 580), le(&ad, 576));
        if time_to_enter != 0 {
            p[2052..2056].copy_from_slice(&time_to_enter.to_le_bytes());
        } else {
            p[2056..2060].copy_from_slice(&time_left.to_le_bytes());
        }
        p[2060..2064].copy_from_slice(&le(&ad, 584).to_le_bytes());
        if le(&ad, 604) == zone_id {
            // the compass takes the zone in point with x and y the other way round
            p[2064..2068].copy_from_slice(&le(&ad, 592).to_le_bytes());
            p[2068..2072].copy_from_slice(&le(&ad, 588).to_le_bytes());
            p[2076..2080].copy_from_slice(&1u32.to_le_bytes());
        }
        p[2080..2084].copy_from_slice(&0x0Au32.to_le_bytes());
        let (count, total) = (le(&ad, 596), le(&ad, 600));
        c.queue(OP_AdventureData, p);
        self.send_adventure_count(id, count, total);
    }

    /// `Client::ClearCurrentAdventure`
    fn clear_current_adventure(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let Some(data) = c.adventure.data.as_mut() else {
            return;
        };
        if le(data, 614) > 0 {
            // finished ones are kept: only the current one is blanked
            data[64..576].fill(0);
            for (at, len) in [
                (576, 4),
                (580, 4),
                (584, 4),
                (588, 4),
                (592, 4),
                (604, 4),
                (608, 4),
                (612, 2),
            ] {
                data[at..at + len].fill(0);
            }
        } else {
            c.adventure.data = None;
        }
        self.adv_error(id, "You are not currently assigned to an adventure.");
    }

    // ---- the zone's own adventure ----

    /// `Zone::DoAdventureCountIncrease`
    pub(crate) fn do_adventure_count_increase(&mut self) {
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id as u16);
        let Some(d) = self.adv_data.as_mut() else {
            return;
        };
        let (count, total) = (le(d, 2) as i32, le(d, 6) as i32);
        if count < total {
            d[2..6].copy_from_slice(&(count + 1).to_le_bytes());
            self.adv_world_send(OP_ADVENTURE_COUNT_UPDATE, &instance.to_le_bytes());
        }
    }

    /// `Adventure_Rescue`'s data id: the NPC type to rescue
    fn rescue_npc_type(&self) -> Option<u32> {
        let d = self.adv_data.as_ref()?;
        (le(d, 10) as i32 == ADVENTURE_RESCUE).then(|| le(d, 14))
    }

    /// `EntityList::CheckNPCsClose`: the NPCs (not pets, treasure chests, untargetables or specials) near the
    /// rescue NPC
    fn check_npcs_close(&self, center: u16) -> u32 {
        let Some(c) = self.entity.npcs.get(&center) else {
            return 0;
        };
        let range = self.rules.r("Adventure:DistanceForRescueAccept");
        self.entity
            .npcs
            .values()
            .filter(|n| {
                n.id != center
                    && n.bot.is_none()
                    && n.pet.is_none()
                    && n.npc_type.class_ != 62
                    && n.bodytype != 11
                    && n.bodytype != 67
            })
            .filter(|n| {
                let d: f32 = (0..3)
                    .map(|i| (n.position[i] - c.position[i]).powi(2))
                    .sum();
                d <= range
            })
            .count() as u32
    }

    /// `Client::CheckLDoNHail(n)`: the rescue NPC of the zone's adventure answers a hail; with enemies still
    /// near it says so, else it becomes the client's follower (the client's old pet is let go)
    pub(crate) fn check_ldon_hail(&mut self, id: u16, npc: u16) {
        let Some(wanted) = self.rescue_npc_type() else {
            return;
        };
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        if n.pet.is_some() || n.npc_type.npc_id != wanted {
            return;
        }
        if self.check_npcs_close(npc) > 0 {
            self.mob_message_close(
                npc,
                200.0,
                10,
                1032,
                "You're here to save me? I couldn't possibly risk leaving yet. There are far too many of those horrid things out there waiting to recapture me! Please get rid of some more of those vermin and then we can try to leave.",
            );
            return;
        }
        let Some(name) = self.entity.clients.get(&id).map(|c| c.name.clone()) else {
            return;
        };
        if let Some(old) = self.pet_of(id)
            && let Some(p) = self.entity.npcs.get_mut(&old)
        {
            // as the C++ does for a replaced pet: a charm fades, any other kind of pet despawns
            if p.pet.as_ref().map(|s| s.pet_type) == Some(crate::pets::pet_type::CHARMED) {
                // the fade itself lets the NPC go (`charm_faded`)
                self.buff_fade_by_effect(old, crate::pet_kinds::SE_CHARM, None);
                // a fade script may keep the buff: the NPC still leaves the player
                if let Some(p) = self.entity.npcs.get_mut(&old) {
                    p.pet = None;
                }
            } else {
                p.p_depop = true;
            }
        }
        if let Some(n) = self.entity.npcs.get_mut(&npc) {
            n.pet = Some(crate::pets::PetState::new(
                id,
                name,
                crate::pets::pet_type::NONE,
                0,
                0,
            ));
        }
        self.mob_message_close(
            npc,
            200.0,
            10,
            1032,
            "Wonderful! Someone to set me free! I feared for my life for so long, never knowing when they might choose to end my life. Now that you're here though I can rest easy. Please help me find my way out of here as soon as you can I'll stay close behind you!",
        );
    }

    /// NPC::Process on the 6 s tic: the rescued NPC that its owner has brought to the exit completes the
    /// adventure and goes
    pub(crate) fn rescue_npc_tic(&mut self, npc: u16) {
        let Some(wanted) = self.rescue_npc_type() else {
            return;
        };
        let Some(d) = self.adv_data.as_ref() else {
            return;
        };
        let dest = [
            le(d, 38) as i32 as f32,
            le(d, 42) as i32 as f32,
            le(d, 46) as i32 as f32,
        ];
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        if n.p_depop || n.npc_type.npc_id != wanted {
            return;
        }
        let owned_by_client = n
            .pet
            .as_ref()
            .is_some_and(|p| self.entity.clients.contains_key(&p.owner));
        let dist: f32 = (0..3).map(|i| (dest[i] - n.position[i]).powi(2)).sum();
        if !owned_by_client || dist >= self.rules.r("Adventure:DistanceForRescueComplete") {
            return;
        }
        self.do_adventure_count_increase();
        self.mob_message_close(
            npc,
            200.0,
            10,
            1032,
            "You don't know what this means to me. Thank you so much for finding and saving me from this wretched place. I'll find my way from here.",
        );
        if let Some(n) = self.entity.npcs.get_mut(&npc) {
            n.p_depop = true;
        }
    }

    /// `Zone::DoAdventureAssassinationCountIncrease`
    fn do_adventure_assassination_count_increase(&mut self) {
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id as u16);
        let max = self.rules.i("Adventure:NumberKillsForBossSpawn");
        let Some(d) = self.adv_data.as_mut() else {
            return;
        };
        let n = le(d, 18) as i32;
        if n < max {
            d[18..22].copy_from_slice(&(n + 1).to_le_bytes());
            self.adv_world_send(OP_ADVENTURE_ASSA_COUNT_UPDATE, &instance.to_le_bytes());
        }
    }

    /// attack.cpp `NPC::Death`: a kill counts for a kill adventure, or (for an assassination) for the
    /// boss or the boss's spawn count
    pub(crate) async fn adventure_npc_killed(&mut self, npc_type_id: u32) {
        let Some(d) = self.adv_data.as_ref() else {
            return;
        };
        match le(d, 10) as i32 {
            ADVENTURE_KILL => self.do_adventure_count_increase(),
            ADVENTURE_ASSASSINATE => {
                if le(d, 14) == npc_type_id {
                    self.do_adventure_count_increase();
                } else {
                    self.do_adventure_assassination_count_increase();
                    // Zone::Process polls this: the kill that fills the count brings the boss
                    crate::client_packet::heap(|| self.do_adventure_actions()).await;
                }
            }
            _ => {}
        }
    }

    /// corpse.cpp: looting the adventure's item counts for a collect adventure
    pub(crate) fn adventure_item_looted(&mut self, item_id: u32) {
        let Some(d) = self.adv_data.as_ref() else {
            return;
        };
        if le(d, 10) as i32 == ADVENTURE_COLLECT && le(d, 14) == item_id {
            self.do_adventure_count_increase();
        }
    }

    /// `Zone::DoAdventureActions`: a collect adventure scatters its items over the NPCs; an
    /// assassination spawns its boss once enough have been killed
    pub(crate) async fn do_adventure_actions(&mut self) {
        let Some(d) = self.adv_data.clone() else {
            return;
        };
        if self.did_adventure_actions {
            return;
        }
        let (kind, data_id) = (le(&d, 10) as i32, le(&d, 14));
        if kind == ADVENTURE_COLLECT {
            let (count, total) = (le(&d, 2) as i32, le(&d, 6) as i32);
            let modifier = self.rules.i("Adventure:LDoNLootCountModifier").max(1);
            // in 64 bits and bounded: the numbers are world's and a template asks for tens of items,
            // while the product of two unchecked 32 bit numbers overflows (found by the world link fuzz
            // at 600 seeds) or hands out items without end
            let left = (i64::from(total) - i64::from(count)) * 25 / i64::from(modifier);
            let mut left = left.clamp(0, MAX_COLLECT_LOOT) as i32;
            // AddLootToNPCS: not pets, chests or the untargetable, spread one at a time
            let mut ids: Vec<u16> = self
                .entity
                .npcs
                .iter()
                .filter(|(_, n)| {
                    n.pet.is_none()
                        && n.bot.is_none()
                        && n.class_ != crate::ldon::CLASS_LDON_TREASURE
                        && !matches!(n.bodytype, 11 | 60 | 67)
                })
                .map(|(id, _)| *id)
                .collect();
            ids.sort_unstable();
            if ids.is_empty() {
                return;
            }
            self.load_items(vec![data_id]).await;
            let item = self.items.source.get_item(data_id);
            while left > 0 {
                let mut pool = ids.clone();
                while !pool.is_empty() && left > 0 {
                    let k = self
                        .roll_int(0, pool.len() as i32 - 1)
                        .clamp(0, pool.len() as i32 - 1) as usize;
                    let npc = pool.remove(k);
                    // the NPC adds the item (entity.cpp:5454), which looks it up: an unknown item adds nothing
                    if let (Some(n), Some(item)) = (self.entity.npcs.get_mut(&npc), &item) {
                        crate::loot::npc_add_item(n, item, 1, true, [0; 6]);
                    }
                    left -= 1;
                }
            }
            self.did_adventure_actions = true;
        } else if kind == ADVENTURE_ASSASSINATE {
            if (le(&d, 18) as i32) >= self.rules.i("Adventure:NumberKillsForBossSpawn") {
                let f =
                    |at: usize| i32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) as f32;
                let at = [f(22), f(26), f(30), f(34)];
                if let Some(boss) = self.quest_spawn_npc(data_id, at).await {
                    // Mob::Shout: GENERIC_SHOUT to every client
                    let name = self.mob_clean_name(boss);
                    for c in self.entity.clients.values_mut() {
                        c.message_string_args(262, 1034, &[name.as_bytes(), b"Rarrrgh!"]);
                    }
                    self.did_adventure_actions = true;
                }
            }
        } else {
            self.did_adventure_actions = true;
        }
    }

    /// doors.cpp: an adventure door asks world to take the player in (needs the entry item when the rule
    /// names one)
    pub(crate) async fn adventure_door_click(&mut self, id: u16, door_db_id: u32) {
        let item = self.rules.i("Adventure:ItemIDToEnablePorts") as u32;
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        // the entry item is on the key ring, or in the bags (and then goes on the ring)
        let mut add_to_ring = false;
        if item != 0 && !self.key_ring_check(id, item).await {
            let has = self.entity.clients.get(&id).is_some_and(|c| {
                c.items.inv.has_item(item, 0, 0xFF) != crate::inventory_profile::INVALID_INDEX
            });
            if !has {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message_string(chat_color::RED, DUNGEON_SEALED);
                }
                return;
            }
            add_to_ring = true;
        }
        if add_to_ring {
            self.key_ring_add(id, item).await;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if pending(c.adventure.door_until) {
            return;
        }
        c.adventure.door_until = deadline(PENDING_MS);
        let mut p = vec![0u8; 72];
        put(&mut p, 0, &c.name, 64);
        p[64..68].copy_from_slice(&door_db_id.to_le_bytes());
        p[68..72].copy_from_slice(&zone_id.to_le_bytes());
        self.adv_world_send(OP_ADVENTURE_CLICK_DOOR, &p);
    }

    /// client_packet.cpp `Handle_Connect`: world hands a zoning character its queued results and adventure.
    /// Called from `complete_connect`, not zone entry as there: until then world has no zone to answer to.
    /// Upstream asks only with an `adventure_members` row, which nothing there writes, so the reward of a
    /// member who was away when the adventure ended was lost.
    pub(crate) fn adventure_zone_in(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut p = vec![0u8; 64];
        put(&mut p, 0, &c.name, 64);
        self.adv_world_send(OP_ADVENTURE_DATA_REQUEST, &p);
    }
}

fn clear_requested(a: &mut AdventureClient) {
    a.requested_id = 0;
    a.requested_theme = 0;
    a.requested_members.clear();
    a.requested_count = 0;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    /// The zone-in load and the stats request put a row's wins and losses in the profile.
    #[test]
    fn adventure_stats_fill_the_profile() {
        let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
        let row = eq_db_repos::tables::adventure_stats::AdventureStats {
            guk_wins: 3,
            tak_losses: 2,
            ..Default::default()
        };
        super::apply_adventure_stats(&mut pp, &row);
        assert_eq!(
            ({ pp.ldon_wins_guk }, { pp.ldon_losses_tak }, {
                pp.ldon_wins_mir
            }),
            (3, 2, 0)
        );
    }

    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::merchant::MerchantEntry;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::servertalk::LinkEvent;

    type Wire = tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>;

    const WARE: u32 = 9100;
    const LORE_WARE: u32 = 9101;
    const SOLD: u32 = 9102;

    fn item(id: u32, price: i32, theme: u32) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.LDoNPrice = price as u32;
        d.LDoNTheme = theme;
        d.LDoNSold = 1;
        d.LDoNSellBackRate = 50;
        d
    }

    fn add_client(s: &mut Server, name: &str, cid: u32) -> u16 {
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = cid;
        c.name = name.as_bytes().to_vec();
        c.client_state = ClientState::Connected;
        c.items.loaded = true;
        c.level = 30;
        s.entity.add_client(c)
    }

    fn world() -> (Server, Wire, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let a = add_client(&mut s, "Alpha", 1);
        let b = add_client(&mut s, "Beta", 2);
        let mut src = DbItems::default();
        src.insert(item(WARE, 40, 2));
        src.insert(item(LORE_WARE, 10, 1));
        src.insert(item(SOLD, 100, 0));
        s.items.source = Box::new(src);
        (s, rx, a, b)
    }

    fn sent(rx: &mut Wire) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    fn named(name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..name.len()].copy_from_slice(name.as_bytes());
        b
    }

    fn giver(s: &mut Server, class: u8, template: u32, merchant: u32) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: class,
                adventure_template: template,
                merchanttype: merchant,
                max_hp: 10,
                current_hp: 10,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ))
    }

    /// The NPC's flavor text (or the default) comes back; an NPC with no adventure says nothing.
    #[test]
    fn the_giver_tells_what_it_offers() {
        let (mut s, _rx, a, _) = world();
        let npc = giver(&mut s, 1, 5, 0);
        let none = giver(&mut s, 1, 0, 0);
        s.handle_adventure_info_request(a, &u32::from(npc).to_le_bytes());
        let text = |s: &mut Server| {
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_AdventureInfo)
                .map(|(_, b)| b.clone())
                .collect::<Vec<_>>()
        };
        assert!(text(&mut s)[0].starts_with(b"Choose your difficulty"));
        s.adv_flavor.insert(5, "Guk awaits".into());
        s.handle_adventure_info_request(a, &u32::from(npc).to_le_bytes());
        assert!(text(&mut s)[1].starts_with(b"Guk awaits"));
        s.handle_adventure_info_request(a, &u32::from(none).to_le_bytes());
        s.handle_adventure_info_request(a, &[1, 2]);
        assert_eq!(text(&mut s).len(), 2);
    }

    fn form_group(s: &mut Server, names: &[&str]) {
        let mut g = crate::groups::Group::new(1, names[0].to_string());
        for (i, n) in names.iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).to_string(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
    }

    fn ask(npc: u16) -> Vec<u8> {
        [1u32, u32::from(npc), 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// A group leader's request goes to world with the group's names; one alone, a too-small group and a
    /// second request inside the timer do not.
    #[test]
    fn a_request_names_the_group_to_world() {
        let (mut s, mut rx, a, _) = world();
        let npc = giver(&mut s, 1, 5, 0);
        s.handle_adventure_request(a, &ask(npc));
        assert!(sent(&mut rx).is_empty(), "not grouped");
        form_group(&mut s, &["Alpha"]);
        s.handle_adventure_request(a, &ask(npc));
        assert!(sent(&mut rx).is_empty(), "a group of one");
        form_group(&mut s, &["Alpha", "Beta"]);
        s.handle_adventure_request(a, &ask(npc));
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, OP_ADVENTURE_REQUEST);
        assert_eq!((le(&got[0].1, 64), got[0].1[70]), (5, 2));
        assert_eq!(name_of(&got[0].1, 0), b"Alpha");
        assert_eq!(name_of(&got[0].1, 71 + 64), b"Beta");
        // the five second timer
        s.handle_adventure_request(a, &ask(npc));
        assert!(sent(&mut rx).is_empty());
        // a short packet, an NPC that is not there
        s.handle_adventure_request(a, &[0u8; 4]);
    }

    fn accept(leader: &str, id: u32, theme: u32, members: &[&str]) -> Vec<u8> {
        let mut p = vec![0u8; 588];
        p[..leader.len()].copy_from_slice(leader.as_bytes());
        p[64..68].copy_from_slice(b"Kill");
        p[576..580].copy_from_slice(&theme.to_le_bytes());
        p[580..584].copy_from_slice(&id.to_le_bytes());
        p[584..588].copy_from_slice(&(members.len() as u32).to_le_bytes());
        for m in members {
            p.extend(named(m));
        }
        p
    }

    /// world's accept shows the offer to the leader; the button sends the create once; the data that
    /// follows puts both on the adventure.
    #[tokio::test]
    async fn two_players_go_from_offer_to_adventure() {
        let (mut s, mut rx, a, b) = world();
        s.world_adventure(
            OP_ADVENTURE_REQUEST_ACCEPT,
            &accept("Alpha", 7, 1, &["Alpha", "Beta"]),
        )
        .await;
        assert_eq!(count(&mut s, a, OP_AdventureDetails), 1);
        // no: forgets it
        s.handle_ldon_button(a, &[0]);
        s.handle_ldon_button(a, &[1]);
        assert!(sent(&mut rx).is_empty(), "nothing to create after a no");
        s.world_adventure(
            OP_ADVENTURE_REQUEST_ACCEPT,
            &accept("Alpha", 7, 1, &["Alpha", "Beta"]),
        )
        .await;
        s.handle_ldon_button(a, &[1]);
        let got = sent(&mut rx);
        assert_eq!(got[0].0, OP_ADVENTURE_REQUEST_CREATE);
        assert_eq!(
            (le(&got[0].1, 64), le(&got[0].1, 68), le(&got[0].1, 72)),
            (1, 7, 2)
        );
        assert_eq!(name_of(&got[0].1, 76 + 64), b"Beta");
        // pressing it again while the create is pending does nothing
        s.handle_ldon_button(a, &[1]);
        assert!(sent(&mut rx).is_empty());
        // world makes the adventure for both
        for (who, id) in [("Alpha", a), ("Beta", b)] {
            let mut d = vec![0u8; 618];
            d[..who.len()].copy_from_slice(who.as_bytes());
            d[64..68].copy_from_slice(b"Kill");
            d[576..580].copy_from_slice(&300u32.to_le_bytes());
            d[580..584].copy_from_slice(&300u32.to_le_bytes());
            d[600..604].copy_from_slice(&10u32.to_le_bytes());
            d[604..608].copy_from_slice(&5u32.to_le_bytes());
            s.world_adventure(OP_ADVENTURE_DATA, &d).await;
            assert!(s.cl(id).unwrap().adventure.is_on_adventure());
            assert_eq!(count(&mut s, id, OP_AdventureData), 1);
            assert_eq!(count(&mut s, id, OP_AdventureUpdate), 1);
        }
        // on an adventure: no new request
        let npc = giver(&mut s, 1, 5, 0);
        form_group(&mut s, &["Alpha", "Beta"]);
        s.handle_adventure_request(a, &ask(npc));
        assert!(sent(&mut rx).is_empty());
    }

    fn on_adventure(s: &mut Server, id: u16, name: &str, zone_in: u32) {
        let mut d = vec![0u8; 618];
        d[..name.len()].copy_from_slice(name.as_bytes());
        d[604..608].copy_from_slice(&zone_in.to_le_bytes());
        s.cl(id).unwrap().adventure.data = Some(d);
    }

    /// Leaving asks world once; the reply clears the adventure; a refusal keeps it.
    #[tokio::test]
    async fn leaving_asks_world() {
        let (mut s, mut rx, a, _) = world();
        s.handle_leave_adventure(a);
        assert!(sent(&mut rx).is_empty(), "not on an adventure");
        on_adventure(&mut s, a, "Alpha", 5);
        s.handle_leave_adventure(a);
        s.handle_leave_adventure(a);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1, "once while pending");
        assert_eq!(got[0].0, OP_ADVENTURE_LEAVE);
        s.world_adventure(OP_ADVENTURE_LEAVE_DENY, &named("Alpha"))
            .await;
        assert!(s.cl(a).unwrap().adventure.is_on_adventure());
        s.handle_leave_adventure(a);
        assert_eq!(sent(&mut rx).len(), 1);
        s.world_adventure(OP_ADVENTURE_LEAVE_REPLY, &named("Alpha"))
            .await;
        assert!(!s.cl(a).unwrap().adventure.is_on_adventure());
    }

    /// The adventure door asks world once, and needs the entry item when the rule names one.
    #[tokio::test]
    async fn the_adventure_door_asks_world() {
        let (mut s, mut rx, a, _) = world();
        s.rules.set("Adventure:ItemIDToEnablePorts", "41000");
        s.adventure_door_click(a, 33).await;
        assert!(sent(&mut rx).is_empty(), "sealed without the item");
        s.rules.set("Adventure:ItemIDToEnablePorts", "0");
        s.adventure_door_click(a, 33).await;
        s.adventure_door_click(a, 33).await;
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].0, le(&got[0].1, 64)), (OP_ADVENTURE_CLICK_DOOR, 33));
    }

    fn zone_data(kind: u32, count: u32, total: u32, data_id: u32) -> Vec<u8> {
        let mut d = vec![0u8; 54];
        d[0..2].copy_from_slice(&41u16.to_le_bytes());
        d[2..6].copy_from_slice(&count.to_le_bytes());
        d[6..10].copy_from_slice(&total.to_le_bytes());
        d[10..14].copy_from_slice(&kind.to_le_bytes());
        d[14..18].copy_from_slice(&data_id.to_le_bytes());
        d
    }

    /// A kill adventure counts every kill up to the total and tells world each time; none after the total.
    #[tokio::test]
    async fn kills_count_up_to_the_total() {
        let (mut s, mut rx, _, _) = world();
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(2, 0, 2, 0))
            .await;
        sent(&mut rx);
        for _ in 0..4 {
            s.adventure_npc_killed(777).await;
        }
        let got = sent(&mut rx);
        assert_eq!(got.len(), 2, "two counts, then it is full");
        assert!(got.iter().all(|(o, _)| *o == OP_ADVENTURE_COUNT_UPDATE));
        assert_eq!(le(s.adv_data.as_ref().unwrap(), 2), 2);
    }

    /// A rescue adventure: the hail is refused while enemies stand near the captive, then it follows the
    /// hailer; brought to the exit it completes the adventure and leaves.
    #[tokio::test]
    async fn a_rescue_npc_follows_after_the_hail_and_completes_at_the_exit() {
        use crate::npc_types::NpcType;
        let (mut s, mut rx, a, _) = world();
        let mut d = zone_data(4, 0, 1, 77);
        d[38..42].copy_from_slice(&500i32.to_le_bytes());
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &d).await;
        sent(&mut rx);
        let spawn = |s: &mut Server, id: u32, at: [f32; 4]| {
            let t = NpcType {
                npc_id: id,
                ..NpcType::default()
            };
            s.add_npc(Npc::new(Arc::new(t), 0, at, None))
        };
        let captive = spawn(&mut s, 77, [0.0, 0.0, 0.0, 0.0]);
        let guard = spawn(&mut s, 5, [10.0, 0.0, 0.0, 0.0]);
        let says = |s: &mut Server, line: &str| {
            let out = &s.cl(a).unwrap().outbox;
            out.iter()
                .any(|(_, p)| p.windows(line.len()).any(|w| w == line.as_bytes()))
        };
        s.check_ldon_hail(a, captive);
        assert!(s.pet_of(a).is_none(), "a guard is close");
        assert!(says(
            &mut s,
            "far too many of those horrid things out there waiting to recapture me! Please get rid of some more of those vermin"
        ));
        s.check_ldon_hail(a, guard);
        assert!(s.pet_of(a).is_none(), "only the adventure's NPC type");
        s.remove_npc(guard);
        s.check_ldon_hail(a, captive);
        assert!(says(
            &mut s,
            "when they might choose to end my life. Now that you're here though I can rest easy. Please help me find my way"
        ));
        assert_eq!(s.pet_of(a), Some(captive));
        // far from the exit: nothing
        s.rescue_npc_tic(captive);
        assert_eq!(le(s.adv_data.as_ref().unwrap(), 2), 0);
        s.entity.npcs.get_mut(&captive).unwrap().position = [499.0, 0.0, 0.0, 0.0];
        s.cl(a).unwrap().position = [499.0, 0.0, 0.0, 0.0];
        s.rescue_npc_tic(captive);
        assert_eq!(le(s.adv_data.as_ref().unwrap(), 2), 1);
        assert!(s.entity.npcs[&captive].p_depop);
        let got = sent(&mut rx);
        assert!(got.iter().any(|(o, _)| *o == OP_ADVENTURE_COUNT_UPDATE));
        assert!(says(&mut s, "saving me from this wretched place."));
    }

    /// CheckLDoNHail leaves the captive's pet type at None: when its escort dies or feigns death
    /// (`SetPet(0)`) it is let go, not depopped. Before, it was gone and the rescue was lost.
    #[tokio::test]
    async fn the_ldon_captive_stays_when_its_escort_dies() {
        use crate::npc_types::NpcType;
        let (mut s, _rx, a, _) = world();
        let mut d = zone_data(4, 0, 1, 77);
        d[38..42].copy_from_slice(&500i32.to_le_bytes());
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &d).await;
        let t = NpcType {
            npc_id: 77,
            ..NpcType::default()
        };
        let captive = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        s.check_ldon_hail(a, captive);
        assert_eq!(s.pet_of(a), Some(captive));
        s.depop_pet_of(a);
        assert!(!s.entity.npcs[&captive].p_depop);
        assert_eq!(s.pet_of(a), None);
    }

    /// CheckLDoNHail fades the charm off a charmed pet (`BuffFadeByEffect`): the NPC does not stay
    /// charmed with no pet.
    #[tokio::test]
    async fn the_ldon_hail_breaks_the_charm_of_the_old_pet() {
        use crate::npc_types::NpcType;
        let (mut s, _rx, a, _) = world();
        let mut d = zone_data(4, 0, 1, 77);
        d[38..42].copy_from_slice(&500i32.to_le_bytes());
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &d).await;
        let spawn = |s: &mut Server, id: u32, at: [f32; 4]| {
            let t = NpcType {
                npc_id: id,
                ..NpcType::default()
            };
            s.add_npc(Npc::new(Arc::new(t), 0, at, None))
        };
        let captive = spawn(&mut s, 77, [0.0; 4]);
        let old = spawn(&mut s, 5, [900.0, 0.0, 0.0, 0.0]);
        let mut charm = crate::spell_data::SpellData::from_row(Default::default(), 900);
        charm.formula.effect_id = [254; 12];
        charm.formula.effect_id[0] = crate::pet_kinds::SE_CHARM;
        s.spells.insert_for_test(charm);
        let pet = |s: &mut Server, id: u16, kind: u8| {
            s.entity.npcs.get_mut(&id).unwrap().pet =
                Some(crate::pets::PetState::new(a, b"Alpha".to_vec(), kind, 0, 0));
        };
        let charmed = |s: &mut Server, id: u16| {
            let b = s.buffs_mut(id).unwrap();
            b.slots.resize_with(1, || None);
            b.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 900,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: a,
            });
            pet(s, id, crate::pets::pet_type::CHARMED);
        };
        charmed(&mut s, old);
        s.check_ldon_hail(a, captive);
        assert_eq!(s.pet_of(a), Some(captive));
        let n = &s.entity.npcs[&old];
        assert!(n.pet.is_none() && !n.p_depop);
        assert!(n.mob.buffs.slots.iter().all(Option::is_none), "charm faded");

        // any other kind of replaced pet despawns, a follower too
        s.entity.npcs.get_mut(&captive).unwrap().pet = None;
        let follower = spawn(&mut s, 6, [900.0, 0.0, 0.0, 0.0]);
        pet(&mut s, follower, crate::pets::pet_type::FOLLOW);
        s.check_ldon_hail(a, captive);
        assert!(s.entity.npcs[&follower].p_depop);

        // a fade script that keeps the charm buff does not keep the pet: the player never has two
        let dir = std::env::temp_dir().join(format!("zz_ldon_fade_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("global/spells")).unwrap();
        std::fs::write(
            dir.join("global/spells/900.lua"),
            "function event_spell_fade(e) return 1 end",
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
        s.entity.npcs.get_mut(&captive).unwrap().pet = None;
        s.entity.npcs.get_mut(&follower).unwrap().p_depop = false;
        charmed(&mut s, old);
        s.check_ldon_hail(a, captive);
        let n = &s.entity.npcs[&old];
        assert!(n.mob.buffs.slots[0].is_some(), "the script kept the buff");
        assert!(n.pet.is_none() && !n.p_depop);
        std::fs::remove_dir_all(dir).ok();
    }

    /// A world with an NPC of type `npc_id` whose Hailed emote says "Who goes there?", targeted by `a`
    fn hailed(npc_id: u32) -> (Server, u16, u16) {
        use crate::npc_types::NpcType;
        let (mut s, _rx, a, _) = world();
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        s.zone.as_mut().unwrap().spawns.npc_emotes = vec![crate::npc_emotes::NpcEmote {
            emoteid: 7,
            event: crate::npc_emotes::EMOTE_HAILED,
            typ: 0,
            text: "Who goes there?".into(),
        }];
        let t = NpcType {
            npc_id,
            emoteid: 7,
            ..NpcType::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        let c = s.entity.clients.get_mut(&a).unwrap();
        c.combat.target = Some(npc);
        c.outbox.clear();
        (s, a, npc)
    }

    async fn hail_is_emoted(s: &mut Server, a: u16) -> bool {
        s.channel_message_received(a, crate::chat::CHAN_SAY, 0, 100, b"Hail", b"", false)
            .await;
        let out = &s.cl(a).unwrap().outbox;
        out.iter()
            .any(|(_, p)| p.windows(15).any(|w| w == b"Who goes there?"))
    }

    /// `Client::CheckLDoNHail` runs before `Client::CheckEmoteHail`: the rescued NPC has an owner by then
    /// and does not answer the same hail with its emote. Before, it emoted on the rescuing hail.
    #[tokio::test]
    async fn the_rescuing_hail_is_not_emoted_at() {
        let (mut s, a, captive) = hailed(77);
        let mut d = zone_data(4, 0, 1, 77);
        d[38..42].copy_from_slice(&500i32.to_le_bytes());
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &d).await;
        assert!(!hail_is_emoted(&mut s, a).await);
        assert_eq!(s.pet_of(a), Some(captive));
    }

    /// Client::ChannelMessageReceived decides whom the hail reaches before the NPC's EVENT_SAY: a say
    /// script that makes the NPC angry does not take its emote away. Before, the emote was not said.
    #[tokio::test]
    async fn a_say_script_that_angers_the_npc_leaves_its_hail() {
        let (mut s, a, npc) = hailed(78);
        let dir = std::env::temp_dir().join(format!("zz_hail_hate_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("qeynos2")).unwrap();
        std::fs::write(
            dir.join("qeynos2/78.lua"),
            "function event_say(e) e.self:AddToHateList(e.other) end",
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
        assert!(hail_is_emoted(&mut s, a).await);
        assert!(s.entity.npcs[&npc].is_engaged(), "the script ran");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Client::ChannelMessageReceived: CheckEmoteHail comes before UpdateTasksOnSpeakWith. Before, the task
    /// was updated first.
    #[tokio::test]
    async fn the_hail_emote_comes_before_the_speak_with_update() {
        use crate::tasks::{
            ActivityInformation, ActivityState, ClientTaskInformation, TaskActivityType,
            TaskInformation,
        };
        let (mut s, a, _) = hailed(78);
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        let activity = ActivityInformation {
            activity_type: TaskActivityType::SpeakWith,
            goal_count: 2,
            req_activity_id: -1,
            ..Default::default()
        };
        s.tasks.tasks.insert(
            5,
            TaskInformation {
                id: 5,
                activity_count: 1,
                activities: vec![activity],
                ..Default::default()
            },
        );
        let mut t = ClientTaskInformation {
            task_id: 5,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        s.quests = Some(crate::quest::Quests::start(
            vec![],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        assert!(hail_is_emoted(&mut s, a).await);
        let out = &s.cl(a).unwrap().outbox;
        let emote = out
            .iter()
            .position(|(_, p)| p.windows(15).any(|w| w == b"Who goes there?"));
        let update = out.iter().position(|(op, _)| *op == OP_TaskActivity);
        assert!(update.is_some() && emote < update, "{emote:?} {update:?}");
    }

    /// An assassination counts the boss as a kill and the rest toward the boss spawn; a collect adventure
    /// counts only its item.
    #[tokio::test]
    async fn assassination_and_collect_count_their_own() {
        let (mut s, mut rx, _, _) = world();
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(1, 0, 1, 900))
            .await;
        sent(&mut rx);
        s.adventure_npc_killed(5).await;
        assert_eq!(sent(&mut rx)[0].0, OP_ADVENTURE_ASSA_COUNT_UPDATE);
        s.adventure_npc_killed(900).await;
        assert_eq!(sent(&mut rx)[0].0, OP_ADVENTURE_COUNT_UPDATE);
        let (mut s, mut rx, _, _) = world();
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(3, 0, 2, 321))
            .await;
        sent(&mut rx);
        s.adventure_npc_killed(5).await;
        s.adventure_item_looted(1);
        assert!(sent(&mut rx).is_empty());
        s.adventure_item_looted(321);
        assert_eq!(sent(&mut rx)[0].0, OP_ADVENTURE_COUNT_UPDATE);
    }

    /// EntityList::AddLootToNPCS: nothing goes to an NPC nobody can target (body types 11, 60, 67), nor to a bot.
    #[tokio::test]
    async fn collect_items_go_only_to_npcs_that_can_be_targeted() {
        let (mut s, _rx, _, _) = world();
        let npcs: Vec<u16> = [1u8, 11, 60, 67]
            .iter()
            .map(|&body| {
                let mut n = Npc::new(Arc::default(), 0, [0.0; 4], None);
                n.bodytype = body;
                s.add_npc(n)
            })
            .collect();
        let mut n = Npc::new(Arc::default(), 0, [0.0; 4], None);
        n.bodytype = 1;
        n.bot = Some(Box::new(crate::bot::spells::state::tests::bot(1, &s.rules)));
        let bot = s.add_npc(n);
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(3, 0, 2, SOLD))
            .await;
        assert!(s.entity.npcs[&bot].loot_items.is_empty());
        let got = npcs
            .iter()
            .map(|id| s.entity.npcs[id].loot_items.len())
            .collect::<Vec<_>>();
        assert_eq!(got, [5, 0, 0, 0]);
    }

    /// Zone::Process runs DoAdventureActions until it has done its work: the kill that fills the boss
    /// spawn count brings the boss, who shouts.
    #[tokio::test]
    async fn the_kill_that_fills_the_count_spawns_the_boss() {
        use crate::npc_types::NpcType;
        let (mut s, _rx, a, _) = world();
        s.rules.set("Adventure:NumberKillsForBossSpawn", "2");
        let boss = NpcType {
            npc_id: 900,
            ..NpcType::default()
        };
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "gukc", 0, 0);
        z.spawns.npctable.insert(900, Arc::new(boss));
        s.zone = Some(z);
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(1, 0, 1, 900))
            .await;
        let bosses = |s: &Server| {
            let n = s.entity.npcs.values();
            n.filter(|n| n.npc_type.npc_id == 900).count()
        };
        s.adventure_npc_killed(5).await;
        assert_eq!(bosses(&s), 0, "one kill short");
        s.adventure_npc_killed(5).await;
        s.adventure_npc_killed(5).await;
        assert_eq!(bosses(&s), 1, "once");
        let out = &s.cl(a).unwrap().outbox;
        assert!(
            out.iter()
                .any(|(_, p)| p.windows(8).any(|w| w == b"Rarrrgh!"))
        );
    }

    /// World holds the result of a member who was away until the zone asks for it at zone-in.
    #[tokio::test]
    async fn zoning_in_asks_world_for_the_adventure() {
        let (mut s, mut rx, a, _) = world();
        sent(&mut rx);
        s.adventure_zone_in(a);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, OP_ADVENTURE_DATA_REQUEST);
        assert_eq!(name_of(&got[0].1, 0), b"Alpha");
    }

    /// A collect adventure puts the item in the NPCs about, also one this zone has not read yet.
    #[tokio::test]
    async fn collect_scatters_the_item_over_the_npcs() {
        let (mut s, _rx, _, _) = world();
        let n = giver(&mut s, 1, 0, 0);
        // the add looks the item up
        on_demand(&mut s, vec![item(321, 0, 0)]);
        s.world_adventure(OP_ADVENTURE_ZONE_DATA, &zone_data(3, 0, 4, 321))
            .await;
        let loot = s.entity.npcs[&n]
            .loot_items
            .iter()
            .filter(|l| l.item_id == 321)
            .count();
        assert_eq!(loot, (4 * 25 / 10) as usize);
        assert!(s.did_adventure_actions);
    }

    fn cz(kind: u8, sub: u8, ident: u32, theme: u32, points: i32, name: &str) -> Vec<u8> {
        let mut d = vec![0u8; 78];
        d[0] = kind;
        d[1] = sub;
        d[2..6].copy_from_slice(&ident.to_le_bytes());
        d[6..10].copy_from_slice(&theme.to_le_bytes());
        d[10..14].copy_from_slice(&points.to_le_bytes());
        d[14..14 + name.len()].copy_from_slice(name.as_bytes());
        d
    }

    /// A CZ LDoN update reaches the character, the group, the guild or the named player it is for, and only
    /// them: points and wins and losses (and their removal) land on the profile.
    #[tokio::test]
    async fn a_cross_zone_ldon_update_reaches_who_it_names() {
        let (mut s, _rx, a, b) = world();
        form_group(&mut s, &["Alpha", "Beta"]);
        s.cl(b).unwrap().guild_id = 9;
        // one character: points to theme 3, then a win and a loss
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 1, 1, 3, 12, ""))
            .await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_mmc }, {
                s.cl(b).unwrap().pp.ldon_points_mmc
            }),
            (12, 0)
        );
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 2, 1, 3, 1, ""))
            .await;
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 0, 1, 3, 1, ""))
            .await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_wins_mmc }, {
                s.cl(a).unwrap().pp.ldon_losses_mmc
            }),
            (1, 1)
        );
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 4, 1, 3, 1, ""))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_wins_mmc }, 0);
        // the group (both), the guild (Beta), the name (Alpha)
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(1, 1, 1, 1, 5, ""))
            .await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_guk }, {
                s.cl(b).unwrap().pp.ldon_points_guk
            }),
            (5, 5)
        );
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(3, 1, 9, 1, 2, ""))
            .await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_guk }, {
                s.cl(b).unwrap().pp.ldon_points_guk
            }),
            (5, 7)
        );
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(5, 1, 0, 1, 3, "Alpha"))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_guk }, 8);
        // taking away more than there is changes nothing; an unknown theme or type does nothing; short is ignored
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 1, 1, 1, -100, ""))
            .await;
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(0, 1, 1, 9, 5, ""))
            .await;
        s.world_adventure(OP_CZ_LDON_UPDATE, &cz(9, 1, 1, 1, 5, ""))
            .await;
        s.world_adventure(OP_CZ_LDON_UPDATE, &[0u8; 10]).await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_guk }, 8);
        let sum = { s.cl(a).unwrap().pp.ldon_points_available };
        assert_eq!(
            sum,
            12 + 5 + 3 + 5 - 5 + 5,
            "available follows the points taken"
        );
    }

    /// A world update reaches the clients inside the status range.
    #[tokio::test]
    async fn a_world_wide_ldon_update_follows_the_status_range() {
        let (mut s, _rx, a, b) = world();
        s.cl(b).unwrap().admin = 80;
        let ww = |sub: u8, min: u8, max: u8| {
            let mut d = vec![0u8; 11];
            d[0] = sub;
            d[1..5].copy_from_slice(&2u32.to_le_bytes());
            d[5..9].copy_from_slice(&4i32.to_le_bytes());
            d[9] = min;
            d[10] = max;
            d
        };
        s.world_adventure(OP_WW_LDON_UPDATE, &ww(1, 0, 0)).await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_mir }, {
                s.cl(b).unwrap().pp.ldon_points_mir
            }),
            (4, 4)
        );
        s.world_adventure(OP_WW_LDON_UPDATE, &ww(1, 50, 0)).await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_mir }, {
                s.cl(b).unwrap().pp.ldon_points_mir
            }),
            (4, 8)
        );
        s.world_adventure(OP_WW_LDON_UPDATE, &ww(1, 0, 10)).await;
        assert_eq!(
            ({ s.cl(a).unwrap().pp.ldon_points_mir }, {
                s.cl(b).unwrap().pp.ldon_points_mir
            }),
            (8, 8)
        );
    }

    /// The finish gives the points and tells the player; the count goes to the window.
    #[tokio::test]
    async fn a_finish_pays_the_points() {
        let (mut s, _rx, a, _) = world();
        s.cl(a).unwrap().client_data_loaded = true;
        let mut d = named("Alpha");
        d.extend([1u8, 25, 0, 0, 0, 2, 0, 0, 0]);
        s.world_adventure(OP_ADVENTURE_FINISH, &d).await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_mir }, 25);
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 25);
        assert_eq!(count(&mut s, a, OP_AdventureFinish), 1);
        let mut c = named("Alpha");
        c.extend(7u32.to_le_bytes());
        c.extend(10u32.to_le_bytes());
        s.world_adventure(OP_ADVENTURE_COUNT_UPDATE, &c).await;
        assert_eq!(count(&mut s, a, OP_AdventureUpdate), 1);
    }

    /// C++ makes a new Zone each boot: nothing of the last adventure is left in a reused process.
    #[tokio::test]
    async fn a_new_boot_forgets_the_adventure() {
        let (mut s, ..) = world();
        s.adv_data = Some(vec![0; 54]);
        s.did_adventure_actions = true;
        s.reset_zone_state();
        assert!(s.adv_data.is_none() && !s.did_adventure_actions);
    }

    /// World has dropped the result once it is sent: the zone saves it at once, or hands it back.
    #[tokio::test]
    async fn a_finish_is_saved_or_goes_back_to_world() {
        let (mut s, mut rx, a, _) = world();
        let mut d = named("Alpha");
        d.extend([1u8, 25, 0, 0, 0, 2, 0, 0, 0]);
        s.world_adventure(OP_ADVENTURE_FINISH, &d).await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 0);
        let back = [(OP_ADVENTURE_FINISH, d.clone())];
        assert_eq!(sent(&mut rx), back, "a client still loading");
        s.cl(a).unwrap().client_data_loaded = true;
        s.world_adventure(OP_ADVENTURE_FINISH, &d).await;
        // Client::Save stamps the login time
        assert_ne!(
            { s.cl(a).unwrap().pp.lastlogin },
            0,
            "the character is saved"
        );
        sent(&mut rx);
        d[..5].copy_from_slice(b"Gamma");
        s.world_adventure(OP_ADVENTURE_FINISH, &d).await;
        assert_eq!(sent(&mut rx), [(OP_ADVENTURE_FINISH, d)]);
    }

    /// C++ sets `is_loss` only for the adventure themes: a purchase (theme 6) is a "gain" event.
    #[tokio::test]
    async fn a_purchase_raises_the_points_gain_event() {
        let (mut s, _rx, a, _) = world();
        let dir = std::env::temp_dir().join(format!("zz_ldon_ev_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_ldon_points_gain(e) e.self:Message(15, 'gain ' .. e.theme_id) end
             function event_ldon_points_loss(e) e.self:Message(15, 'loss ' .. e.theme_id) end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir],
            vec![],
            "qeynos2",
            0,
            vec![],
            Default::default(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.set_ldon_points(a, crate::ldon::theme::MIR, 50);
        assert!(s.update_ldon_points(a, 6, -10));
        assert!(s.update_ldon_points(a, crate::ldon::theme::MIR, -10));
        s.quest_flush().await;
        let said = |s: &mut Server, text: &str| {
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        assert!(said(&mut s, "gain 6") && !said(&mut s, "loss 6"));
        assert!(said(&mut s, "loss 2"));
    }

    fn stock(s: &mut Server, merchant: u32) {
        s.merchants.permanent.insert(
            merchant,
            [WARE, LORE_WARE]
                .iter()
                .enumerate()
                .map(|(i, it)| MerchantEntry {
                    merchant_id: merchant,
                    slot: i as u32 + 1,
                    item: *it,
                    ..Default::default()
                })
                .collect(),
        );
    }

    fn buy(npc: u16, item: u32, kind: u32) -> Vec<u8> {
        [kind, u32::from(npc), item, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// Like DbItems, this source knows an item once it was asked to load it.
    fn on_demand(s: &mut Server, items: Vec<ItemData>) {
        struct OnDemand(Vec<std::sync::Arc<ItemData>>, Vec<u32>);
        impl crate::item_data::ItemSource for OnDemand {
            fn get_item(&self, id: u32) -> Option<std::sync::Arc<ItemData>> {
                let known = self.1.contains(&id);
                self.0.iter().find(|i| known && { i.ID } == id).cloned()
            }
            fn load<'a>(
                &'a mut self,
                _: &'a crate::db::Db,
                _: &'a crate::rules::Rules,
                ids: Vec<u32>,
            ) -> crate::item_data::Fut<'a> {
                self.1.extend(ids);
                Box::pin(async { Ok(()) })
            }
        }
        s.items.source = Box::new(OnDemand(
            items.into_iter().map(std::sync::Arc::new).collect(),
            vec![],
        ));
    }

    /// A merchant lists and sells wares this zone has not read yet.
    #[tokio::test]
    async fn an_adventure_merchant_reads_its_wares() {
        let (mut s, _rx, a, _) = world();
        stock(&mut s, 70);
        on_demand(&mut s, vec![item(WARE, 40, 2), item(LORE_WARE, 10, 1)]);
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        s.set_ldon_points(a, crate::ldon::theme::MIR, 50);
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 10);
        on_demand(&mut s, vec![item(WARE, 40, 2), item(LORE_WARE, 10, 1)]);
        s.handle_adventure_merchant_request(a, &[1, 0, 0, 0, npc as u8, 0, 0, 0])
            .await;
        let list = &s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_AdventureMerchantResponse)
            .unwrap()
            .1;
        assert_eq!(list[0], 2);

        // nothing to sell: the count and one NUL, as upstream's text + 2
        let empty = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 71);
        s.cl(a).unwrap().outbox.clear();
        s.handle_adventure_merchant_request(a, &[1, 0, 0, 0, empty as u8, 0, 0, 0])
            .await;
        let out = &s.cl(a).unwrap().outbox;
        let list = out.iter().find(|(o, _)| *o == OP_AdventureMerchantResponse);
        assert_eq!(list.unwrap().1, [0, 0]);
    }

    /// A closed shop sends no list.
    #[tokio::test]
    async fn a_closed_adventure_merchant_offers_nothing() {
        let (mut s, _rx, a, _) = world();
        stock(&mut s, 70);
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        s.entity.npcs.get_mut(&npc).unwrap().merchant_open = false;
        s.handle_adventure_merchant_request(a, &[1, 0, 0, 0, npc as u8, 0, 0, 0])
            .await;
        assert_eq!(count(&mut s, a, OP_AdventureMerchantResponse), 0);
    }

    /// The list names the wares with price and theme; a purchase costs the price and gives one item; one
    /// that cannot be paid for gives nothing and costs nothing.
    #[tokio::test]
    async fn buying_with_points_costs_the_price_and_nothing_is_free() {
        let (mut s, _rx, a, _) = world();
        stock(&mut s, 70);
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        s.load_items(vec![WARE, LORE_WARE]).await;
        s.handle_adventure_merchant_request(a, &[1, 0, 0, 0, npc as u8, 0, 0, 0])
            .await;
        let list = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_AdventureMerchantResponse)
            .unwrap()
            .1
            .clone();
        assert_eq!(list[0], 2);
        // upstream's copy drops the last character and leaves two NULs
        let (classes, end) = (list.len() - 2, &list[list.len() - 2..]);
        assert_eq!(end, [0, 0]);
        let wares = s.adv_wares(a, 70, 0).await;
        let want = { wares[1].Classes }.to_string();
        assert!(list[..classes].ends_with(format!("|{}", &want[..want.len() - 1]).as_bytes()));
        assert!(String::from_utf8_lossy(&list[1..]).contains("|9100|40|2|"));
        // 30 points: a 40 point item cannot be bought
        s.set_ldon_points(a, crate::ldon::theme::MIR, 30);
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 30);
        assert!(
            s.cl(a).unwrap().items.inv.has_item(WARE, 0, 0xFF)
                == crate::inventory_profile::INVALID_INDEX
        );
        // 50 points: bought for 40
        s.set_ldon_points(a, crate::ldon::theme::MIR, 50);
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 10);
        assert!(
            s.cl(a).unwrap().items.inv.has_item(WARE, 0, 0xFF)
                != crate::inventory_profile::INVALID_INDEX
        );
        assert!(s.discovered_items.contains(&WARE), "bought is discovered");
        // an item the merchant does not stock, a far merchant, a wrong size
        s.handle_adventure_merchant_purchase(a, &buy(npc, SOLD, 1))
            .await;
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1)[..8])
            .await;
        s.entity.npcs.get_mut(&npc).unwrap().position = [900.0, 0.0, 0.0, 0.0];
        s.set_ldon_points(a, crate::ldon::theme::MIR, 500);
        s.handle_adventure_merchant_purchase(a, &buy(npc, LORE_WARE, 1))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 500);
    }

    /// A theme that is short is only a message: the points of the other themes pay.
    #[tokio::test]
    async fn another_themes_points_buy_with_a_warning() {
        let (mut s, _rx, a, _) = world();
        stock(&mut s, 70);
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        s.load_items(vec![WARE]).await;
        s.set_ldon_points(a, crate::ldon::theme::GUK, 100);
        s.cl(a).unwrap().outbox.clear();
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1))
            .await;
        // the total pays, and no theme's own count moves (upstream passes theme 6)
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 60);
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_guk }, 100);
        assert_eq!(count(&mut s, a, OP_SpecialMesg), 1);
        assert!(
            s.cl(a).unwrap().items.inv.has_item(WARE, 0, 0xFF)
                != crate::inventory_profile::INVALID_INDEX
        );
    }

    /// Crystals buy with the count, never below zero, and never an item for free.
    #[tokio::test]
    async fn a_crystal_merchant_cannot_be_overdrawn() {
        let (mut s, _rx, a, _) = world();
        stock(&mut s, 71);
        let npc = giver(&mut s, CLASS_NORRATHS_KEEPERS_MERCHANT, 0, 71);
        s.load_items(vec![WARE]).await;
        s.cl(a).unwrap().pp.currentRadCrystals = 30;
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 4))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.currentRadCrystals }, 30);
        assert!(
            s.cl(a).unwrap().items.inv.has_item(WARE, 0, 0xFF)
                == crate::inventory_profile::INVALID_INDEX
        );
        s.cl(a).unwrap().pp.currentRadCrystals = 45;
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 4))
            .await;
        assert_eq!({ s.cl(a).unwrap().pp.currentRadCrystals }, 5);
    }

    /// Selling an item the merchant takes pays the sell back price once, and only for what leaves.
    #[tokio::test]
    async fn selling_pays_the_sell_back_price_once() {
        let (mut s, _rx, a, _) = world();
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        let inst = ItemInstance::new(s.get_item(SOLD).unwrap(), 1, &mut s.items.serials);
        s.cl(a).unwrap().items.inv.put_item(23, inst);
        let sell = |slot: u32| -> Vec<u8> {
            [1u32, u32::from(npc), slot, 1, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        s.handle_adventure_merchant_sell(a, &sell(23)).await;
        // (100 + 1) * 50 / 100 = 50
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, 50);
        s.handle_adventure_merchant_sell(a, &sell(23)).await;
        assert_eq!(
            { s.cl(a).unwrap().pp.ldon_points_available },
            50,
            "nothing left to sell"
        );
        s.handle_adventure_merchant_sell(a, &sell(23)[..12]).await;
    }

    /// The leaderboard and stats requests are throttled and go to world.
    #[tokio::test]
    async fn the_leaderboard_request_is_throttled() {
        let (mut s, mut rx, a, _) = world();
        let req: Vec<u8> = [1u32, 2, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        s.handle_adventure_leaderboard_request(a, &req);
        s.handle_adventure_leaderboard_request(a, &req);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].0, got[0].1[64]),
            (OP_ADVENTURE_LEADERBOARD, 1 + 2 * 2 + 1)
        );
        // the reply goes to the client
        let mut r = named("Alpha");
        r.extend(vec![0u8; 7220]);
        s.world_adventure(OP_ADVENTURE_LEADERBOARD, &r).await;
        assert_eq!(count(&mut s, a, OP_AdventureLeaderboardReply), 1);
        s.handle_adventure_stats_request(a).await;
        s.handle_adventure_stats_request(a).await;
        assert_eq!(count(&mut s, a, OP_AdventureStatsReply), 1);
    }

    /// L3: only what the client carries loose is sold: not a worn slot, a bank slot, the trade window, a bag
    /// with something in it or an augmented item; nothing is paid and nothing is lost for those.
    #[tokio::test]
    async fn only_loose_items_are_sold_back() {
        let (mut s, _rx, a, _) = world();
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        let sell = |slot: i16| -> Vec<u8> {
            [1u32, u32::from(npc), u32::from(slot as u16), 1, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        // a worn slot and a bank slot
        for slot in [
            invslot::slotPrimary,
            crate::inventory_profile::invslot::BANK_BEGIN,
            2000,
            -1,
        ] {
            let inst = ItemInstance::new(s.get_item(SOLD).unwrap(), 1, &mut s.items.serials);
            s.cl(a).unwrap().items.inv.put_item(slot, inst);
            s.handle_adventure_merchant_sell(a, &sell(slot)).await;
            assert_eq!(
                { s.cl(a).unwrap().pp.ldon_points_available },
                0,
                "slot {slot}"
            );
            s.cl(a).unwrap().items.inv.pop_item(slot);
        }
        let inst = ItemInstance::new(s.get_item(SOLD).unwrap(), 1, &mut s.items.serials);
        s.cl(a).unwrap().items.inv.put_item(23, inst);
        s.handle_adventure_merchant_sell(a, &sell(23)).await;
        assert_eq!(
            { s.cl(a).unwrap().pp.ldon_points_available },
            50,
            "a loose item sells"
        );
    }

    /// L2: a stack bought for one price and its MaxCharges charges sells back at that price for that many
    /// charges, so buying and selling it over again does not make points.
    #[tokio::test]
    async fn a_stack_cannot_be_bought_once_and_sold_for_each_charge() {
        let (mut s, _rx, a, _) = world();
        let mut src = DbItems::default();
        let mut d = item(WARE, 40, 2);
        d.Stackable = 1;
        d.StackSize = 20;
        d.MaxCharges = 10;
        d.LDoNSellBackRate = 100;
        d.LDoNSold = 1;
        src.insert(d);
        s.items.source = Box::new(src);
        stock(&mut s, 70);
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        s.load_items(vec![WARE]).await;
        s.set_ldon_points(a, crate::ldon::theme::MIR, 100);
        s.handle_adventure_merchant_purchase(a, &buy(npc, WARE, 1))
            .await;
        let after_buy = { s.cl(a).unwrap().pp.ldon_points_available };
        assert_eq!(after_buy, 60);
        let slot = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
            .find(|sl| {
                s.cl(a)
                    .unwrap()
                    .items
                    .inv
                    .get(*sl)
                    .is_some_and(|i| i.item.ID == WARE)
            })
            .expect("the stack is in a general slot");
        let held = s.cl(a).unwrap().items.inv.get(slot).unwrap().charges;
        assert_eq!(held, 10);
        let sell: Vec<u8> = [1u32, u32::from(npc), slot as u32, held as u32, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        s.handle_adventure_merchant_sell(a, &sell).await;
        let back = { s.cl(a).unwrap().pp.ldon_points_available };
        assert!(
            back <= 100,
            "sold back for no more than the purchase cost: {back}"
        );
    }

    /// LD2: a purse that cannot take the whole price does not get the item: it stays, nothing is credited.
    #[tokio::test]
    async fn a_full_purse_does_not_eat_the_item() {
        let (mut s, _rx, a, _) = world();
        let npc = giver(&mut s, CLASS_ADVENTURE_MERCHANT, 0, 70);
        let sell = |slot: i16| -> Vec<u8> {
            [1u32, u32::from(npc), u32::from(slot as u16), 1, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        let inst = ItemInstance::new(s.get_item(SOLD).unwrap(), 1, &mut s.items.serials);
        s.cl(a).unwrap().items.inv.put_item(23, inst);
        s.cl(a).unwrap().pp.ldon_points_available = i32::MAX - 10;
        s.handle_adventure_merchant_sell(a, &sell(23)).await;
        assert!(
            s.cl(a).unwrap().items.inv.get(23).is_some(),
            "the item stays"
        );
        assert_eq!({ s.cl(a).unwrap().pp.ldon_points_available }, i32::MAX - 10);
    }

    /// A request's deadline that nothing clears stays past, also 30 days later (as a u32 it read as pending again).
    #[test]
    fn an_old_deadline_does_not_become_pending_again() {
        crate::timer::set_for_test64(1_000);
        let d = super::deadline(8_000);
        assert!(super::pending(d) && !super::pending(0));
        for days in [1, 30, 60] {
            crate::timer::set_for_test64(1_000 + days * 86_400_000);
            assert!(!super::pending(d), "{days} days");
        }
    }

    /// A leaderboard request with the largest numbers wraps like the C++'s uint32 arithmetic instead of
    /// overflowing (found by the opcode fuzz).
    #[tokio::test]
    async fn a_leaderboard_request_with_huge_numbers_does_not_overflow() {
        let (mut s, _rx, a, _) = world();
        s.handle_adventure_leaderboard_request(a, &[0xFF; 12]);
        s.cl(a).unwrap().adventure.leaderboard_until = 0;
        let mut d = [0u8; 12];
        d[..4].copy_from_slice(&0x8000_0000u32.to_le_bytes());
        d[4..8].copy_from_slice(&0x8000_0000u32.to_le_bytes());
        s.handle_adventure_leaderboard_request(a, &d);
    }
}
