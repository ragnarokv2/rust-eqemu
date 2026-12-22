//! Looking for group, looking for players and looking for guild: client_packet.cpp `Handle_OP_LFGCommand`,
//! `LFGGetMatchesRequest`, `LFPCommand`, `LFPGetMatchesRequest`, `LFGuild`, worldserver.cpp `UpdateLFP`,
//! `StopLFP`, `HandleLFGMatches`, `HandleLFPMatches` and client_process.cpp `HandleLFGuildResponse` -
//! upstream 1d9cb5c.
//!
//! The lists live in world (`lfp.rs`, the who list for LFG) and in queryserv (LFGuild); the zone relays the
//! client's request and turns the answer into the window's packet. Every size is checked on the way in and
//! every length on the way out, so a short or hostile packet changes nothing.
//!
//! `Client::UpdateLFP` (client.cpp) tells world the group again when a member joins (in the zone or from
//! another), a member in another zone leaves, or the group is disbanded; a camp withdraws the post. The
//! C++ also calls it at zone-in, where it never runs: its LFP flag is false until the client sets it in that
//! zone (the quirk kept at the zone entry reads).

use eq_db_repos::tables::character_data::CharacterData;
use eq_rof2::ops::*;

use crate::Server;
use crate::db::ok;
use crate::inventory::chat_color;

/// `ServerOP_LFGMatches`, `ServerOP_LFPUpdate`, `ServerOP_LFPMatches`, `ServerOP_QueryServGeneric`
pub const OP_LFG_MATCHES: u16 = 0x0212;
pub const OP_LFP_UPDATE: u16 = 0x0213;
pub const OP_LFP_MATCHES: u16 = 0x0214;
pub const OP_QUERY_SERV_GENERIC: u16 = 0x4002;
/// `ServerOP_LFGuildUpdate`
pub const OP_LFGUILD_UPDATE: u16 = 0x0017;
/// `LFPOff`, `LFPOn`
const LFP_OFF: u8 = 0;
/// `LFPMemberUpdate`: the members again, the filters as world has them (never sent by a client)
const LFP_MEMBER_UPDATE: u8 = 255;
const MAX_GROUP_MEMBERS: usize = 6;
/// GroupLFPMemberEntry: Name[64], Class, Level, Zone, GuildID
const LFP_MEMBER: usize = 72;
/// `QSG_LFGuild` and its sub types
const QSG_LFGUILD: u32 = 0;
const QSG_PLAYER_MATCHES: u32 = 0;
const QSG_UPDATE_PLAYER_INFO: u32 = 1;
const QSG_REQUEST_PLAYER_INFO: u32 = 2;
const QSG_UPDATE_GUILD_INFO: u32 = 3;
const QSG_GUILD_MATCHES: u32 = 4;
const QSG_REQUEST_GUILD_INFO: u32 = 5;
/// sizes of the structs the client sends
const LFG_SIZE: usize = 80;
const LFP_SIZE: usize = 84;
const LFG_MATCHES_REQUEST: usize = 16;
const LFP_MATCHES_REQUEST: usize = 12;

fn le(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn le16(d: &[u8], at: usize) -> u16 {
    d.get(at..at + 2)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn cstr(d: &[u8]) -> Vec<u8> {
    d.iter().take_while(|c| **c != 0).copied().collect()
}

/// A ServerLFPUpdate_Struct of `leader` (LeaderID, Action, MatchFilter, FromLevel, ToLevel, Classes,
/// Comments[64], Members[6]) with six empty members: no class, no level, no zone, no guild.
fn lfp_blank(leader: u32, action: u8) -> Vec<u8> {
    let mut p = vec![0u8; 82 + MAX_GROUP_MEMBERS * LFP_MEMBER];
    p[0..4].copy_from_slice(&leader.to_le_bytes());
    p[4] = action;
    for m in 0..MAX_GROUP_MEMBERS {
        let at = 82 + m * LFP_MEMBER;
        p[at + 70..at + 72].copy_from_slice(&0xFFFFu16.to_le_bytes());
    }
    p
}

fn put(buf: &mut [u8], at: usize, s: &[u8], max: usize) {
    let n = s.len().min(max - 1);
    buf[at..at + n].copy_from_slice(&s[..n]);
}

/// A ServerPacket's WriteUInt32 / WriteString
#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn string(&mut self, s: &[u8]) {
        self.0.extend_from_slice(s);
        self.0.push(0);
    }
}

/// A ServerPacket's ReadUInt32 / ReadString (an overrun reads zeros and an empty string)
struct R<'a> {
    d: &'a [u8],
    at: usize,
}

impl R<'_> {
    fn u32(&mut self) -> u32 {
        let v = le(self.d, self.at);
        self.at = (self.at + 4).min(self.d.len());
        v
    }
    fn string(&mut self) -> Vec<u8> {
        let rest = self.d.get(self.at..).unwrap_or(&[]);
        let s = cstr(rest);
        self.at = (self.at + s.len() + 1).min(self.d.len());
        s
    }
}

/// An LFGuild_GuildToggle_Struct (616) with Command 1 and no Name; `v` is FromLevel, ToLevel, Classes, AACount,
/// TimeZone, Toggle, TimePosted
fn guild_toggle_packet(comments: &[u8], v: [u32; 7]) -> Vec<u8> {
    let mut p = vec![0u8; 616];
    p[0..4].copy_from_slice(&1u32.to_le_bytes());
    put(&mut p, 12, comments, 256);
    for (at, v) in [524, 528, 532, 536, 540, 548]
        .into_iter()
        .zip([v[0], v[1], v[2], v[3], v[4], v[6]])
    {
        p[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    p[544] = v[5] as u8;
    p
}

impl Server {
    /// `SendLFGuildStatus` and, in a guild, `SendGuildLFGuildStatus` at zone-in (`Guild:EnableLFGuild`)
    pub(crate) fn send_lfguild_status(&mut self, id: u16) {
        if !self.rules.b("Guild:EnableLFGuild") {
            return;
        }
        let guild = self.entity.clients.get(&id).and_then(|c| {
            c.is_in_a_guild()
                .then(|| self.guilds.get_guild_name(c.guild_id).unwrap_or_default())
        });
        if let Some(g) = guild {
            let g = g.to_string();
            self.qs_lfguild(id, |w| {
                w.u32(QSG_REQUEST_GUILD_INFO);
                w.string(g.as_bytes());
            });
        }
        self.qs_lfguild(id, |w| w.u32(QSG_REQUEST_PLAYER_INFO));
    }

    /// `ServerOP_LFGuildUpdate` (queryserv by way of world): the guild's own window learns its listing
    pub(crate) fn world_lfguild_update(&mut self, d: &[u8]) {
        let mut r = R { d, at: 0 };
        let (name, comments) = (r.string(), r.string());
        let v = [
            r.u32(),
            r.u32(),
            r.u32(),
            r.u32(),
            r.u32(),
            r.u32(),
            r.u32(),
        ];
        // from, to, classes, aa, tz, posted, toggle -> the struct's order
        let p = guild_toggle_packet(&comments, [v[0], v[1], v[2], v[3], v[4], v[6], v[5]]);
        let Some(gid) = self
            .guilds
            .get_guild_id_by_name(&String::from_utf8_lossy(&name))
        else {
            return;
        };
        for c in self.entity.clients.values_mut() {
            if c.guild_id == gid {
                c.queue(OP_LFGuild, p.clone());
            }
        }
    }

    /// `Database::SetLFG`, `Database::SetLFP`
    pub(crate) async fn set_lfg_flag(&mut self, cid: u32, lfg: Option<bool>, lfp: Option<bool>) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let repo = db.repo::<CharacterData>();
            let rows = repo.get_where(&mut c, &format!("`id` = {cid}")).await?;
            let Some(mut e) = rows.into_iter().next() else {
                return Ok(0);
            };
            if let Some(v) = lfg {
                e.lfg = u8::from(v);
            }
            if let Some(v) = lfp {
                e.lfp = u8::from(v);
            }
            repo.update_one(&mut c, &e).await
        }
        .await;
        ok(r, "SetLFG");
    }

    /// `Handle_OP_LFGCommand`: LFG_Struct {unknown, value, MatchFilter, unknown, FromLevel, ToLevel, Comments[64]}
    pub(crate) async fn handle_lfg_command(&mut self, id: u16, d: &[u8]) {
        if d.len() != LFG_SIZE {
            crate::log!(
                Error,
                "Wrong size on OP_LFGCommand. Got: {}, Expected: {LFG_SIZE}",
                d.len()
            );
            return;
        }
        let value = d[4];
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        match value {
            0 => {
                if c.lfg {
                    c.lfg = false;
                    c.lfg_comments.clear();
                    self.set_lfg_flag(cid, Some(false), None).await;
                }
            }
            1 => {
                let was = c.lfg;
                c.lfg = true;
                c.lfg_match_filter = d[5];
                c.lfg_from_level = le(d, 8) as u8;
                c.lfg_to_level = le(d, 12) as u8;
                let mut comments = cstr(&d[16..80]);
                comments.truncate(63);
                c.lfg_comments = comments;
                if !was {
                    self.set_lfg_flag(cid, Some(true), None).await;
                }
            }
            other => {
                c.message(
                    chat_color::RED,
                    &format!("Error: unknown LFG value {other}"),
                );
            }
        }
        self.client_update_who(id, 0);
        // the others in the zone see the flag
        let lfg = self.entity.clients.get(&id).is_some_and(|c| c.lfg);
        let mut p = u32::from(id).to_le_bytes().to_vec();
        p.extend([u8::from(lfg), 0, 0, 0]);
        self.entity
            .queue_clients(Some(id), true, OP_LFGAppearance, &p);
    }

    /// `Handle_OP_LFGGetMatchesRequest`: {unknown, FromLevel, ToLevel, Classes}, asked of world
    pub(crate) fn handle_lfg_get_matches_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != LFG_MATCHES_REQUEST {
            crate::log!(
                Error,
                "Wrong size: OP_LFGGetMatchesRequest, size=[{}], expected [{LFG_MATCHES_REQUEST}]",
                d.len()
            );
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Error: World server disconnected");
            }
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // ServerLFGMatchesRequest_Struct {FromID, QuerierLevel, FromName[64], FromLevel, ToLevel, Classes}
        let mut p = vec![0u8; 75];
        p[0..4].copy_from_slice(&u32::from(id).to_le_bytes());
        p[4] = c.level;
        put(&mut p, 5, &c.name, 64);
        p[69] = le(d, 4) as u8;
        p[70] = le(d, 8) as u8;
        p[71..75].copy_from_slice(&le(d, 12).to_le_bytes());
        self.world.send(OP_LFG_MATCHES, &p);
    }

    /// `Handle_OP_LFPCommand`: LFP_Struct {unknown, Action, MatchFilter, unknown, FromLevel, ToLevel, Classes,
    /// Comments[64]}; only a group's leader (or a player alone) may list a group
    pub(crate) async fn handle_lfp_command(&mut self, id: u16, d: &[u8]) {
        if d.len() != LFP_SIZE {
            crate::log!(
                Error,
                "Wrong size: OP_LFPCommand, size=[{}], expected [{LFP_SIZE}]",
                d.len()
            );
            return;
        }
        let action = d[4];
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        let on = action != LFP_OFF;
        c.lfp = on;
        let who = (c.name.clone(), c.class_, c.level, c.guild_id);
        self.set_lfg_flag(cid, None, Some(on)).await;
        if !on {
            self.world.send(OP_LFP_UPDATE, &lfp_blank(cid, LFP_OFF));
            return;
        }
        let mut p = lfp_blank(cid, action);
        p[5] = d[5];
        p[6..10].copy_from_slice(&le(d, 8).to_le_bytes());
        p[10..14].copy_from_slice(&le(d, 12).to_le_bytes());
        p[14..18].copy_from_slice(&le(d, 16).to_le_bytes());
        put(&mut p, 18, &cstr(&d[20..84]), 64);
        // the client does not list a group it does not lead
        if !self.lfp_members(&mut p, &who) {
            crate::log!(
                Error,
                "Client sent LFP on for character [{}] who is grouped but not leader",
                String::from_utf8_lossy(&crate::npc::remove_numbers(&who.0))
            );
            return;
        }
        self.world.send(OP_LFP_UPDATE, &p);
    }

    /// The members of an LFP update: the player (name, class, level, guild) in slot 0, the others of the
    /// group by name only (world knows the rest). False when the player is in a group and does not lead it.
    fn lfp_members(&self, p: &mut [u8], who: &(Vec<u8>, u8, u8, u32)) -> bool {
        let (name, class, level, guild) = (&who.0, who.1, who.2, who.3);
        let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let me = crate::npc::remove_numbers(name);
        put(p, 82, &me, 64);
        p[82 + 64..82 + 66].copy_from_slice(&u16::from(class).to_le_bytes());
        p[82 + 66..82 + 68].copy_from_slice(&u16::from(level).to_le_bytes());
        p[82 + 68..82 + 70].copy_from_slice(&(zone as u16).to_le_bytes());
        p[82 + 70..82 + 72].copy_from_slice(&(guild as u16).to_le_bytes());
        let name_s = String::from_utf8_lossy(&me).to_string();
        if let Some(g) = self.groups.get_group_by_client_name(&name_s) {
            if !g.leader_name.eq_ignore_ascii_case(&name_s) {
                return false;
            }
            let others = g
                .members
                .iter()
                .filter(|m| !m.name.eq_ignore_ascii_case(&name_s));
            for (i, m) in others.take(MAX_GROUP_MEMBERS - 1).enumerate() {
                put(p, 82 + (i + 1) * LFP_MEMBER, m.name.as_bytes(), 64);
            }
        }
        true
    }

    /// `Client::UpdateLFP`: world is told the group again of a player who is looking for players (a member
    /// joined or left, the group is gone). A player who is in a group and does not lead it stops looking.
    pub(crate) async fn update_lfp(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.lfp {
            return;
        }
        let cid = c.character_id;
        let who = (c.name.clone(), c.class_, c.level, c.guild_id);
        let mut p = lfp_blank(cid, LFP_MEMBER_UPDATE);
        if !self.lfp_members(&mut p, &who) {
            self.set_lfg_flag(cid, None, Some(false)).await;
            self.world.send(OP_LFP_UPDATE, &lfp_blank(cid, LFP_OFF));
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.lfp = false;
            }
            return;
        }
        self.world.send(OP_LFP_UPDATE, &p);
    }

    /// `WorldServer::StopLFP` for a player who is looking for players (Handle_OP_Camp): world drops the
    /// entry. The player's flag stays, as in the C++.
    pub(crate) fn stop_lfp(&mut self, id: u16) {
        if let Some(c) = self.entity.clients.get(&id)
            && c.lfp
        {
            let cid = c.character_id;
            self.world.send(OP_LFP_UPDATE, &lfp_blank(cid, LFP_OFF));
        }
    }

    /// `Handle_OP_LFPGetMatchesRequest`: {unknown, FromLevel, ToLevel}
    pub(crate) fn handle_lfp_get_matches_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != LFP_MATCHES_REQUEST {
            crate::log!(
                Error,
                "Wrong size: OP_LFPGetMatchesRequest, size=[{}], expected [{LFP_MATCHES_REQUEST}]",
                d.len()
            );
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Error: World server disconnected");
            }
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // ServerLFPMatchesRequest_Struct {FromID, FromLevel, ToLevel, QuerierClass, QuerierLevel, FromName[64]}
        let mut p = vec![0u8; 72];
        p[0..4].copy_from_slice(&u32::from(id).to_le_bytes());
        p[4] = le(d, 4) as u8;
        p[5] = le(d, 8) as u8;
        p[6] = c.class_;
        p[7] = c.level;
        put(&mut p, 8, &c.name, 64);
        self.world.send(OP_LFP_MATCHES, &p);
    }

    /// `WorldServer::HandleLFGMatches`: {EntityID, entries of Name[64], Level, Class, Zone, GuildID, Anon,
    /// Comments[64]} become the window's list
    pub(crate) fn world_lfg_matches(&mut self, d: &[u8]) {
        const ENTRY: usize = 64 + 1 + 1 + 2 + 2 + 2 + 64;
        if d.len() < 4 {
            return;
        }
        let entries = (d.len() - 4) / ENTRY;
        let id = le(d, 0) as u16;
        let mut p = 0x74af_u32.to_le_bytes().to_vec();
        for i in 0..entries {
            let e = &d[4 + i * ENTRY..4 + (i + 1) * ENTRY];
            p.extend(cstr(&e[72..136]));
            p.push(0);
            p.extend(cstr(&e[..64]));
            p.push(0);
            p.extend((u16::from(e[65])).to_le_bytes()); // Class_
            p.extend((u16::from(e[64])).to_le_bytes()); // Level
            p.extend(le16(e, 66).to_le_bytes()); // Zone
            p.extend(le16(e, 68).to_le_bytes()); // GuildID
            p.extend(le16(e, 70).to_le_bytes()); // Anon
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_LFGGetMatchesResponse, p);
        }
    }

    /// `WorldServer::HandleLFPMatches`: {EntityID, entries of FromLevel, ToLevel, Classes, Members[6],
    /// Comments[64]}
    pub(crate) fn world_lfp_matches(&mut self, d: &[u8]) {
        const ENTRY: usize = 12 + MAX_GROUP_MEMBERS * LFP_MEMBER + 64;
        if d.len() < 4 {
            return;
        }
        let entries = (d.len() - 4) / ENTRY;
        let id = le(d, 0) as u16;
        let mut p = 0x74af_u32.to_le_bytes().to_vec();
        for i in 0..entries {
            let e = &d[4 + i * ENTRY..4 + (i + 1) * ENTRY];
            let members: Vec<&[u8]> = (0..MAX_GROUP_MEMBERS)
                .map(|m| &e[12 + m * LFP_MEMBER..12 + (m + 1) * LFP_MEMBER])
                .filter(|m| m[0] != 0)
                .collect();
            p.extend(cstr(&e[12 + MAX_GROUP_MEMBERS * LFP_MEMBER..]));
            p.push(0);
            p.extend((le(e, 0) as u16).to_le_bytes());
            p.extend((le(e, 4) as u16).to_le_bytes());
            p.extend(le(e, 8).to_le_bytes());
            p.extend((members.len() as u16).to_le_bytes());
            for m in members {
                p.extend(cstr(&m[..64]));
                p.push(0);
                for at in [64, 66, 68, 70] {
                    p.extend(le16(m, at).to_le_bytes());
                }
            }
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_LFPGetMatchesResponse, p);
        }
    }

    // ---- looking for a guild (through queryserv) ----

    fn qs_lfguild(&mut self, id: u16, build: impl FnOnce(&mut W)) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (zone, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let mut w = W::default();
        w.u32(zone);
        w.u32(instance);
        w.string(&c.name);
        w.u32(QSG_LFGUILD);
        build(&mut w);
        self.world.send(OP_QUERY_SERV_GENERIC, &w.0);
    }

    /// `Handle_OP_LFGuild`: the command in the first word
    pub(crate) fn handle_lfguild(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let class = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| u32::from(c.class_));
        let level = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| u32::from(c.level));
        let guild_id = self.entity.clients.get(&id).map_or(0, |c| c.guild_id);
        match le(d, 0) {
            // LFGuild_PlayerToggle_Struct (624): Comment[256] at 72, TimeZone at 596, Toggle at 600
            0 => {
                if d.len() != 624 {
                    return;
                }
                let comment = cstr(&d[72..328]);
                if comment.len() >= 256 {
                    return;
                }
                let (tz, toggle) = (le(d, 596), u32::from(d[600]));
                self.qs_lfguild(id, |w| {
                    w.u32(QSG_UPDATE_PLAYER_INFO);
                    w.u32(class);
                    w.u32(level);
                    w.u32(0); // GetSpentAA: not tracked here
                    w.string(&comment);
                    w.u32(toggle);
                    w.u32(tz);
                });
            }
            // LFGuild_GuildToggle_Struct (616): Comment[256] at 12, FromLevel 524, ToLevel 528, Classes 532,
            // AACount 536, TimeZone 540, Toggle 544
            1 => {
                if d.len() != 616 {
                    return;
                }
                let comment = cstr(&d[12..268]);
                let guild = self
                    .guilds
                    .get_guild_name(guild_id)
                    .unwrap_or_default()
                    .to_string();
                let f = |at: usize| le(d, at);
                let (from, to, classes, aa, tz, toggle) =
                    (f(524), f(528), f(532), f(536), f(540), u32::from(d[544]));
                self.qs_lfguild(id, |w| {
                    w.u32(QSG_UPDATE_GUILD_INFO);
                    w.string(guild.as_bytes());
                    w.string(&comment);
                    w.u32(from);
                    w.u32(to);
                    w.u32(classes);
                    w.u32(aa);
                    w.u32(toggle);
                    w.u32(tz);
                });
            }
            // LFGuild_SearchPlayer_Struct (28): Command, Unknown04, FromLevel, ToLevel, MinAA, TimeZone, Classes
            3 => {
                if d.len() != 28 {
                    return;
                }
                self.qs_lfguild(id, |w| {
                    w.u32(QSG_PLAYER_MATCHES);
                    for at in [8, 12, 16, 20, 24] {
                        w.u32(le(d, at));
                    }
                });
            }
            // LFGuild_SearchGuild_Struct (24): Command, Unknown04, Level, AAPoints, TimeZone, Class
            4 => {
                if d.len() != 24 {
                    return;
                }
                self.qs_lfguild(id, |w| {
                    w.u32(QSG_GUILD_MATCHES);
                    w.u32(le(d, 8));
                    w.u32(le(d, 12));
                    w.u32(le(d, 16));
                    w.u32(le(d, 20));
                });
            }
            _ => {}
        }
    }

    /// `ServerOP_QueryServGeneric` from world: {zone, instance, name, type, ...}; an LFGuild answer is turned
    /// into the window's packet (`HandleLFGuildResponse`)
    pub(crate) fn world_query_serv_generic(&mut self, d: &[u8]) {
        let mut r = R { d, at: 8 };
        let name = r.string();
        if r.u32() != QSG_LFGUILD {
            return;
        }
        let Some(id) = self.entity.by_name(&name) else {
            return;
        };
        let sub = r.u32();
        let out: Option<Vec<u8>> = match sub {
            QSG_PLAYER_MATCHES => {
                let n = r.u32();
                if n as usize > d.len() {
                    return;
                }
                let mut w = W::default();
                w.u32(3);
                w.u32(0xeb63);
                w.u32(n);
                for _ in 0..n {
                    let a = r.string();
                    let b = r.string();
                    let (level, class, aa, tz) = (r.u32(), r.u32(), r.u32(), r.u32());
                    w.string(&a);
                    w.u32(level);
                    w.u32(class);
                    w.u32(aa);
                    w.u32(tz);
                    w.string(&b);
                }
                Some(w.0)
            }
            QSG_REQUEST_PLAYER_INFO => {
                // LFGuild_PlayerToggle_Struct
                let mut p = vec![0u8; 624];
                let comment = r.string();
                put(&mut p, 72, &comment, 256);
                p[596..600].copy_from_slice(&r.u32().to_le_bytes());
                p[608..612].copy_from_slice(&r.u32().to_le_bytes());
                p[600] = r.u32() as u8;
                Some(p)
            }
            QSG_GUILD_MATCHES => {
                let n = r.u32();
                if n as usize > d.len() {
                    return;
                }
                let mut w = W::default();
                w.u32(4);
                w.u32(0xeb63);
                w.u32(n);
                for _ in 0..n {
                    let a = r.string();
                    let tz = r.u32();
                    let b = r.string();
                    w.string(&a);
                    w.u32(tz);
                    w.string(&b);
                }
                Some(w.0)
            }
            QSG_REQUEST_GUILD_INFO => {
                let comments = r.string();
                let (from, to, classes, aa, tz, posted) =
                    (r.u32(), r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
                Some(guild_toggle_packet(
                    &comments,
                    [from, to, classes, aa, tz, 1, posted],
                ))
            }
            _ => None,
        };
        if let (Some(p), Some(c)) = (out, self.cl(id)) {
            c.queue(OP_LFGuild, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::servertalk::LinkEvent;

    type Wire = tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>;

    fn world() -> (Server, Wire, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let mut ids = vec![];
        for (i, name) in ["Seeker", "Watcher"].iter().enumerate() {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = i as u32 + 1;
            c.name = name.as_bytes().to_vec();
            c.client_state = ClientState::Connected;
            c.items.loaded = true;
            c.level = 40;
            c.class_ = 3;
            ids.push(s.entity.add_client(c));
        }
        (s, rx, ids[0], ids[1])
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

    fn lfg(value: u8, from: u32, to: u32, comments: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; LFG_SIZE];
        d[4] = value;
        d[5] = 2;
        d[8..12].copy_from_slice(&from.to_le_bytes());
        d[12..16].copy_from_slice(&to.to_le_bytes());
        d[16..16 + comments.len()].copy_from_slice(comments);
        d
    }

    /// ServerOP_LFGuildUpdate from QueryServ: the members of the guild in the zone get its new post,
    /// nobody else does; a guild this zone does not know and a message that is cut short do no harm.
    #[test]
    fn a_guilds_new_post_reaches_its_members_in_the_zone() {
        let (mut s, _rx, member, other) = world();
        // no zone booted: nobody to tell
        s.world_lfguild_update(b"Night Watch\0x\0");
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.guilds.guilds.insert(
            7,
            crate::guilds::Guild {
                id: 7,
                name: "Night Watch".into(),
                ..Default::default()
            },
        );
        s.cl(member).unwrap().guild_id = 7;
        let msg = |guild: &[u8]| {
            let mut w = W::default();
            w.string(guild);
            w.string(b"raiders wanted");
            for v in [40u32, 65, 0x8002, 100, 3, 1_700_000_000, 1] {
                w.u32(v);
            }
            w.0
        };
        let posts = |s: &mut Server, id: u16| -> Vec<Vec<u8>> {
            let c = s.cl(id).unwrap();
            let got = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_LFGuild)
                .map(|(_, d)| d.clone())
                .collect();
            c.outbox.clear();
            got
        };
        s.world_lfguild_update(&msg(b"night watch"));
        let got = posts(&mut s, member);
        assert_eq!(got.len(), 1);
        let p = &got[0];
        assert_eq!(p.len(), 616);
        assert_eq!(le(p, 0), 1);
        assert_eq!(cstr(&p[12..268]), b"raiders wanted");
        assert_eq!(
            [524, 528, 532, 536, 540, 548].map(|at| le(p, at)),
            [40, 65, 0x8002, 100, 3, 1_700_000_000]
        );
        assert_eq!(p[544], 1);
        assert!(p[552..].iter().all(|b| *b == 0), "no name");
        assert!(posts(&mut s, other).is_empty(), "not to another guild");

        s.world_lfguild_update(&msg(b"No Such Guild"));
        let whole = msg(b"Night Watch");
        for cut in 0..whole.len() {
            s.world_lfguild_update(&whole[..cut]);
        }
        assert!(posts(&mut s, other).is_empty());
        // a cut message names the guild or it does not; what is missing reads as zero
        assert!(posts(&mut s, member).iter().all(|p| p.len() == 616));
    }

    /// LFG on and off: the flag, the filter and the comment are kept for the who list, the others in the zone
    /// are told; a wrong size, an unknown value and a comment with no end do no harm.
    #[tokio::test]
    async fn looking_for_group_is_kept_and_announced() {
        let (mut s, _rx, a, b) = world();
        s.handle_lfg_command(a, &lfg(1, 30, 50, b"fun group")).await;
        let c = s.cl(a).unwrap();
        assert!(c.lfg);
        assert_eq!(
            (c.lfg_from_level, c.lfg_to_level, c.lfg_match_filter),
            (30, 50, 2)
        );
        assert_eq!(c.lfg_comments, b"fun group");
        let who = c.who_struct(0, 1, 0);
        assert_eq!(
            (who.LFG, who.LFGFromLevel, { who.LFGComments }[0]),
            (1, 30, b'f' as i8)
        );
        let told = s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_LFGAppearance)
            .unwrap()
            .1
            .clone();
        assert_eq!((le(&told, 0), told[4]), (u32::from(a), 1));
        assert!(
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .all(|(o, _)| *o != OP_LFGAppearance),
            "not to oneself"
        );
        s.handle_lfg_command(a, &lfg(0, 0, 0, b"")).await;
        assert!(!s.cl(a).unwrap().lfg && s.cl(a).unwrap().lfg_comments.is_empty());
        s.handle_lfg_command(a, &[0u8; 20]).await;
        s.handle_lfg_command(a, &lfg(9, 1, 2, b"")).await;
        assert!(!s.cl(a).unwrap().lfg);
        let mut long = lfg(1, 1, 60, b"");
        long[16..80].fill(b'x');
        s.handle_lfg_command(a, &long).await;
        assert_eq!(s.cl(a).unwrap().lfg_comments.len(), 63);
    }

    /// A match request goes to world with the asker's level and name and the filter; a wrong size does not.
    #[tokio::test]
    async fn a_match_request_goes_to_world() {
        let (mut s, mut rx, a, _) = world();
        let mut d = vec![0u8; 16];
        d[4..8].copy_from_slice(&10u32.to_le_bytes());
        d[8..12].copy_from_slice(&20u32.to_le_bytes());
        d[12..16].copy_from_slice(&0x8u32.to_le_bytes());
        s.handle_lfg_get_matches_request(a, &d);
        let got = sent(&mut rx);
        assert_eq!(got[0].0, OP_LFG_MATCHES);
        let p = &got[0].1;
        assert_eq!(
            (le(p, 0), p[4], p[69], p[70], le(p, 71)),
            (u32::from(a), 40, 10, 20, 8)
        );
        assert_eq!(&p[5..11], b"Seeker");
        s.handle_lfg_get_matches_request(a, &d[..8]);
        let mut e = vec![0u8; 12];
        e[4] = 5;
        e[8] = 9;
        s.handle_lfp_get_matches_request(a, &e);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1);
        let p = &got[0].1;
        assert_eq!(
            (got[0].0, p[4], p[5], p[6], p[7]),
            (OP_LFP_MATCHES, 5, 9, 3, 40)
        );
        s.handle_lfp_get_matches_request(a, &[1, 2, 3]);
        assert!(sent(&mut rx).is_empty());
    }

    fn lfp(action: u8, comments: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; LFP_SIZE];
        d[4] = action;
        d[5] = 1;
        d[8..12].copy_from_slice(&20u32.to_le_bytes());
        d[12..16].copy_from_slice(&60u32.to_le_bytes());
        d[16..20].copy_from_slice(&0xffffu32.to_le_bytes());
        d[20..20 + comments.len()].copy_from_slice(comments);
        d
    }

    /// LFP on lists the player alone, or the leader first and the others by name; off stops it; a member who
    /// is not the leader may not list the group.
    #[tokio::test]
    async fn looking_for_players_lists_the_group_by_its_leader() {
        let (mut s, mut rx, a, _) = world();
        s.handle_lfp_command(a, &lfp(1, b"need healer")).await;
        let got = sent(&mut rx);
        let p = &got[0].1;
        assert_eq!((got[0].0, le(p, 0), p[4]), (OP_LFP_UPDATE, 1, 1));
        assert_eq!(&p[82..88], b"Seeker");
        assert_eq!(le16(p, 82 + 64), 3, "the class");
        assert_eq!(&p[18..29], b"need healer");
        assert_eq!(p[82 + 72], 0);
        assert_eq!(le16(p, 82 + 72 + 70), 0xFFFF);
        let mut g = crate::groups::Group::new(1, "Seeker".into());
        for (i, n) in ["Seeker", "Friend"].iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).into(),
                character_id: i as u32,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        s.handle_lfp_command(a, &lfp(1, b"")).await;
        let p = &sent(&mut rx)[0].1;
        assert_eq!(&p[82 + 72..82 + 78], b"Friend");
        s.handle_lfp_command(a, &lfp(0, b"")).await;
        let p = &sent(&mut rx)[0].1;
        assert_eq!(p[4], 0);
        assert!(!s.cl(a).unwrap().lfp);
        s.groups.groups.get_mut(&1).unwrap().leader_name = "Friend".into();
        s.handle_lfp_command(a, &lfp(1, b"")).await;
        assert!(sent(&mut rx).is_empty());
        s.handle_lfp_command(a, &[0u8; 10]).await;
        assert!(sent(&mut rx).is_empty());
    }

    fn group_of(names: &[&str]) -> crate::groups::Group {
        let mut g = crate::groups::Group::new(1, names[0].into());
        for (i, n) in names.iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        g
    }

    /// Client::UpdateLFP and WorldServer::StopLFP: a player who is looking for players is listed again when
    /// the group changes (the members only, action 255: world keeps the filters), alone when the group is
    /// gone, not at all once another leads the group; a camp withdraws the post. Nothing for a player who
    /// is not looking.
    #[tokio::test]
    async fn a_looking_for_players_post_follows_the_group() {
        let (mut s, mut rx, a, b) = world();
        s.update_lfp(a).await;
        s.stop_lfp(a);
        assert!(sent(&mut rx).is_empty(), "not looking: nothing");
        s.handle_lfp_command(a, &lfp(1, b"need healer")).await;
        sent(&mut rx);
        // a member joined
        s.groups.groups.insert(1, group_of(&["Seeker", "Watcher"]));
        s.update_lfp(a).await;
        let got = sent(&mut rx);
        let p = &got[0].1;
        assert_eq!((got[0].0, le(p, 0), p[4]), (OP_LFP_UPDATE, 1, 255));
        assert_eq!((p[5], le(p, 6), p[18]), (0, 0, 0), "no filters, no comment");
        assert_eq!(&p[82..88], b"Seeker");
        assert_eq!(&p[82 + 72..82 + 79], b"Watcher");
        assert_eq!(le16(p, 82 + 72 + 64), 0, "the others by name only");
        // the member who does not lead is never listed in the leader's place
        s.cl(b).unwrap().lfp = true;
        s.update_lfp(b).await;
        let got = sent(&mut rx);
        assert_eq!((got.len(), le(&got[0].1, 0), got[0].1[4]), (1, 2, 0));
        assert!(!s.cl(b).unwrap().lfp);
        // the group is disbanded: the leader is listed alone
        s.disband_group(1, true).await;
        let got = sent(&mut rx);
        let p = &got
            .iter()
            .find(|(op, _)| *op == OP_LFP_UPDATE)
            .expect("an update at the disband")
            .1;
        assert_eq!((le(p, 0), p[4], p[82 + 72]), (1, 255, 0));
        assert_eq!(&p[82..88], b"Seeker");
        // a camp withdraws the post; the flag stays, as in the C++
        s.handle_camp(a).await;
        let got = sent(&mut rx);
        assert_eq!((got.len(), le(&got[0].1, 0), got[0].1[4]), (1, 1, 0));
        assert!(s.cl(a).unwrap().lfp);
    }

    /// The answers of world become the windows' lists, whatever their length.
    #[tokio::test]
    async fn world_answers_become_the_lists() {
        let (mut s, _rx, a, _) = world();
        let mut d = u32::from(a).to_le_bytes().to_vec();
        let mut e = vec![0u8; 136];
        e[..4].copy_from_slice(b"Ally");
        e[64] = 50;
        e[65] = 7;
        e[66..68].copy_from_slice(&151u16.to_le_bytes());
        e[68..70].copy_from_slice(&0xFFFFu16.to_le_bytes());
        e[72..76].copy_from_slice(b"hi!\0");
        d.extend(&e);
        s.world_lfg_matches(&d);
        let p = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_LFGGetMatchesResponse)
            .unwrap()
            .1
            .clone();
        assert_eq!(le(&p, 0), 0x74af);
        assert_eq!(&p[4..], b"hi!\0Ally\0\x07\0\x32\0\x97\0\xff\xff\0\0");
        let mut torn = d.clone();
        torn.extend(&e[..50]);
        s.world_lfg_matches(&torn);
        s.world_lfg_matches(&[1, 2]);
        s.world_lfg_matches(&999u32.to_le_bytes());
        let mut d = u32::from(a).to_le_bytes().to_vec();
        let mut e = vec![0u8; 12 + 6 * LFP_MEMBER + 64];
        e[0..4].copy_from_slice(&20u32.to_le_bytes());
        e[4..8].copy_from_slice(&60u32.to_le_bytes());
        e[8..12].copy_from_slice(&0xffu32.to_le_bytes());
        e[12..16].copy_from_slice(b"Lead");
        e[12 + LFP_MEMBER..12 + LFP_MEMBER + 3].copy_from_slice(b"Two");
        e[12 + 6 * LFP_MEMBER..12 + 6 * LFP_MEMBER + 5].copy_from_slice(b"need\0");
        d.extend(&e);
        s.world_lfp_matches(&d);
        let p = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_LFPGetMatchesResponse)
            .unwrap()
            .1
            .clone();
        assert_eq!(&p[4..9], b"need\0");
        assert_eq!(le16(&p, 9), 20);
        assert_eq!(le16(&p, 13), 0xff);
        assert_eq!(le16(&p, 17), 2, "two members");
    }

    /// LFGuild: the requests go to queryserv by way of world with the right fields; a wrong size does not;
    /// the answers turn into the window's packets and a garbled one cannot overrun.
    #[tokio::test]
    async fn looking_for_a_guild_goes_through_queryserv() {
        let (mut s, mut rx, a, _) = world();
        let mut find = vec![0u8; 24];
        find[0..4].copy_from_slice(&4u32.to_le_bytes());
        for (i, v) in [30u32, 100, 7, 3].iter().enumerate() {
            find[8 + 4 * i..12 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        s.handle_lfguild(a, &find);
        let got = sent(&mut rx);
        assert_eq!(got[0].0, OP_QUERY_SERV_GENERIC);
        let mut r = R {
            d: &got[0].1,
            at: 8,
        };
        assert_eq!(r.string(), b"Seeker");
        assert_eq!(
            (r.u32(), r.u32(), r.u32(), r.u32(), r.u32(), r.u32()),
            (0, QSG_GUILD_MATCHES, 30, 100, 7, 3)
        );
        let mut people = vec![0u8; 28];
        people[0..4].copy_from_slice(&3u32.to_le_bytes());
        s.handle_lfguild(a, &people);
        assert_eq!(sent(&mut rx).len(), 1);
        for bad in [
            vec![0u8; 3],
            vec![4, 0, 0, 0, 1],
            vec![3, 0, 0, 0, 1, 2],
            vec![0, 0, 0, 0, 0, 0, 0, 0],
            vec![9, 0, 0, 0],
        ] {
            s.handle_lfguild(a, &bad);
        }
        assert!(sent(&mut rx).is_empty());
        let mut w = W::default();
        w.u32(1);
        w.u32(0);
        w.string(b"Seeker");
        w.u32(QSG_LFGUILD);
        w.u32(QSG_GUILD_MATCHES);
        w.u32(2);
        for (n, tz, c) in [("Alpha", 1u32, "hello"), ("Beta", 2, "")] {
            w.string(n.as_bytes());
            w.u32(tz);
            w.string(c.as_bytes());
        }
        s.world_query_serv_generic(&w.0);
        let p = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_LFGuild)
            .unwrap()
            .1
            .clone();
        assert_eq!((le(&p, 0), le(&p, 4), le(&p, 8)), (4, 0xeb63, 2));
        assert_eq!(&p[12..18], b"Alpha\0");
        let mut w = W::default();
        w.u32(1);
        w.u32(0);
        w.string(b"Seeker");
        w.u32(QSG_LFGUILD);
        w.u32(QSG_GUILD_MATCHES);
        w.u32(0x7fff_ffff);
        let before = s.cl(a).unwrap().outbox.len();
        s.world_query_serv_generic(&w.0);
        s.world_query_serv_generic(&[0u8; 4]);
        let mut w2 = W::default();
        w2.u32(1);
        w2.u32(0);
        w2.string(b"Nobody");
        w2.u32(QSG_LFGUILD);
        w2.u32(QSG_GUILD_MATCHES);
        w2.u32(0);
        s.world_query_serv_generic(&w2.0);
        assert_eq!(s.cl(a).unwrap().outbox.len(), before);
    }

    /// Zone-in asks queryserv for the player's and the guild's listing (only with `Guild:EnableLFGuild`), and
    /// `ServerOP_LFGuildUpdate` shows the guild's listing to the members in the zone.
    #[tokio::test]
    async fn lfguild_status_at_zone_in_and_the_update_of_world() {
        let (mut s, mut rx, a, b) = world();
        s.send_lfguild_status(a);
        assert!(sent(&mut rx).is_empty(), "rule off");
        s.rules.set("Guild:EnableLFGuild", "true");
        s.send_lfguild_status(a);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 1, "not in a guild: the player's status only");
        let mut r = R {
            d: &got[0].1,
            at: 8,
        };
        assert_eq!(r.string(), b"Seeker");
        assert_eq!((r.u32(), r.u32()), (QSG_LFGUILD, QSG_REQUEST_PLAYER_INFO));
        s.guilds.guilds.insert(
            3,
            crate::guilds::Guild {
                id: 3,
                name: "Alpha".into(),
                ..Default::default()
            },
        );
        s.cl(a).unwrap().guild_id = 3;
        s.send_lfguild_status(a);
        let got = sent(&mut rx);
        assert_eq!(got.len(), 2, "the guild's status, then the player's");
        let mut r = R {
            d: &got[0].1,
            at: 8,
        };
        assert_eq!(r.string(), b"Seeker");
        assert_eq!((r.u32(), r.u32()), (QSG_LFGUILD, QSG_REQUEST_GUILD_INFO));
        assert_eq!(r.string(), b"Alpha");

        let mut w = W::default();
        w.string(b"Alpha");
        w.string(b"we recruit");
        for v in [10, 60, 0xff, 5, 3, 1234, 1] {
            w.u32(v);
        }
        s.world_lfguild_update(&w.0);
        s.world_lfguild_update(&w.0[..4]);
        assert!(s.cl(b).unwrap().outbox.is_empty(), "not a member");
        let p = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_LFGuild)
            .unwrap()
            .1
            .clone();
        assert_eq!(le(&p, 0), 1);
        assert_eq!(&p[12..23], b"we recruit\0");
        assert_eq!(
            (le(&p, 524), le(&p, 528), le(&p, 532), le(&p, 536)),
            (10, 60, 0xff, 5)
        );
        assert_eq!((le(&p, 540), p[544], le(&p, 548)), (3, 1, 1234));
    }
}
