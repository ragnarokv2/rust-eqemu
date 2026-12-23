//! ZoneServer (world/zoneserver.cpp) and ZSList (world/zonelist.cpp): the zone processes connected
//! over servertalk, what world relays between them, and zone boot/assignment.

use std::net::SocketAddr;

use crate::cle::Status;
use crate::ops;
use crate::pod::{cstr, read, read_padded, set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::structs_zone::emu as zsz;
use crate::text::{cpy, cstr_at, eq_nocase, lossy};
use crate::timer::{Timer, now_ms};
use crate::world::{ConnId, World};

pub mod chat {
    pub const WHITE: u32 = 0;
    pub const NPC_QUEST_SAY: u32 = 10;
    pub const RED: u32 = 13;
    pub const YELLOW: u32 = 15;
    pub const SYSTEM: u32 = 335;
}

pub mod status {
    pub const PLAYER: i16 = 0;
    pub const QUEST_TROUPE: i16 = 80;
    pub const GM_ADMIN: i16 = 100;
    pub const GM_LEAD_ADMIN: i16 = 150;
}

const CHAN_TELL: u16 = 7;
const CHAN_GMSAY: u16 = 11;
const CHAN_TELL_ECHO: u16 = 14;
const CHAN_UCS_RELAY: u16 = 20;
const VOICE_MACRO_TELL: u32 = 1;
pub const ZONE_BAZAAR: u32 = 151;

/// ServerOP_ZoneEnding, Rust only (both ways): a zone's one state byte, and world's echo of it
pub const ZONE_ENDING: u16 = 0x5A5A;

#[derive(Clone, Debug)]
pub struct ZoneServer {
    /// `ZONE_ENDING`: 0 staying, 1 ending and then asleep, 2 ending and then gone
    pub ending: u8,
    /// `ServertalkServerConnection::GetUUID`: a uuid of the connection
    pub uuid: String,
    pub id: u32,
    pub conn: ConnId,
    pub peer: SocketAddr,
    pub client_address: Vec<u8>,
    pub client_local_address: Vec<u8>,
    pub client_port: u16,
    pub is_booting_up: bool,
    pub is_static: bool,
    pub num_players: u32,
    pub compiled: Vec<u8>,
    pub zone_name: Vec<u8>,
    pub long_name: Vec<u8>,
    pub zone_id: u32,
    pub prev_zone_id: u32,
    pub boot_timer: Timer,
    pub instance_id: u32,
    pub os_pid: u32,
    pub launcher_name: Vec<u8>,
    pub launched_name: Vec<u8>,
}

/// sizeof() of a generated struct
macro_rules! sz {
    ($t:ty) => {
        size::<$t>()
    };
}

/// vsnprintf(buffer[1024], message): what SendEmoteMessage keeps of a message.
fn fmt1024(m: &[u8]) -> Vec<u8> {
    m[..m.len().min(1023)].to_vec()
}

/// Strings::SecondsToTime(ms, true)
pub fn ms_to_time(ms: u32) -> String {
    let ms = ms as i32;
    if ms <= 0 {
        return "Unknown".into();
    }
    if ms < 1000 {
        return format!("{ms} Millisecond{}", if ms != 1 { "s" } else { "" });
    }
    let mut t = (ms as f32 / 1000.0).ceil() as i32;
    let d = t / 86400;
    t %= 86400;
    let h = t / 3600;
    t %= 3600;
    let m = t / 60;
    let s = t % 60;
    let parts: Vec<String> = [(d, "Day"), (h, "Hour"), (m, "Minute"), (s, "Second")]
        .iter()
        .filter(|(v, _)| *v != 0)
        .map(|(v, n)| format!("{v} {n}{}", if *v == 1 { "" } else { "s" }))
        .collect();
    match parts.len() {
        0 => "Unknown".into(),
        1 => parts[0].clone(),
        2 => format!("{} and {}", parts[0], parts[1]),
        n => format!("{}, and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

/// ServerEmoteMessage_Struct + message + NUL
pub fn emote_packet(to: &[u8], guild: u32, minstatus: i16, kind: u32, msg: &[u8]) -> Vec<u8> {
    let mut sem: ServerEmoteMessage_Struct = zeroed();
    set_cstr(&mut sem.to, to);
    sem.guilddbid = guild;
    sem.minstatus = minstatus;
    sem.r#type = kind;
    let mut b = to_vec(&sem);
    b.extend_from_slice(msg);
    b.push(0);
    b
}

impl World {
    // ---- lookups ----

    pub fn zone(&self, id: u32) -> Option<&ZoneServer> {
        self.zs.iter().find(|z| z.id == id)
    }
    pub fn zone_mut(&mut self, id: u32) -> Option<&mut ZoneServer> {
        self.zs.iter_mut().find(|z| z.id == id)
    }
    pub fn zone_by_conn(&self, conn: ConnId) -> Option<u32> {
        self.zs.iter().find(|z| z.conn == conn).map(|z| z.id)
    }
    /// FindByName: strcasecmp on the zone short name
    pub fn find_zone_by_name(&self, name: &[u8]) -> Option<u32> {
        self.zs
            .iter()
            .find(|z| eq_nocase(&z.zone_name, name))
            .map(|z| z.id)
    }
    /// FindByZoneID: the non-instanced copy
    pub fn find_zone_by_zone_id(&self, zone_id: u32) -> Option<u32> {
        self.zs
            .iter()
            .find(|z| z.zone_id == zone_id && z.instance_id == 0)
            .map(|z| z.id)
    }
    pub fn find_zone_by_instance_id(&self, instance_id: u32) -> Option<u32> {
        self.zs
            .iter()
            .find(|z| z.instance_id == instance_id)
            .map(|z| z.id)
    }
    pub fn find_zone_by_port(&self, port: u16) -> Option<u32> {
        self.zs.iter().find(|z| z.client_port == port).map(|z| z.id)
    }

    /// ZoneName(id): None for an unknown zone (ZoneName(id, true) gives "UNKNOWN")
    pub fn zone_name(&self, zone_id: u32) -> Option<&[u8]> {
        self.zone_rows
            .iter()
            .find(|z| z.zoneidnumber == zone_id)
            .map(|z| &z.short_name[..])
    }
    pub fn zone_name_or_unknown(&self, zone_id: u32) -> Vec<u8> {
        self.zone_name(zone_id)
            .map_or(b"UNKNOWN".to_vec(), |n| n.to_vec())
    }
    pub fn zone_long_name_or_unknown(&self, zone_id: u32) -> Vec<u8> {
        self.zone_rows
            .iter()
            .find(|z| z.zoneidnumber == zone_id)
            .map_or(b"UNKNOWN".to_vec(), |z| z.long_name.clone())
    }
    /// ZoneID(name): the short name lower-cased; 0 when unknown
    pub fn zone_id_by_name(&self, name: &[u8]) -> u32 {
        let l = name.to_ascii_lowercase();
        self.zone_rows
            .iter()
            .find(|z| z.short_name == l)
            .map_or(0, |z| z.zoneidnumber)
    }

    // ---- sending ----

    /// The answer to a parcel purchase, to the buyer's zone. A refusal (`marker` 2) carries coin: with the
    /// buyer between zones it is held until they are in one.
    fn bazaar_answer_buyer(&mut self, buyer: u32, marker: u32, message: &[u8]) {
        let at = self
            .find_cle_by_character_id(buyer)
            .and_then(|c| self.cle(c))
            .map(|c| (c.zone, c.instance as u32));
        let sent = at.is_some_and(|(zone, instance)| {
            zone != 0
                && self.zones_send_to_zone_instance(zone, instance, ops::BazaarPurchase, message)
        });
        if !sent && marker == 2 {
            // held in memory only: this line is what a world that stops has left of the coin owed
            let s: BazaarPurchaseMessaging_Struct = read_padded(message);
            let (item, price, quantity) = (
                { s.trader_buy_struct.item_id },
                { s.trader_buy_struct.price },
                { s.trader_buy_struct.quantity },
            );
            eq_log::error!(
                "bazaar refund held for character [{buyer}], who is in no zone: item [{item}], [{quantity}] x [{price}] copper and the delivery fee"
            );
            self.bazaar_held.push((buyer, message.to_vec()));
        }
    }

    /// A character is in a zone: what was held for them goes there.
    pub(crate) fn bazaar_deliver_held(&mut self, buyer: u32) {
        let held: Vec<Vec<u8>> = self
            .bazaar_held
            .extract_if(.., |(cid, _)| *cid == buyer)
            .map(|(_, m)| m)
            .collect();
        for m in held {
            self.bazaar_answer_buyer(buyer, 2, &m);
        }
    }

    pub fn zone_send(&self, id: u32, op: u16, data: &[u8]) {
        if let Some(z) = self.zone(id) {
            self.conn_send(z.conn, op, data);
        }
    }
    pub fn zones_send_all(&self, op: u16, data: &[u8]) {
        for z in &self.zs {
            self.conn_send(z.conn, op, data);
        }
    }
    /// SendPacket(zone_id, pack): the first server with that zone id (any instance)
    pub fn zones_send_to_zone(&self, zone_id: u32, op: u16, data: &[u8]) -> bool {
        if let Some(z) = self.zs.iter().find(|z| z.zone_id == zone_id) {
            self.conn_send(z.conn, op, data);
            return true;
        }
        false
    }
    /// SendPacket(zone_id, instance_id, pack)
    pub fn zones_send_to_zone_instance(
        &self,
        zone_id: u32,
        instance: u32,
        op: u16,
        d: &[u8],
    ) -> bool {
        let inst = instance as u16 as u32;
        let z = if inst != 0 {
            self.zs.iter().find(|z| z.instance_id == inst)
        } else {
            self.zs
                .iter()
                .find(|z| z.zone_id == zone_id && z.instance_id == 0)
        };
        z.is_some_and(|z| self.conn_send(z.conn, op, d))
    }
    pub fn zones_send_booted(&self, op: u16, data: &[u8]) {
        for z in self.zs.iter().filter(|z| z.zone_id > 0) {
            self.conn_send(z.conn, op, data);
        }
    }
    pub fn zones_send_with_guild(&self, guild_id: u32, op: u16, data: &[u8]) {
        let servers = self.guild_zone_servers(guild_id);
        for z in &self.zs {
            for s in &servers {
                if z.id == *s && z.zone_id > 0 {
                    self.conn_send(z.conn, op, data);
                }
            }
        }
    }
    pub fn zones_send_with_gms(&self, op: u16, data: &[u8]) {
        let servers = self.zone_servers_with_gms();
        for z in &self.zs {
            for s in &servers {
                if z.id == *s && z.zone_id > 0 {
                    self.conn_send(z.conn, op, data);
                }
            }
        }
    }

    /// ZSList::SendEmoteMessage (vsnprintf into 1024 bytes first)
    pub fn send_emote(&self, to: &[u8], guild: u32, minstatus: i16, kind: u32, msg: &str) {
        self.send_emote_raw(
            to,
            guild,
            minstatus,
            kind,
            &fmt1024(&crate::text::bytes(msg)),
        );
    }

    /// ZSList::SendEmoteMessageRaw: to a zone by name, else by guild, GMs or everyone.
    pub fn send_emote_raw(&self, to: &[u8], guild: u32, minstatus: i16, kind: u32, msg: &[u8]) {
        let to = cpy(to, 64);
        let p = emote_packet(&to, guild, minstatus, kind, msg);
        if !to.is_empty()
            && let Some(z) = self.find_zone_by_name(&to)
        {
            self.zone_send(z, ops::EmoteMessage, &p);
        } else if guild > 0 {
            self.zones_send_with_guild(guild, ops::EmoteMessage, &p);
        } else if minstatus > 0 {
            self.zones_send_with_gms(ops::EmoteMessage, &p);
        } else {
            self.zones_send_all(ops::EmoteMessage, &p);
        }
    }

    /// ZoneServer::SendEmoteMessage: to this zone only
    pub fn zone_send_emote(
        &self,
        zs: u32,
        to: &[u8],
        guild: u32,
        minstatus: i16,
        kind: u32,
        msg: &str,
    ) {
        let m = fmt1024(&crate::text::bytes(msg));
        self.zone_send(
            zs,
            ops::EmoteMessage,
            &emote_packet(&cpy(to, 64), guild, minstatus, kind, &m),
        );
    }

    // ---- list management ----

    pub fn zones_add(&mut self, conn: ConnId, peer: SocketAddr) {
        let id = self.next_zs_id;
        self.next_zs_id += 1;
        self.zs.push(ZoneServer {
            id,
            uuid: crate::dz_mgr::new_uuid(),
            conn,
            peer,
            client_address: vec![],
            client_local_address: vec![],
            client_port: 0,
            ending: 0,
            is_booting_up: false,
            is_static: false,
            num_players: 0,
            compiled: vec![],
            zone_name: vec![],
            long_name: vec![],
            zone_id: 0,
            prev_zone_id: 0,
            // zone_boot_timer(5000) is running from the constructor
            boot_timer: Timer::new(5000),
            instance_id: 0,
            os_pid: 0,
            launcher_name: vec![],
            launched_name: vec![],
        });
        self.zone_send_group_ids(id);
    }

    /// ZSList::Remove + ~ZoneServer
    pub async fn zones_remove(&mut self, conn: ConnId) {
        let Some(i) = self.zs.iter().position(|z| z.conn == conn) else {
            return;
        };
        let (id, port, zone_id, inst, ending) = {
            let z = &self.zs[i];
            (z.id, z.client_port, z.zone_id, z.instance_id, z.ending)
        };
        if zone_id == ZONE_BAZAAR {
            self.db.clear_bazaar_zone(zone_id, inst).await;
        }
        self.zs.remove(i);
        if ending != 0 {
            self.release_held_clients(id, zone_id, inst);
        }
        if self.run {
            self.cle_remove_zs_ref(id);
        }
        if port != 0 {
            self.ports_free.push_back(port);
        }
    }

    pub fn zones_kill_all(&mut self) {
        let conns: Vec<ConnId> = self.zs.iter().map(|z| z.conn).collect();
        for c in conns {
            self.conn_disconnect(c);
        }
        self.zs.clear();
    }

    pub fn zone_add_player(&mut self, id: u32) {
        if let Some(z) = self.zone_mut(id) {
            z.num_players = z.num_players.wrapping_add(1);
        }
    }
    pub fn zone_remove_player(&mut self, id: u32) {
        if let Some(z) = self.zone_mut(id) {
            z.num_players = z.num_players.wrapping_sub(1);
        }
    }

    pub fn is_zone_locked(&self, zone_id: u16) -> bool {
        self.locked_zones.contains(&zone_id)
    }

    pub fn set_locked_zone(&mut self, zone_id: u16, lock: bool) -> bool {
        for z in self.locked_zones.iter_mut() {
            if lock && *z == 0 {
                *z = zone_id;
                return true;
            }
            if !lock && *z == zone_id {
                *z = 0;
                return true;
            }
        }
        false
    }

    /// NextGroupIDs: 1000 at a time
    pub fn next_group_ids(&mut self) -> (u32, u32) {
        let mut start = self.cur_group_id;
        self.cur_group_id = self.cur_group_id.wrapping_add(1000);
        if self.cur_group_id < start {
            start = 1;
            self.cur_group_id = 1001;
        }
        (start, self.cur_group_id - 1)
    }

    pub fn zone_send_group_ids(&mut self, id: u32) {
        let (start, end) = self.next_group_ids();
        let p = ServerGroupIDReply_Struct { start, end };
        self.zone_send(id, ops::GroupIDReply, &to_vec(&p));
    }

    /// GetAvailableZonePort
    pub fn available_zone_port(&mut self) -> u16 {
        self.ports_free.pop_front().unwrap_or(0)
    }

    /// ZoneServer::ChangeWID: to every zone
    pub fn zone_change_wid(&self, char_id: u32, wid: u32) {
        let p = ServerChangeWID_Struct {
            charid: char_id,
            newwid: wid,
        };
        self.zones_send_all(ops::ChangeWID, &to_vec(&p));
    }

    /// ZoneServer::LSBootUpdate(zone, instance, startup)
    pub fn zone_ls_boot_update(&mut self, id: u32, zone_id: u32, instance: u32, startup: bool) {
        if !self.cfg.update_stats {
            return;
        }
        let Some(z) = self.zone(id) else { return };
        let mut p: ZoneBoot_Struct = zeroed();
        if startup {
            set_cstr(&mut p.compile_time, &z.compiled.clone());
        }
        p.zone = zone_id;
        p.zone_wid = z.id;
        p.instance = instance;
        let op = if startup {
            ops::LSZoneStart
        } else {
            ops::LSZoneBoot
        };
        self.ls_send_all(op, &to_vec(&p));
    }

    pub fn zone_ls_sleep_update(&mut self, id: u32, zone_id: u32) {
        if !self.cfg.update_stats {
            return;
        }
        let mut p: ServerLSZoneSleep_Struct = zeroed();
        p.zone = zone_id;
        p.zone_wid = id;
        self.ls_send_all(ops::LSZoneSleep, &to_vec(&p));
    }

    /// ZSList::SendLSZones (on loginserver connect). LSBootUpdate(GetZoneID(), true) passes `true`
    /// as the instance id, so this sends ServerOP_LSZoneBoot with instance 1 (kept C++ bug).
    pub fn zones_send_ls_zones(&mut self) {
        let v: Vec<(u32, u32)> = self.zs.iter().map(|z| (z.id, z.zone_id)).collect();
        for (id, zone) in v {
            self.zone_ls_boot_update(id, zone, 1, false);
        }
    }

    /// ZoneServer::SetZone
    pub fn zone_set_zone(&mut self, id: u32, zone_id: u32, instance: u32, is_static: bool) {
        let short = self.zone_name_or_unknown(zone_id);
        let long = self.zone_long_name_or_unknown(zone_id);
        let Some(z) = self.zone_mut(id) else { return };
        z.is_booting_up = false;
        if zone_id != 0 {
            eq_log::info!(
                "[zone] Setting zone process to Zone [{}] [{}] zone_id [{}]{}{}",
                lossy(&long),
                lossy(&short),
                zone_id,
                if instance != 0 {
                    format!(" (Instance ID {instance})")
                } else {
                    String::new()
                },
                if is_static { " (Static)" } else { "" }
            );
        }
        let was = (z.zone_id, z.instance_id);
        z.zone_id = zone_id;
        z.instance_id = instance;
        if zone_id != 0 {
            z.prev_zone_id = zone_id;
        }
        let prev = z.prev_zone_id;
        if zone_id == 0 {
            self.cle_remove_zs_ref(id);
            if let Some(z) = self.zone_mut(id) {
                z.num_players = 0;
            }
            self.zone_ls_sleep_update(id, prev);
            if let Some(z) = self.zone_mut(id)
                && z.ending != 0
            {
                // 2 stays: the process is going, it must never be picked again
                if z.ending == 1 {
                    z.ending = 0;
                }
                self.release_held_clients(id, was.0, was.1);
            }
        }
        let Some(z) = self.zone_mut(id) else { return };
        z.is_static = is_static;
        z.zone_name = cpy(&short, 32);
        z.long_name = cpy(&long, 256);
        self.clients_zone_bootup(id);
        if let Some(z) = self.zone_mut(id) {
            z.boot_timer.restart();
        }
    }

    /// `ZONE_ENDING`: a zone about to shut down. Its clients wait here until it has let go of the
    /// zone (`zone_set_zone`), then boot it like any sleeping one. The echo tells the zone that
    /// whatever world sent it before has arrived.
    fn zone_ending(&mut self, id: u32, state: u8) {
        let Some(z) = self.zone_mut(id) else { return };
        z.ending = state;
        if state == 0 {
            self.clients_zone_bootup(id);
        } else {
            self.zone_send(id, ZONE_ENDING, &[state]);
        }
    }

    /// The zone server `zs` has let go of (`zone_id`, `instance`): the clients held for it enter
    /// again, and so do the logins it was told of and never answered.
    fn release_held_clients(&mut self, zs: u32, zone_id: u32, instance: u32) {
        for c in self.clients.iter_mut() {
            let unanswered = c.seen_character_select
                && c.enter_world_triggered
                && c.autobootup_timeout.enabled()
                && (c.zone_id, c.instance_id) == (zone_id, instance);
            if unanswered {
                c.enter_world_triggered = false;
            }
            if unanswered || c.zone_waiting_for_bootup == zs {
                c.zone_waiting_for_bootup = 0;
                self.clients_pending_enter.push(c.id);
            }
        }
    }

    /// ZoneServer::TriggerBootup
    pub fn zone_trigger_bootup(
        &mut self,
        id: u32,
        zone_id: u32,
        instance: u32,
        admin: &[u8],
        is_static: bool,
    ) {
        let Some(z) = self.zone_mut(id) else { return };
        z.is_booting_up = true;
        z.zone_id = zone_id;
        z.instance_id = instance;
        let mut s: ServerZoneStateChange_Struct = zeroed();
        s.zone_server_id = z.id;
        s.zone_id = if zone_id != 0 { zone_id } else { z.zone_id };
        s.instance_id = instance as u16;
        s.is_static = is_static as u8;
        set_cstr(&mut s.admin_name, admin);
        self.zone_send(id, ops::ZoneBootup, &to_vec(&s));
        self.zone_ls_boot_update(id, zone_id, instance, false);
    }

    /// ZSList::TriggerBootup: an already booted copy, else the first free zone process.
    pub fn zones_trigger_bootup(&mut self, zone_id: u32, instance: u32) -> u32 {
        if instance > 0 {
            if let Some(z) = self.zs.iter().find(|z| z.instance_id == instance) {
                return z.id;
            }
        } else if let Some(z) = self
            .zs
            .iter()
            .find(|z| z.zone_id == zone_id && z.instance_id == 0)
        {
            return z.id;
        }
        let Some(id) = self
            .zs
            .iter()
            .find(|z| z.zone_id == 0 && !z.is_booting_up && z.ending == 0)
            .map(|z| z.id)
        else {
            return 0;
        };
        self.zone_trigger_bootup(id, zone_id, instance, b"", false);
        id
    }

    /// SOPZoneBootup (#zonebootup)
    pub(crate) fn sop_zone_bootup(
        &mut self,
        admin: &[u8],
        zs_id: u32,
        zone_name: &[u8],
        is_static: bool,
    ) {
        let zone_id = self.zone_id_by_name(zone_name);
        if zone_id == 0 {
            self.send_emote(
                admin,
                0,
                status::PLAYER,
                chat::WHITE,
                &format!(
                    "Error: SOP_ZoneBootup: Zone '{}' not found in 'zone' table.",
                    lossy(zone_name)
                ),
            );
            return;
        }
        let mut zs = None;
        if zs_id != 0 {
            zs = self.zone(zs_id).map(|z| z.id);
        } else {
            self.send_emote(
                admin,
                0,
                status::PLAYER,
                chat::WHITE,
                "Error: SOP_ZoneBootup: Server ID must be specified.",
            );
        }
        let Some(zs) = zs else {
            self.send_emote(
                admin,
                0,
                status::PLAYER,
                chat::WHITE,
                "Error: SOP_ZoneBootup: Zoneserver not found.",
            );
            return;
        };
        if let Some(z2) = self.find_zone_by_name(zone_name) {
            self.send_emote(
                admin,
                0,
                status::PLAYER,
                chat::WHITE,
                &format!(
                    "Error: SOP_ZoneBootup: Zone '{}' already being hosted by Zoneserver ID {}.",
                    lossy(zone_name),
                    z2
                ),
            );
        } else {
            self.zone_trigger_bootup(zs, zone_id, 0, admin, is_static);
        }
    }

    /// ZSList::DropClient: every zone but `ignore`
    pub fn zones_drop_client(&self, ls_id: u32, ignore: u32) {
        let p = ServerZoneDropClient_Struct { lsid: ls_id };
        for z in self.zs.iter().filter(|z| z.id != ignore) {
            self.conn_send(z.conn, ops::DropClient, &to_vec(&p));
        }
    }

    pub fn zones_send_time_sync(&self) {
        self.zones_send_all(ops::SyncWorldTime, &to_vec(&self.worldclock.packet()));
    }

    /// ZSList::WorldShutDown (time and interval in seconds)
    pub fn world_shutdown(&mut self, time: u32, interval: u32) {
        if time > 0 {
            self.send_emote(
                b"",
                0,
                status::PLAYER,
                chat::SYSTEM,
                &format!(
                    "[SYSTEM] World will be shutting down in {} minutes.",
                    time / 60
                ),
            );
            let time = time.wrapping_mul(1000);
            let interval = interval.wrapping_mul(1000).max(5000);
            self.shutdown_timer.set_timer(time);
            self.reminder.set_timer(interval - 1000);
            self.reminder.set_at_trigger(interval);
            self.shutdown_timer.restart();
            self.reminder.restart();
        } else {
            self.send_emote(
                b"",
                0,
                status::PLAYER,
                chat::YELLOW,
                "[SYSTEM] World is shutting down.",
            );
            self.zones_send_all(ops::ShutdownAll, &[]);
            self.run = false;
        }
    }

    /// ZSList::Process + every zone's 100 ms boot timer
    pub fn zones_process(&mut self) {
        if self.shutdown_timer.check() {
            eq_log::info!(
                "[zone] Shutdown timer has expired. Telling all zones to shut down and exiting. (fake sigint)"
            );
            self.zones_send_all(ops::ShutdownAll, &[]);
            self.run = false;
        }
        if self.reminder.check() {
            let left = self.shutdown_timer.remaining() / 1000 / 60;
            self.send_emote(
                b"",
                0,
                status::PLAYER,
                chat::SYSTEM,
                &format!("[SYSTEM] World will be shutting down in {left} minutes."),
            );
        }
        let due: Vec<(u32, u32)> = self
            .zs
            .iter_mut()
            .filter_map(|z| {
                if z.boot_timer.check() {
                    z.boot_timer.disable();
                    Some((z.id, z.zone_id))
                } else {
                    None
                }
            })
            .collect();
        for (id, zone) in due {
            // LSBootUpdate(GetZoneID(), true): instance 1, startup false (kept C++ bug)
            self.zone_ls_boot_update(id, zone, 1, false);
        }
    }

    /// ZSList::SendZoneStatus (#zonestatus)
    fn send_zone_status(&self, to: &[u8], admin: i16, zs: u32) {
        let send = |out: &str| {
            self.zone_send(
                zs,
                ops::EmoteMessage,
                &emote_packet(
                    &cpy(to, 64),
                    0,
                    status::PLAYER,
                    chat::NPC_QUEST_SAY,
                    out.as_bytes(),
                ),
            )
        };
        self.zone_status_to(admin, &send);
    }

    /// SendZoneStatus into `send` (zone emotes, or the telnet console: lines are split at `^`)
    pub fn zone_status_to(&self, admin: i16, send: &dyn Fn(&str)) {
        let mut out = format!(
            "World Locked: {}^",
            if self.cfg.locked { "Yes" } else { "No" }
        );
        out.push_str("Zoneservers online:^");
        let (mut v, mut w, mut x, mut y, mut zc) = (0, 0, 0, 0, 0);
        for z in &self.zs {
            if z.is_static {
                zc += 1;
            } else if z.zone_id != 0 {
                w += 1;
            } else if !z.is_booting_up {
                v += 1;
            }
            let st = if z.is_static { "S" } else { "D" };
            if admin >= status::GM_LEAD_ADMIN {
                let data = if z.zone_id != 0 {
                    format!("{} ({})", lossy(&z.zone_name), z.zone_id)
                } else if z.is_booting_up {
                    "...".into()
                } else {
                    String::new()
                };
                out.push_str(&format!(
                    "#{:<3} :: {} :: {}:{:<5} :: {:2} :: {}:{} :: {} :: ({})",
                    z.id,
                    st,
                    z.peer.ip(),
                    z.peer.port(),
                    z.num_players,
                    lossy(&z.client_address),
                    z.client_port,
                    data,
                    z.os_pid
                ));
                if out.len() >= 3584 {
                    send(&out);
                    out.clear();
                } else {
                    out.push('^');
                }
                x += 1;
            } else if z.zone_id != 0 {
                out.push_str(&format!("  #{} {}  {}", z.id, st, lossy(&z.zone_name)));
                if out.len() >= 3584 {
                    send(&out);
                    out.clear();
                } else {
                    out.push('^');
                }
                x += 1;
            }
            y += 1;
        }
        out.push_str(&format!("{x} servers listed. {y} servers online.^"));
        out.push_str(&format!(
            "{zc} zones are static zones, {w} zones are booted zones, {v} zones available."
        ));
        send(&out);
    }

    fn list_locked_zones(&self, to: &[u8], zs: u32) {
        let mut n = 0;
        for &zid in self.locked_zones.iter().filter(|z| **z != 0) {
            n += 1;
            let m = format!(
                "Zone {} | Name: {} ({}) ID: {}",
                n,
                lossy(&self.zone_long_name_or_unknown(zid as u32)),
                lossy(&self.zone_name_or_unknown(zid as u32)),
                zid
            );
            self.zone_send(
                zs,
                ops::EmoteMessage,
                &emote_packet(&cpy(to, 64), 0, status::PLAYER, chat::WHITE, m.as_bytes()),
            );
        }
        let m = if n > 0 {
            format!("{n} Zones are locked.")
        } else {
            "There are no zones locked.".into()
        };
        self.zone_send_emote(zs, to, 0, status::PLAYER, chat::WHITE, &m);
    }

    /// ZSList::SendServerReload: reload world's own copy where world has one, then every zone
    /// (10 per second, staggered by reload_at_unix).
    pub async fn send_server_reload(&mut self, kind: i32, packet: Option<&[u8]>) {
        let mut r: Request = zeroed();
        if let Some(p) = packet {
            r = read_padded(p);
        }
        r.r#type = kind;
        // no_zone_boot_required: Opcodes, Rules, ContentFlags, Logs, Commands, PerlExportSettings,
        // DataBucketsCache, Quests, QuestsTimerReset, WorldRepop, WorldWithRespawn
        // (ServerReload::Type: Opcodes 20, Rules 24, ContentFlags 6, Logs 13, Commands 5, PerlExportSettings 21,
        // DataBucketsCache 7, Quests 22, QuestsTimerReset 23, WorldRepop 32, WorldWithRespawn 33)
        const NO_BOOT: [i32; 11] = [20, 24, 6, 13, 5, 21, 7, 22, 23, 32, 33];
        r.requires_zone_booted = (!NO_BOOT.contains(&kind)) as u8;
        match kind {
            20 => eq_log::info!(
                "[zone] Opcodes reload: the RoF2 opcode table is compiled in (eq-rof2)"
            ),
            24 => {
                let set = self.rules.active_name.clone();
                let db = self.db.clone();
                let mut c = db.conn().await;
                if let Some(c) = c.as_mut() {
                    self.rules.load(c, &set, true).await;
                }
                eq_log::instance().set_print_file_function_and_line(
                    self.rules.b("Logging:PrintFileFunctionAndLine"),
                );
            }
            13 => {
                // zonelist.cpp: LoadLogDatabaseSettings(), then PlayerEventLogs::ReloadSettings()
                let db = self.db.clone();
                if let Some(mut c) = db.conn().await
                    && let Err(e) = eq_log::instance().reload(&mut c).await
                {
                    eq_log::log!(General, MySQLError, "Reloading log settings failed: {e}");
                }
                self.player_events_reload().await;
                self.ucs_send(ops::ServerReloadRequest, &to_vec(&r));
                self.qs_send(ops::ServerReloadRequest, &to_vec(&r));
            }
            _ => {}
        }
        let now = eq_db_repos::now();
        let local = r.zone_server_id != 0;
        let mut counter = 0i64;
        for z in &self.zs {
            if r.zone_server_id != 0 && r.zone_server_id != z.id {
                continue;
            }
            r.reload_at_unix = if local { 0 } else { now + 1 + counter / 10 };
            self.conn_send(z.conn, ops::ServerReloadRequest, &to_vec(&r));
            counter += 1;
        }
    }

    // ---- ZoneServer::HandleMessage ----

    pub async fn zone_handle_message(&mut self, zs: u32, op: u16, p: &[u8]) {
        let n = p.len();
        let h = self.hooks.clone();
        if h.zone_message(self, zs, op, p) {
            return;
        }
        match op {
            0 | ops::KeepAlive | ops::ZAAuth => {}
            ops::LSZoneBoot => {
                if n == sz!(ZoneBoot_Struct)
                    && let Some(b) = read::<ZoneBoot_Struct>(p)
                    && let Some(z) = self.zone_mut(zs)
                {
                    z.compiled = cpy(&cstr(&b.compile_time), 25);
                }
            }
            ops::GroupInvite => {
                if n == sz!(GroupInvite_Struct)
                    && let Some(g) = read::<GroupInvite_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.invitee_name), op, p);
                }
            }
            ops::GroupFollow => {
                if n == sz!(ServerGroupFollow_Struct)
                    && let Some(g) = read::<ServerGroupFollow_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.gf.name1), op, p);
                }
            }
            ops::GroupFollowAck => {
                if n == sz!(ServerGroupFollowAck_Struct)
                    && let Some(g) = read::<ServerGroupFollowAck_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.Name), op, p);
                }
            }
            ops::GroupCancelInvite => {
                if n == sz!(GroupCancel_Struct)
                    && let Some(g) = read::<GroupCancel_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.name1), op, p);
                }
            }
            ops::GroupIDReq => self.zone_send_group_ids(zs),
            ops::GroupLeave | ops::GroupJoin => {
                if n == sz!(zsz::ServerGroupLeave_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::ForceGroupUpdate | ops::DisbandGroup => {
                if n == sz!(zsz::ServerDisbandGroup_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidAdd
            | ops::RaidRemove
            | ops::RaidDisband
            | ops::RaidLockFlag
            | ops::RaidChangeGroup
            | ops::UpdateGroup
            | ops::RaidGroupDisband
            | ops::RaidGroupLeader
            | ops::RaidLeader
            | ops::DetailsChange => {
                if n == sz!(zsz::ServerRaidGeneralAction_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidGroupAdd | ops::RaidGroupRemove => {
                if n == sz!(zsz::ServerRaidGroupAction_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidMOTD => {
                if n >= sz!(zsz::ServerRaidMOTD_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidNote => {
                if n >= sz!(zsz::ServerRaidNote_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::PlayerEvent => self.player_event(p),
            ops::SpawnCondition => {
                if n == sz!(ServerSpawnCondition_Struct)
                    && let Some(s) = read::<ServerSpawnCondition_Struct>(p)
                {
                    self.zones_send_to_zone_instance(s.zoneID, s.instanceID, op, p);
                }
            }
            ops::SpawnEvent => {
                if n == sz!(ServerSpawnEvent_Struct)
                    && let Some(s) = read::<ServerSpawnEvent_Struct>(p)
                {
                    self.zones_send_to_zone_instance(s.zoneID, 0, op, p);
                }
            }
            ops::ChannelMessage => self.channel_message(zs, p),
            ops::EmoteMessage => {
                // the C++ reads the struct and message without a size check
                if n < sz!(ServerEmoteMessage_Struct) {
                    return;
                }
                let sem: ServerEmoteMessage_Struct = read_padded(p);
                let msg = cstr_at(&p[sz!(ServerEmoteMessage_Struct)..]).to_vec();
                self.send_emote_raw(
                    &cstr(&sem.to),
                    sem.guilddbid,
                    sem.minstatus,
                    sem.r#type,
                    &msg,
                );
            }
            ops::VoiceMacro => {
                if n < sz!(ServerVoiceMacro_Struct) {
                    return;
                }
                let v: ServerVoiceMacro_Struct = read_padded(p);
                if v.Type == VOICE_MACRO_TELL {
                    let to = cstr(&v.To);
                    let cle = self.find_character(&to);
                    let target = cle
                        .and_then(|c| self.cle(c))
                        .filter(|c| c.online >= Status::Zoning && c.server.is_some());
                    match target.and_then(|c| c.server) {
                        Some(s) => self.zone_send(s, op, p),
                        None => self.send_emote(
                            &cstr(&v.From),
                            0,
                            status::PLAYER,
                            chat::WHITE,
                            &format!("'{} is not online at this time'", lossy(&to)),
                        ),
                    }
                } else {
                    self.zones_send_all(op, p);
                }
            }
            ops::RezzPlayer => {
                self.zones_send_all(op, p);
                if n >= sz!(RezzPlayer_Struct) {
                    let r: RezzPlayer_Struct = read_padded(p);
                    eq_log::info!(
                        "[zone] Sent Rez packet for [{}]",
                        lossy(&cstr(&r.rez.your_name))
                    );
                }
            }
            ops::RezzPlayerReject => {
                let to = cstr_at(p).to_vec();
                self.cl_send_packet(&to, op, p);
            }
            ops::MultiLineMsg => {
                if n < sz!(ServerMultiLineMsg_Struct) {
                    return;
                }
                let m: ServerMultiLineMsg_Struct = read_padded(p);
                self.cl_send_packet(&cstr(&m.to), op, p);
            }
            ZONE_ENDING => self.zone_ending(zs, p.first().copied().unwrap_or(0)),
            ops::SetZone => {
                if n != sz!(SetZone_Struct) {
                    return;
                }
                let Some(s) = read::<SetZone_Struct>(p) else {
                    return;
                };
                if s.zoneid != 0 && self.zone_name(s.zoneid).is_some() {
                    self.zone_set_zone(zs, s.zoneid, s.instanceid as u32, s.staticzone != 0);
                } else {
                    self.zone_set_zone(zs, 0, 0, false);
                }
            }
            ops::SetConnectInfo => {
                if n != sz!(ServerConnectInfo) {
                    return;
                }
                let Some(sci) = read::<ServerConnectInfo>(p) else {
                    return;
                };
                if sci.port == 0 {
                    // a zone that could not bind its port asks again: the old port goes to the end
                    // of the free ports
                    let old = self.zone_mut(zs).map_or(0, |z| z.client_port);
                    if old != 0 {
                        eq_log::info!("[zone] Zone gave back port [{old}]");
                        self.ports_free.push_back(old);
                    }
                    let port = self.available_zone_port();
                    if let Some(z) = self.zone_mut(zs) {
                        z.client_port = port;
                    }
                    let mut r: ServerConnectInfo = zeroed();
                    r.port = port;
                    self.zone_send(zs, ops::SetConnectInfo, &to_vec(&r));
                    eq_log::info!(
                        "[zone] Auto zone port configuration. Telling zone to use port [{port}]"
                    );
                } else {
                    if let Some(z) = self.zone_mut(zs) {
                        z.client_port = sci.port;
                    }
                    eq_log::info!("[zone] Zone specified port [{}]", { sci.port });
                }
                let Some(z) = self.zone_mut(zs) else { return };
                if sci.address[0] != 0 {
                    z.client_address = cpy(&cstr(&sci.address), 250);
                    eq_log::info!(
                        "[zone] Zone specified address [{}]",
                        lossy(&z.client_address)
                    );
                }
                if sci.local_address[0] != 0 {
                    z.client_local_address = cpy(&cstr(&sci.local_address), 250);
                    eq_log::info!(
                        "[zone] Zone specified local address [{}]",
                        lossy(&z.client_local_address)
                    );
                }
                if sci.process_id != 0 {
                    z.os_pid = sci.process_id;
                }
            }
            ops::SetLaunchName => {
                if n != sz!(LaunchName_Struct) {
                    return;
                }
                let Some(l) = read::<LaunchName_Struct>(p) else {
                    return;
                };
                if let Some(z) = self.zone_mut(zs) {
                    z.launcher_name = cstr(&l.launcher_name);
                    z.launched_name = cstr(&l.zone_name);
                    eq_log::info!(
                        "[zone] Zone started with name [{}] by launcher [{}]",
                        lossy(&z.launched_name),
                        lossy(&z.launcher_name)
                    );
                }
            }
            ops::ShutdownAll => {
                if n == 0 {
                    self.zones_send_all(op, p);
                    self.run = false;
                } else {
                    let w: WorldShutDown_Struct = read_padded(p);
                    if w.time == 0 && w.interval == 0 && self.shutdown_timer.enabled() {
                        self.shutdown_timer.disable();
                        self.reminder.disable();
                    } else {
                        self.shutdown_timer.set_timer(w.time);
                        self.reminder.set_timer(w.interval.wrapping_sub(1000));
                        self.reminder.set_at_trigger(w.interval);
                        self.shutdown_timer.restart();
                        self.reminder.restart();
                    }
                }
            }
            ops::ZoneShutdown => {
                let s: ServerZoneStateChange_Struct = read_padded(p);
                let admin = cstr(&s.admin_name);
                let target = if s.zone_server_id != 0 {
                    self.zone(s.zone_server_id).map(|z| z.id)
                } else if s.zone_id != 0 {
                    let name = self.zone_name(s.zone_id).map(|n| n.to_vec());
                    name.and_then(|n| self.find_zone_by_name(&n))
                } else if s.instance_id != 0 {
                    self.find_zone_by_instance_id(s.instance_id as u32)
                } else {
                    self.send_emote(
                        &admin,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        "Error: SOP_ZoneShutdown: Zone ID, Instance ID, nor Zone Short Name specified",
                    );
                    None
                };
                match target {
                    Some(t) => self.zone_send(t, op, p),
                    None => self.send_emote(
                        &admin,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        "Error: SOP_ZoneShutdown: zoneserver not found",
                    ),
                }
            }
            ops::ZoneBootup => {
                let s: ServerZoneStateChange_Struct = read_padded(p);
                // ZoneName(zone_id) is nullptr for an unknown zone (UB in the C++ ZoneID(nullptr)
                // path returns 0); an empty name reports "not found" the same way
                let name = self
                    .zone_name(s.zone_id)
                    .map(|n| n.to_vec())
                    .unwrap_or_default();
                self.sop_zone_bootup(
                    &cstr(&s.admin_name),
                    s.zone_server_id,
                    &name,
                    s.is_static != 0,
                );
            }
            ops::ZoneStatus => {
                if n >= 1 {
                    let z: ServerZoneStatus_Struct = read_padded(p);
                    self.send_zone_status(&cstr(&z.name), z.admin, zs);
                }
            }
            ops::AcceptWorldEntrance => {
                if n == sz!(WorldToZone_Struct) {
                    let w: WorldToZone_Struct = read_padded(p);
                    if let Some(c) = self.find_client_by_account_id(w.account_id) {
                        self.client_clearance(c, w.response);
                    }
                }
                // falls through into ZoneToZoneRequest in the C++ (no break), whose size check
                // then fails for this packet: nothing more happens
            }
            ops::ZoneToZoneRequest => self.zone_to_zone(zs, p),
            ops::ClientList => {
                if n != sz!(ServerClientList_Struct) {
                    eq_log::info!(
                        "[zone] Wrong size on ServerOP_ClientList. Got: [{n}], Expected: [{}]",
                        sz!(ServerClientList_Struct)
                    );
                    return;
                }
                if let Some(scl) = read::<ServerClientList_Struct>(p) {
                    self.cl_client_update(zs, &scl);
                }
            }
            ops::ClientListKA => {
                let count = p
                    .get(..4)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
                if n < 4 || n != 4 + 4 * count {
                    eq_log::info!("[zone] Wrong size on ServerOP_ClientListKA. Got: [{n}]");
                    return;
                }
                let wids: Vec<u32> = p[4..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect();
                self.cle_keepalive(&wids);
            }
            ops::Who => self.who_all_from_zone(zs, p).await,
            ops::RequestOnlineGuildMembers => {
                let s: ServerRequestOnlineGuildMembers_Struct = read_padded(p);
                self.send_online_guild_members(s.FromID, s.GuildID);
            }
            ops::ClientVersionSummary => {
                let s: ServerRequestClientVersionSummary_Struct = read_padded(p);
                self.send_client_version_summary(&cstr(&s.Name));
            }
            ops::FriendsWho => self.friends_who(zs, p).await,
            ops::LFGMatches => self.lfg_matches(p),
            ops::LFPMatches => self.lfp_matches(p),
            ops::LFPUpdate => self.lfp_update(p),
            ops::DeleteGuild
            | ops::GuildCharRefresh
            | ops::GuildMemberUpdate
            | ops::GuildPermissionUpdate
            | ops::GuildRankNameChange
            | ops::GuildRankUpdate
            | ops::RefreshGuild
            | ops::GuildMemberLevelUpdate
            | ops::GuildMemberPublicNote
            | ops::GuildChannel
            | ops::GuildURL
            | ops::GuildMemberRemove
            | ops::GuildMemberAdd
            | ops::GuildSendGuildList
            | ops::GuildMembersList => self.guild_zone_packet(op, p).await,
            ops::FlagUpdate => {
                if n >= 6 {
                    let acct = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    let admin = i16::from_le_bytes([p[4], p[5]]);
                    if let Some(c) = self.find_cle_by_account_id(acct)
                        && let Some(c) = self.cle_mut(c)
                    {
                        c.admin = admin as u16 as i16;
                    }
                }
                self.zones_send_all(op, p);
            }
            ops::GMGoto => self.gm_goto(zs, p),
            ops::Lock => {
                if n != sz!(ServerLock_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Lock. Got: [{n}]");
                    return;
                }
                let l: ServerLock_Struct = read_padded(p);
                self.cfg.locked = l.is_locked != 0;
                let what = if l.is_locked != 0 {
                    "locked"
                } else {
                    "unlocked"
                };
                if self.ls_connected_any() {
                    self.ls_send_status_all();
                    self.zone_send_emote(
                        zs,
                        &cstr(&l.character_name),
                        0,
                        status::PLAYER,
                        chat::YELLOW,
                        &format!("World {what}."),
                    );
                } else {
                    self.zone_send_emote(
                        zs,
                        &cstr(&l.character_name),
                        0,
                        status::PLAYER,
                        chat::YELLOW,
                        &format!("World {what}, but login server not connected."),
                    );
                }
            }
            ops::Motd => {
                if n != sz!(ServerMotd_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Motd. Got: [{n}]");
                    return;
                }
                // SetRule("MOTD", ...) names no rule, so it changes and saves nothing (kept C++ bug)
                let m: ServerMotd_Struct = read_padded(p);
                self.rules.set("MOTD", &lossy(&cstr(&m.motd)), true);
                self.zones_send_all(op, p);
            }
            ops::Uptime => {
                if n != sz!(ServerUptime_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Uptime. Got: [{n}]");
                    return;
                }
                let u: ServerUptime_Struct = read_padded(p);
                if u.zoneserverid == 0 {
                    let t = ms_to_time(now_ms());
                    self.zone_send_emote(
                        zs,
                        &cstr(&u.adminname),
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("Worldserver Uptime | {t}"),
                    );
                } else if self.zone(u.zoneserverid).is_some() {
                    self.zone_send(u.zoneserverid, op, p);
                }
            }
            ops::GetWorldTime => {
                eq_log::info!("[zone] Broadcasting a world time update");
                self.zone_send(zs, ops::SyncWorldTime, &to_vec(&self.worldclock.packet()));
            }
            ops::SetWorldTime => {
                if n < sz!(eqTimeOfDay) {
                    return;
                }
                let t: eqTimeOfDay = read_padded(p);
                self.worldclock.set(t.start_eqtime, t.start_realtime);
                let e = t.start_eqtime;
                eq_log::info!(
                    "[zone] New time = [{}]-[{}]-[{}] [{}]:[{}] ([{}])",
                    { e.year },
                    e.month,
                    e.day,
                    e.hour,
                    e.minute,
                    { t.start_realtime }
                );
                self.db
                    .save_time(e.minute, e.hour, e.day, e.month, e.year as u16)
                    .await;
                self.zones_send_time_sync();
            }
            ops::IPLookup => {
                if n < sz!(ServerGenericWorldQuery_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_IPLookup. Got: [{n}]");
                    return;
                }
                let q: ServerGenericWorldQuery_Struct = read_padded(p);
                let query = if n == sz!(ServerGenericWorldQuery_Struct) {
                    None
                } else {
                    Some(cstr_at(&p[sz!(ServerGenericWorldQuery_Struct)..]).to_vec())
                };
                self.send_cle_list(q.admin, &cstr(&q.from), zs, query.as_deref());
            }
            ops::LockZone => {
                if n < sz!(ServerLockZone_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_LockZone. Got: [{n}]");
                    return;
                }
                let l: ServerLockZone_Struct = read_padded(p);
                let admin = cstr(&l.adminname);
                match l.op {
                    0 => self.list_locked_zones(&admin, zs),
                    1 | 2 => {
                        let lock = l.op == 1;
                        let zid = l.zoneID;
                        let (long, short) = (
                            lossy(&self.zone_long_name_or_unknown(zid as u32)),
                            lossy(&self.zone_name_or_unknown(zid as u32)),
                        );
                        if self.set_locked_zone(zid, lock) {
                            self.send_emote(
                                b"",
                                0,
                                status::QUEST_TROUPE,
                                chat::WHITE,
                                &format!(
                                    "Zone {} | Name: {} ({}) ID: {}",
                                    if lock { "Locked" } else { "Unlocked" },
                                    long,
                                    short,
                                    zid
                                ),
                            );
                        } else {
                            let m = format!(
                                "Zone Failed to {} | Name: {} ({}) ID: {}",
                                if lock { "Lock" } else { "Unlock" },
                                long,
                                short,
                                zid
                            );
                            self.zone_send(
                                zs,
                                ops::EmoteMessage,
                                &emote_packet(&admin, 0, status::PLAYER, chat::WHITE, m.as_bytes()),
                            );
                        }
                    }
                    _ => {}
                }
            }
            ops::Revoke => {
                let r: RevokeStruct = read_padded(p);
                if let Some(c) = self.find_character(&cstr(&r.name))
                    && let Some(s) = self.cle(c).and_then(|c| c.server)
                {
                    self.zone_send(s, op, p);
                }
            }
            ops::SpawnPlayerCorpse => {
                let s: SpawnPlayerCorpse_Struct = read_padded(p);
                if let Some(z) = self.find_zone_by_zone_id(s.zone_id) {
                    self.zone_send(z, op, p);
                }
            }
            ops::Consent_Response => {
                let s: ServerOP_Consent_Struct = read_padded(p);
                let owner = if s.instance_id != 0 {
                    self.find_zone_by_instance_id(s.instance_id as u32)
                } else {
                    self.find_zone_by_zone_id(s.zone_id)
                };
                match owner {
                    Some(o) => self.zone_send(o, op, p),
                    None => eq_log::error!(
                        "[zone] Unable to locate zone record for zone id [{}] or instance id [{}] in zoneserver list for ServerOP_Consent_Response operation",
                        { s.zone_id },
                        { s.instance_id }
                    ),
                }
                // EQ::consent::Normal == 0
                if s.consent_type == 0
                    && let Some(c) = self.find_character(&cstr(&s.grantname))
                    && let Some(c) = self.cle(c)
                {
                    let granted = if c.instance != 0 {
                        self.find_zone_by_instance_id(c.instance as u32)
                    } else {
                        self.find_zone_by_zone_id(c.zone)
                    };
                    if let Some(g) = granted
                        && Some(g) != owner
                    {
                        self.zone_send(g, op, p);
                    }
                }
            }
            ops::InstanceUpdateTime => {
                let s: ServerInstanceUpdateTime_Struct = read_padded(p);
                if let Some(z) = self.find_zone_by_instance_id(s.instance_id as u32) {
                    self.zone_send(z, op, p);
                }
            }
            ops::QGlobalUpdate => {
                if n == sz!(zsz::ServerQGlobalUpdate_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::QGlobalDelete => {
                if n == sz!(zsz::ServerQGlobalDelete_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::AdventureRequest
            | ops::AdventureRequestCreate
            | ops::AdventureDataRequest
            | ops::AdventureFinish
            | ops::AdventureClickDoor
            | ops::AdventureLeave
            | ops::AdventureCountUpdate
            | ops::AdventureAssaCountUpdate
            | ops::AdventureZoneData
            | ops::AdventureLeaderboard => self.adventure_message(op, p).await,
            ops::LSAccountUpdate => self.ls_send_account_update(p),
            ops::DiscordWebhookMessage | ops::UCSMailMessage => self.ucs_send(op, p),
            ops::UCSServerStatusRequest => {
                // UCSServerStatus_Struct: available (u8), then port (u16) in the union
                if n < 3 {
                    return;
                }
                let port = u16::from_le_bytes([p[1], p[2]]);
                if let Some(z) = self.find_zone_by_port(port) {
                    let mut r = vec![0u8; 5];
                    r[0] = self.ucs_available as u8;
                    r[1..5].copy_from_slice(&now_ms().to_le_bytes());
                    self.zone_send(z, ops::UCSServerStatusReply, &r);
                }
            }
            ops::QueryServGeneric => self.qs_send(op, p),
            ops::CZDialogueWindow
            | ops::CZLDoNUpdate
            | ops::CZMarquee
            | ops::CZMessage
            | ops::CZMove
            | ops::CZSetEntityVariable
            | ops::CZSignal
            | ops::CZSpell
            | ops::CZTaskUpdate
            | ops::CameraShake
            | ops::Consent
            | ops::DepopAllPlayersCorpses
            | ops::DepopPlayerCorpse
            | ops::ItemStatus
            | ops::KickPlayer
            | ops::KillPlayer
            | ops::OOCMute
            | ops::OOZGroupMessage
            | ops::Petition
            | ops::RaidGroupSay
            | ops::RaidSay
            | ops::RefreshCensorship
            | ops::RezzPlayerAccept
            | ops::SpawnStatusChange
            | ops::TraderMessaging
            | ops::UpdateSpawn
            | ops::WWDialogueWindow
            | ops::WWLDoNUpdate
            | ops::WWMarquee
            | ops::WWMessage
            | ops::WWMove
            | ops::WWSetEntityVariable
            | ops::WWSignal
            | ops::WWSpell
            | ops::WWTaskUpdate
            | ops::ZonePlayer => self.zones_send_all(op, p),
            ops::ServerReloadRequest => {
                let r: Request = read_padded(p);
                self.send_server_reload(r.r#type, Some(p)).await;
            }
            ops::IsOwnerOnline => {
                if n != sz!(ServerIsOwnerOnline_Struct) {
                    return;
                }
                let Some(mut o) = read::<ServerIsOwnerOnline_Struct>(p) else {
                    return;
                };
                o.online = self.find_cle_by_account_id(o.account_id).is_some() as u8;
                if let Some(z) = self.find_zone_by_zone_id(o.zone_id as u32) {
                    self.zone_send(z, op, &to_vec(&o));
                }
            }
            ops::ChangeSharedMem => {
                // world reloads its item cache (shared memory) here; this port reads items from
                // the database when it needs them, so there is nothing to reload
                eq_log::info!("[zone] Loading items");
                self.zones_send_all(op, p);
            }
            ops::RequestTellQueue => {
                let r: ServerRequestTellQueue_Struct = read_padded(p);
                if let Some(c) = self.find_character(&cstr(&r.name))
                    && self.cle(c).is_some_and(|c| !c.tell_queue.is_empty())
                {
                    self.cle_process_tell_queue(c);
                }
            }
            ops::CZClientMessageString => {
                let b: CZClientMessageString_Struct = read_padded(p);
                self.cl_send_packet(&cstr(&b.client_name), op, p);
            }
            ops::SharedTaskRequest
            | ops::SharedTaskAddPlayer
            | ops::SharedTaskQuit
            | ops::SharedTaskUpdate
            | ops::SharedTaskRequestMemberlist
            | ops::SharedTaskRemovePlayer
            | ops::SharedTaskInviteAcceptedPlayer
            | ops::SharedTaskMakeLeader
            | ops::SharedTaskCreateDynamicZone
            | ops::SharedTaskPurgeAllCommand
            | ops::SharedTaskPlayerList
            | ops::SharedTaskLock
            | ops::SharedTaskEndByDz
            | ops::SharedTaskEnd
            | ops::SharedTaskKickPlayers => self.shared_task_zone_message(op, p).await,
            ops::DzCreated
            | ops::DzAddPlayer
            | ops::DzSaveInvite
            | ops::DzRequestInvite
            | ops::DzMakeLeader
            | ops::DzAddRemoveMember
            | ops::DzSwapMembers
            | ops::DzRemoveAllMembers
            | ops::DzGetMemberStatuses
            | ops::DzGetBulkMemberStatuses
            | ops::DzSetSecondsRemaining
            | ops::DzSetCompass
            | ops::DzSetSafeReturn
            | ops::DzSetZoneIn
            | ops::DzSetSwitchID
            | ops::DzMovePC
            | ops::DzLock
            | ops::DzReplayOnJoin
            | ops::DzLockout
            | ops::DzLockoutDuration
            | ops::DzCharacterLockout
            | ops::DzUpdateMemberStatus => self.dz_zone_message(op, p).await,
            ops::GuildTributeUpdate
            | ops::GuildTributeActivate
            | ops::GuildTributeOptInToggle
            | ops::RequestGuildActiveTributes
            | ops::RequestGuildFavorAndTimer
            | ops::GuildTributeUpdateDonations => self.guild_tribute_packet(op, p).await,
            ops::ParcelDelivery => {
                let s: Parcel_Struct = read_padded(p);
                if cstr(&s.send_to).is_empty() {
                    eq_log::error!(
                        "[zone] ServerOP_ParcelDelivery pack received with invalid character name of []"
                    );
                    return;
                }
                self.zones_send_booted(op, p);
            }
            ops::BazaarPurchase => {
                let s: BazaarPurchaseMessaging_Struct = read_padded(p);
                let trader = { s.trader_buy_struct.trader_id };
                let (marker, buyer) = ({ s.trader_buy_struct.already_sold }, { s.buyer_id });
                if marker != 0 {
                    // the trader's zone answered: it goes to the buyer's zone
                    self.bazaar_answer_buyer(buyer, marker, p);
                    return;
                }
                if trader == 0 {
                    return;
                }
                let served = self
                    .find_cle_by_character_id(trader)
                    .and_then(|c| self.cle(c))
                    .is_some_and(|c| {
                        self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p)
                    });
                if !served {
                    // nobody can take the item: the buyer's zone gives the coin back
                    let mut m = p.to_vec();
                    if m.len() >= 276 {
                        m[272..276].copy_from_slice(&2u32.to_le_bytes());
                    }
                    self.bazaar_answer_buyer(buyer, 2, &m);
                }
            }
            ops::BuyerMessaging => {
                let s: BuyerMessaging_Struct = read_padded(p);
                // BarterBuyerActions (eq_packet_structs.h)
                let action = s.action;
                match action {
                    BARTER_ADD | BARTER_REMOVE => {
                        if { s.buyer_id } == 0 {
                            return;
                        }
                        self.zones_send_booted(op, p);
                    }
                    BARTER_SELL | BARTER_QUERY => {
                        if let Some(c) = self.find_character(&cstr(&s.buyer_name))
                            && let Some(c) = self.cle(c)
                        {
                            self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p);
                        }
                    }
                    BARTER_FAILED | BARTER_COMPLETE => {
                        // the answer goes to the zone that asked (its zone and instance ride in the packet), not
                        // to wherever the seller is by now: the seller's items are held by the zone he sold from
                        let (zone, instance) = (s.zone_id, s.sub_action);
                        let routed =
                            zone != 0 && self.zones_send_to_zone_instance(zone, instance, op, p);
                        if !routed
                            && let Some(c) = self.find_character(&cstr(&s.seller_name))
                            && let Some(c) = self.cle(c)
                        {
                            self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p);
                        }
                    }
                    _ => {}
                }
                // (the C++ BuyerMessaging case has no break after its inner switch: it falls into
                // default and logs every routed message as an unknown opcode; that line is left out)
            }
            _ => eq_log::info!("[zone] Unknown ServerOPcode from zone {op:#06x}, size [{n}]"),
        }
    }

    /// ServerOP_ChannelMessage: UCS relay, tells (with the tell queue), and channel broadcast.
    fn channel_message(&mut self, zs: u32, p: &[u8]) {
        const HDR: usize = size::<ServerChannelMessage_Struct>();
        if p.len() < HDR {
            return;
        }
        let Some(mut scm) = read::<ServerChannelMessage_Struct>(p) else {
            return;
        };
        let msg = cstr_at(&p[HDR..]).to_vec();
        let from = cstr(&scm.from);
        let echo = |w: &World, scm: &mut ServerChannelMessage_Struct, queued: u8| {
            let Some(sender) = w.find_character(&from) else {
                return;
            };
            let Some(s) = w.cle(sender).and_then(|c| c.server) else {
                return;
            };
            scm.noreply = 1;
            scm.queued = queued;
            scm.chan_num = CHAN_TELL_ECHO;
            scm.deliverto = scm.from;
            let mut b = to_vec(scm);
            b.extend_from_slice(&p[HDR..]);
            w.zone_send(s, ops::ChannelMessage, &b);
        };
        if scm.chan_num == CHAN_UCS_RELAY {
            self.ucs_send_message(&from, &msg);
            return;
        }
        if scm.chan_num == CHAN_TELL || scm.chan_num == CHAN_TELL_ECHO {
            let deliverto = cstr(&scm.deliverto);
            if deliverto.first() == Some(&b'*') {
                // a tell to a console user (ConsoleServer::FindByAccountName, the first of that name): shown
                // there when it accepts messages, and the sender gets the tell back as its echo (deliverto =
                // from, noreply); no such user, or one that refuses messages, tells the sender it is offline
                let to = lossy(&deliverto[1..]).to_string();
                let con = self
                    .console
                    .iter()
                    .filter(|(_, c)| c.session.user == to)
                    .map(|(i, _)| *i)
                    .min();
                let accepted = con.is_some_and(|id| {
                    self.console
                        .get(&id)
                        .is_some_and(|c| c.session.accept_messages)
                });
                if let (Some(id), true) = (con, accepted) {
                    let m = lossy(&msg).to_string();
                    if let Some(c) = self.console.get_mut(&id) {
                        c.session.queue_message(&format!(
                            "[{}] tells {}, '{m}'",
                            lossy(&from),
                            lossy(&cstr(&scm.to))
                        ));
                    }
                    self.console_flush(id);
                    let mut back = scm;
                    back.deliverto = back.from;
                    back.noreply = 1;
                    let mut b = to_vec(&back);
                    b.extend_from_slice(&p[HDR..]);
                    self.cl_send_packet(&from, ops::ChannelMessage, &b);
                } else if con.is_none() || scm.noreply == 0 {
                    // (`!con || (!SendChannelMessage && !noreply)`: no such user ignores noreply)
                    self.send_emote(
                        &from,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("{} is not online at this time.", lossy(&cstr(&scm.to))),
                    );
                }
                return;
            }
            let cle = self.find_character(&deliverto).and_then(|c| self.cle(c));
            let Some(c) = cle else {
                if scm.noreply == 0 {
                    echo(self, &mut scm, 3);
                }
                return;
            };
            let (online, tells_off, admin, server, id) =
                (c.online, c.tells_off, c.admin, c.server, c.id);
            if online < Status::Zoning
                || (tells_off != 0
                    && ((scm.fromadmin as i16) < admin
                        || (scm.fromadmin as i16) < status::QUEST_TROUPE))
            {
                if scm.noreply == 0 {
                    echo(self, &mut scm, 3);
                }
            } else if online == Status::Zoning {
                if scm.noreply == 0 {
                    let full = self
                        .cle(id)
                        .is_some_and(|c| c.tell_queue_full(self.rules.i("World:TellQueueSize")));
                    if full {
                        echo(self, &mut scm, 2);
                    } else {
                        let mut q = scm;
                        q.noreply = 1;
                        self.cle_push_tell(id, &q, &msg);
                        echo(self, &mut scm, 1);
                    }
                }
            } else if server.is_none() {
                if scm.noreply == 0 {
                    let to = lossy(&cstr(&scm.to));
                    self.send_emote(
                        &from,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("You told {to}, '{to} is not contactable at this time'"),
                    );
                }
            } else if let Some(s) = server {
                self.zone_send(s, ops::ChannelMessage, p);
            }
            let _ = zs;
            return;
        }
        // Guild/Auction/OOC/Broadcast/GMSay also go to every telnet console that accepts messages
        {
            let (f, m) = (lossy(&from).to_string(), lossy(&msg).to_string());
            self.console_channel_message(scm.chan_num, &f, "", scm.guilddbid, &m);
        }
        if scm.guilddbid > 0 {
            self.zones_send_with_guild(scm.guilddbid, ops::ChannelMessage, p);
        } else if scm.chan_num == CHAN_GMSAY {
            self.zones_send_with_gms(ops::ChannelMessage, p);
        } else {
            self.zones_send_all(ops::ChannelMessage, p);
        }
    }

    /// ServerOP_ZoneToZoneRequest: egress zone asks; world finds/boots the ingress zone and
    /// tells both; the ingress zone's answer is passed back to the egress zone.
    fn zone_to_zone(&mut self, zs: u32, p: &[u8]) {
        if p.len() != size::<ZoneToZone_Struct>() {
            return;
        }
        let Some(mut ztz) = read::<ZoneToZone_Struct>(p) else {
            return;
        };
        let client = if self.cfg.update_stats {
            self.find_character(&cstr(&ztz.name))
        } else {
            None
        };
        let Some(me) = self.zone(zs) else { return };
        if me.zone_id == ztz.current_zone_id && me.instance_id == ztz.current_instance_id {
            if ztz.admin < status::QUEST_TROUPE
                && ztz.ignorerestrictions < 2
                && self.is_zone_locked(ztz.requested_zone_id as u16)
            {
                ztz.response = 0;
                self.zone_send(zs, ops::ZoneToZoneRequest, &to_vec(&ztz));
                return;
            }
            let mut ingress = if ztz.requested_instance_id != 0 {
                self.find_zone_by_instance_id(ztz.requested_instance_id)
            } else {
                self.find_zone_by_zone_id(ztz.requested_zone_id)
            };
            if ingress.is_some() {
                ztz.response = 1;
            } else {
                let id =
                    self.zones_trigger_bootup(ztz.requested_zone_id, ztz.requested_instance_id);
                if id != 0 {
                    eq_log::info!(
                        "[zone] ZoneToZone successfully booted a zone for character [{}] zone [{}] ({}) instance [{}] ({})",
                        lossy(&cstr(&ztz.name)),
                        lossy(&self.zone_name_or_unknown(ztz.requested_zone_id)),
                        { ztz.requested_zone_id },
                        { ztz.requested_instance_id },
                        id
                    );
                    ztz.response = 1;
                    ingress = self.zone(id).map(|z| z.id);
                } else {
                    eq_log::error!(
                        "[zone] failed to boot a zone for [{}]",
                        lossy(&cstr(&ztz.name))
                    );
                    ztz.response = 0;
                }
            }
            if ztz.response != 0
                && let Some(c) = client
            {
                self.cle_ls_zone_change(c, &ztz);
            }
            let b = to_vec(&ztz);
            self.zone_send(zs, ops::ZoneToZoneRequest, &b);
            if let Some(i) = ingress {
                self.zone_send(i, ops::ZoneToZoneRequest, &b);
            }
        } else {
            let egress = if ztz.current_instance_id != 0 {
                self.find_zone_by_instance_id(ztz.current_instance_id)
            } else {
                self.find_zone_by_zone_id(ztz.current_zone_id)
            };
            if let Some(e) = egress {
                self.zone_send(e, ops::ZoneToZoneRequest, p);
            }
        }
    }

    fn gm_goto(&mut self, zs: u32, p: &[u8]) {
        if p.len() != size::<ServerGMGoto_Struct>() {
            eq_log::info!("[zone] Wrong size on ServerOP_GMGoto. Got: [{}]", p.len());
            return;
        }
        let Some(g) = read::<ServerGMGoto_Struct>(p) else {
            return;
        };
        let (me, target) = (cstr(&g.myname), cstr(&g.gotoname));
        let t = lossy(&target);
        let err = |w: &World, m: String| {
            w.zone_send_emote(zs, &me, 0, status::PLAYER, chat::RED, &m);
        };
        match self.find_character(&target).and_then(|c| self.cle(c)) {
            Some(c) => match c.server {
                None => err(self, format!("Error: Cannot identify {t}'s zoneserver.")),
                Some(_) if c.anon == 1 && c.admin > g.admin => {
                    err(self, format!("Error: {t} not found."))
                }
                Some(s) => self.zone_send(s, ops::GMGoto, p),
            },
            None => err(self, format!("Error: {t} not found")),
        }
    }
}

const BARTER_SELL: u32 = 7;
const BARTER_COMPLETE: u32 = 9;
const BARTER_ADD: u32 = 26;
const BARTER_REMOVE: u32 = 27;
const BARTER_FAILED: u32 = 51;
/// internal to the Rust zones: the seller zone asks the buyer zone what became of a transaction
const BARTER_QUERY: u32 = 56;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_text() {
        assert_eq!(ms_to_time(0), "Unknown");
        assert_eq!(ms_to_time(999), "999 Milliseconds");
        assert_eq!(ms_to_time(1000), "1 Second");
        assert_eq!(ms_to_time(61_000), "1 Minute and 1 Second");
        assert_eq!(ms_to_time(3_661_000), "1 Hour, 1 Minute, and 1 Second");
        assert_eq!(
            ms_to_time(90_061_000),
            "1 Day, 1 Hour, 1 Minute, and 1 Second"
        );
        assert_eq!(ms_to_time(7_200_000), "2 Hours");
    }

    #[test]
    fn emote_layout() {
        // ServerEmoteMessage_Struct: to[64], guilddbid u32, minstatus i16, type u32, message
        let p = emote_packet(b"Bob", 7, 80, 15, b"hi");
        assert_eq!(p.len(), 74 + 3);
        assert_eq!(&p[..3], b"Bob");
        assert_eq!(&p[64..68], &7u32.to_le_bytes());
        assert_eq!(&p[68..70], &80i16.to_le_bytes());
        assert_eq!(&p[70..74], &15u32.to_le_bytes());
        assert_eq!(&p[74..], b"hi\0");
    }
}

#[cfg(test)]
pub(crate) mod barter_route_tests {
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;
    use crate::cle::{Cle, Status};
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    use crate::timer::Timer;
    use crate::world::Conn;

    pub(crate) type Rx = UnboundedReceiver<Vec<u8>>;

    fn world() -> World {
        let cfg = Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = unbounded_channel();
        World::new(cfg, Rules::default(), Db::offline(), tx)
    }

    pub(crate) fn add_zone(w: &mut World, id: u32, zone: u32, instance: u32) -> Rx {
        let (tx, rx) = unbounded_channel();
        w.conns.insert(
            u64::from(id),
            Conn {
                tx,
                kill: None,
                ident: None,
                peer: "127.0.0.1:1".parse().unwrap(),
            },
        );
        w.zs.push(ZoneServer {
            id,
            uuid: String::new(),
            conn: u64::from(id),
            peer: "127.0.0.1:1".parse().unwrap(),
            client_address: vec![],
            client_local_address: vec![],
            client_port: 0,
            ending: 0,
            is_booting_up: false,
            is_static: false,
            num_players: 0,
            compiled: vec![],
            zone_name: vec![],
            long_name: vec![],
            zone_id: zone,
            prev_zone_id: 0,
            boot_timer: Timer::disabled(1000),
            instance_id: instance,
            os_pid: 0,
            launcher_name: vec![],
            launched_name: vec![],
        });
        rx
    }

    fn got(rx: &mut Rx) -> usize {
        let mut n = 0;
        while rx.try_recv().is_ok() {
            n += 1;
        }
        n
    }

    fn msg(action: u32, zone: u32, instance: u32, seller: &str) -> Vec<u8> {
        let mut p = vec![0u8; 248];
        p[0..4].copy_from_slice(&action.to_le_bytes());
        p[4..8].copy_from_slice(&instance.to_le_bytes());
        p[8..12].copy_from_slice(&zone.to_le_bytes());
        p[12..16].copy_from_slice(&7u32.to_le_bytes());
        p[108..108 + seller.len()].copy_from_slice(seller.as_bytes());
        p
    }

    /// The opcodes a zone was sent
    fn ops_sent(rx: &mut Rx) -> Vec<u16> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|f| eq_servertalk::parse_message(&f[5..]).map(|(op, _)| op))
            .collect()
    }

    /// A zone that is ending takes nobody. Two players wait for it, and when it has let go it is booted
    /// once: in another process when this one is exiting, never in two.
    #[tokio::test]
    async fn an_ending_zone_holds_its_clients_and_boots_once() {
        for state in [1u8, 2] {
            let mut w = world();
            let mut free = add_zone(&mut w, 1, 0, 0);
            let mut ending = add_zone(&mut w, 2, 10, 0);
            w.attach_client_socket(std::sync::Arc::new(
                tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
            ));
            w.zone_handle_message(2, ZONE_ENDING, &[state]).await;
            assert_eq!(ops_sent(&mut ending), [ZONE_ENDING], "the echo");
            let ids: Vec<u64> = (1..=2u32)
                .map(|n| {
                    let id = w.add_test_client(n as u16, n);
                    let c = w.client_mut(id).unwrap();
                    (c.zone_id, c.charid) = (10, n);
                    id
                })
                .collect();
            for &id in &ids {
                w.client_enter_world(id, true).await;
                assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 2);
            }
            assert_eq!(w.zones_trigger_bootup(10, 0), 2, "still the one copy");
            assert!(ops_sent(&mut free).is_empty() && ops_sent(&mut ending).is_empty());
            w.zone_set_zone(2, 0, 0, false);
            w.clients_pending().await;
            let boots = |rx: &mut Rx| {
                ops_sent(rx)
                    .iter()
                    .filter(|o| **o == ops::ZoneBootup)
                    .count()
            };
            assert_eq!((boots(&mut free), boots(&mut ending)), (1, 0), "{state}");
            // an exiting process is never picked again, a sleeping one is
            assert_eq!(
                w.zones_trigger_bootup(20, 0),
                if state == 1 { 2 } else { 0 }
            );
        }
    }

    /// A zone that finds somebody on the way after all stays, and takes them.
    #[tokio::test]
    async fn a_zone_that_stays_takes_the_clients_it_held() {
        let mut w = world();
        let mut zone = add_zone(&mut w, 1, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        w.zone_handle_message(1, ZONE_ENDING, &[1]).await;
        let id = w.add_test_client(1, 10);
        let c = w.client_mut(id).unwrap();
        (c.zone_id, c.charid) = (10, 100);
        w.client_enter_world(id, true).await;
        ops_sent(&mut zone);
        w.zone_handle_message(1, ZONE_ENDING, &[0]).await;
        w.clients_pending().await;
        assert!(ops_sent(&mut zone).contains(&ops::ZoneIncClient));
    }

    /// An admission sent before world read `ZONE_ENDING` is never answered: the client is admitted
    /// again, to the zone world boots, when the old one has let go.
    #[tokio::test]
    async fn a_zone_that_ended_gives_back_an_admission_it_never_answered() {
        let mut w = world();
        let mut free = add_zone(&mut w, 1, 0, 0);
        let mut zone = add_zone(&mut w, 2, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        let id = w.add_test_client(1, 10);
        let c = w.client_mut(id).unwrap();
        (c.zone_id, c.charid, c.seen_character_select) = (10, 100, true);
        w.client_enter_world(id, true).await;
        assert!(ops_sent(&mut zone).contains(&ops::AcceptWorldEntrance));
        w.zone_handle_message(2, ZONE_ENDING, &[1]).await;
        w.zone_set_zone(2, 0, 0, false);
        w.clients_pending().await;
        assert!(ops_sent(&mut free).contains(&ops::ZoneBootup));
        assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 1);
    }

    /// A zone that asked and then crashed releases the clients held for it.
    #[tokio::test]
    async fn a_zone_that_crashes_while_ending_releases_its_clients() {
        let mut w = world();
        let mut free = add_zone(&mut w, 1, 0, 0);
        let _zone = add_zone(&mut w, 2, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        w.zone_handle_message(2, ZONE_ENDING, &[2]).await;
        let id = w.add_test_client(1, 10);
        let c = w.client_mut(id).unwrap();
        (c.zone_id, c.charid) = (10, 100);
        w.client_enter_world(id, true).await;
        w.zones_remove(2).await;
        w.clients_pending().await;
        assert!(ops_sent(&mut free).contains(&ops::ZoneBootup));
        assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 1);
    }

    /// A zone that never lets go does not keep a client waiting for ever.
    #[tokio::test]
    async fn a_held_client_times_out() {
        let mut w = world();
        let mut free = add_zone(&mut w, 1, 0, 0);
        let _zone = add_zone(&mut w, 2, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        w.zone_handle_message(2, ZONE_ENDING, &[1]).await;
        let id = w.add_test_client(1, 10);
        let c = w.client_mut(id).unwrap();
        (c.zone_id, c.charid) = (10, 100);
        w.client_enter_world(id, true).await;
        assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 2);
        w.client_mut(id).unwrap().autobootup_timeout.trigger();
        w.clients_process().await;
        let c = w.client(id).unwrap();
        assert_eq!((c.zone_id, c.zone_waiting_for_bootup), (0, 0));
        w.zone_set_zone(2, 0, 0, false);
        w.clients_pending().await;
        assert!(!ops_sent(&mut free).contains(&ops::ZoneBootup));
    }

    /// A refused bazaar parcel purchase carries the buyer's coin: while the buyer is between zones it waits,
    /// and reaches the zone they arrive in.
    #[tokio::test]
    async fn a_refusal_for_a_zoning_buyer_is_delivered_on_arrival() {
        let mut w = world();
        let mut old = add_zone(&mut w, 1, 10, 0);
        let mut new = add_zone(&mut w, 2, 20, 0);
        let mut c = Cle::blank(1);
        c.char_id = 9;
        c.online = Status::Zoning;
        w.cles.push(c);
        let mut m = vec![0u8; 320];
        m[272..276].copy_from_slice(&2u32.to_le_bytes());
        m[308..312].copy_from_slice(&9u32.to_le_bytes());
        w.zone_handle_message(1, ops::BazaarPurchase, &m).await;
        assert_eq!((got(&mut old), got(&mut new)), (0, 0));
        let mut scl: ServerClientList_Struct = zeroed();
        scl.wid = 1;
        scl.charid = 9;
        scl.zone = 20;
        w.cl_client_update(2, &scl);
        assert_eq!(got(&mut new), 1);
        // once
        w.cl_client_update(2, &scl);
        assert_eq!(got(&mut new), 0);
    }

    /// The buyer is listed in a zone that no zone server serves (it just went away): the coin waits.
    #[tokio::test]
    async fn a_refusal_for_a_zone_that_is_gone_is_held() {
        let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let before = eq_log::instance().capture_console(Some(sink.clone()));
        let mut w = world();
        let mut new = add_zone(&mut w, 2, 20, 0);
        let mut c = Cle::blank(1);
        c.char_id = 9;
        c.zone = 30;
        c.online = Status::InZone;
        w.cles.push(c);
        let mut m = vec![0u8; 320];
        m[272..276].copy_from_slice(&2u32.to_le_bytes());
        m[308..312].copy_from_slice(&9u32.to_le_bytes());
        m[268..272].copy_from_slice(&125u32.to_le_bytes());
        w.zone_handle_message(1, ops::BazaarPurchase, &m).await;
        eq_log::instance().capture_console(before);
        let lines = sink.lock().unwrap().clone();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("held for character [9") && l.contains("[125] copper")),
            "{lines:?}"
        );
        let mut scl: ServerClientList_Struct = zeroed();
        scl.wid = 1;
        scl.charid = 9;
        scl.zone = 20;
        w.cl_client_update(2, &scl);
        assert_eq!(got(&mut new), 1);
    }

    /// ZoneServer::HandleMessage's tell to a console user (`*name`): shown on a console that accepts messages,
    /// with the tell sent back to the sender's zone (deliverto = sender, noreply); otherwise the sender is told
    /// "<to> is not online at this time." Before, the sender got nothing either way.
    #[tokio::test]
    async fn a_tell_to_a_console_user_echoes_or_says_offline() {
        let mut w = world();
        let mut zone = add_zone(&mut w, 1, 10, 0);
        let mut c = Cle::blank(1);
        c.name = b"Sender".to_vec();
        c.zone = 10;
        c.server = Some(1);
        c.online = Status::InZone;
        w.cles.push(c);
        let tell = |noreply: u8| {
            let mut scm: ServerChannelMessage_Struct = zeroed();
            scm.from[..6].copy_from_slice(&[83, 101, 110, 100, 101, 114].map(|b: u8| b as _));
            scm.to[..4].copy_from_slice(&[42, 79, 112, 115].map(|b: u8| b as _));
            scm.deliverto[..4].copy_from_slice(&[42, 79, 112, 115].map(|b: u8| b as _));
            scm.chan_num = CHAN_TELL;
            scm.noreply = noreply;
            let mut b = to_vec(&scm);
            b.extend_from_slice(b"hello\0");
            b
        };
        let said = |rx: &mut Rx| -> Vec<(u16, Vec<u8>)> {
            let mut v = vec![];
            while let Ok(f) = rx.try_recv() {
                if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                    v.push((op, d.to_vec()));
                }
            }
            v
        };
        // nobody named Ops: offline, even with noreply
        w.zone_handle_message(1, ops::ChannelMessage, &tell(1))
            .await;
        let got = said(&mut zone);
        assert!(
            got.iter().any(|(op, d)| *op == ops::EmoteMessage
                && String::from_utf8_lossy(d).contains("*Ops is not online at this time.")),
            "{got:?}"
        );
        // a console user that accepts messages: shown there, the tell goes back to the sender
        let (tx, mut con) = unbounded_channel();
        let mut session = crate::console::Session::new(&"127.0.0.1:1".parse().unwrap());
        session.user = "Ops".into();
        session.accept_messages = true;
        w.console
            .insert(5, crate::console_cmds::ConsoleConn { session, tx });
        w.zone_handle_message(1, ops::ChannelMessage, &tell(0))
            .await;
        let mut shown = String::new();
        while let Ok(b) = con.try_recv() {
            shown += &String::from_utf8_lossy(&b);
        }
        assert!(shown.contains("[Sender] tells *Ops, 'hello'"), "{shown}");
        let back = said(&mut zone);
        let echo = back
            .iter()
            .find(|(op, _)| *op == ops::ChannelMessage)
            .expect("the tell back to the sender");
        let e: ServerChannelMessage_Struct = read(&echo.1).unwrap();
        assert_eq!((cstr(&e.deliverto), e.noreply), (b"Sender".to_vec(), 1));
        // one that refuses messages: offline, unless noreply
        w.console.get_mut(&5).unwrap().session.accept_messages = false;
        w.zone_handle_message(1, ops::ChannelMessage, &tell(1))
            .await;
        assert!(said(&mut zone).is_empty());
        w.zone_handle_message(1, ops::ChannelMessage, &tell(0))
            .await;
        assert!(
            said(&mut zone)
                .iter()
                .any(|(op, _)| *op == ops::EmoteMessage)
        );
    }

    /// A zone that asks for a port a second time (it could not bind the first) gets the next free port,
    /// and the first goes to the end of the free ports.
    #[tokio::test]
    async fn a_zone_that_asks_again_gets_the_next_port() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 0, 0);
        let ask = to_vec(&zeroed::<ServerConnectInfo>());
        w.zone_handle_message(1, ops::SetConnectInfo, &ask).await;
        assert_eq!(w.zs[0].client_port, 7000);
        w.zone_handle_message(1, ops::SetConnectInfo, &ask).await;
        assert_eq!(w.zs[0].client_port, 7001);
        assert_eq!(w.ports_free, [7002, 7000]);
        assert_eq!(got(&mut rx), 2);
    }

    /// A player who drops on the way into a zone and logs in again at once: the entry left behind
    /// still has the character's name, and it must not take the tells for the new one.
    #[tokio::test]
    async fn entering_the_world_takes_over_the_entry_the_character_left_behind() {
        let mut w = world();
        let _zone = add_zone(&mut w, 1, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        let mut old = Cle::blank(1);
        (old.account_id, old.char_id, old.online) = (10, 100, Status::Zoning);
        old.name = b"Alice".to_vec();
        old.tell_queue = vec![b"a queued tell".to_vec()];
        w.cles.push(old);
        // somebody else on the way into a zone, and the same character's entry in a zone, are left alone
        for (n, account, char_id, online) in
            [(50, 20, 200, Status::Zoning), (51, 10, 100, Status::InZone)]
        {
            let mut c = Cle::blank(n);
            (c.account_id, c.char_id, c.online) = (account, char_id, online);
            c.name = b"Other".to_vec();
            c.tell_queue = vec![b"kept".to_vec()];
            w.cles.push(c);
        }
        let id = w.add_test_client(1, 10);
        let c = w.client_mut(id).unwrap();
        (c.zone_id, c.charid, c.char_name) = (10, 100, b"Alice".to_vec());
        let cle = c.cle.unwrap();
        w.client_enter_world(id, false).await;
        assert_eq!(w.find_character(b"Alice"), Some(cle));
        assert_eq!(w.cle(cle).unwrap().tell_queue, [b"a queued tell".to_vec()]);
        for (n, online) in [(50, Status::Zoning), (51, Status::InZone)] {
            let c = w.cle(n).unwrap();
            assert_eq!((c.online, c.tell_queue.len()), (online, 1), "{n}");
        }
    }

    /// The answer of a barter sale goes to the zone and instance that asked, not to wherever the seller has
    /// moved since; with no zone named it falls back to the seller's name.
    #[tokio::test]
    async fn a_barter_answer_goes_back_to_the_zone_that_asked() {
        let mut w = world();
        let mut origin = add_zone(&mut w, 1, 10, 0);
        let mut other = add_zone(&mut w, 2, 20, 0);
        let mut inst = add_zone(&mut w, 3, 30, 77);
        // the seller is now in zone 20
        let mut c = Cle::blank(1);
        c.name = b"Seller".to_vec();
        c.zone = 20;
        c.online = Status::InZone;
        w.cles.push(c);
        for action in [BARTER_COMPLETE, BARTER_FAILED] {
            w.zone_handle_message(9, ops::BuyerMessaging, &msg(action, 10, 0, "Seller"))
                .await;
            assert_eq!(got(&mut origin), 1, "the zone that asked");
            assert_eq!(got(&mut other), 0);
        }
        // an instance
        w.zone_handle_message(
            9,
            ops::BuyerMessaging,
            &msg(BARTER_COMPLETE, 30, 77, "Seller"),
        )
        .await;
        assert_eq!(got(&mut inst), 1);
        assert_eq!(got(&mut origin), 0);
        // no zone named: by the seller's name
        w.zone_handle_message(9, ops::BuyerMessaging, &msg(BARTER_FAILED, 0, 0, "Seller"))
            .await;
        assert_eq!(got(&mut other), 1);
        // a zone that is not running: by name too
        w.zone_handle_message(9, ops::BuyerMessaging, &msg(BARTER_FAILED, 99, 0, "Seller"))
            .await;
        assert_eq!(got(&mut other), 1);
        // the question goes to the buyer by name
        let mut q = msg(BARTER_QUERY, 10, 0, "Seller");
        q[20..25].copy_from_slice(b"Buyer");
        let mut b = Cle::blank(2);
        b.name = b"Buyer".to_vec();
        b.zone = 20;
        b.online = Status::InZone;
        w.cles.push(b);
        w.zone_handle_message(9, ops::BuyerMessaging, &q).await;
        assert_eq!(got(&mut other), 1);
    }
}
