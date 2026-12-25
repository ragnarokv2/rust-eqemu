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

mod messages;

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
}

const BARTER_SELL: u32 = 7;
const BARTER_COMPLETE: u32 = 9;
const BARTER_ADD: u32 = 26;
const BARTER_REMOVE: u32 = 27;
const BARTER_FAILED: u32 = 51;
/// internal to the Rust zones: the seller zone asks the buyer zone what became of a transaction
const BARTER_QUERY: u32 = 56;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod barter_route_tests;
