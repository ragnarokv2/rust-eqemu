//! WorldGuildManager (world/wguild_mgr.cpp) on top of the BaseGuildManager pieces world uses
//! (common/guild_base.cpp): guild names for char select and /who, the zone relays, and the guild
//! tribute timers.

use std::collections::{BTreeMap, HashMap};

use eq_db_repos::Cells;

use crate::ops;
use crate::pod::{read_padded, set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::structs_zone::emu::ServerGuildMemberUpdate_Struct;
use crate::timer::Timer;
use crate::world::World;

/// RoF2::constants::MAX_GUILD_ID
const MAX_GUILD_ID: u32 = 50000;

#[derive(Clone, Debug, Default)]
pub struct Tribute {
    pub id_1: u32,
    pub id_2: u32,
    pub id_1_tier: u32,
    pub id_2_tier: u32,
    pub enabled: u32,
    pub favor: u32,
    pub time_remaining: u32,
    pub timer: Option<Timer>,
    pub send_timer: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GuildInfo {
    pub name: Vec<u8>,
    pub tribute: Tribute,
}

#[derive(Debug, Default)]
pub struct Guilds {
    pub guilds: BTreeMap<u32, GuildInfo>,
    /// tribute id -> tiers (level, cost)
    pub tributes: HashMap<u32, Vec<(u32, u32)>>,
}

impl Guilds {
    pub fn name(&self, id: u32) -> Option<Vec<u8>> {
        self.guilds.get(&id).map(|g| g.name.clone())
    }

    /// GuildsListMessaging_Struct through cereal::BinaryOutputArchive: header[64], count,
    /// string length, then the vector (u64 size, each entry u32 id + u64 length + bytes).
    pub fn make_guild_list(&self) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        let strlen: u32 = self.guilds.values().map(|g| g.name.len() as u32 + 1).sum();
        b.extend((self.guilds.len() as u32).to_le_bytes());
        b.extend(strlen.to_le_bytes());
        b.extend((self.guilds.len() as u64).to_le_bytes());
        for (id, g) in &self.guilds {
            b.extend(id.to_le_bytes());
            b.extend((g.name.len() as u64).to_le_bytes());
            b.extend_from_slice(&g.name);
        }
        b
    }
}

fn tribute_from_row(t: &mut Tribute, r: &Cells, tribute_time: u32) {
    t.id_1 = r.u32(1, 0);
    t.id_2 = r.u32(2, 0);
    t.id_1_tier = r.u32(3, 0);
    t.id_2_tier = r.u32(4, 0);
    t.enabled = r.u32(5, 0);
    let tr = r.u32(6, 0);
    // the clamp to TributeTime is overwritten on the next line in the C++ (kept)
    let _ = tribute_time;
    t.time_remaining = tr;
}

impl World {
    /// BaseGuildManager::LoadGuilds + WorldGuildManager::LoadTributes
    pub async fn guilds_load(&mut self) {
        let t = |n| self.db.t(n);
        let tt = self.rules.i("Guild:TributeTime") as u32;
        let mut g = Guilds::default();
        for r in self
            .db
            .rows(&format!(
                "SELECT id, name, favor FROM {} WHERE `id` < '{MAX_GUILD_ID}'",
                t("guilds")
            ))
            .await
        {
            let c = Cells(&r);
            g.guilds.insert(
                c.u32(0, 0),
                GuildInfo {
                    name: c.raw(1).unwrap_or_default().to_vec(),
                    tribute: Tribute {
                        favor: c.u32(2, 0),
                        ..Default::default()
                    },
                },
            );
        }
        for r in self
            .db
            .rows(&format!(
                "SELECT guild_id, tribute_id_1, tribute_id_2, tribute_id_1_tier, tribute_id_2_tier, enabled, time_remaining FROM {} WHERE `guild_id` < '{MAX_GUILD_ID}'",
                t("guild_tributes")
            ))
            .await
        {
            let c = Cells(&r);
            if let Some(info) = g.guilds.get_mut(&c.u32(0, 0)) {
                tribute_from_row(&mut info.tribute, &c, tt);
            }
        }
        for r in self
            .db
            .rows(&format!(
                "SELECT tribute_id, level, cost FROM {} WHERE TRUE ORDER BY tribute_id, level",
                t("tribute_levels")
            ))
            .await
        {
            let c = Cells(&r);
            let tiers = g.tributes.entry(c.u32(0, 0)).or_default();
            // MAX_TRIBUTE_TIERS
            if tiers.len() < 10 {
                tiers.push((c.u32(1, 0), c.u32(2, 0)));
            }
        }
        eq_log::info!("[guilds] Loaded [{}] guilds", g.guilds.len());
        self.guilds = g;
    }

    /// WorldGuildManager::RefreshGuild: re-read one guild (name, favor, tributes), keeping a
    /// running tribute. false when the guild is not loaded or not in the database.
    async fn guild_refresh(&mut self, guild_id: u32, must_exist: bool) -> bool {
        let old = self.guilds.guilds.get(&guild_id).cloned();
        if must_exist && old.is_none() {
            return false;
        }
        if guild_id == 0 {
            return false;
        }
        let rows = self
            .db
            .rows(&format!(
                "SELECT id, name, favor FROM {} WHERE id = {guild_id}",
                self.db.t("guilds")
            ))
            .await;
        let Some(r) = rows.first() else { return false };
        let c = Cells(r);
        let mut info = GuildInfo {
            name: c.raw(1).unwrap_or_default().to_vec(),
            tribute: Tribute {
                favor: c.u32(2, 0),
                ..Default::default()
            },
        };
        let tt = self.rules.i("Guild:TributeTime") as u32;
        if let Some(r) = self
            .db
            .rows(&format!(
                "SELECT guild_id, tribute_id_1, tribute_id_2, tribute_id_1_tier, tribute_id_2_tier, enabled, time_remaining FROM {} WHERE guild_id = {guild_id}",
                self.db.t("guild_tributes")
            ))
            .await
            .first()
        {
            tribute_from_row(&mut info.tribute, &Cells(r), tt);
        }
        if let Some(o) = old
            && o.tribute.enabled == 1
        {
            info.tribute = o.tribute;
        }
        self.guilds.guilds.insert(guild_id, info);
        true
    }

    /// GetGuildTributeCost: what this guild's opted-in members cost per tribute period.
    /// (The C++ reads both levels from the second tribute's tiers; kept.)
    pub fn guild_tribute_cost(&self, guild_id: u32) -> u32 {
        let Some(g) = self.guilds.guilds.get(&guild_id) else {
            return 0;
        };
        let t = &g.tribute;
        let tier = |id: u32, i: u32| {
            self.guilds
                .tributes
                .get(&id)
                .and_then(|v| v.get(i as usize))
                .copied()
                .unwrap_or((0, 0))
        };
        let cost1 = tier(t.id_1, t.id_1_tier).1;
        let cost2 = tier(t.id_2, t.id_2_tier).1;
        let level1 = tier(t.id_2, t.id_1_tier).0;
        let level2 = tier(t.id_2, t.id_2_tier).0;
        let mut total = 0u32;
        // GetGuildClientsWithTributeOptIn: one entry per character id
        let mut seen = std::collections::BTreeSet::new();
        for c in self
            .cles
            .iter()
            .filter(|c| c.guild_id == guild_id && c.guild_tribute_opt_in)
        {
            if !seen.insert(c.char_id) {
                continue;
            }
            if c.level as u32 >= level1 {
                total = total.wrapping_add(cost1);
            }
            if c.level as u32 >= level2 {
                total = total.wrapping_add(cost2);
            }
        }
        total
    }

    pub fn guild_tribute_time_remaining(&mut self, guild_id: u32) -> u32 {
        let Some(g) = self.guilds.guilds.get_mut(&guild_id) else {
            return 0;
        };
        if let Some(t) = g.tribute.timer.as_ref().filter(|t| t.enabled()) {
            g.tribute.time_remaining = t.remaining();
        }
        g.tribute.time_remaining
    }

    fn send_guild_tribute_favor_timer(&self, guild_id: u32, favor: u32, time: u32) {
        let mut d: GuildTributeFavorTimer_Struct = zeroed();
        d.guild_id = guild_id;
        d.guild_favor = favor;
        d.tribute_timer = time;
        self.zones_send_with_guild(guild_id, ops::GuildTributeFavAndTimer, &to_vec(&d));
    }

    async fn guild_update_favor(&self, guild_id: u32, favor: u32) {
        self.db
            .exec(&format!(
                "UPDATE {} SET favor = {favor} WHERE id = {guild_id}",
                self.db.t("guilds")
            ))
            .await;
    }

    async fn guild_update_time_remaining(&self, guild_id: u32, t: u32) {
        self.db
            .exec(&format!(
                "UPDATE {} SET `time_remaining` = '{t}' WHERE `guild_id` = {guild_id}",
                self.db.t("guild_tributes")
            ))
            .await;
    }

    /// WorldGuildManager::Process: the per-guild tribute timers
    pub async fn guilds_process(&mut self) {
        let tt = self.rules.i("Guild:TributeTime") as u32;
        let refresh = (self.rules.i("Guild:TributeTimeRefreshInterval") / 1000).max(1) as u32;
        let ids: Vec<u32> = self.guilds.guilds.keys().copied().collect();
        for id in ids {
            let cost = self.guild_tribute_cost(id);
            let Some(g) = self.guilds.guilds.get_mut(&id) else {
                continue;
            };
            let t = &mut g.tribute;
            if t.enabled == 0 {
                continue;
            }
            let timer_on = t.timer.as_ref().is_some_and(|x| x.enabled());
            if !timer_on {
                t.timer = Some(Timer::new(t.time_remaining));
                continue;
            }
            let timer = t.timer.as_mut().expect("timer set above");
            if timer.check() {
                t.favor = t.favor.wrapping_sub(cost);
                t.time_remaining = tt;
                timer.start(tt);
                let (favor, left) = (t.favor, timer.remaining());
                self.guild_update_favor(id, favor).await;
                self.guild_update_time_remaining(id, tt).await;
                self.send_guild_tribute_favor_timer(id, favor, left);
                continue;
            }
            let rem = timer.remaining();
            if t.send_timer && (rem / 1000) % refresh == 0 {
                t.send_timer = false;
                t.time_remaining = rem;
                let favor = t.favor;
                self.send_guild_tribute_favor_timer(id, favor, rem);
                self.guild_update_time_remaining(id, rem).await;
            } else if !t.send_timer && (rem / 1000) % refresh > 0 {
                t.send_timer = true;
            }
        }
    }

    /// WorldGuildManager::ProcessZonePacket
    pub async fn guild_zone_packet(&mut self, op: u16, p: &[u8]) {
        let gid = |p: &[u8]| {
            p.get(..4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match op {
            ops::RefreshGuild => {
                if p.len() != size::<ServerGuildRefresh_Struct>() {
                    return;
                }
                let id = gid(p);
                if !self.guild_refresh(id, true).await {
                    // BaseGuildManager::RefreshGuild: load it fresh
                    self.guild_refresh(id, false).await;
                }
                self.zones_send_booted(op, p);
            }
            ops::GuildCharRefresh => {
                let s: ServerGuildCharRefresh_Struct = read_padded(p);
                self.guild_refresh(s.guild_id, true).await;
                for c in self.cles.iter_mut().filter(|c| c.char_id == s.char_id) {
                    c.guild_id = s.guild_id;
                }
                self.zones_send_with_guild(s.guild_id, op, p);
            }
            ops::DeleteGuild => {
                if p.len() != size::<ServerGuildID_Struct>() {
                    return;
                }
                self.guilds.guilds.remove(&gid(p));
                self.zones_send_all(op, p);
            }
            ops::GuildMemberUpdate => {
                if p.len() != size::<ServerGuildMemberUpdate_Struct>() {
                    return;
                }
                let id = gid(p);
                self.guild_refresh(id, true).await;
                self.zones_send_with_guild(id, op, p);
            }
            ops::GuildPermissionUpdate => {
                if p.len() != size::<ServerGuildPermissionUpdate_Struct>() {
                    return;
                }
                let id = gid(p);
                if !self.guilds.guilds.contains_key(&id) {
                    self.guilds_load().await;
                }
                // shortcut: world keeps no permission table (only zones read it); relay only
                if self.guilds.guilds.contains_key(&id) {
                    self.zones_send_with_guild(id, op, p);
                } else {
                    eq_log::error!(
                        "[guilds] ServerOP_GuildPermissionUpdate for guild [{id}] but guild could not be found."
                    );
                }
            }
            ops::GuildRankNameChange => {
                if p.len() != size::<ServerGuildRankNameChange>() {
                    return;
                }
                let id = gid(p);
                if !self.guilds.guilds.contains_key(&id) {
                    self.guilds_load().await;
                }
                // shortcut: rank names are not kept in world (nothing in world reads them)
                if self.guilds.guilds.contains_key(&id) {
                    self.zones_send_with_guild(id, op, p);
                } else {
                    eq_log::error!(
                        "[guilds] ServerOP_GuildRankNameChange for guild [{id}] but could not find guild."
                    );
                }
            }
            ops::GuildRankUpdate
            | ops::GuildMemberLevelUpdate
            | ops::GuildMemberPublicNote
            | ops::GuildChannel
            | ops::GuildURL
            | ops::GuildMembersList => self.zones_send_with_guild(gid(p), op, p),
            ops::GuildMemberRemove => {
                // the zones first: with RealTimeCalculateGuilds they are picked by the members' guild ids
                self.zones_send_with_guild(gid(p), op, p);
                if p.len() == size::<ServerOP_GuildMessage_Struct>() {
                    let s: ServerOP_GuildMessage_Struct = read_padded(p);
                    let name = crate::pod::cstr(&s.player_name);
                    if let Some(c) = self.find_character(&name)
                        && let Some(c) = self.cle_mut(c)
                    {
                        c.guild_id = 0;
                    }
                }
            }
            ops::GuildMemberAdd => {
                let id = gid(p);
                if !self.guilds.guilds.contains_key(&id) {
                    self.guild_refresh(id, false).await;
                }
                if p.len() == size::<ServerOP_GuildMessage_Struct>() {
                    let s: ServerOP_GuildMessage_Struct = read_padded(p);
                    let name = crate::pod::cstr(&s.player_name);
                    let mut sid = None;
                    if let Some(c) = self.find_character(&name)
                        && let Some(c) = self.cle_mut(c)
                    {
                        c.guild_id = id;
                        sid = c.server;
                    }
                    if let Some(s) = sid {
                        self.guild_zone_server_ids.entry(id).or_default().insert(s);
                    }
                }
                self.zones_send_with_guild(id, op, p);
            }
            ops::GuildSendGuildList => self.zones_send_booted(op, p),
            _ => {}
        }
    }

    /// The ServerOP_GuildTribute* cases of ZoneServer::HandleMessage
    pub async fn guild_tribute_packet(&mut self, op: u16, p: &[u8]) {
        let tt = self.rules.i("Guild:TributeTime") as u32;
        match op {
            ops::GuildTributeUpdate => {
                let d: GuildTributeUpdate = read_padded(p);
                let Some(g) = self.guilds.guilds.get_mut(&{ d.guild_id }) else {
                    return;
                };
                let t = &mut g.tribute;
                t.enabled = 0;
                t.id_1 = d.tribute_id_1;
                t.id_2 = d.tribute_id_2;
                t.id_1_tier = d.tribute_id_1_tier;
                t.id_2_tier = d.tribute_id_2_tier;
                t.time_remaining = tt;
                if let Some(x) = t.timer.as_mut() {
                    x.disable();
                }
                self.zones_send_with_guild(d.guild_id, op, p);
            }
            ops::GuildTributeActivate => {
                let mut d: GuildTributeUpdate = read_padded(p);
                let cost = self.guild_tribute_cost(d.guild_id);
                let Some(g) = self.guilds.guilds.get_mut(&{ d.guild_id }) else {
                    return;
                };
                let t = &mut g.tribute;
                t.enabled = d.enabled;
                if t.enabled != 0 {
                    d.enabled = 1;
                    if t.time_remaining == tt {
                        t.favor = t.favor.wrapping_sub(cost);
                        d.favor = t.favor;
                    }
                    d.time_remaining = t.time_remaining;
                    let mut x = Timer::new(t.time_remaining);
                    x.start(t.time_remaining);
                    t.timer = Some(x);
                    eq_log::info!("[guilds] Guild Tribute Timer Started.");
                } else {
                    if let Some(x) = t.timer.as_ref().filter(|x| x.enabled()) {
                        t.time_remaining = x.remaining();
                    }
                    d.enabled = 0;
                    d.favor = t.favor;
                    d.time_remaining = t.time_remaining;
                    if let Some(x) = t.timer.as_mut() {
                        x.disable();
                    }
                    eq_log::info!(
                        "[guilds] Guild Tribute Timer Stopped with {} ms remaining.",
                        { d.time_remaining }
                    );
                }
                d.tribute_id_1 = t.id_1;
                d.tribute_id_2 = t.id_2;
                d.tribute_id_1_tier = t.id_1_tier;
                d.tribute_id_2_tier = t.id_2_tier;
                let gid = d.guild_id;
                self.db
                    .exec(&format!(
                        "UPDATE {} SET `enabled` = '{}' WHERE `guild_id` = {gid}",
                        self.db.t("guild_tributes"),
                        { d.enabled }
                    ))
                    .await;
                self.guild_update_favor(gid, d.favor).await;
                self.guild_update_time_remaining(gid, d.time_remaining)
                    .await;
                let mut out = p.to_vec();
                let b = to_vec(&d);
                let n = out.len().min(b.len());
                out[..n].copy_from_slice(&b[..n]);
                self.zones_send_with_guild(gid, op, &out);
            }
            ops::GuildTributeOptInToggle => {
                let i: GuildTributeMemberToggle = read_padded(p);
                let on = i.tribute_toggle != 0;
                let name = crate::pod::cstr(&i.player_name);
                if let Some(c) = self.find_character(&name)
                    && let Some(c) = self.cle_mut(c)
                {
                    c.guild_tribute_opt_in = on;
                }
                if let Some(c) = self.find_cle_by_character_id(i.char_id)
                    && let Some(c) = self.cle_mut(c)
                {
                    c.guild_tribute_opt_in = on;
                }
                if self.guilds.guilds.contains_key(&{ i.guild_id }) {
                    // GetCharInfo: total_tribute / last_tribute of the member
                    let rows = self
                        .db
                        .rows(&format!(
                            "SELECT g.`total_tribute`, g.`last_tribute` FROM `{}` AS c LEFT JOIN `{}` AS g ON c.`id` = g.`char_id` WHERE c.id={} AND c.deleted_at IS NULL",
                            self.db.t("character_data"),
                            self.db.t("guild_members"),
                            i.char_id as i32
                        ))
                        .await;
                    let (total, last) = rows
                        .first()
                        .map_or((0, 0), |r| (Cells(r).u32(0, 0), Cells(r).u32(1, 0)));
                    let mut d: GuildTributeMemberToggle = zeroed();
                    d.char_id = i.char_id;
                    d.command = i.command;
                    d.tribute_toggle = i.tribute_toggle;
                    d.no_donations = total;
                    d.member_last_donated = last;
                    d.guild_id = i.guild_id;
                    d.time_remaining = i.time_remaining;
                    set_cstr(&mut d.player_name, &name);
                    self.zones_send_with_guild(i.guild_id, op, &to_vec(&d));
                }
            }
            ops::RequestGuildActiveTributes => {
                let i: GuildTributeUpdate = read_padded(p);
                if !self.guilds.guilds.contains_key(&{ i.guild_id }) {
                    return;
                }
                let left = self.guild_tribute_time_remaining(i.guild_id);
                let Some(g) = self.guilds.guilds.get(&{ i.guild_id }) else {
                    return;
                };
                let t = &g.tribute;
                let mut o: GuildTributeUpdate = zeroed();
                o.guild_id = i.guild_id;
                o.enabled = t.enabled;
                o.favor = t.favor;
                o.tribute_id_1 = t.id_1;
                o.tribute_id_2 = t.id_2;
                o.tribute_id_1_tier = t.id_1_tier;
                o.tribute_id_2_tier = t.id_2_tier;
                o.time_remaining = left;
                self.zones_send_with_guild(i.guild_id, op, &to_vec(&o));
            }
            ops::RequestGuildFavorAndTimer => {
                let i: GuildTributeUpdate = read_padded(p);
                if !self.guilds.guilds.contains_key(&{ i.guild_id }) {
                    return;
                }
                let left = self.guild_tribute_time_remaining(i.guild_id);
                let favor = self
                    .guilds
                    .guilds
                    .get(&{ i.guild_id })
                    .map_or(0, |g| g.tribute.favor);
                let mut o: GuildTributeFavorTimer_Struct = zeroed();
                o.guild_id = i.guild_id;
                o.guild_favor = favor;
                o.tribute_timer = left;
                self.zones_send_with_guild(i.guild_id, op, &to_vec(&o));
            }
            ops::GuildTributeUpdateDonations => {
                let i: GuildTributeUpdate = read_padded(p);
                let Some(g) = self.guilds.guilds.get_mut(&{ i.guild_id }) else {
                    return;
                };
                g.tribute.favor = i.favor;
                let favor = g.tribute.favor;
                let left = self.guild_tribute_time_remaining(i.guild_id);
                self.send_guild_tribute_favor_timer(i.guild_id, favor, left);
                let mut o: GuildTributeUpdate = zeroed();
                o.guild_id = i.guild_id;
                o.member_favor = i.member_favor;
                o.member_enabled = (i.member_enabled != 0) as u32;
                o.member_time = i.member_time;
                o.player_name = i.player_name;
                self.zones_send_with_guild(i.guild_id, op, &to_vec(&o));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guild_list_is_cereal_binary() {
        let mut g = Guilds::default();
        g.guilds.insert(
            3,
            GuildInfo {
                name: b"Ab".to_vec(),
                ..Default::default()
            },
        );
        let b = g.make_guild_list();
        assert_eq!(b.len(), 64 + 4 + 4 + 8 + 4 + 8 + 2);
        assert_eq!(&b[64..68], &1u32.to_le_bytes());
        assert_eq!(&b[68..72], &3u32.to_le_bytes()); // "Ab" + NUL
        assert_eq!(&b[72..80], &1u64.to_le_bytes());
        assert_eq!(&b[80..84], &3u32.to_le_bytes());
        assert_eq!(&b[84..92], &2u64.to_le_bytes());
        assert_eq!(&b[92..], b"Ab");
    }

    /// With `World:RealTimeCalculateGuilds` the zones are picked from the members' guild ids: the removed
    /// member's zone is picked before its id is cleared.
    #[tokio::test]
    async fn the_removed_members_zone_is_told() {
        let mut w = crate::adventure::tests::world();
        w.rules.set("World:RealTimeCalculateGuilds", "true", false);
        let mut rx = crate::adventure::tests::add_zone(&mut w, 1, 22, 0);
        let mut c = crate::cle::Cle::blank(1);
        c.name = b"Gone".to_vec();
        c.guild_id = 5;
        c.online = crate::cle::Status::InZone;
        c.server = Some(1);
        w.cles.push(c);
        let mut m: ServerOP_GuildMessage_Struct = crate::pod::zeroed();
        m.guild_id = 5;
        for (d, b) in m.player_name.iter_mut().zip(b"Gone") {
            *d = *b as _;
        }
        w.guild_zone_packet(ops::GuildMemberRemove, crate::pod::bytes(&m))
            .await;
        assert!(rx.try_recv().is_ok());
    }
}
