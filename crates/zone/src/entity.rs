//! EntityList (zone/entity.cpp): the zone's clients and the id pool, and the fan-out helpers.
//! This port has no NPCs, doors, objects or corpses yet, so the mob list is the client list.

use std::collections::{BTreeMap, VecDeque};

use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::client::Client;
use crate::pod;
use crate::servertalk::*;
use crate::structs::emu::{
    ServerClientList_Struct, SpawnAppearance_Struct, TimeOfDay_Struct, ZoneChange_Struct,
    ZoneToZone_Struct,
};
use crate::{Server, log};

pub struct EntityList {
    pub clients: BTreeMap<u16, Client>,
    pub corpses: BTreeMap<u16, crate::death::NpcCorpse>,
    pub doors: BTreeMap<u16, crate::doors::Door>,
    pub objects: BTreeMap<u16, crate::doors::Object>,
    pub free_ids: VecDeque<u16>,
}

impl Default for EntityList {
    /// EntityList(): ids 1..=1500 are free.
    fn default() -> Self {
        EntityList {
            clients: BTreeMap::new(),
            corpses: BTreeMap::new(),
            doors: BTreeMap::new(),
            objects: BTreeMap::new(),
            free_ids: (1..=1500).collect(),
        }
    }
}

impl EntityList {
    /// GetFreeID: the pool, else the first unused id above 1500.
    pub fn get_free_id(&mut self) -> u16 {
        if let Some(id) = self.free_ids.pop_front() {
            return id;
        }
        let mut id: u16 = 1500;
        loop {
            id = id.wrapping_add(1);
            if !self.clients.contains_key(&id)
                && !self.corpses.contains_key(&id)
                && !self.doors.contains_key(&id)
                && !self.objects.contains_key(&id)
            {
                return id;
            }
        }
    }

    /// GetFreeID with the NPCs counted as used ids above the pool.
    pub fn get_free_id_with(&mut self, npcs: &BTreeMap<u16, crate::npc::Npc>) -> u16 {
        if let Some(id) = self.free_ids.pop_front() {
            return id;
        }
        let mut id: u16 = 1500;
        loop {
            id = id.wrapping_add(1);
            if !self.clients.contains_key(&id)
                && !npcs.contains_key(&id)
                && !self.corpses.contains_key(&id)
                && !self.doors.contains_key(&id)
                && !self.objects.contains_key(&id)
            {
                return id;
            }
        }
    }

    /// AddClient, with the NPC ids taken.
    pub fn add_client_with(&mut self, mut c: Client, npcs: &BTreeMap<u16, crate::npc::Npc>) -> u16 {
        let id = self.get_free_id_with(npcs);
        c.id = id;
        self.clients.insert(id, c);
        id
    }

    /// AddClient
    pub fn add_client(&mut self, mut c: Client) -> u16 {
        let id = self.get_free_id();
        c.id = id;
        self.clients.insert(id, c);
        id
    }

    /// RemoveMob for a client: the id goes back to the pool.
    pub fn remove_client(&mut self, id: u16) -> Option<Client> {
        let c = self.clients.remove(&id)?;
        self.free_ids.push_back(id);
        Some(c)
    }

    /// GetClientByName (case-insensitive, like strcasecmp)
    pub fn by_name(&self, name: &[u8]) -> Option<u16> {
        self.clients
            .values()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .map(|c| c.id)
    }

    pub fn by_lsid(&self, lsid: u32) -> Option<u16> {
        self.clients
            .values()
            .find(|c| c.lsaccountid == lsid)
            .map(|c| c.id)
    }

    pub fn by_char_id(&self, cid: u32) -> Option<u16> {
        self.clients
            .values()
            .find(|c| c.character_id == cid)
            .map(|c| c.id)
    }

    pub fn by_account_id(&self, aid: u32) -> Option<u16> {
        self.clients
            .values()
            .find(|c| c.account_id == aid)
            .map(|c| c.id)
    }

    /// QueueClients(sender, app, ignore_sender): every client, as QueuePacket(.., CLIENT_CONNECTED).
    pub fn queue_clients(
        &mut self,
        sender: Option<u16>,
        ignore_sender: bool,
        op: EmuOp,
        data: &[u8],
    ) {
        for c in self.clients.values_mut() {
            if !ignore_sender || Some(c.id) != sender {
                c.queue_connected(op, data.to_vec());
            }
        }
    }

    /// QueueCloseClients: clients nearer than `distance` (2D+Z squared distance) to the sender.
    /// shortcut: the C++ walks the sender's close-mob cache; this walks every client (same
    /// distance test), which is fine at this port's client counts.
    pub fn queue_close_clients(
        &mut self,
        sender: u16,
        ignore_sender: bool,
        distance: f32,
        op: EmuOp,
        data: &[u8],
    ) {
        let Some(pos) = self.clients.get(&sender).map(|c| c.position) else {
            return;
        };
        let d2 = distance * distance;
        for c in self.clients.values_mut() {
            if ignore_sender && c.id == sender {
                continue;
            }
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            if dx * dx + dy * dy + dz * dz >= d2 || !c.connected() {
                continue;
            }
            c.queue(op, data.to_vec());
        }
    }
}

impl Server {
    /// The shared mob state of an entity (client or NPC), for code that does not care which.
    pub fn mob_mut(&mut self, id: u16) -> Option<&mut crate::mob::MobState> {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            return Some(&mut c.mob);
        }
        self.npcs.npcs.get_mut(&id).map(|n| &mut n.mob)
    }

    /// EntityList::UpdateWho(iSendFullUpdate)
    pub fn update_who_all(&mut self, full: bool) {
        if !self.world.connected() || self.zone.is_none() {
            return;
        }
        if full {
            let ids: Vec<u16> = self
                .entity
                .clients
                .values()
                .filter(|c| c.in_zone())
                .map(|c| c.id)
                .collect();
            for id in ids {
                self.client_update_who(id, 0);
            }
            return;
        }
        let wids: Vec<u32> = self
            .entity
            .clients
            .values()
            .filter(|c| c.in_zone())
            .map(|c| c.wid)
            .collect();
        let mut b = (wids.len() as u32).to_le_bytes().to_vec();
        for w in wids {
            b.extend(w.to_le_bytes());
        }
        self.world.send(OP_CLIENT_LIST_KA, &b);
    }

    /// Client::UpdateWho(remove)
    pub fn client_update_who(&mut self, id: u16, remove: u8) {
        let Some(z) = &self.zone else { return };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.account_id == 0 || !self.world.connected() {
            return;
        }
        let s: ServerClientList_Struct = c.who_struct(remove, z.zone_id, z.instance_id);
        self.world.send(OP_CLIENT_LIST, pod::bytes(&s));
    }

    /// EntityList::MessageStatus: every client with status >= min_status (guild filter unported:
    /// guilds are not loaded, so a guild-only message reaches no one).
    pub fn message_status(&mut self, guild: u32, min_status: i16, typ: u32, msg: &[u8]) {
        let text = eq_db_repos::latin1_decode(msg);
        for c in self.entity.clients.values_mut() {
            if c.admin >= min_status && (guild == 0 || c.guild_id == guild) {
                c.message(typ, &text);
            }
        }
    }

    /// ServerOP_ZoneToZoneRequest answered by world for one of our clients.
    pub async fn zone_to_zone_reply(&mut self, ztz: &ZoneToZone_Struct) {
        let Some(id) = self.entity.by_name(&pod::cstr(&ztz.name)) else {
            return;
        };
        let mut zc2: ZoneChange_Struct = pod::zeroed();
        let response = ztz.response;
        if response <= 0 {
            zc2.success = -1; // ZoningMessage::ZoneNotReady
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.pp.zone_id = ztz.current_zone_id as u16;
                c.pp.zoneInstance = ztz.current_instance_id as u16;
                c.zoning = false;
                c.lock_save_position = false;
            }
            log!(
                Zoning,
                "ZoneToZone (ZoneNotReady) client [{}]",
                String::from_utf8_lossy(&pod::cstr(&ztz.name))
            );
        } else {
            self.client_update_who(id, 1);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                pod::strn0cpy(&mut zc2.char_name, &c.name);
                zc2.zoneID = ztz.requested_zone_id as u16;
                zc2.instanceID = ztz.requested_instance_id as u16;
                zc2.success = 1;
                c.pp.zone_id = ztz.requested_zone_id as u16;
                c.pp.zoneInstance = ztz.requested_instance_id as u16;
                // ignorerestrictions 3 = GoToSafeCoords: not ported
            }
        }
        // Mob::SetZone -> SaveCharacterData
        self.client_save_character_data(id).await;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.queue(OP_ZoneChange, pod::to_vec(&zc2));
        match response {
            -2 => c.message(
                crate::worldserver::chat::RED,
                "You do not own the required locations to enter this zone.",
            ),
            -1 => c.message(
                crate::worldserver::chat::RED,
                "The zone is currently full, please try again later.",
            ),
            0 => c.message(
                crate::worldserver::chat::RED,
                "All zone servers are taken at this time, please try again later.",
            ),
            _ => {}
        }
    }

    /// ServerOP_ChangeWID
    pub fn set_client_wid(&mut self, charid: u32, wid: u32) {
        if let Some(id) = self.entity.by_char_id(charid)
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.wid = wid;
        }
    }

    /// The OP_TimeOfDay broadcast of ServerOP_SyncWorldTime (QueueClients(0, outapp, false)).
    pub fn queue_clients_time_of_day(&mut self, tod: &TimeOfDay_Struct) {
        self.entity
            .queue_clients(None, false, OP_TimeOfDay, pod::bytes(tod));
    }

    /// weatherSend(nullptr)
    pub fn queue_clients_weather(&mut self, p: &[u8]) {
        self.entity.queue_clients(None, false, OP_Weather, p);
    }

    /// entity_list.Save()
    pub async fn save_all(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            self.client_save(id, 0).await;
        }
    }

    /// ServerOP_ZoneIncClient / DropClient: a client already here with that login is kicked and saved.
    pub async fn kick_and_save_lsid(&mut self, lsid: u32, why: &str) {
        if let Some(id) = self.entity.by_lsid(lsid) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.kick(why);
            }
            self.client_save(id, 0).await;
        }
    }

    /// Zone::Shutdown: save and WorldKick every client.
    pub async fn save_and_world_kick_all(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            self.client_save(id, 0).await;
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.world_kick();
            }
        }
    }

    /// entity_list.Clear() in ~Zone: the clients go (their streams close).
    pub fn entity_clear(&mut self) {
        self.entity.free_ids.extend(self.entity.corpses.keys());
        self.entity.corpses.clear();
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            if let Some(c) = self.entity.remove_client(id) {
                self.release_stream(&c);
            }
        }
        self.numclients = 0;
    }

    /// SendAppearancePacket(type, value) to everyone else (and the client when `to_self`).
    pub fn send_appearance(&mut self, id: u16, typ: u16, value: u32, to_self: bool) {
        let mut sa: SpawnAppearance_Struct = pod::zeroed();
        sa.spawn_id = id;
        sa.r#type = typ;
        sa.parameter = value;
        self.entity
            .queue_clients(Some(id), !to_self, OP_SpawnAppearance, pod::bytes(&sa));
    }
}
