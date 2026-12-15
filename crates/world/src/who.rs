//! /who all, friends, LFG matches, #iplookup, online guild members, #clientversion summary
//! (ClientList in world/clientlist.cpp).

use crate::cle::{Cle, GUILD_NONE, Status};
use crate::ops;
use crate::pod::{cstr, read_padded, set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::text::{lossy, prefix_nocase};
use crate::world::World;
use crate::zones::{chat, status};

/// GetPlayerClassBit: 1 << (class - 1) for the 16 player classes, else 0
pub fn class_bit(class_id: u8) -> u32 {
    if (1..=16).contains(&class_id) {
        1 << (class_id - 1)
    } else {
        0
    }
}

const FROGLOK: u16 = 330;

#[derive(Clone, Copy)]
struct WhoQuery<'a> {
    whom: &'a [u8],
    wrace: u16,
    wclass: u16,
    lvllow: u16,
    lvlhigh: u16,
    gmlookup: u16,
}

impl World {
    pub fn guild_name(&self, guild_id: u32) -> Vec<u8> {
        if guild_id == GUILD_NONE {
            return vec![];
        }
        self.guilds
            .name(guild_id)
            .unwrap_or_else(|| b"Invalid Guild".to_vec())
    }

    /// the `whom` filter both passes of SendWhoAll use
    fn who_matches(&self, c: &Cle, admin: i16, q: Option<WhoQuery>) -> bool {
        if c.online < Status::Zoning || !(c.gm == 0 || c.anon != 1 || admin >= c.admin) {
            return false;
        }
        let Some(q) = q else { return true };
        let n = q.whom.len();
        let anon_ok = c.anon == 0 || admin > c.admin;
        ((c.admin >= status::QUEST_TROUPE && c.gm != 0) || q.gmlookup == 0xFFFF)
            && (q.lvllow == 0xFFFF
                || (c.level as u16 >= q.lvllow && c.level as u16 <= q.lvlhigh && anon_ok))
            && (q.wclass == 0xFFFF || (c.class_ as u16 == q.wclass && anon_ok))
            && (q.wrace == 0xFFFF || (c.race == q.wrace && anon_ok))
            && (n == 0
                || self
                    .zone_name(c.zone)
                    .is_some_and(|z| prefix_nocase(z, q.whom, n))
                || prefix_nocase(&c.name, q.whom, n)
                || prefix_nocase(&self.guild_name(c.guild_id), q.whom, n)
                || (admin >= status::GM_ADMIN && prefix_nocase(&c.account_name, q.whom, n)))
    }

    async fn who_class(&self, c: &Cle, class: u32) -> u32 {
        self.hooks.clone().who_class(self, c, class).await
    }

    /// ServerOP_Who -> ClientList::SendWhoAll (reply ServerOP_WhoAllReply to the asker)
    pub async fn who_all_from_zone(&mut self, _zs: u32, p: &[u8]) {
        if p.len() < size::<ServerWhoAll_Struct>() {
            return;
        }
        let w: ServerWhoAll_Struct = read_padded(p);
        let mut whom = cstr(&w.whom);
        let mut wrace = w.wrace;
        // strn0cpy(whom->whom, whoall->whom, 64) then the race keyword rewrites
        for (race, name) in [
            (221u16, &b"scarlet"[..]),
            (327, b"crystal"),
            (103, b"kedge"),
            (230, b"akheva"),
            (229, b"netherbian"),
        ] {
            if wrace == race {
                wrace = 0xFFFF;
                whom = name.to_vec();
            }
        }
        if wrace == 0x001A {
            wrace = FROGLOK;
        }
        let q = WhoQuery {
            whom: &whom,
            wrace,
            wclass: w.wclass,
            lvllow: w.lvllow,
            lvlhigh: w.lvlhigh,
            gmlookup: w.gmlookup,
        };
        let admin = w.admin;
        let n = whom.len();
        let mut total = 0u32;
        let mut total_len = 0usize;
        for c in &self.cles {
            if !self.who_matches(c, admin, Some(q)) {
                continue;
            }
            let gl = self.guild_name(c.guild_id).len();
            let counted = (c.anon > 0 && admin >= c.admin && admin > status::PLAYER)
                || c.anon == 0
                || (c.anon == 1 && admin <= c.admin && n != 0 && prefix_nocase(&c.name, &whom, n))
                || (c.anon == 2
                    && admin <= c.admin
                    && n != 0
                    && (prefix_nocase(&c.name, &whom, n)
                        || prefix_nocase(&self.guild_name(c.guild_id), &whom, n)));
            if counted {
                total += 1;
                if total <= 20 || admin >= status::GM_ADMIN {
                    total_len += c.name.len() + c.account_name.len() + gl + 5;
                }
            }
        }
        let mut in_zone_string = 5028u32;
        if total > 20 && admin < status::GM_ADMIN {
            total = 20;
            in_zone_string = 5033;
        } else if total > 1 {
            in_zone_string = 5036;
        }
        let size = 64 + total_len + 49 * total as usize;
        let mut b = vec![];
        b.extend(w.fromid.to_le_bytes());
        b.extend(5001u32.to_le_bytes());
        b.extend_from_slice(b"---------------------------");
        b.push(0x0A);
        b.extend(0u32.to_le_bytes());
        b.extend(in_zone_string.to_le_bytes());
        b.extend([0u8; 8]);
        b.extend(total.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(total.to_le_bytes());
        let mut idx = -1i32;
        let cles = self.cles.clone();
        for c in &cles {
            if !self.who_matches(c, admin, Some(q)) {
                continue;
            }
            let gname = self.guild_name(c.guild_id);
            if (c.anon == 1 && c.gm != 0 && c.admin > admin)
                || (idx >= 20 && admin < status::GM_ADMIN)
            {
                continue;
            }
            if c.anon == 1 && c.admin >= admin && (n == 0 || !prefix_nocase(&c.name, &whom, n)) {
                continue;
            }
            if c.anon == 2
                && c.admin >= admin
                && (n == 0
                    || (!prefix_nocase(&c.name, &whom, n) && !prefix_nocase(&gname, &whom, n)))
            {
                continue;
            }
            let mut rank = 0xFFFF_FFFFu32;
            if c.gm != 0 {
                rank = match c.admin {
                    a if a >= 250 => 5021,
                    a if a >= 200 => 5020,
                    a if a >= 180 => 5019,
                    a if a >= 170 => 5018,
                    a if a >= 160 => 5017,
                    a if a >= 150 => 5016,
                    a if a >= 100 => 5015,
                    a if a >= 95 => 5014,
                    a if a >= 90 => 5013,
                    a if a >= 85 => 5012,
                    a if a >= 81 => 5011,
                    a if a >= 80 => 5010,
                    a if a >= 50 => 5009,
                    a if a >= 20 => 5008,
                    a if a >= 10 => 5007,
                    _ => rank,
                };
            }
            idx += 1;
            let mut guild = vec![];
            if c.guild_id != GUILD_NONE && c.guild_id > 0 {
                guild = [b"<", &gname[..], b">"].concat();
                guild.truncate(66);
            }
            let format = if c.anon == 1 && (admin < c.admin || admin == status::PLAYER) {
                5024
            } else if c.anon == 1 && admin >= c.admin && admin > status::PLAYER {
                5022
            } else if c.anon == 2 && (admin < c.admin || admin == status::PLAYER) {
                5023
            } else if c.anon == 2 && admin >= c.admin && admin > status::PLAYER {
                5022
            } else {
                5025u32
            };
            let (mut class, mut level, mut pid, mut race, mut zstr, mut zone) =
                (0u32, 0u32, 0xFFFF_FFFFu32, 0u32, 0xFFFF_FFFFu32, 0u32);
            if c.anon == 0 || (admin >= c.admin && admin > status::PLAYER) {
                class = c.class_ as u32;
                level = c.level as u32;
                if admin >= status::GM_ADMIN {
                    pid = 5003;
                }
                race = c.race as u32;
                zstr = 5006;
                zone = c.zone;
            }
            let unk0 = if admin >= c.admin && admin > status::PLAYER {
                c.admin as i32 as u32
            } else {
                0xFFFF_FFFF
            };
            class = self.who_class(c, class).await;
            let account = if admin >= c.admin && admin > status::PLAYER {
                c.account_name.clone()
            } else {
                vec![]
            };
            b.extend(format.to_le_bytes());
            b.extend(pid.to_le_bytes());
            b.extend_from_slice(&c.name);
            b.push(0);
            b.extend(rank.to_le_bytes());
            b.extend_from_slice(&guild);
            b.push(0);
            for v in [unk0, 0xFFFF_FFFF, zstr, zone, class, level, race] {
                b.extend(v.to_le_bytes());
            }
            b.extend_from_slice(&account);
            b.push(0);
            b.extend(207u32.to_le_bytes());
        }
        // the C++ writes into a buffer of the counted size: zero tail when shorter; when the
        // two passes disagree and it is longer, the C++ overruns the heap (cut here)
        b.resize(size, 0);
        self.cl_send_packet(&cstr(&w.from), ops::WhoAllReply, &b);
    }

    /// ServerOP_FriendsWho -> SendFriendsWho
    pub async fn friends_who(&mut self, _zs: u32, p: &[u8]) {
        const HDR: usize = 4 + 64;
        if p.len() < HDR {
            return;
        }
        let from_id = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        let from_name = cstr(&read_padded::<ServerFriendsWho_Struct>(p).FromName);
        let list = crate::text::cstr_at(&p[HDR..]).to_vec();
        let mut friends = vec![];
        let mut total_len = 0usize;
        for f in list.split(|&c| c == b',') {
            if f.len() > 64 {
                return;
            }
            if let Some(id) = self.find_character(f)
                && let Some(c) = self.cle(id)
                && c.online >= Status::Zoning
                && !(c.gm != 0 && c.anon != 0)
            {
                total_len += c.name.len();
                let gl = self.guild_name(c.guild_id).len();
                if gl > 0 {
                    total_len += gl + 2;
                }
                friends.push(c.clone());
            }
        }
        let online = friends.len() as u32;
        let mut wars: WhoAllReturnStruct = zeroed();
        wars.id = from_id;
        wars.playerineqstring = 0xFFFF_FFFF;
        wars.unknown35 = 0x0a;
        wars.playersinzonestring = if friends.len() == 1 { 5028 } else { 5036 };
        wars.unknown52 = online;
        wars.unknown56 = 1;
        wars.playercount = online;
        let mut b = to_vec(&wars);
        for c in &friends {
            let mut guild = vec![];
            if c.guild_id != GUILD_NONE && c.guild_id > 0 {
                guild = [b"<", &self.guild_name(c.guild_id)[..], b">"].concat();
                guild.truncate(66);
            }
            let format: u32 = match c.anon {
                1 => 5024,
                2 => 5023,
                _ => 5025,
            };
            let (mut class, mut level, mut race, mut zstr, mut zone) =
                (0u32, 0, 0, 0xFFFF_FFFFu32, 0);
            if c.anon == 0 {
                class = c.class_ as u32;
                level = c.level as u32;
                race = c.race as u32;
                zstr = 5006;
                zone = c.zone;
            }
            class = self.who_class(c, class).await;
            // WhoAllPlayerPart1..4 laid end to end, each string with its NUL
            b.extend(format.to_le_bytes());
            b.extend(0xFFFF_FFFFu32.to_le_bytes());
            b.extend_from_slice(&c.name);
            b.push(0);
            b.extend(0xFFFF_FFFFu32.to_le_bytes());
            b.extend_from_slice(&guild);
            b.push(0);
            for v in [0xFFFF_FFFFu32, 0xFFFF_FFFF, zstr, zone, class, level, race] {
                b.extend(v.to_le_bytes());
            }
            b.push(0);
            b.extend(207u32.to_le_bytes());
        }
        // PacketLength = sizeof(WhoAllReturnStruct) + 47 * online + TotalLength (the parts are
        // 9+5+29+4 bytes with one char of each string; guild id 0 counts "Invalid Guild" but
        // writes no guild, leaving zeros at the end, as here)
        b.resize(
            size::<WhoAllReturnStruct>() + 47 * friends.len() + total_len,
            0,
        );
        self.cl_send_packet(&from_name, ops::WhoAllReply, &b);
    }

    /// ServerOP_LFGMatches -> SendLFGMatches
    pub fn lfg_matches(&mut self, p: &[u8]) {
        if p.len() < size::<ServerLFGMatchesRequest_Struct>() {
            return;
        }
        let r: ServerLFGMatchesRequest_Struct = read_padded(p);
        let first = |c: &Cle| {
            c.lfg
                && c.level >= r.FromLevel
                && c.level <= r.ToLevel
                && ((1u32.checked_shl(c.class_ as u32).unwrap_or(0)) & { r.Classes }) != 0
        };
        let mut matches = self
            .cles
            .iter()
            .filter(|c| {
                first(c)
                    && (!c.lfg_match_filter
                        || (r.QuerierLevel >= c.lfg_from_level && r.QuerierLevel <= c.lfg_to_level))
            })
            .count();
        let mut b = r.FromID.to_le_bytes().to_vec();
        let total = matches;
        // the second pass skips the match-filter check (kept C++ bug)
        for c in self.cles.iter() {
            if matches == 0 {
                break;
            }
            if first(c) {
                matches -= 1;
                let mut e: ServerLFGMatchesResponse_Struct = zeroed();
                set_cstr(&mut e.Name, &c.name);
                e.Class_ = c.class_;
                e.Level = c.level;
                e.Zone = c.zone as u16;
                e.Anon = (c.anon != 0) as u16;
                e.GuildID = c.guild_id as u16;
                set_cstr(&mut e.Comments, &c.lfg_comments);
                b.extend(to_vec(&e));
            }
        }
        b.resize(4 + total * size::<ServerLFGMatchesResponse_Struct>(), 0);
        self.cl_send_packet(&cstr(&r.FromName), ops::LFGMatches, &b);
    }

    /// ServerOP_IPLookup -> SendCLEList
    pub fn send_cle_list(&self, admin: i16, to: &[u8], zs: u32, name: Option<&[u8]>) {
        let send = |m: &str| {
            self.zone_send(
                zs,
                ops::EmoteMessage,
                &crate::zones::emote_packet(
                    to,
                    0,
                    status::PLAYER,
                    chat::NPC_QUEST_SAY,
                    m.as_bytes(),
                ),
            )
        };
        self.cle_list_to(admin, name, &send);
    }

    /// SendCLEList into `send` (zone emotes, or the telnet console: lines are split at `^`)
    pub fn cle_list_to(&self, admin: i16, name: Option<&[u8]>, send: &dyn Fn(&str)) {
        let nl = "^";
        let n = name.map_or(0, |s| s.len());
        let mut out = String::new();
        let (mut x, mut y) = (0, 0);
        let mut addnewline = false;
        for c in &self.cles {
            let hit = admin >= c.admin
                && (n == 0
                    || name.is_some_and(|s| {
                        prefix_nocase(&c.name, s, n)
                            || prefix_nocase(&c.account_name, s, n)
                            || prefix_nocase(&c.login_account_name, s, n)
                    }));
            if hit {
                if addnewline {
                    out.push_str(nl);
                }
                out.push_str(&format!(
                    "ID: {}  Acc# {}  AccName: {}  IP: {}",
                    c.id,
                    c.account_id,
                    lossy(&c.account_name),
                    crate::text::long2ip(c.ip)
                ));
                out.push_str(&format!(
                    "{nl}  Stale: {}  Online: {}  Admin: {}",
                    c.stale, c.online as u8, c.admin
                ));
                if c.ls_id != 0 {
                    out.push_str(&format!(
                        "{nl}  LSID: {}  LSName: {}  WorldAdmin: {}",
                        c.ls_id,
                        lossy(&c.login_account_name),
                        c.world_admin
                    ));
                }
                if c.char_id != 0 {
                    out.push_str(&format!(
                        "{nl}  CharID: {}  CharName: {}  Zone: {} ({})",
                        c.char_id,
                        lossy(&c.name),
                        lossy(self.zone_name(c.zone).unwrap_or(b"")),
                        c.zone
                    ));
                }
                if out.len() >= 3072 {
                    send(&out);
                    addnewline = false;
                    out.clear();
                } else {
                    addnewline = true;
                }
                y += 1;
            }
            x += 1;
        }
        out.push_str(&format!(
            "{nl}{x} CLEs in memory. {y} CLEs listed. numplayers = {}.",
            self.numplayers
        ));
        send(&out);
    }

    /// ServerOP_RequestOnlineGuildMembers -> SendOnlineGuildMembers
    pub fn send_online_guild_members(&self, from_id: u32, guild_id: u32) {
        let Some(from) = self
            .find_cle_by_character_id(from_id)
            .and_then(|c| self.cle(c))
        else {
            eq_log::error!("[who] Invalid client. FromID=[{from_id}] GuildID=[{guild_id}]");
            return;
        };
        let members: Vec<&Cle> = self
            .cles
            .iter()
            .filter(|c| c.guild_id == guild_id)
            .collect();
        let mut b = from_id.to_le_bytes().to_vec();
        b.extend((members.len() as u32).to_le_bytes());
        for c in members {
            b.extend_from_slice(&c.name);
            b.push(0);
            b.extend(c.zone.to_le_bytes());
        }
        self.zones_send_to_zone_instance(
            from.zone,
            from.instance as u32,
            ops::OnlineGuildMembersResponse,
            &b,
        );
    }

    /// ServerOP_ClientVersionSummary -> SendClientVersionSummary
    pub fn send_client_version_summary(&self, name: &[u8]) {
        let lines = client_version_summary(
            self.cles
                .iter()
                .filter(|c| c.zone != 0)
                .map(|c| (c.client_version, c.ip)),
        );
        for l in &lines {
            self.send_emote(name, 0, status::PLAYER, chat::WHITE, l);
        }
    }
}

/// The lines of `ClientList::SendClientVersionSummary` for the clients in a zone, as (`EQ::versions::ClientVersion`, ip):
/// a line per version that has clients, then the total and the number of different IPs. The enum is
/// Unknown 0, Client62 1, Titanium 2, SoF 3, SoD 4, UF 5, RoF 6, RoF2 7.
pub fn client_version_summary(clients: impl Iterator<Item = (u8, u32)>) -> Vec<String> {
    let mut counts = [0u32; 8];
    let mut ips: Vec<u32> = vec![];
    for (version, ip) in clients {
        if (2..=7).contains(&version) {
            counts[version as usize] += 1;
        }
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    let mut out = vec![];
    for (i, label) in [
        (2, "Titanium"),
        (3, "SOF"),
        (4, "SOD"),
        (5, "UF"),
        (6, "ROF"),
        (7, "ROF2"),
    ] {
        if counts[i] != 0 {
            out.push(format!("Client Counts | {label}: {}", counts[i]));
        }
    }
    let total: u32 = counts[2..].iter().sum();
    out.push(format!(
        "Client Counts | Total: {total} Unique IPs: {}",
        ips.len()
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_bits() {
        assert_eq!(class_bit(1), 1);
        assert_eq!(class_bit(16), 1 << 15);
        assert_eq!(class_bit(0), 0);
        assert_eq!(class_bit(17), 0);
        // the who-all parts the C++ sizes as 47 + strings
        assert_eq!(
            size::<WhoAllPlayerPart1>()
                + size::<WhoAllPlayerPart2>()
                + size::<WhoAllPlayerPart3>()
                + size::<WhoAllPlayerPart4>(),
            47
        );
        assert_eq!(size::<WhoAllReturnStruct>(), 64);
    }

    /// `EQ::versions::ClientVersion` has Client62 at 1, so Titanium is 2 and RoF2 is 7 (the Rust list stopped at 6 and
    /// counted no RoF2 client: "Total: 0")
    #[test]
    fn the_client_version_summary_counts_rof2_and_titanium_by_the_upstream_enum() {
        let lines = client_version_summary([(7, 5), (7, 5), (2, 9), (1, 9), (0, 3)].into_iter());
        assert_eq!(
            lines,
            [
                "Client Counts | Titanium: 1",
                "Client Counts | ROF2: 2",
                "Client Counts | Total: 3 Unique IPs: 3"
            ]
        );
        assert_eq!(
            client_version_summary([].into_iter()),
            ["Client Counts | Total: 0 Unique IPs: 0"]
        );
    }
}
