//! EntityList (zone/entity.cpp): the zone's clients and the id pool, and the fan-out helpers.
//! This port has no NPCs, doors, objects or corpses yet, so the mob list is the client list.

use std::collections::{BTreeMap, HashMap, VecDeque};

use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::client::Client;
use crate::pod;
use crate::servertalk::*;
use crate::structs::emu::{
    DeleteSpawn_Struct, ServerClientList_Struct, SpawnAppearance_Struct, TimeOfDay_Struct,
    ZoneChange_Struct, ZoneToZone_Struct,
};
use crate::{Server, log};

pub struct EntityList {
    pub clients: BTreeMap<u16, Client>,
    /// the NPCs (ids come from the one allocator)
    pub npcs: BTreeMap<u16, Box<crate::npc::Npc>>,
    pub corpses: BTreeMap<u16, crate::death::NpcCorpse>,
    pub doors: BTreeMap<u16, crate::doors::Door>,
    pub objects: BTreeMap<u16, crate::doors::Object>,
    pub free_ids: VecDeque<u16>,
    /// ids promised to NPCs a script spawned (`eq.spawn2` hands the script the NPC before it is
    /// made): (id, npc type). `get_free_id` skips them; reserved from the script thread's questions
    /// (`&Server`), hence the lock.
    pub reserved: std::sync::Mutex<Vec<(u16, u32)>>,
    /// what scripts read of a promised NPC until it is made
    pub reserved_info: std::sync::Mutex<HashMap<u16, eq_quest_lua::MobInfo>>,
}

impl Default for EntityList {
    /// EntityList(): ids 1..=1500 are free.
    fn default() -> Self {
        EntityList {
            clients: BTreeMap::new(),
            npcs: BTreeMap::new(),
            corpses: BTreeMap::new(),
            doors: BTreeMap::new(),
            objects: BTreeMap::new(),
            free_ids: (1..=1500).collect(),
            reserved: Default::default(),
            reserved_info: Default::default(),
        }
    }
}

impl EntityList {
    /// GetFreeID: the pool, else the first unused id above 1500. Clients, NPCs, corpses, doors and
    /// objects all draw from this one allocator.
    pub fn get_free_id(&mut self) -> u16 {
        let reserved = self.reserved_ids();
        if let Some(pos) = self.free_ids.iter().position(|id| !reserved.contains(id))
            && let Some(id) = self.free_ids.remove(pos)
        {
            return id;
        }
        self.unused_id_above_pool(&reserved)
    }

    fn reserved_ids(&self) -> Vec<u16> {
        self.reserved
            .lock()
            .map(|r| r.iter().map(|(id, _)| *id).collect())
            .unwrap_or_default()
    }

    /// GetFreeID's search past the pool: the first id above 1500 nothing uses (or has reserved)
    fn unused_id_above_pool(&self, reserved: &[u16]) -> u16 {
        let mut id: u16 = 1500;
        loop {
            id = id.wrapping_add(1);
            if !self.clients.contains_key(&id)
                && !self.npcs.contains_key(&id)
                && !self.corpses.contains_key(&id)
                && !self.doors.contains_key(&id)
                && !self.objects.contains_key(&id)
                && !reserved.contains(&id)
            {
                return id;
            }
        }
    }

    /// `eq.spawn2` / `unique_spawn` while the script runs: for `unique`, an NPC of the type that is
    /// there (GetMobByNpcTypeID) or already promised to a script; otherwise the id GetFreeID would
    /// give, kept for the NPC until `take_reserved` / `release_reserved`.
    pub fn reserve_spawn(&self, npc_type: u32, unique: bool) -> Option<eq_quest_lua::SpawnSlot> {
        use eq_quest_lua::SpawnSlot;
        let mut r = self.reserved.lock().ok()?;
        if unique {
            if let Some(n) = self.npcs.values().find(|n| n.npc_type.npc_id == npc_type) {
                return Some(SpawnSlot::Existing(u32::from(n.id)));
            }
            if let Some((id, _)) = r.iter().find(|(_, t)| *t == npc_type) {
                return Some(SpawnSlot::Existing(u32::from(*id)));
            }
        }
        let taken: Vec<u16> = r.iter().map(|(id, _)| *id).collect();
        let id = self
            .free_ids
            .iter()
            .copied()
            .find(|id| !taken.contains(id))
            .unwrap_or_else(|| self.unused_id_above_pool(&taken));
        r.push((id, npc_type));
        Some(SpawnSlot::Reserved(u32::from(id)))
    }

    /// The NPCs promised to a script and not made yet: (entity id, npc type). The C++ has them from the call on.
    pub fn pending_npcs(&self) -> Vec<(u16, u32)> {
        let mut r = self.reserved.lock().map(|r| r.clone()).unwrap_or_default();
        // u32::MAX holds an id for a door or a ground object
        r.retain(|&(_, t)| t != u32::MAX);
        r
    }

    /// The reserved id goes to its NPC now.
    pub fn take_reserved(&mut self, id: u16) {
        self.release_reserved(id);
        if let Some(pos) = self.free_ids.iter().position(|f| *f == id) {
            self.free_ids.remove(pos);
        }
    }

    /// The NPC was not made: the id is still held, but no NPC is promised on it any more.
    pub fn abandon_reserved(&self, id: u16) {
        if let Ok(mut r) = self.reserved.lock() {
            r.iter_mut()
                .filter(|(r, _)| *r == id)
                .for_each(|r| r.1 = u32::MAX);
        }
        if let Ok(mut i) = self.reserved_info.lock() {
            i.remove(&id);
        }
    }

    /// The NPC was not made (unknown type): the id is free again.
    pub fn release_reserved(&self, id: u16) {
        if let Ok(mut r) = self.reserved.lock() {
            r.retain(|(r, _)| *r != id);
        }
        if let Ok(mut i) = self.reserved_info.lock() {
            i.remove(&id);
        }
    }

    /// AddClient
    pub fn add_client(&mut self, mut c: Client) -> u16 {
        let id = self.get_free_id();
        c.id = id;
        self.clients.insert(id, c);
        id
    }

    /// The id back to the pool (the one place ids are freed).
    pub fn release_id(&mut self, id: u16) {
        self.free_ids.push_back(id);
    }

    /// The client out of the map. The id stays taken until `Server::release_entity_id`.
    pub(crate) fn detach_client(&mut self, id: u16) -> Option<Client> {
        self.clients.remove(&id)
    }

    /// Client::SetID for a client whose id a corpse takes over (Client::Death calls
    /// `AddCorpse(corpse, GetID())` and then `SetID(0)`; ClearHover gives the client a free id
    /// again). This port moves the client to a fresh id at once and leaves the old one to the
    /// caller, who must scrub it (`clear_combat_target`) and give it to the corpse.
    pub(crate) fn rekey_client(&mut self, old: u16) -> Option<u16> {
        if !self.clients.contains_key(&old) {
            return None;
        }
        let new = self.get_free_id();
        let mut c = self.clients.remove(&old)?;
        c.id = new;
        self.clients.insert(new, c);
        for other in self.clients.values_mut() {
            other.last_seen_mob_position.remove(&old);
        }
        // the C++ bot holds its owner by pointer: here the owner and follow ids move with the client
        for n in self.npcs.values_mut() {
            if let Some(b) = n.bot.as_deref_mut() {
                if b.owner == Some(old) {
                    b.owner = Some(new);
                }
                if n.follow_id == old {
                    n.follow_id = new;
                }
            }
        }
        Some(new)
    }

    /// GetClientByName (case-insensitive, like strcasecmp)
    /// the mob state of a client or NPC (borrows only the list, so other Server fields stay usable)
    pub fn mob_ref(&self, id: u16) -> Option<&crate::mob::MobState> {
        if let Some(c) = self.clients.get(&id) {
            return Some(&c.mob);
        }
        self.npcs.get(&id).map(|n| &n.mob)
    }

    pub fn mob_mut(&mut self, id: u16) -> Option<&mut crate::mob::MobState> {
        if let Some(c) = self.clients.get_mut(&id) {
            return Some(&mut c.mob);
        }
        self.npcs.get_mut(&id).map(|n| &mut n.mob)
    }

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
        // the sender is any mob (QueueCloseClients(sender): a client or an NPC)
        let Some(pos) = self
            .clients
            .get(&sender)
            .map(|c| c.position)
            .or_else(|| self.npcs.get(&sender).map(|n| n.position))
        else {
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

/// What `Server::remove_entity` took out of the zone.
#[derive(Default)]
pub struct Removed {
    pub npc: Option<crate::npc::Npc>,
    pub client: Option<Client>,
    pub corpse: Option<crate::death::NpcCorpse>,
    pub object: Option<crate::doors::Object>,
}

impl Server {
    /// The one removal path for a client, an NPC or an NPC corpse (EntityList::RemoveMob and
    /// Mob::~Mob): it leaves the entity maps, everything that remembers the id forgets it
    /// (`clear_combat_target`: targets, hate lists, casts, buffs, pets, trades), the quest timers
    /// and spawn limit go, and the id goes back to the pool. `decay` Some sends OP_DeleteSpawn with
    /// that decay flag first. Callers that need more of the entity (a client's save, auth entry
    /// and stream) do that around this call.
    pub fn remove_entity(&mut self, id: u16, decay: Option<u8>) -> Removed {
        let r = self.detach_entity(id);
        self.quest_mob_removed(id);
        if r.npc.is_some() || r.client.is_some() || r.corpse.is_some() || r.object.is_some() {
            match decay {
                Some(d) => self.release_entity_id(id, d),
                None => self.entity.release_id(id),
            }
        }
        r
    }

    /// First half of `remove_entity`: out of the maps and scrubbed, the id still taken (a corpse
    /// takes an NPC's id over; `release_entity_id` finishes it). The quest side (entity variables,
    /// timers) stays for the death events: the caller ends it with `quest_mob_removed`.
    pub(crate) fn detach_entity(&mut self, id: u16) -> Removed {
        self.quest_keep_lines_of(id);
        // Bot::~Bot and Mob::~Mob: the heal rotations it was in
        self.heal_rotation_entity_gone(id);
        // the /shield of the one that goes, on both sides
        self.shield_clear_variables(id);
        self.duel_client_gone(id);
        self.zone_entry_forget(id);
        self.zone_in_no_rent.remove(&id);
        self.zone_in_tasks.remove(&id);
        self.zone_in_connect.remove(&id);
        self.afk_forget(id);
        self.gm_tools.forget(id);
        let zoned = self.group_member_zoned_roles(id);
        self.trade_partner_npc_gone(id);
        let r = Removed {
            npc: self.entity.npcs.remove(&id).map(|n| *n),
            client: self.entity.detach_client(id),
            corpse: self.entity.corpses.remove(&id),
            object: self.entity.objects.remove(&id),
        };
        self.clear_combat_target(id);
        // Group::MemberZoned: the target of a role the client held is no one's now
        if let Some((gid, roles)) = zoned {
            for role in roles {
                self.group_set_role_target(gid, role, None);
            }
        }
        self.groups_unmark_npc(id);
        self.raids_unmark_npc(id);
        self.xtarget_mob_removed(id);
        self.bazaar_forget(id);
        self.npcs.limits.remove(&id);
        for c in self.entity.clients.values_mut() {
            // EntityList::RemoveMobFromCloseLists
            c.last_seen_mob_position.remove(&id);
            // Client::TrackingID: the id may be reused
            if c.tracking.id == id {
                c.tracking.id = 0;
                // TRACK_LOST_TARGET (DoTracking would tell it at its next tick)
                c.message_string(270, 12681);
            }
        }
        // a tradeskill container the client had open, and what scripts queued for it
        for o in self.entity.objects.values_mut() {
            if o.user == Some(id) {
                o.user = None;
                o.last_user = Some(id);
            }
        }
        self.tradeskills.objects.remove(&id);
        let client = r.client.is_some();
        self.quest_pending.retain(|a| {
            !a.names_client(u32::from(id))
                && !matches!(a, crate::quest::Action::Message(to, ..) if *to == u32::from(id))
                && !matches!(a, crate::quest::Action::Do(h)
                    if client && crate::quest_api::acts_on(h, u32::from(id)))
        });
        #[cfg(debug_assertions)]
        self.assert_scrubbed(id);
        r
    }

    /// (Mob::CreateDespawnPacket: DeleteSpawn_Struct with the id and Decay)
    /// Second half: OP_DeleteSpawn to everyone and the id back to the pool (delete_combat_spawn).
    pub(crate) fn release_entity_id(&mut self, id: u16, decay: u8) {
        let packet = DeleteSpawn_Struct {
            spawn_id: u32::from(id),
            Decay: decay,
        };
        self.entity
            .queue_clients(None, false, OP_DeleteSpawn, pod::bytes(&packet));
        self.entity.release_id(id);
    }

    /// Debug builds: nothing the zone keeps still points at a removed id (the generational check
    /// ids would give, without widening the ids).
    #[cfg(debug_assertions)]
    fn assert_scrubbed(&self, id: u16) {
        for c in self.entity.clients.values() {
            debug_assert!(
                !c.dragged_corpses.iter().any(|(_, cid)| *cid == id),
                "client {} still dragging corpse {id}",
                c.id
            );
            debug_assert!(
                c.combat.target != Some(id),
                "client {} still targets {id}",
                c.id
            );
            debug_assert!(c.tracking.id != id, "client {} still tracks {id}", c.id);
            debug_assert!(
                c.combat.bindwound_target != Some(id),
                "client {} still binds {id}",
                c.id
            );
            debug_assert!(
                c.trade.with != Some(id),
                "client {} still trades with {id}",
                c.id
            );
            debug_assert!(
                c.bazaar.customer_id != id && c.bazaar.trader_id != id,
                "client {} still has {id} as its bazaar customer or trader",
                c.id
            );
        }
        for o in self.entity.objects.values() {
            debug_assert!(o.user != Some(id), "object still used by {id}");
        }
        for c in self.entity.clients.values() {
            debug_assert!(
                c.casting.song.as_ref().is_none_or(|s| s.target != id),
                "client {} still sings to {id}",
                c.id
            );
        }
        for corpse in self.entity.corpses.values() {
            debug_assert!(
                corpse.loot.being_looted_by != Some(id),
                "corpse still being looted by {id}"
            );
        }
        for (gid, g) in &self.groups.groups {
            let r = &g.roles;
            debug_assert!(
                r.tank_target != id && r.assist_target != id && r.puller_target != id,
                "group {gid} still has {id} as a role target"
            );
            debug_assert!(!r.marked.contains(&id), "group {gid} still marks {id}");
        }
        for (rid, r) in &self.raids.raids {
            let (zone, inst) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            debug_assert!(
                !r.marked
                    .iter()
                    .any(|m| m.entity_id == id && m.zone_id == zone && m.instance_id == inst),
                "raid {rid} still marks {id}"
            );
        }
        for c in self.entity.clients.values() {
            debug_assert!(
                !c.xt.has(id),
                "client {} still has {id} in an extended target slot",
                c.id
            );
        }
        for n in self.entity.npcs.values() {
            debug_assert!(
                !n.combat.feign_memory.contains(&id),
                "npc {} still remembers {id} feigning",
                n.id
            );
            debug_assert!(
                n.casting
                    .active
                    .as_ref()
                    .is_none_or(|c| c.target != Some(id)),
                "npc {} still casts at {id}",
                n.id
            );
            debug_assert!(
                n.combat.target != Some(id),
                "npc {} still targets {id}",
                n.id
            );
            debug_assert!(!n.combat.hate.contains(id), "npc {} still hates {id}", n.id);
            debug_assert!(
                !n.combat.rampage.contains(&id),
                "npc {} still has {id} on its rampage list",
                n.id
            );
        }
    }

    /// `mob_mut`, read-only.
    pub fn mob_ref(&self, id: u16) -> Option<&crate::mob::MobState> {
        self.entity.mob_ref(id)
    }

    /// The shared mob state of an entity (client or NPC), for code that does not care which.
    pub fn mob_mut(&mut self, id: u16) -> Option<&mut crate::mob::MobState> {
        self.entity.mob_mut(id)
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
                .filter(|c| c.in_zone() || c.is_ld())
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
            .filter(|c| c.in_zone() || c.is_ld())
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

    /// EntityList::MessageStatus: every client with status >= min_status, of that guild when one is given.
    pub fn message_status(&mut self, guild: u32, min_status: i16, typ: u32, msg: &[u8]) {
        let text = eq_db_repos::latin1_decode(msg);
        for c in self.entity.clients.values_mut() {
            if c.admin >= min_status && (guild == 0 || c.guild_id == guild) {
                c.message(typ, &text);
            }
        }
    }

    /// Hands world's yes back to `zone_to_zone_reply` once the character's saves are written. Never
    /// when the process goes down before that: the client is not sent on.
    fn grant_when_saved(&self, cid: u32, ztz: &ZoneToZone_Struct) {
        let (w, ev) = (self.writer.clone(), self.events.clone());
        let reply = pod::bytes(ztz).to_vec();
        tokio::spawn(async move {
            if w.hold_at(cid, "zone reply (background)").await.is_ok() {
                let _ = ev.send((
                    "zone_granted",
                    crate::servertalk::LinkEvent::Message(0, reply),
                ));
            }
        });
    }

    /// ServerOP_ZoneToZoneRequest answered by world for one of our clients.
    pub async fn zone_to_zone_reply(&mut self, ztz: &ZoneToZone_Struct) {
        let Some(id) = self.entity.by_name(&pod::cstr(&ztz.name)) else {
            return;
        };
        if !self.cl(id).is_some_and(|c| c.zone_request.waiting()) {
            return;
        }
        let mut zc2: ZoneChange_Struct = pod::zeroed();
        let response = ztz.response;
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let lost = self.writer.lost(cid); // before the saves made here
        if response <= 0 {
            zc2.success = -1; // ZoningMessage::ZoneNotReady
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.pp.zone_id = ztz.current_zone_id as u16;
                c.pp.zoneInstance = ztz.current_instance_id as u16;
                c.zoning = false;
                c.lock_save_position = false;
                c.zone_request = crate::client::ZoneRequest::Idle;
            }
            log!(
                Zoning,
                "ZoneToZone (ZoneNotReady) client [{}]",
                String::from_utf8_lossy(&pod::cstr(&ztz.name))
            );
        } else {
            // A death or a share of coin may have saved since the request was made: the next zone process
            // reads the tables as soon as the client arrives, so that is written before it is sent on.
            // Not on a shared queue that gave up saves of the character: there the next zone waits for it.
            let given_up = self.writer.is_shared() && self.writer.lost(cid) != 0;
            if self.writer.pending(cid) && !given_up {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.zone_id = ztz.requested_zone_id as u16;
                    c.pp.zoneInstance = ztz.requested_instance_id as u16;
                    c.zone_request = crate::client::ZoneRequest::Saving(std::time::Instant::now());
                }
                // the whole of it: what was saved may be the death of the pet
                if !self.client_save(id, 0).await {
                    self.client_save_character_data(id).await;
                }
                self.grant_when_saved(cid, ztz);
                return;
            }
            self.client_update_who(id, 1);
            // before the save below, whose flush the next zone's process waits for
            self.write_offline(id).await;
            // Merc::ProcessClientZoneChange: the merc zones with its owner, saved before the client is told
            if let Some(m) = self.get_merc(id) {
                self.merc_process_client_zone_change(m, Some(id)).await;
            }
            // the next zone waits for the last save made here (client_destroy), when it is a zone of
            // this process
            if let (Some(h), Some(c)) = (&self.handoffs, self.entity.clients.get(&id)) {
                h.leaving(c.character_id);
            }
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
        // Mob::SetZone -> SaveCharacterData. The next zone's process may read the row at once, and nothing
        // but this wait (the C++ saves in place) puts the save before that read.
        self.client_save_character_data(id).await;
        if response > 0
            && !self.writer.is_shared()
            && self.writer.flush_at(cid, "zone reply").await.is_err()
        {
            // not written yet (an outage, a slow save): the client is not sent on. A save lost here
            // would be lost again by every further try, so then it is.
            if self.writer.pending(cid) || self.writer.lost(cid) == lost {
                if let Some(c) = self.cl(id) {
                    c.zone_request = crate::client::ZoneRequest::Saving(std::time::Instant::now());
                }
                self.grant_when_saved(cid, ztz);
                return;
            }
            log!(
                Error,
                "Character [{cid}] is not wholly saved (the database refused it), sent to the next zone anyway"
            );
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.queue(OP_ZoneChange, pod::to_vec(&zc2));
        if response > 0 {
            c.zone_request = crate::client::ZoneRequest::Granted(std::time::Instant::now());
            // a zone change that was still waiting is dropped, and its mode with it
            c.zone_mode = crate::client::ZoneMode::ZoneUnsolicited;
        }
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
            // what is in a trade or parcel window is in no save: it goes back first
            self.trade_cancel_for(id, false).await;
            self.do_parcel_cancel(id).await;
            self.close_object_of(id).await;
            self.client_save(id, 0).await;
        }
    }

    /// Zone::Shutdown: save and WorldKick every client.
    pub async fn save_and_world_kick_all(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            // what is in a trade or parcel window is in no save: it goes back first
            self.trade_cancel_for(id, false).await;
            self.do_parcel_cancel(id).await;
            // (the C++ closes an open container in ~Client; here its writes go with the save)
            self.close_object_of(id).await;
            self.hover_to_bind(id);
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
            if let Some(c) = self.remove_entity(id, None).client {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::client::Client;
    use crate::itest;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    #[test]
    fn clients_and_npcs_share_one_allocator_and_one_removal_path() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let cid = s.entity.add_client(c);
        let nid = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        assert_ne!(cid, nid);
        assert!(s.entity.npcs.contains_key(&nid));
        // the NPC hates the client and the client targets it: removing the client scrubs both
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .hate
            .add(cid, 5, 0);
        s.entity.npcs.get_mut(&nid).unwrap().combat.target = Some(cid);
        s.entity.clients.get_mut(&cid).unwrap().combat.target = Some(nid);
        let gone = s.remove_entity(cid, Some(1));
        assert!(gone.client.is_some() && gone.npc.is_none());
        assert!(!s.entity.npcs[&nid].combat.hate.contains(cid));
        assert_eq!(s.entity.npcs[&nid].combat.target, None);
        assert_eq!(s.entity.free_ids.iter().filter(|&&i| i == cid).count(), 1);
        // removing it again changes nothing (no second release)
        assert!(s.remove_entity(cid, Some(1)).client.is_none());
        assert_eq!(s.entity.free_ids.iter().filter(|&&i| i == cid).count(), 1);
        // the NPC through the same path, then its id is free exactly once
        assert!(s.remove_entity(nid, Some(1)).npc.is_some());
        assert_eq!(s.entity.free_ids.iter().filter(|&&i| i == nid).count(), 1);
        assert!(s.entity.npcs.is_empty());
    }
}

#[cfg(test)]
mod who_keepalive_tests {
    /// `Client::InZone` (client.h:485) counts a linkdead client, so `EntityList::UpdateWho` keeps it on world's list.
    /// Before, a long linkdead or a world restart lost it from /who all and friends while it still stood in the zone.
    #[test]
    fn a_linkdead_client_stays_on_worlds_list() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::LinkDead;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        s.entity.add_client(c);
        s.update_who_all(false);
        let f = rx.try_recv().expect("a keepalive");
        let (_, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
        assert_eq!(&b[..4], &1u32.to_le_bytes());
    }
}
