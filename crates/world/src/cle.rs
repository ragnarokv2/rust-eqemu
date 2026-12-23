//! ClientListEntry (world/cliententry.cpp) and the CLE half of ClientList (world/clientlist.cpp):
//! one entry per account the loginserver authorised or a zone reported.

use crate::ops;
use crate::pod::{cstr, to_vec, zeroed};
use crate::structs::emu::{
    LoginserverZoneInfoUpdate, ServerChannelMessage_Struct, ServerClientList_Struct,
    ServerLSPlayerZoneChange_Struct, ZoneToZone_Struct,
};
use crate::text::{cpy, eq_nocase};
use crate::world::World;

/// CLE_Status
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Never,
    Offline,
    Online,
    CharSelect,
    Zoning,
    InZone,
}

pub const GUILD_NONE: u32 = 0xFFFF_FFFF;

#[derive(Clone, Debug)]
pub struct Cle {
    pub id: u32,
    pub ip: u32,
    pub online: Status,
    pub stale: u8,
    pub source_loginserver: Vec<u8>,
    pub ls_id: u32,
    pub login_account_name: Vec<u8>,
    pub key: Vec<u8>,
    pub world_admin: i16,
    pub is_local: bool,
    pub account_id: u32,
    pub account_name: Vec<u8>,
    pub admin: i16,
    /// m_zone_server: the zone server's id
    pub server: Option<u32>,
    pub zone: u32,
    pub instance: u16,
    pub char_id: u32,
    pub name: Vec<u8>,
    pub level: u8,
    pub class_: u8,
    pub race: u16,
    pub anon: u8,
    pub tells_off: u8,
    pub guild_id: u32,
    pub guild_rank: u32,
    pub guild_tribute_opt_in: bool,
    pub lfg: bool,
    pub gm: u8,
    pub client_version: u8,
    pub lfg_from_level: u8,
    pub lfg_to_level: u8,
    pub lfg_match_filter: bool,
    pub lfg_comments: Vec<u8>,
    /// whole ServerChannelMessage_Struct + message (+ NUL), as queued
    pub tell_queue: Vec<Vec<u8>>,
    pub dz_invite: Option<(u16, Vec<u8>)>,
}

impl Cle {
    pub(crate) fn blank(id: u32) -> Cle {
        Cle {
            id,
            ip: 0,
            online: Status::Never,
            stale: 0,
            source_loginserver: vec![],
            ls_id: 0,
            login_account_name: vec![],
            key: vec![],
            world_admin: 0,
            is_local: false,
            account_id: 0,
            account_name: vec![],
            admin: 0,
            server: None,
            zone: 0,
            instance: 0,
            char_id: 0,
            name: vec![],
            level: 0,
            class_: 0,
            race: 0,
            anon: 0,
            tells_off: 0,
            guild_id: GUILD_NONE,
            guild_rank: 0,
            guild_tribute_opt_in: false,
            lfg: false,
            gm: 0,
            client_version: 0,
            lfg_from_level: 0,
            lfg_to_level: 0,
            lfg_match_filter: false,
            lfg_comments: vec![],
            tell_queue: vec![],
            dz_invite: None,
        }
    }

    /// ClearVars(false): the character half
    fn clear_char(&mut self) {
        self.server = None;
        self.zone = 0;
        self.char_id = 0;
        self.name.clear();
        self.level = 0;
        self.class_ = 0;
        self.race = 0;
        self.anon = 0;
        self.tells_off = 0;
        self.guild_id = GUILD_NONE;
        self.guild_rank = 0;
        self.lfg = false;
        self.gm = 0;
        self.client_version = 0;
        self.tell_queue.clear();
    }

    pub fn tell_queue_full(&self, size: i32) -> bool {
        self.tell_queue.len() as i64 >= size as i64
    }
}

impl World {
    pub fn cle_index(&self, id: u32) -> Option<usize> {
        self.cles.iter().position(|c| c.id == id)
    }
    pub fn cle(&self, id: u32) -> Option<&Cle> {
        self.cles.iter().find(|c| c.id == id)
    }
    pub fn cle_mut(&mut self, id: u32) -> Option<&mut Cle> {
        self.cles.iter_mut().find(|c| c.id == id)
    }

    fn next_cle_id(&mut self) -> u32 {
        let id = self.next_cle_id;
        self.next_cle_id = self.next_cle_id.wrapping_add(1);
        id
    }

    /// FindCharacter: strcasecmp on the character name.
    pub fn find_character(&self, name: &[u8]) -> Option<u32> {
        self.cles
            .iter()
            .find(|c| eq_nocase(&c.name, name))
            .map(|c| c.id)
    }
    pub fn find_cle_by_account_id(&self, account_id: u32) -> Option<u32> {
        self.cles
            .iter()
            .find(|c| c.account_id == account_id)
            .map(|c| c.id)
    }
    pub fn find_cle_by_character_id(&self, char_id: u32) -> Option<u32> {
        self.cles
            .iter()
            .find(|c| c.char_id == char_id)
            .map(|c| c.id)
    }

    /// ClientList::CLEAdd (from ServerOP_LSClientAuth)
    #[allow(clippy::too_many_arguments)]
    pub async fn cle_add(
        &mut self,
        ls_id: u32,
        loginserver: &[u8],
        account: &[u8],
        key: &[u8],
        world_admin: i16,
        ip: u32,
        local: u8,
    ) {
        let id = self.next_cle_id();
        let mut c = Cle::blank(id);
        c.ip = ip;
        c.ls_id = ls_id;
        if ls_id > 0
            && let Some((aid, name, status)) = self.db.account_from_lsid(loginserver, ls_id).await
        {
            c.account_id = aid;
            c.account_name = name;
            c.admin = status;
        }
        c.login_account_name = cpy(account, 32);
        c.key = cpy(key, 16);
        c.source_loginserver = cpy(loginserver, 64);
        c.world_admin = world_admin;
        c.is_local = local == 1;
        self.cles.push(c);
    }

    /// ClientListEntry(id, zs, scl, online): a character a zone knows about but world does not.
    fn cle_from_zone(&mut self, zs: u32, scl: &ServerClientList_Struct, online: Status) -> u32 {
        let id = self.next_cle_id();
        let mut c = Cle::blank(id);
        c.ls_id = scl.LSAccountID;
        c.login_account_name = cpy(&cstr(&scl.name), 32);
        c.key = cpy(&cstr(&scl.lskey), 16);
        c.account_id = scl.AccountID;
        c.account_name = cpy(&cstr(&scl.AccountName), 32);
        c.admin = scl.Admin;
        self.cles.insert(0, c);
        if online >= Status::Zoning {
            self.cle_update(id, Some(zs), scl, online);
        } else {
            self.cle_set_online(id, online);
        }
        id
    }

    pub fn cle_set_online(&mut self, id: u32, status: Status) {
        let Some(c) = self.cle_mut(id) else { return };
        let was = c.online;
        eq_log::info!(
            "[cle] Online status [{}] ({}) status [{:?}] ({})",
            String::from_utf8_lossy(&c.account_name),
            c.account_id,
            status,
            status as u8
        );
        let mut players = 0i32;
        if status >= Status::Online && was < Status::Online {
            players = 1;
        } else if status < Status::Online && was >= Status::Online {
            players = -1;
        }
        if status != Status::Online || was < Status::Online {
            c.online = status;
        }
        let online_now = c.online;
        // out of the game, whatever no zone said (a crashed zone, a member removed before logging out): the
        // dynamic zone member caches go with it. Not at the lower statuses a zoning client passes through.
        if status == Status::Offline {
            let char_id = c.char_id;
            self.dz_online.remove(&char_id);
            self.dz_away.remove(&char_id);
        }
        self.numplayers = self.numplayers.wrapping_add_signed(players);
        if players == 1
            && let Some(m) = &self.metrics
        {
            m.logins.inc();
        }
        if status < Status::Zoning {
            self.cle_camp(id, None);
        }
        if online_now >= Status::Online
            && let Some(c) = self.cle_mut(id)
        {
            c.stale = 0;
        }
    }

    /// Camp(iZS)
    pub fn cle_camp(&mut self, id: u32, zs: Option<u32>) {
        let Some(c) = self.cle_mut(id) else { return };
        if zs.is_some() && zs != c.server {
            return;
        }
        let server = c.server;
        c.clear_char();
        c.stale = 0;
        if let Some(s) = server {
            self.zone_remove_player(s);
            self.cle_ls_update(s);
        }
    }

    /// LSUpdate(zs): ServerOP_LSZoneInfo
    pub fn cle_ls_update(&mut self, zs: u32) {
        if !self.cfg.update_stats {
            return;
        }
        let Some(z) = self.zone(zs) else { return };
        let mut p: LoginserverZoneInfoUpdate = zeroed();
        p.count = z.num_players as u16;
        p.zone = z.zone_id;
        p.zone_wid = z.id;
        self.ls_send_all(ops::LSZoneInfo, &to_vec(&p));
    }

    pub fn cle_ls_zone_change(&mut self, id: u32, ztz: &ZoneToZone_Struct) {
        if !self.cfg.update_stats {
            return;
        }
        let Some(c) = self.cle(id) else { return };
        let mut p: ServerLSPlayerZoneChange_Struct = zeroed();
        p.lsaccount_id = c.ls_id;
        p.from = ztz.current_zone_id;
        p.to = ztz.requested_zone_id;
        self.ls_send_all(ops::LSPlayerZoneChange, &to_vec(&p));
    }

    /// Update(zs, scl, online)
    pub fn cle_update(
        &mut self,
        id: u32,
        zs: Option<u32>,
        scl: &ServerClientList_Struct,
        status: Status,
    ) {
        let Some(c) = self.cle(id) else { return };
        let old = c.server;
        if old != zs {
            if let Some(o) = old {
                self.zone_remove_player(o);
                self.cle_ls_update(o);
            }
            if let Some(n) = zs {
                self.zone_add_player(n);
                self.cle_ls_update(n);
            }
        }
        let Some(c) = self.cle_mut(id) else { return };
        c.server = zs;
        c.zone = scl.zone;
        c.instance = scl.instance_id;
        c.char_id = scl.charid;
        c.name = cpy(&cstr(&scl.name), 64);
        if c.account_id == 0 {
            c.account_id = scl.AccountID;
            c.account_name = cpy(&cstr(&scl.AccountName), 32);
            c.login_account_name = cpy(&cstr(&scl.AccountName), 32);
            c.ip = scl.IP;
            c.ls_id = scl.LSAccountID;
            c.key = cpy(&cstr(&scl.lskey), 16);
        }
        c.admin = scl.Admin;
        c.level = scl.level;
        c.class_ = scl.class_;
        c.race = scl.race;
        c.anon = scl.anon;
        c.tells_off = scl.tellsoff;
        c.guild_id = scl.guild_id;
        c.guild_rank = scl.guild_rank;
        c.guild_tribute_opt_in = scl.guild_tribute_opt_in != 0;
        c.lfg = scl.LFG != 0;
        c.gm = scl.gm;
        c.client_version = scl.ClientVersion;
        if scl.LFGFromLevel != 0 && scl.LFGToLevel != 0 {
            c.lfg_from_level = scl.LFGFromLevel;
            c.lfg_to_level = scl.LFGToLevel;
            c.lfg_match_filter = scl.LFGMatchFilter != 0;
            c.lfg_comments = cstr(&scl.LFGComments);
        }
        self.cle_set_online(id, status);
    }

    /// LeavingZone(zs, online)
    pub fn cle_leaving_zone(&mut self, id: u32, zs: Option<u32>, status: Status) {
        let Some(c) = self.cle(id) else { return };
        if zs.is_some() && zs != c.server {
            return;
        }
        let char_id = c.char_id;
        self.cle_set_online(id, status);
        self.shared_task_remove_invitation(char_id);
        let Some(c) = self.cle_mut(id) else { return };
        let server = c.server.take();
        c.zone = 0;
        if let Some(s) = server {
            self.zone_remove_player(s);
            self.cle_ls_update(s);
        }
    }

    /// ~ClientListEntry while running: Camp() and drop every Client's reference to it.
    pub fn cle_remove(&mut self, id: u32) {
        self.cle_camp(id, None);
        for c in self.clients.iter_mut() {
            if c.cle == Some(id) {
                c.cle = None;
            }
        }
        if let Some(i) = self.cle_index(id) {
            self.cles.remove(i);
        }
    }

    /// CLCheckStale (every 10 s): an entry not kept alive for 21 checks is removed.
    pub fn cl_check_stale(&mut self) {
        let ids: Vec<u32> = self.cles.iter().map(|c| c.id).collect();
        for id in ids {
            let Some(c) = self.cle_mut(id) else { continue };
            c.stale = c.stale.wrapping_add(1);
            if c.stale > 20 {
                if c.online > Status::Offline {
                    self.cle_set_online(id, Status::Offline);
                }
                self.cle_remove(id);
            }
        }
    }

    /// CLERemoveZSRef: a zone went away; its players leave it (count untouched: server cleared first).
    pub fn cle_remove_zs_ref(&mut self, zs: u32) {
        let ids: Vec<u32> = self
            .cles
            .iter()
            .filter(|c| c.server == Some(zs))
            .map(|c| c.id)
            .collect();
        for id in ids {
            if let Some(c) = self.cle_mut(id) {
                c.server = None;
            }
            self.cle_leaving_zone(id, None, Status::Offline);
        }
    }

    /// Fixed vs C++: a player who dropped on the way into a zone left an entry that keeps the
    /// character's name until it goes stale (210 s), and stands before the new login's entry, so tells
    /// to the player went to it and were lost with it. `cle` is entering with the character now: the
    /// others give it up and hand on their queued tells. An entry in a zone is left to that zone.
    pub(crate) fn cle_take_over_character(&mut self, cle: u32, char_id: u32) {
        let left: Vec<u32> = self
            .cles
            .iter()
            .filter(|c| c.id != cle && c.char_id == char_id && char_id != 0)
            .filter(|c| c.online != Status::InZone)
            .map(|c| c.id)
            .collect();
        for id in left {
            let tells = self.cle_mut(id).map(|c| std::mem::take(&mut c.tell_queue));
            self.cle_set_online(id, Status::Offline);
            if let Some(c) = self.cle_mut(cle) {
                c.tell_queue.extend(tells.unwrap_or_default());
            }
        }
    }

    /// ClientList::ClientUpdate (ServerOP_ClientList)
    pub fn cl_client_update(&mut self, zs: u32, scl: &ServerClientList_Struct) {
        // Fixed vs C++ (the id alone): after a world restart a zone reports the ids of the old world,
        // which this one hands out again, and one player's entry took over another's
        let same_account = |c: &&Cle| c.account_id == scl.AccountID;
        let found = self.cles.iter().find(|c| c.id == scl.wid);
        if let Some(id) = found.filter(same_account).map(|c| c.id) {
            match scl.remove {
                2 => self.cle_leaving_zone(id, Some(zs), Status::Offline),
                1 => self.cle_leaving_zone(id, Some(zs), Status::Zoning),
                _ => {
                    self.cle_update(id, Some(zs), scl, Status::InZone);
                    self.add_to_zone_server_caches(id);
                    self.bazaar_deliver_held(scl.charid);
                }
            }
            return;
        }
        let status = match scl.remove {
            2 => Status::Online,
            1 => Status::Zoning,
            _ => Status::InZone,
        };
        let id = self.cle_from_zone(zs, scl, status);
        self.add_to_zone_server_caches(id);
        self.zone_change_wid(scl.charid, id);
        if scl.remove == 0 {
            self.bazaar_deliver_held(scl.charid);
        }
    }

    pub fn cle_keepalive(&mut self, wids: &[u32]) {
        for c in self.cles.iter_mut() {
            if wids.contains(&c.id) {
                c.stale = 0;
            }
        }
    }

    /// ClientList::CheckAuth -> ClientListEntry::CheckAuth: the LS key (first 10 chars) and id.
    pub async fn cl_check_auth(&mut self, ls_id: u32, key: &[u8]) -> Option<u32> {
        let ids: Vec<u32> = self.cles.iter().map(|c| c.id).collect();
        for id in ids {
            let Some(c) = self.cle(id) else { continue };
            let k = |b: &[u8]| -> Vec<u8> { b.iter().take(10).copied().collect() };
            if c.ls_id != ls_id || k(&c.key) != k(key) {
                continue;
            }
            if c.account_id == 0 && c.ls_id > 0 {
                let status = self.cfg.default_status;
                let (name, ls) = (c.login_account_name.clone(), c.source_loginserver.clone());
                let aid = self.db.create_account(&name, status, &ls, ls_id).await;
                if aid == 0 {
                    eq_log::error!(
                        "[cle] Error adding local account for LS login [{}] [{}], duplicate name",
                        String::from_utf8_lossy(&ls),
                        String::from_utf8_lossy(&name)
                    );
                    return None;
                }
                let c = self.cle_mut(id)?;
                c.account_id = aid;
                c.account_name = cpy(&c.login_account_name.clone(), 32);
                c.admin = status;
            }
            if let Some(v) = self.variable("honorlsworldadmin") {
                let c = self.cle_mut(id)?;
                if eq_db_repos::ext::to_int(&v) == 1
                    && c.world_admin != 0
                    && (c.admin < c.world_admin || c.admin == 0)
                {
                    c.admin = c.world_admin;
                }
            }
            return Some(id);
        }
        None
    }

    /// IsAccountInGame (by LS id)
    pub fn is_account_in_game(&self, ls_id: u32) -> bool {
        self.cles
            .iter()
            .any(|c| c.ls_id == ls_id && c.online == Status::InZone)
    }

    /// ProcessTellQueue
    pub fn cle_process_tell_queue(&mut self, id: u32) {
        let Some(c) = self.cle_mut(id) else { return };
        let Some(zs) = c.server else { return };
        let q = std::mem::take(&mut c.tell_queue);
        for m in q {
            self.zone_send(zs, ops::ChannelMessage, &m);
        }
    }

    pub fn cle_push_tell(&mut self, id: u32, scm: &ServerChannelMessage_Struct, msg: &[u8]) {
        let mut b = to_vec(scm);
        b.extend_from_slice(msg);
        b.push(0);
        if let Some(c) = self.cle_mut(id) {
            c.tell_queue.push(b);
        }
    }

    pub fn rebuild_zone_server_caches(&mut self) {
        self.gm_zone_server_ids.clear();
        self.guild_zone_server_ids.clear();
        let ids: Vec<u32> = self.cles.iter().map(|c| c.id).collect();
        for id in ids {
            self.add_to_zone_server_caches(id);
        }
    }

    pub fn add_to_zone_server_caches(&mut self, id: u32) {
        let Some(c) = self.cle(id) else { return };
        let Some(s) = c.server else { return };
        if c.online != Status::InZone {
            return;
        }
        let (gm, guild) = (c.gm, c.guild_id);
        if gm != 0 {
            self.gm_zone_server_ids.insert(s);
        }
        if guild > 0 {
            self.guild_zone_server_ids
                .entry(guild)
                .or_default()
                .insert(s);
        }
    }

    pub fn guild_zone_servers(&self, guild_id: u32) -> Vec<u32> {
        if self.rules.b("World:RealTimeCalculateGuilds") {
            let mut v = vec![];
            for c in &self.cles {
                if c.online != Status::InZone {
                    continue;
                }
                if let Some(s) = c.server
                    && c.guild_id == guild_id
                    && !v.contains(&s)
                {
                    v.push(s);
                }
            }
            return v;
        }
        self.guild_zone_server_ids
            .get(&guild_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// GetZoneServersWithGMs: the cache only (rebuilt every 6 s, added to on ClientUpdate)
    pub fn zone_servers_with_gms(&self) -> Vec<u32> {
        self.gm_zone_server_ids.iter().copied().collect()
    }

    /// ClientList::SendPacket(to, pack): "" = every zone, '*' = console (none), else the
    /// character's zone or the zone with that short name.
    pub fn cl_send_packet(&mut self, to: &[u8], op: u16, data: &[u8]) -> bool {
        if to.is_empty() {
            self.zones_send_all(op, data);
            return true;
        }
        if to[0] == b'*' {
            return false;
        }
        if let Some(id) = self.find_character(to) {
            if let Some(s) = self.cle(id).and_then(|c| c.server) {
                self.zone_send(s, op, data);
                return true;
            }
            return false;
        }
        if let Some(z) = self.find_zone_by_name(to) {
            self.zone_send(z, op, data);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k"},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        World::new(
            cfg,
            crate::rules::Rules::default(),
            crate::db::Db::offline(),
            tx,
        )
    }

    fn report(wid: u32, account: u32, charid: u32, name: &[u8]) -> ServerClientList_Struct {
        let mut s: ServerClientList_Struct = zeroed();
        s.wid = wid;
        s.AccountID = account;
        s.charid = charid;
        for (d, b) in s.name.iter_mut().zip(name) {
            *d = *b as _;
        }
        s
    }

    /// World restarts while zones keep their players: each zone reports them with the entry ids the
    /// old world gave, and the new world counts from 1 again.
    #[test]
    fn a_report_with_the_old_worlds_entry_id_does_not_take_over_another_accounts_entry() {
        let mut w = world();
        // the old world's 5 comes first and gets this world's 1
        w.cl_client_update(1, &report(5, 10, 100, b"Alice"));
        // the old world's 1 is another account's
        w.cl_client_update(2, &report(1, 20, 200, b"Bob"));
        let alice = w.find_character(b"Alice").and_then(|c| w.cle(c));
        let bob = w.find_character(b"Bob").and_then(|c| w.cle(c));
        assert_eq!(alice.map(|c| (c.account_id, c.server)), Some((10, Some(1))));
        assert_eq!(bob.map(|c| (c.account_id, c.server)), Some((20, Some(2))));
        // a report with this world's id and the right account updates that entry
        let (bob, n) = (bob.unwrap().id, w.cles.len());
        w.cl_client_update(3, &report(bob, 20, 200, b"Bob"));
        assert_eq!((w.cle(bob).unwrap().server, w.cles.len()), (Some(3), n));
    }

    #[test]
    fn a_crashed_zones_players_are_no_longer_in_the_game_for_dynamic_zones() {
        let mut w = world();
        w.cl_client_update(1, &report(1, 10, 100, b"Alice"));
        w.cl_client_update(2, &report(2, 20, 200, b"Bob"));
        w.dz_online.extend([100, 200]);
        w.dz_away.insert(100, 4);
        // a zoning member's entry drops to Online (the client is back at world) and stays in the game
        let bob = w.find_character(b"Bob").unwrap();
        w.cle_set_online(bob, Status::Online);
        w.cle_remove_zs_ref(1);
        assert_eq!(w.dz_online.iter().copied().collect::<Vec<_>>(), [200]);
        assert!(w.dz_away.is_empty());
    }
}
