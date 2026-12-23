//! Guild tribute, the zone side: zone/tribute.cpp (`SendGuildTributeDetails`, `DoGuildTributeUpdate`,
//! `SendGuildActiveTributes`, `SendGuildFavorAndTimer`, `SendGuildTributeOptInToggle`, the donation replies),
//! client_packet.cpp (`Handle_OP_OpenGuildTributeMaster`, `OP_GuildTributeSelect`, `OP_GuildTributeModifyBenefits`,
//! `OP_GuildTributeOptInOut`, `OP_GuildTributeSaveActiveTributes`, `OP_GuildTributeToggle`,
//! `OP_GuildTributeDonateItem`, `OP_GuildTributeDonatePlat`) and the `ServerOP_GuildTribute*` cases of
//! zone/worldserver.cpp - upstream 1d9cb5c. World keeps the timers and the favor (`crates/world/src/guilds.rs`).
//!
//! The two guild tribute items sit in the slots 450 and 451 and count for the bonuses like worn items without the
//! equip check. The player event log lines of the donations are `pe_guild_tribute_item` / `pe_guild_tribute_plat`.

use crate::transfer_check::Transfer;
use eq_rof2::ops::*;

use crate::inventory::{USE_NPC_RANGE2, packet_type};
use crate::inventory_profile::invslot;
use crate::live_opcodes::TributeData;
use crate::{Server, log};

/// `Class::GuildTributeMaster`
pub const CLASS_GUILD_TRIBUTE_MASTER: u8 = 64;
/// `GUILD_TRIBUTES_SAVE` / `GUILD_TRIBUTES_MODIFY` (the same numbers as OFF / ON)
const GUILD_TRIBUTES_SAVE: u32 = 0;
const GUILD_TRIBUTES_MODIFY: u32 = 1;
const GUILD_TRIBUTES_OFF: u32 = 0;
const GUILD_TRIBUTES_ON: u32 = 1;
/// the command of the opt-in toggle the zone-in sends
const OPT_IN_COMMAND_ZONE_IN: u32 = 0x2fb;

/// `ServerOP_GuildTribute*` (servertalk.h)
pub const OP_GUILD_TRIBUTE_UPDATE: u16 = 0x0070;
pub const OP_GUILD_TRIBUTE_ACTIVATE: u16 = 0x0072;
pub const OP_GUILD_TRIBUTE_OPT_IN_TOGGLE: u16 = 0x0073;
pub const OP_GUILD_TRIBUTE_FAV_AND_TIMER: u16 = 0x0074;
pub const OP_REQUEST_GUILD_ACTIVE_TRIBUTES: u16 = 0x0075;
pub const OP_REQUEST_GUILD_FAVOR_AND_TIMER: u16 = 0x0076;
pub const OP_GUILD_TRIBUTE_UPDATE_DONATIONS: u16 = 0x0077;

/// A guild's tribute settings (`GuildInfo::tribute`; the timer runs in world).
#[derive(Clone, Debug)]
pub struct GuildTribute {
    pub id_1: u32,
    pub id_2: u32,
    pub id_1_tier: u32,
    pub id_2_tier: u32,
    pub enabled: u32,
    pub favor: u32,
    pub time_remaining: u32,
}

impl Default for GuildTribute {
    /// `BaseGuildManager::_CreateGuild`
    fn default() -> Self {
        Self {
            id_1: 0xFFFF_FFFF,
            id_2: 0xFFFF_FFFF,
            id_1_tier: 0,
            id_2_tier: 0,
            enabled: 0,
            favor: 0,
            time_remaining: 600_000,
        }
    }
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn put(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn name_bytes(name: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    let n = name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(name.len())
        .min(63);
    out[..n].copy_from_slice(&name[..n]);
    out
}

/// `GuildTributeSendActive_Struct` (40 bytes)
fn send_active(not_used: u32, t: &GuildTribute) -> Vec<u8> {
    let mut p = vec![0u8; 40];
    put(&mut p, 0, not_used);
    put(&mut p, 4, t.favor);
    put(&mut p, 8, t.time_remaining);
    put(&mut p, 12, t.enabled);
    put(&mut p, 24, t.id_1);
    put(&mut p, 28, t.id_2);
    put(&mut p, 32, t.id_1_tier);
    put(&mut p, 36, t.id_2_tier);
    p
}

/// `GuildTributeFavorTimer_Struct` (16 bytes)
fn favor_timer(guild_id: u32, favor: u32, timer: u32) -> Vec<u8> {
    let mut p = vec![0u8; 16];
    put(&mut p, 0, guild_id);
    put(&mut p, 4, favor);
    put(&mut p, 8, timer);
    p
}

/// `GuildTributeOptInOutReply_Struct` (88 bytes)
fn opt_in_out_reply(
    guild_id: u32,
    name: &[u8],
    toggle: u32,
    no_donations: u32,
    time: u32,
    command: u32,
) -> Vec<u8> {
    let mut p = vec![0u8; 88];
    put(&mut p, 0, guild_id);
    p[4..68].copy_from_slice(&name_bytes(name));
    put(&mut p, 68, toggle);
    put(&mut p, 76, no_donations);
    put(&mut p, 80, time);
    put(&mut p, 84, command);
    p
}

/// `GuildTributeUpdate` (servertalk.h, 108 bytes)
#[derive(Default)]
struct GuildTributeUpdate {
    guild_id: u32,
    tribute_id_1: u32,
    tribute_id_2: u32,
    tribute_id_1_tier: u32,
    tribute_id_2_tier: u32,
    enabled: u32,
    favor: u32,
    time_remaining: u32,
    member_favor: u32,
    member_time: u32,
    member_enabled: u32,
    player_name: Vec<u8>,
}

impl GuildTributeUpdate {
    fn to_bytes(&self) -> Vec<u8> {
        let mut p = vec![0u8; 108];
        for (i, v) in [
            self.guild_id,
            self.tribute_id_1,
            self.tribute_id_2,
            self.tribute_id_1_tier,
            self.tribute_id_2_tier,
            self.enabled,
            self.favor,
            self.time_remaining,
            self.member_favor,
            self.member_time,
            self.member_enabled,
        ]
        .into_iter()
        .enumerate()
        {
            put(&mut p, i * 4, v);
        }
        p[44..108].copy_from_slice(&name_bytes(&self.player_name));
        p
    }

    fn from_bytes(d: &[u8]) -> Option<Self> {
        if d.len() < 108 {
            return None;
        }
        let g = |i: usize| u32_at(d, i * 4);
        Some(Self {
            guild_id: g(0),
            tribute_id_1: g(1),
            tribute_id_2: g(2),
            tribute_id_1_tier: g(3),
            tribute_id_2_tier: g(4),
            enabled: g(5),
            favor: g(6),
            time_remaining: g(7),
            member_favor: g(8),
            member_time: g(9),
            member_enabled: g(10),
            player_name: d[44..108].to_vec(),
        })
    }
}

impl Server {
    /// `QueueClientsGuild`
    fn queue_guild_clients(&mut self, guild_id: u32, op: eq_rof2::EmuOp, p: &[u8]) {
        for c in self.entity.clients.values_mut() {
            if c.guild_id == guild_id {
                c.queue(op, p.to_vec());
            }
        }
    }

    fn guild_tribute_of(&self, guild_id: u32) -> Option<GuildTribute> {
        self.guilds.get_guild(guild_id).map(|g| g.tribute.clone())
    }

    /// Mob::GetPosition against a guild tribute master: a real NPC of that class within reach.
    fn guild_tribute_master_in_reach(&self, id: u16, master: u32) -> bool {
        let (Some(c), Some(n)) = (
            self.entity.clients.get(&id),
            u16::try_from(master)
                .ok()
                .and_then(|m| self.entity.npcs.get(&m)),
        ) else {
            return false;
        };
        let d: [f32; 3] = std::array::from_fn(|i| c.position[i] - n.position[i]);
        n.class_ == CLASS_GUILD_TRIBUTE_MASTER
            && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= USE_NPC_RANGE2
    }

    /// Handle_OP_OpenGuildTributeMaster
    pub fn handle_open_guild_tribute_master(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Error,
                "Error in OP_OpenGuildTributeMaster. Expected size of: 12, but got: {}",
                d.len()
            );
            return;
        }
        let master = u32_at(d, 4);
        let mut reply = d.to_vec();
        let ok = self.guild_tribute_master_in_reach(id, master);
        put(&mut reply, 8, u32::from(ok));
        if let Some(c) = self.cl(id) {
            c.queue(OP_OpenGuildTributeMaster, reply);
            if ok {
                c.tribute_master_id = master;
            }
        }
    }

    /// Client::SendGuildTributeDetails
    async fn send_guild_tribute_details(&mut self, id: u16, tribute_id: u32, tier: u32) {
        let t = self
            .tribute_list()
            .await
            .iter()
            .find(|t| t.id == tribute_id)
            .cloned();
        let Some(t) = t else {
            log!(Guilds, "Details request for invalid tribute [{tribute_id}]");
            return;
        };
        // GuildTributeSelectReply_Struct {tribute_id, tier, tribute_id2, char description}, sized + len + 1
        let mut p = vec![0u8; 13 + t.description.len() + 1];
        put(&mut p, 0, tribute_id);
        put(&mut p, 4, tier);
        put(&mut p, 8, tribute_id);
        p[12..12 + t.description.len()].copy_from_slice(t.description.as_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildSelectTribute, p);
        }
    }

    /// Client::DoGuildTributeUpdate
    pub async fn do_guild_tribute_update(&mut self, id: u16) {
        let Some((gid, opt_in, level)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.guild_id, c.guild_tribute_opt_in, u32::from(c.level)))
        else {
            return;
        };
        let guild = self.guild_tribute_of(gid);
        if let Some(t) = guild.filter(|t| t.enabled != 0 && opt_in) {
            let list: Vec<TributeData> = self.tribute_list().await.to_vec();
            let cap = self.rules.i("Character:MaxLevel") as u32;
            let use_cap = self.rules.b("Guild:UseCharacterMaxLevelForGuildTributes");
            for (n, (tid, tier)) in [(t.id_1, t.id_1_tier), (t.id_2, t.id_2_tier)]
                .into_iter()
                .enumerate()
            {
                let slot = invslot::GUILD_TRIBUTE_BEGIN + n as i16;
                // the C++ indexes a default tribute for an id the table does not have
                let (inst_level, item_id) = list
                    .iter()
                    .find(|d| d.id == tid)
                    .and_then(|d| d.tiers.get(tier as usize))
                    .map_or((0, 0), |x| (x.0, x.2));
                if item_id == 0 {
                    continue;
                }
                self.load_items(vec![item_id]).await;
                let Some(item) = self.get_item(item_id) else {
                    log!(
                        Guilds,
                        "Guild Tribute Item {} was not found. {item_id}",
                        n + 1
                    );
                    return;
                };
                let inst = crate::item_instance::ItemInstance::create_base(
                    item,
                    1,
                    &mut self.items.serials,
                );
                if self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| c.items.inv.get(slot).is_some())
                {
                    self.delete_item_in_inventory(id, slot, 0, true, true).await;
                }
                if !use_cap || (cap >= inst_level && level >= inst_level) {
                    if let Some(c) = self.cl(id) {
                        c.items.inv.put_item(slot, inst.clone());
                    }
                    self.send_item_packet(id, slot, &inst, packet_type::GUILD_TRIBUTE_ITEM);
                }
            }
        } else {
            for slot in invslot::GUILD_TRIBUTE_BEGIN..=invslot::GUILD_TRIBUTE_END {
                if self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| c.items.inv.get(slot).is_some())
                {
                    self.delete_item_in_inventory(id, slot, 0, true, true).await;
                }
            }
        }
        let (data, rules) = (&self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.calc_bonuses(data, rules);
        }
    }

    /// Client::SendGuildActiveTributes
    pub fn send_guild_active_tributes(&mut self, id: u16, guild_id: u32) {
        let p = match self.guild_tribute_of(guild_id) {
            Some(t) => send_active(0, &t),
            None => send_active(
                0,
                &GuildTribute {
                    favor: 0,
                    time_remaining: 0,
                    enabled: 0,
                    id_1: 0xFFFF_FFFF,
                    id_2: 0xFFFF_FFFF,
                    id_1_tier: 0,
                    id_2_tier: 0,
                },
            ),
        };
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildSendActiveTributes, p);
        }
    }

    /// Client::SendGuildFavorAndTimer (the guild id is not filled in)
    pub fn send_guild_favor_and_timer(&mut self, id: u16, guild_id: u32) {
        let Some(t) = self.guild_tribute_of(guild_id) else {
            return;
        };
        let p = favor_timer(0, t.favor, t.time_remaining);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildTributeFavorAndTimer, p);
        }
    }

    fn request_guild_active_tributes(&mut self, guild_id: u32, enabled: u32) {
        let u = GuildTributeUpdate {
            guild_id,
            enabled,
            ..Default::default()
        };
        self.world
            .send(OP_REQUEST_GUILD_ACTIVE_TRIBUTES, &u.to_bytes());
    }

    fn request_guild_favor_and_timer(&mut self, guild_id: u32) {
        let u = GuildTributeUpdate {
            guild_id,
            ..Default::default()
        };
        self.world
            .send(OP_REQUEST_GUILD_FAVOR_AND_TIMER, &u.to_bytes());
    }

    /// The guild part of the zone-in (CompleteConnect): the active tribute, favor and timer, the items, and
    /// the member's opt-in state for the guild's other zones.
    pub async fn guild_tribute_zone_in(&mut self, id: u16) {
        let Some((gid, cid, opt_in, name)) = self.entity.clients.get(&id).map(|c| {
            (
                c.guild_id,
                c.character_id,
                c.guild_tribute_opt_in,
                c.name.clone(),
            )
        }) else {
            return;
        };
        self.send_guild_active_tributes(id, gid);
        self.send_guild_favor_and_timer(id, gid);
        self.do_guild_tribute_update(id).await;
        if self.guilds.get_guild(gid).is_none() {
            return;
        }
        // read at zone entry on a task; the live read waits for the writes of every character (char_info)
        let no_donations = match self
            .zone_in_connect
            .get_mut(&id)
            .and_then(|c| c.total_tribute.take())
        {
            Some(t) => t,
            None => {
                // only this character's own row: its own saves first, not those of every character
                if self
                    .writer
                    .flush_at(cid, "guild tribute zone-in")
                    .await
                    .is_err()
                {
                    return;
                }
                crate::guilds::GuildManager::get_char_info(&self.db, cid)
                    .await
                    .map_or(0, |g| g.total_tribute)
            }
        };
        let time = self.guild_tribute_of(gid).map_or(0, |t| t.time_remaining);
        // GuildTributeMemberToggle: guild_id, char_id, player_name[64], toggle, command, time_remaining,
        // no_donations, member_last_donated
        let mut p = vec![0u8; 92];
        put(&mut p, 0, gid);
        put(&mut p, 4, cid);
        p[8..72].copy_from_slice(&name_bytes(&name));
        put(&mut p, 72, u32::from(opt_in));
        put(&mut p, 76, OPT_IN_COMMAND_ZONE_IN);
        put(&mut p, 80, time);
        put(&mut p, 84, no_donations);
        self.world.send(OP_GUILD_TRIBUTE_OPT_IN_TOGGLE, &p);
    }

    /// Handle_OP_GuildTributeSelect
    pub async fn handle_guild_tribute_select(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(Error, "Invalid size on OP_GuildSelectTribute packet");
            return;
        }
        self.send_guild_tribute_details(id, u32_at(d, 0), u32_at(d, 4))
            .await;
    }

    /// Handle_OP_GuildTributeModifyBenefits
    pub fn handle_guild_tribute_modify_benefits(&mut self, id: u16, d: &[u8]) {
        if d.len() != 80 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildModifyBenefits packet"
            );
            return;
        }
        let gid = self.entity.clients.get(&id).map_or(0, |c| c.guild_id);
        let mut out = vec![0u8; 80];
        put(&mut out, 4, 1);
        let command = u32_at(d, 0);
        match command {
            GUILD_TRIBUTES_SAVE | GUILD_TRIBUTES_MODIFY => {
                put(&mut out, 0, command);
                for at in [20, 24, 28, 32, 36] {
                    put(&mut out, at, u32_at(d, at));
                }
            }
            _ => put(&mut out, 0, GUILD_TRIBUTES_SAVE),
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildModifyBenefits, out);
        }
        if command == GUILD_TRIBUTES_SAVE {
            self.request_guild_active_tributes(gid, 0);
        }
    }

    /// Handle_OP_GuildTributeOptInOut: {guild_id, tribute_toggle, player[64], command, tribute_master_id}
    pub async fn handle_guild_tribute_opt_in_out(&mut self, id: u16, d: &[u8]) {
        if d.len() != 80 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildTributeOptInOut packet"
            );
            return;
        }
        let Some((gid, rank, own_name)) = self.entity.clients.get(&id).map(|c| {
            (
                c.guild_id,
                c.guildrank,
                String::from_utf8_lossy(&c.name).to_string(),
            )
        }) else {
            return;
        };
        let toggle = u32_at(d, 4);
        let player = name_bytes(&d[8..72]);
        let pname =
            String::from_utf8_lossy(&player[..player.iter().position(|&b| b == 0).unwrap_or(64)])
                .to_string();
        // anybody may switch themselves; switching another member needs the guild's permission
        if !pname.eq_ignore_ascii_case(&own_name)
            && !self.guilds.check_permission(
                gid,
                rank,
                crate::guilds::GUILD_ACTION_TRIBUTE_CHANGE_FOR_OTHERS,
            )
        {
            return;
        }
        let char_id = self
            .char_info_by_name(&pname)
            .await
            .filter(|g| g.guild_id == gid)
            .map_or(0, |g| g.char_id);
        // UpdateDbMemberTributeEnabled (nothing when the character is not found)
        if char_id != 0 {
            if self.writer.flush_all().await.is_err() {
                return;
            }
            let db = self.db.clone();
            db.raw(&format!(
                "UPDATE {} SET tribute_enable = {} WHERE char_id = {char_id} AND guild_id = {gid}",
                db.t("guild_members"),
                u8::from(toggle != 0)
            ))
            .await;
        }
        // GuildTributeMemberToggle
        let mut p = vec![0u8; 92];
        put(&mut p, 0, gid);
        put(&mut p, 4, char_id);
        p[8..72].copy_from_slice(&player);
        put(&mut p, 72, toggle);
        put(&mut p, 76, u32_at(d, 72));
        self.world.send(OP_GUILD_TRIBUTE_OPT_IN_TOGGLE, &p);
    }

    /// Handle_OP_GuildTributeSaveActiveTributes
    pub async fn handle_guild_tribute_save_active(&mut self, id: u16, d: &[u8]) {
        if d.len() != 48 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildTributeOptInOut packet"
            );
            return;
        }
        let Some((gid, rank)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.guild_id, c.guildrank))
        else {
            return;
        };
        if !self.guilds.check_permission(
            gid,
            rank,
            crate::guilds::GUILD_ACTION_TRIBUTE_CHANGE_ACTIVE_BENEFIT,
        ) {
            return;
        }
        let (t1, t2, tier1, tier2) = (u32_at(d, 24), u32_at(d, 28), u32_at(d, 32), u32_at(d, 36));
        // every chosen tribute must be a guild tribute with that tier (0xFFFFFFFF: none)
        let list = self.tribute_list().await.to_vec();
        let valid = |t: u32, tier: u32| {
            t == 0xFFFF_FFFF
                || list
                    .iter()
                    .any(|x| x.id == t && x.is_guild && (tier as usize) < x.tiers.len())
        };
        if !valid(t1, tier1) || !valid(t2, tier2) {
            return;
        }
        let tt = self.rules.i("Guild:TributeTime") as u32;
        let Some(g) = self.guilds.guilds.get_mut(&gid) else {
            return;
        };
        // nothing changed: the timer is not re-armed for free
        if g.tribute.id_1 == t1
            && g.tribute.id_2 == t2
            && g.tribute.id_1_tier == tier1
            && g.tribute.id_2_tier == tier2
        {
            return;
        }
        g.tribute.enabled = 0;
        g.tribute.id_1 = t1;
        g.tribute.id_2 = t2;
        g.tribute.id_1_tier = tier1;
        g.tribute.id_2_tier = tier2;
        g.tribute.time_remaining = tt;
        let favor = g.tribute.favor;
        self.db
            .raw(&format!(
                "REPLACE INTO {} (guild_id, tribute_id_1, tribute_id_2, tribute_id_1_tier, tribute_id_2_tier, enabled, time_remaining) \
                 VALUES ({gid}, {t1}, {t2}, {tier1}, {tier2}, 0, {tt})",
                self.db.t("guild_tributes")
            ))
            .await;
        let u = GuildTributeUpdate {
            guild_id: gid,
            tribute_id_1: t1,
            tribute_id_2: t2,
            tribute_id_1_tier: tier1,
            tribute_id_2_tier: tier2,
            enabled: 0,
            favor,
            time_remaining: tt,
            ..Default::default()
        };
        self.world.send(OP_GUILD_TRIBUTE_UPDATE, &u.to_bytes());
    }

    /// Handle_OP_GuildTributeToggle: {command, unknown, unknown}
    pub fn handle_guild_tribute_toggle(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildModifyBenefits packet"
            );
            return;
        }
        let Some((gid, rank)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.guild_id, c.guildrank))
        else {
            return;
        };
        if !self.guilds.check_permission(
            gid,
            rank,
            crate::guilds::GUILD_ACTION_TRIBUTE_CHANGE_ACTIVE_BENEFIT,
        ) {
            return;
        }
        if let Some(t) = self.guild_tribute_of(gid) {
            let command = u32_at(d, 0);
            if command == GUILD_TRIBUTES_OFF || command == GUILD_TRIBUTES_ON {
                let u = GuildTributeUpdate {
                    guild_id: gid,
                    enabled: command,
                    favor: t.favor,
                    tribute_id_1: t.id_1,
                    tribute_id_2: t.id_2,
                    tribute_id_1_tier: t.id_1_tier,
                    tribute_id_2_tier: t.id_2_tier,
                    time_remaining: t.time_remaining,
                    ..Default::default()
                };
                self.world.send(OP_GUILD_TRIBUTE_ACTIVATE, &u.to_bytes());
            } else {
                log!(
                    Error,
                    "Unknown GuildTributeUpdate to WorldServer command received."
                );
            }
        }
        self.request_guild_favor_and_timer(gid);
    }

    /// GuildTributeDonateItemReply_Struct with no favor: the item stays
    fn refuse_guild_tribute_item(&mut self, id: u16, d: &[u8]) {
        let mut p = vec![0u8; 24];
        p[0..16].copy_from_slice(&d[0..16]);
        p[16..20].copy_from_slice(&d[20..24]);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildTributeDonateItem, p);
        }
    }

    /// Handle_OP_GuildTributeDonateItem
    pub async fn handle_guild_tribute_donate_item(&mut self, id: u16, d: &[u8]) {
        if self.refused_for_outage(id) {
            return;
        }
        if d.len() != 36 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildTributeDonateItemRequest packet"
            );
            return;
        }
        if self
            .transfer_blocked(id, Transfer::GuildTribute, None, true)
            .await
        {
            self.refuse_guild_tribute_item(id, d);
            return;
        }
        let slot = u16::from_le_bytes([d[4], d[5]]) as i16;
        let mut quantity = u32_at(d, 12);
        if !self.guild_tribute_master_in_reach(id, u32_at(d, 16)) {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let gid = c.guild_id;
        // a bag would go with everything in it
        let Some(inst) = c.items.inv.get(slot).filter(|i| !i.is_class_bag()) else {
            return;
        };
        if let Some(why) = crate::tribute::tribute_refusal(inst) {
            if let Some(c) = self.cl(id) {
                c.message(crate::inventory::chat_color::RED, why);
            }
            self.refuse_guild_tribute_item(id, d);
            return;
        }
        let (stackable, charges) = (inst.is_stackable(), inst.charges);
        // one piece of anything that does not stack, however many the packet says; a stack gives what it
        // holds, never more
        if !stackable {
            quantity = 1;
        } else if quantity == 0 || i64::from(quantity) > i64::from(charges) {
            self.refuse_guild_tribute_item(id, d);
            return;
        }
        // EQ::ItemInstance::GetItemGuildFavor
        let favor = inst.item.GuildFavor.saturating_mul(quantity);
        let donated = inst.clone();
        if self.guilds.get_guild(gid).is_none() {
            return;
        }
        // the item leaves first (and is flushed), then the guild is credited
        if stackable {
            self.delete_item_in_inventory(id, slot, quantity as i16, false, true)
                .await;
        } else {
            self.delete_item_in_inventory(id, slot, 0, false, true)
                .await;
        }
        let member_favor = self.donate_favor(id, gid, favor).await;
        // GuildTributeDonateItemReply_Struct
        let mut p = vec![0u8; 24];
        p[0..4].copy_from_slice(&d[0..4]);
        p[4..6].copy_from_slice(&d[4..6]);
        p[6..8].copy_from_slice(&d[6..8]);
        p[8..10].copy_from_slice(&d[8..10]);
        p[10..12].copy_from_slice(&d[10..12]);
        p[12..16].copy_from_slice(&d[12..16]);
        p[16..20].copy_from_slice(&d[20..24]);
        put(&mut p, 20, favor);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildTributeDonateItem, p);
        }
        self.pe_guild_tribute_item(id, &donated, favor);
        self.donate_world_update(id, gid, member_favor).await;
    }

    /// Handle_OP_GuildTributeDonatePlat: {quantity, tribute_master_id, unknown, guild_id, unknown}
    pub async fn handle_guild_tribute_donate_plat(&mut self, id: u16, d: &[u8]) {
        if self.refused_for_outage(id) {
            return;
        }
        if d.len() != 20 {
            log!(
                Error,
                "Invalid size on Handle_OP_GuildTributeDonatePlatRequest_Struct packet"
            );
            return;
        }
        let quantity = u32_at(d, 0);
        if self
            .transfer_blocked(id, Transfer::GuildTribute, None, true)
            .await
        {
            let mut p = vec![0u8; 12];
            put(&mut p, 0, quantity);
            if let Some(c) = self.cl(id) {
                c.queue(OP_GuildTributeDonatePlat, p);
            }
            return;
        }
        if quantity == 0 || !self.guild_tribute_master_in_reach(id, u32_at(d, 4)) {
            return;
        }
        let gid = self.entity.clients.get(&id).map_or(0, |c| c.guild_id);
        if self.guilds.get_guild(gid).is_none() {
            return;
        }
        let rate = self.rules.i("Guild:TributePlatConversionRate").max(0) as u32;
        let Some(favor) = quantity.checked_mul(rate) else {
            return;
        };
        // the platinum is paid first; no platinum, no favor
        let paid = self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(u64::from(quantity) * 1000, false));
        if !paid {
            return;
        }
        Box::pin(self.client_save(id, 0)).await;
        let member_favor = self.donate_favor(id, gid, favor).await;
        let mut p = vec![0u8; 12];
        put(&mut p, 0, quantity);
        put(&mut p, 8, favor);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildTributeDonatePlat, p);
        }
        self.pe_guild_tribute_plat(id, quantity, favor);
        self.donate_world_update(id, gid, member_favor).await;
    }

    /// `guild->tribute.favor += favor`, `UpdateDbGuildFavor`, `UpdateDbMemberFavor`
    async fn donate_favor(&mut self, id: u16, gid: u32, favor: u32) -> u32 {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return 0;
        };
        let Some(g) = self.guilds.guilds.get_mut(&gid) else {
            return 0;
        };
        g.tribute.favor = g.tribute.favor.saturating_add(favor);
        let total = g.tribute.favor;
        // (a donation during an outage is refused at its start)
        let _ = self.writer.flush_all().await;
        let db = self.db.clone();
        db.exec_paid(&format!(
            "UPDATE {} SET favor = {total} WHERE id = {gid}",
            db.t("guilds")
        ))
        .await;
        // added in place: what was paid for does not depend on a read, or on the queue being flushed
        db.exec_paid(&format!(
            "UPDATE {} SET total_tribute = LEAST(total_tribute + {favor}, {}), last_tribute = {} \
             WHERE char_id = {cid} AND guild_id = {gid}",
            db.t("guild_members"),
            u32::MAX,
            crate::unix_now() as u32
        ))
        .await;
        crate::guilds::GuildManager::get_char_info(&db, cid)
            .await
            .map_or(0, |g| g.total_tribute)
    }

    /// `ServerOP_GuildTributeUpdateDonations` to world, then the favor and timer request
    async fn donate_world_update(&mut self, id: u16, gid: u32, member_favor: u32) {
        let Some((name, opt_in)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.name.clone(), c.guild_tribute_opt_in))
        else {
            return;
        };
        let favor = self.guild_tribute_of(gid).map_or(0, |t| t.favor);
        let u = GuildTributeUpdate {
            guild_id: gid,
            favor,
            player_name: name,
            member_time: crate::unix_now() as u32,
            member_enabled: u32::from(opt_in),
            member_favor,
            ..Default::default()
        };
        self.world
            .send(OP_GUILD_TRIBUTE_UPDATE_DONATIONS, &u.to_bytes());
        self.request_guild_favor_and_timer(gid);
    }

    /// The `ServerOP_GuildTribute*` messages of world (zone/worldserver.cpp)
    pub async fn world_guild_tribute_message(&mut self, op: u16, d: &[u8]) {
        match op {
            OP_GUILD_TRIBUTE_UPDATE => {
                let Some(u) = GuildTributeUpdate::from_bytes(d) else {
                    return;
                };
                if let Some(g) = self.guilds.guilds.get_mut(&u.guild_id) {
                    g.tribute = GuildTribute {
                        id_1: u.tribute_id_1,
                        id_2: u.tribute_id_2,
                        id_1_tier: u.tribute_id_1_tier,
                        id_2_tier: u.tribute_id_2_tier,
                        enabled: u.enabled,
                        favor: u.favor,
                        time_remaining: u.time_remaining,
                    };
                }
                let t = GuildTribute {
                    id_1: u.tribute_id_1,
                    id_2: u.tribute_id_2,
                    id_1_tier: u.tribute_id_1_tier,
                    id_2_tier: u.tribute_id_2_tier,
                    enabled: u.enabled,
                    favor: u.favor,
                    time_remaining: u.time_remaining,
                };
                self.queue_guild_clients(
                    u.guild_id,
                    OP_GuildSendActiveTributes,
                    &send_active(u.guild_id, &t),
                );
            }
            OP_GUILD_TRIBUTE_ACTIVATE => {
                let Some(u) = GuildTributeUpdate::from_bytes(d) else {
                    return;
                };
                let t = GuildTribute {
                    id_1: u.tribute_id_1,
                    id_2: u.tribute_id_2,
                    id_1_tier: u.tribute_id_1_tier,
                    id_2_tier: u.tribute_id_2_tier,
                    enabled: u.enabled,
                    favor: u.favor,
                    time_remaining: u.time_remaining,
                };
                if let Some(g) = self.guilds.guilds.get_mut(&u.guild_id) {
                    g.tribute = t.clone();
                }
                self.queue_guild_clients(
                    u.guild_id,
                    OP_GuildTributeToggleReply,
                    &send_active(u.guild_id, &t),
                );
                let members: Vec<u16> = self
                    .entity
                    .clients
                    .iter()
                    .filter(|(_, c)| c.guild_id == u.guild_id)
                    .map(|(&i, _)| i)
                    .collect();
                for m in members {
                    self.do_guild_tribute_update(m).await;
                }
            }
            OP_GUILD_TRIBUTE_UPDATE_DONATIONS => {
                let Some(u) = GuildTributeUpdate::from_bytes(d) else {
                    return;
                };
                let reply = opt_in_out_reply(
                    u.guild_id,
                    &u.player_name,
                    u32::from(u.member_enabled != 0),
                    u.member_favor,
                    u.member_time,
                    1,
                );
                self.queue_guild_clients(u.guild_id, OP_GuildOptInOut, &reply);
                let Some(t) = self.guild_tribute_of(u.guild_id) else {
                    return;
                };
                self.queue_guild_clients(
                    u.guild_id,
                    OP_GuildTributeToggleReply,
                    &send_active(u.guild_id, &t),
                );
            }
            OP_GUILD_TRIBUTE_OPT_IN_TOGGLE => {
                // GuildTributeMemberToggle: guild_id, char_id, player_name[64], toggle, command, time_remaining,
                // no_donations, member_last_donated
                if d.len() < 92 {
                    return;
                }
                let (gid, cid) = (u32_at(d, 0), u32_at(d, 4));
                let (toggle, command) = (u32_at(d, 72), u32_at(d, 76));
                let (no_donations, last) = (u32_at(d, 84), u32_at(d, 88));
                let reply = opt_in_out_reply(
                    gid,
                    &d[8..72],
                    u32::from(toggle != 0),
                    no_donations,
                    last,
                    command,
                );
                self.queue_guild_clients(gid, OP_GuildOptInOut, &reply);
                let (Some(t), Some(client)) =
                    (self.guild_tribute_of(gid), self.entity.by_char_id(cid))
                else {
                    return;
                };
                if let Some(c) = self.cl(client) {
                    c.guild_tribute_opt_in = toggle != 0;
                    c.queue(OP_GuildTributeToggleReply, send_active(gid, &t));
                }
                self.do_guild_tribute_update(client).await;
            }
            OP_GUILD_TRIBUTE_FAV_AND_TIMER | OP_REQUEST_GUILD_FAVOR_AND_TIMER => {
                if d.len() < 16 {
                    return;
                }
                let (gid, favor, timer) = (u32_at(d, 0), u32_at(d, 4), u32_at(d, 8));
                let Some(g) = self.guilds.guilds.get_mut(&gid) else {
                    return;
                };
                g.tribute.favor = favor;
                g.tribute.time_remaining = timer;
                self.queue_guild_clients(
                    gid,
                    OP_GuildTributeFavorAndTimer,
                    &favor_timer(gid, favor, timer),
                );
            }
            OP_REQUEST_GUILD_ACTIVE_TRIBUTES => {
                let Some(u) = GuildTributeUpdate::from_bytes(d) else {
                    return;
                };
                let Some(g) = self.guilds.guilds.get_mut(&u.guild_id) else {
                    return;
                };
                g.tribute = GuildTribute {
                    id_1: u.tribute_id_1,
                    id_2: u.tribute_id_2,
                    id_1_tier: u.tribute_id_1_tier,
                    id_2_tier: u.tribute_id_2_tier,
                    enabled: u.enabled,
                    favor: u.favor,
                    time_remaining: u.time_remaining,
                };
                let t = g.tribute.clone();
                self.queue_guild_clients(
                    u.guild_id,
                    OP_GuildSendActiveTributes,
                    &send_active(0, &t),
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::Client;
    use crate::guilds::Guild;
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn item(id: u32, hp: i32, guild_favor: u32, stack: bool) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.HP = hp;
        d.GuildFavor = guild_favor;
        if stack {
            d.Stackable = 1;
            d.StackSize = 20;
        }
        d
    }

    /// Guild 5 with a client in it, next to a guild tribute master; two guild tributes with one tier each.
    fn world() -> (
        Server,
        u16,
        u16,
        tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    ) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (link, rx) = crate::servertalk::test_link();
        s.world = link;
        s.guilds.guilds.insert(
            5,
            Guild {
                id: 5,
                name: "Tributers".into(),
                ..Default::default()
            },
        );
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 7;
        c.race = 1;
        c.class_ = 1;
        c.level = 30;
        c.guild_id = 5;
        c.guild_tribute_opt_in = true;
        c.guildrank = 1;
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
        n.class_ = CLASS_GUILD_TRIBUTE_MASTER;
        let master = s.add_npc(n);
        let mut src = DbItems::default();
        src.insert(item(9101, 40, 0, false));
        src.insert(item(9102, 3, 0, false));
        src.insert(item(5100, 0, 6, true));
        s.items.source = Box::new(src);
        let td = |id, tiers: Vec<(u32, u32, u32)>| TributeData {
            id,
            unknown: tiers.len() as u32,
            name: format!("guild {id}"),
            description: format!("about guild {id}"),
            is_guild: true,
            tiers,
        };
        s.tributes = Some(vec![td(10, vec![(1, 5, 9101)]), td(11, vec![(1, 5, 9102)])]);
        (s, id, master, rx)
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn to_world(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(m) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&m[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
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

    fn update(guild: u32, ids: [u32; 2], enabled: u32, favor: u32, time: u32) -> Vec<u8> {
        GuildTributeUpdate {
            guild_id: guild,
            tribute_id_1: ids[0],
            tribute_id_2: ids[1],
            tribute_id_1_tier: 0,
            tribute_id_2_tier: 0,
            enabled,
            favor,
            time_remaining: time,
            ..Default::default()
        }
        .to_bytes()
    }

    /// The window opens only next to a guild tribute master; the details carry the description.
    #[tokio::test]
    async fn the_guild_tribute_master_window_and_details() {
        let (mut s, id, master, _rx) = world();
        s.handle_open_guild_tribute_master(id, &le(&[u32::from(id), u32::from(master), 0]));
        let r = sent(&mut s, id, OP_OpenGuildTributeMaster);
        assert_eq!(u32_at(&r[0], 8), 1);
        s.entity.npcs.get_mut(&master).unwrap().class_ = 63;
        s.handle_open_guild_tribute_master(id, &le(&[u32::from(id), u32::from(master), 0]));
        assert_eq!(
            u32_at(&sent(&mut s, id, OP_OpenGuildTributeMaster)[1], 8),
            0
        );
        s.handle_guild_tribute_select(id, &le(&[10, 0, 11, 0]))
            .await;
        let r = sent(&mut s, id, OP_GuildSelectTribute);
        assert_eq!(&r[0][12..12 + 15], b"about guild 10\0");
        assert_eq!(u32_at(&r[0], 8), 10);
    }

    /// Saving the choice resets the guild's tribute (off, full time) and tells world; the toggle
    /// asks world to switch it on.
    #[tokio::test]
    async fn saving_and_toggling_go_through_world() {
        let (mut s, id, _master, mut rx) = world();
        let mut p = vec![0u8; 48];
        for (at, v) in [(24, 10), (28, 11), (32, 0), (36, 0)] {
            put(&mut p, at, v);
        }
        s.handle_guild_tribute_save_active(id, &p).await;
        let t = s.guilds.get_guild(5).unwrap().tribute.clone();
        assert_eq!((t.id_1, t.id_2, t.enabled), (10, 11, 0));
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_GUILD_TRIBUTE_UPDATE);
        assert_eq!(u32_at(&w[0].1, 4), 10);
        s.handle_guild_tribute_toggle(id, &le(&[GUILD_TRIBUTES_ON, 0, 0]));
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_GUILD_TRIBUTE_ACTIVATE);
        assert_eq!(u32_at(&w[0].1, 20), 1, "enabled");
        assert_eq!(w[1].0, OP_REQUEST_GUILD_FAVOR_AND_TIMER);
        // modify benefits echo and ask world for the settings after a save
        let mut m = vec![0u8; 80];
        put(&mut m, 24, 10);
        s.handle_guild_tribute_modify_benefits(id, &m);
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_REQUEST_GUILD_ACTIVE_TRIBUTES);
        assert_eq!(sent(&mut s, id, OP_GuildModifyBenefits).len(), 1);
    }

    /// World's activation puts the two items in the guild tribute slots of opted-in members of the
    /// guild, the bonuses count them, and switching it off takes them away.
    #[tokio::test]
    async fn an_active_guild_tribute_gives_items_and_bonuses() {
        let (mut s, id, _master, _rx) = world();
        s.world_guild_tribute_message(
            OP_GUILD_TRIBUTE_ACTIVATE,
            &update(5, [10, 11], 1, 100, 600_000),
        )
        .await;
        let c = &s.entity.clients[&id];
        let a = c
            .items
            .inv
            .get(invslot::GUILD_TRIBUTE_BEGIN)
            .map(|i| i.id());
        let b = c
            .items
            .inv
            .get(invslot::GUILD_TRIBUTE_BEGIN + 1)
            .map(|i| i.id());
        assert_eq!((a, b), (Some(9101), Some(9102)));
        assert_eq!(crate::bonuses::ItemBonuses::calc(c, &s.rules).hp, 43);
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, 100);
        assert_eq!(sent(&mut s, id, OP_GuildTributeToggleReply).len(), 1);
        // opted out: no items
        s.cl(id).unwrap().guild_tribute_opt_in = false;
        s.world_guild_tribute_message(
            OP_GUILD_TRIBUTE_ACTIVATE,
            &update(5, [10, 11], 1, 100, 600_000),
        )
        .await;
        assert!(
            s.entity.clients[&id]
                .items
                .inv
                .get(invslot::GUILD_TRIBUTE_BEGIN)
                .is_none()
        );
        // opting in again through world's toggle message brings them back
        let mut p = vec![0u8; 92];
        put(&mut p, 0, 5);
        put(&mut p, 4, 7);
        put(&mut p, 72, 1);
        s.world_guild_tribute_message(OP_GUILD_TRIBUTE_OPT_IN_TOGGLE, &p)
            .await;
        assert!(s.entity.clients[&id].guild_tribute_opt_in);
        assert!(
            s.entity.clients[&id]
                .items
                .inv
                .get(invslot::GUILD_TRIBUTE_BEGIN)
                .is_some()
        );
        // off
        s.world_guild_tribute_message(
            OP_GUILD_TRIBUTE_ACTIVATE,
            &update(5, [10, 11], 0, 100, 500_000),
        )
        .await;
        assert!(
            s.entity.clients[&id]
                .items
                .inv
                .get(invslot::GUILD_TRIBUTE_BEGIN)
                .is_none()
        );
        assert_eq!(
            crate::bonuses::ItemBonuses::calc(&s.entity.clients[&id], &s.rules).hp,
            0
        );
    }

    /// Favor and timer messages update the guild and every member; world's request answers do the same.
    #[tokio::test]
    async fn favor_and_timer_messages_reach_the_guild() {
        let (mut s, id, _master, _rx) = world();
        let mut p = favor_timer(5, 777, 123_000);
        s.world_guild_tribute_message(OP_GUILD_TRIBUTE_FAV_AND_TIMER, &p)
            .await;
        let t = s.guilds.get_guild(5).unwrap().tribute.clone();
        assert_eq!((t.favor, t.time_remaining), (777, 123_000));
        let r = sent(&mut s, id, OP_GuildTributeFavorAndTimer);
        assert_eq!((u32_at(&r[0], 4), u32_at(&r[0], 8)), (777, 123_000));
        p = favor_timer(5, 800, 100_000);
        s.world_guild_tribute_message(OP_REQUEST_GUILD_FAVOR_AND_TIMER, &p)
            .await;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, 800);
        // the donation update: the opt-in reply and the toggle reply
        let mut u = GuildTributeUpdate::from_bytes(&update(5, [10, 11], 0, 800, 100_000)).unwrap();
        u.member_favor = 30;
        u.member_enabled = 1;
        u.player_name = b"Donor".to_vec();
        s.world_guild_tribute_message(OP_GUILD_TRIBUTE_UPDATE_DONATIONS, &u.to_bytes())
            .await;
        let r = sent(&mut s, id, OP_GuildOptInOut);
        assert_eq!(&r[0][4..9], b"Donor");
        assert_eq!(u32_at(&r[0], 76), 30);
        assert_eq!(sent(&mut s, id, OP_GuildTributeToggleReply).len(), 1);
    }

    /// Platinum becomes favor at the rule's rate, an item at its guild favor per piece; the donor gets the
    /// reply and world the new total.
    #[tokio::test]
    async fn donations_add_favor() {
        let (mut s, id, master, mut rx) = world();
        let m = u32::from(master);
        s.cl(id).unwrap().pp.platinum = 20;
        s.handle_guild_tribute_donate_plat(id, &le(&[3, m, 0, 5, 0]))
            .await;
        let rate = s.rules.i("Guild:TributePlatConversionRate") as u32;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, 3 * rate);
        assert_eq!({ s.entity.clients[&id].pp.platinum }, 17);
        let r = sent(&mut s, id, OP_GuildTributeDonatePlat);
        assert_eq!((u32_at(&r[0], 0), u32_at(&r[0], 8)), (3, 3 * rate));
        let w = to_world(&mut rx);
        let up = w
            .iter()
            .find(|(op, _)| *op == OP_GUILD_TRIBUTE_UPDATE_DONATIONS)
            .unwrap();
        assert_eq!(u32_at(&up.1, 24), 3 * rate, "favor");
        assert!(
            w.iter()
                .any(|(op, _)| *op == OP_REQUEST_GUILD_FAVOR_AND_TIMER)
        );
        // 4 of a stack of 5 worth 6 each
        let inst = ItemInstance::create_base(s.get_item(5100).unwrap(), 5, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        let mut d = vec![0u8; 36];
        put(&mut d, 0, 0);
        d[4..6].copy_from_slice(&23u16.to_le_bytes());
        put(&mut d, 12, 4);
        put(&mut d, 16, m);
        s.handle_guild_tribute_donate_item(id, &d).await;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, 3 * rate + 24);
        assert_eq!(
            s.entity.clients[&id].items.inv.get(23).map(|i| i.charges),
            Some(1)
        );
        let r = sent(&mut s, id, OP_GuildTributeDonateItem);
        assert_eq!(u32_at(&r[0], 20), 24);
    }

    /// Platinum nobody has buys no favor, and neither does an amount that overflows; a master out of reach
    /// does nothing.
    #[tokio::test]
    async fn hostile_platinum_donations_change_nothing() {
        let (mut s, id, master, mut rx) = world();
        let m = u32::from(master);
        let base = s.guilds.get_guild(5).unwrap().tribute.favor;
        // nothing to pay with
        s.handle_guild_tribute_donate_plat(id, &le(&[4_000_000_000, m, 0, 5, 0]))
            .await;
        s.handle_guild_tribute_donate_plat(id, &le(&[3, m, 0, 5, 0]))
            .await;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, base);
        assert!(sent(&mut s, id, OP_GuildTributeDonatePlat).is_empty());
        assert!(to_world(&mut rx).is_empty());
        // plenty of platinum, an amount that overflows the favor
        s.cl(id).unwrap().pp.platinum = i32::MAX;
        s.handle_guild_tribute_donate_plat(id, &le(&[4_000_000_000, m, 0, 5, 0]))
            .await;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, base);
        // zero, and a master that is not there
        s.handle_guild_tribute_donate_plat(id, &le(&[0, m, 0, 5, 0]))
            .await;
        s.handle_guild_tribute_donate_plat(id, &le(&[1, m + 100, 0, 5, 0]))
            .await;
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.favor, base);
        assert_eq!({ s.entity.clients[&id].pp.platinum }, i32::MAX);
    }

    fn donate_item(slot: u16, quantity: u32, master: u32) -> Vec<u8> {
        let mut d = vec![0u8; 36];
        d[4..6].copy_from_slice(&slot.to_le_bytes());
        put(&mut d, 12, quantity);
        put(&mut d, 16, master);
        d
    }

    /// One piece of a thing that does not stack, however many the packet says; a stack gives what it holds,
    /// never more; zero gives nothing; a bag or an augmented item cannot be given. Before, an augmented item
    /// went with its augments, and a refused quantity got no answer.
    #[tokio::test]
    async fn hostile_item_donations_credit_only_what_leaves() {
        let (mut s, id, master, _rx) = world();
        let m = u32::from(master);
        let mut src = DbItems::default();
        src.insert(item(5100, 0, 6, true));
        src.insert(item(5200, 0, 10, false));
        let mut bag = item(5300, 0, 50, false);
        bag.ItemClass = 1;
        src.insert(bag);
        s.items.source = Box::new(src);
        let put_item = |s: &mut Server, slot: i16, item: u32, charges: i16| {
            let inst =
                ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
            s.cl(id).unwrap().items.inv.put_item(slot, inst);
        };
        let favor = |s: &Server| s.guilds.get_guild(5).unwrap().tribute.favor;
        // a sword, a hundred million of them
        put_item(&mut s, 23, 5200, 1);
        s.handle_guild_tribute_donate_item(id, &donate_item(23, 100_000_000, m))
            .await;
        assert_eq!(favor(&s), 10);
        // augmented: the augment would be destroyed with it
        let mut sword =
            ItemInstance::create_base(s.get_item(5200).unwrap(), 1, &mut s.items.serials);
        let aug = ItemInstance::create_base(s.get_item(5100).unwrap(), 1, &mut s.items.serials);
        sword.put_augment(0, aug);
        s.cl(id).unwrap().items.inv.put_item(27, sword);
        s.handle_guild_tribute_donate_item(id, &donate_item(27, 1, m))
            .await;
        assert_eq!(favor(&s), 10);
        assert!(s.entity.clients[&id].items.inv.get(27).is_some());
        // a stack of 2, a thousand asked: refused, nothing taken
        put_item(&mut s, 24, 5100, 2);
        s.cl(id).unwrap().outbox.clear();
        s.handle_guild_tribute_donate_item(id, &donate_item(24, 1000, m))
            .await;
        assert_eq!(favor(&s), 10);
        let outbox = &s.entity.clients[&id].outbox;
        assert!(
            outbox.iter().any(|p| p.0 == OP_GuildTributeDonateItem),
            "answered"
        );
        assert_eq!(
            s.entity.clients[&id].items.inv.get(24).map(|i| i.charges),
            Some(2)
        );
        // 65536 would cut to zero and take the whole stack
        s.handle_guild_tribute_donate_item(id, &donate_item(24, 65_536, m))
            .await;
        assert_eq!(
            s.entity.clients[&id].items.inv.get(24).map(|i| i.charges),
            Some(2)
        );
        // zero
        s.handle_guild_tribute_donate_item(id, &donate_item(24, 0, m))
            .await;
        assert_eq!(
            s.entity.clients[&id].items.inv.get(24).map(|i| i.charges),
            Some(2)
        );
        // a real one
        s.handle_guild_tribute_donate_item(id, &donate_item(24, 1, m))
            .await;
        assert_eq!(favor(&s), 16);
        // a bag, and a master out of reach
        put_item(&mut s, 25, 5300, 1);
        s.handle_guild_tribute_donate_item(id, &donate_item(25, 1, m))
            .await;
        put_item(&mut s, 26, 5200, 1);
        s.handle_guild_tribute_donate_item(id, &donate_item(26, 1, m + 100))
            .await;
        assert_eq!(favor(&s), 16);
        assert!(s.entity.clients[&id].items.inv.get(25).is_some());
        assert!(s.entity.clients[&id].items.inv.get(26).is_some());
    }

    /// A rank without the guild's permission cannot save or switch the tributes, nor opt somebody else in or
    /// out; choices that are not guild tributes are refused and an unchanged choice does not re-arm the timer.
    #[tokio::test]
    async fn hostile_tribute_management_needs_the_permission() {
        let (mut s, id, _master, mut rx) = world();
        let mut save = vec![0u8; 48];
        for (at, v) in [(24, 10), (28, 11), (32, 0), (36, 0)] {
            put(&mut save, at, v);
        }
        s.cl(id).unwrap().guildrank = 8;
        s.handle_guild_tribute_save_active(id, &save).await;
        s.handle_guild_tribute_toggle(id, &le(&[GUILD_TRIBUTES_ON, 0, 0]));
        let mut oi = vec![0u8; 80];
        put(&mut oi, 4, 1);
        oi[8..16].copy_from_slice(b"Somebody");
        s.handle_guild_tribute_opt_in_out(id, &oi).await;
        assert!(to_world(&mut rx).is_empty(), "a recruit changes nothing");
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.id_1, 0xFFFF_FFFF);
        // the leader: a bogus tribute id and a tier it does not have are refused
        s.cl(id).unwrap().guildrank = 1;
        let mut bad = save.clone();
        put(&mut bad, 24, 777);
        s.handle_guild_tribute_save_active(id, &bad).await;
        let mut bad = save.clone();
        put(&mut bad, 32, 9);
        s.handle_guild_tribute_save_active(id, &bad).await;
        assert!(to_world(&mut rx).is_empty());
        // a good one goes through once; the same again is not sent
        s.handle_guild_tribute_save_active(id, &save).await;
        assert_eq!(to_world(&mut rx).len(), 1);
        s.guilds.guilds.get_mut(&5).unwrap().tribute.time_remaining = 1234;
        s.handle_guild_tribute_save_active(id, &save).await;
        assert!(to_world(&mut rx).is_empty());
        assert_eq!(s.guilds.get_guild(5).unwrap().tribute.time_remaining, 1234);
    }

    /// A donation that was paid for is credited when the queue of another character cannot be flushed.
    #[tokio::test]
    async fn a_donation_is_credited_while_a_save_cannot_be_flushed() {
        use eq_db_repos::tables::character_data::CharacterData;
        use eq_db_repos::tables::guild_members::GuildMembers;
        let tables = [
            ("guilds", "1 = 0"),
            ("guild_members", "1 = 0"),
            ("character_data", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let mut c = db.conn().await.unwrap();
            let donor = CharacterData {
                id: 31,
                name: "Donor".into(),
                ..Default::default()
            };
            let member = GuildMembers {
                char_id: 31,
                guild_id: 5,
                total_tribute: 10,
                ..Default::default()
            };
            db.repo::<CharacterData>()
                .insert_one(&mut c, donor)
                .await
                .unwrap();
            db.repo::<GuildMembers>()
                .insert_one(&mut c, member)
                .await
                .unwrap();
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            s.writer.submit(99, |_| std::future::pending::<()>()).await;
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            s.cl(id).unwrap().character_id = 31;
            s.guilds.guilds.insert(5, Guild::default());
            assert_eq!(s.donate_favor(id, 5, 7).await, 17);
        })
        .await;
    }

    /// The favor is paid for: a write the server undid (a deadlock) is made again, once.
    #[tokio::test]
    async fn a_deadlocked_favor_write_is_made_again() {
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("guilds", ""), ("guild_members", "")], |db| async move {
            let (guilds, members) = (db.t("guilds"), db.t("guild_members"));
            let (mut s, id, _master, _rx) = world();
            let cid = s.entity.clients[&id].character_id;
            let once = format!("{guilds}_once");
            for q in [
                format!("INSERT INTO {guilds} (id, name, motd) VALUES (5, 'zz', '')"),
                format!("INSERT INTO {members} (char_id, guild_id, public_note) VALUES ({cid}, 5, '')"),
                format!("DROP TABLE IF EXISTS {once}"),
                // MyISAM: the count survives the rollback of the statement that failed
                format!("CREATE TABLE {once} (t INT) ENGINE=MyISAM"),
            ] {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            for (n, table) in [(1, &guilds), (2, &members)] {
                let q = format!(
                    "CREATE TRIGGER {table}_dead BEFORE UPDATE ON {table} FOR EACH ROW BEGIN \
                     INSERT INTO {once} VALUES ({n}); \
                     IF (SELECT COUNT(*) FROM {once} WHERE t = {n}) = 1 THEN SIGNAL SQLSTATE '40001' \
                     SET MYSQL_ERRNO = 1213, MESSAGE_TEXT = 'zz'; END IF; END"
                );
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.donate_favor(id, 5, 7).await;
            for q in [
                format!("SELECT favor FROM {guilds}"),
                format!("SELECT total_tribute FROM {members}"),
            ] {
                assert_eq!(db.raw(&q).await[0][0].as_deref(), Some(&b"7"[..]), "{q}");
            }
            assert!(db.raw_ok(&format!("DROP TABLE {once}")).await.is_some());
        })
        .await;
    }
}
