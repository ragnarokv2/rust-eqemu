//! Doors and world objects: zone/doors.cpp, zone/object.cpp and the door/object parts of zone.cpp
//! (LoadZoneDoors, LoadZoneObjects, LoadGroundSpawns), entity.cpp (AddDoor, AddObject,
//! MakeDoorSpawnPacket, SendZoneObjects, DoorProcess, ObjectProcess) and client_packet.cpp
//! (Handle_OP_ClickDoor, Handle_OP_ClickObject, Handle_OP_ClickObjectAction).
//!
//! Ported: loading, OP_SpawnDoor at zone-in, OP_GroundSpawn for every object, door clicks (open,
//! close, close timers, locks with key items or a GM, guild doors, trigger doors, teleport doors
//! through OP_RequestClientZoneChange), ground spawns with their respawn timers and pickup to the
//! cursor, dropped items (temporary objects that decay after 5 minutes), and tradeskill containers as objects (opening and
//! closing them; the items and the combine are in world_containers.rs). Not ported:
//! LDoN doors and dynamic zone switches (no adventures or dynamic zones here), quest
//! events, player event logs and object saving. Dropping the cursor item on the ground
//! (Handle_OP_CreateObject, Client::DropItem, Object::Object(Client*, item)) is ported.

use eq_db_repos::tables::doors::Doors as DoorRow;
use eq_db_repos::tables::ground_spawns::GroundSpawns as GroundSpawnRow;
use eq_db_repos::tables::object::Object as ObjectRow;
use eq_rof2::ops::*;
use eq_rof2::pod::{bytes, zeroed};
use eq_rof2::structs::emu::{Door_Struct, Object_Struct};

use crate::db::ok;
use crate::inventory::packet_type;
use crate::inventory_profile::invslot;
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::timer::Timer;
use crate::{Server, log};

const OPEN_DOOR: u8 = 0x02;
const CLOSE_DOOR: u8 = 0x03;
const OPEN_INVDOOR: u8 = 0x03;
const CLOSE_INVDOOR: u8 = 0x02;

/// ObjectTypes
pub const OBJECT_STATIC_LOCKED: u32 = 0;
pub const OBJECT_TEMPORARY: u32 = 1;
/// SAYLINK_ITEM_ID: ground spawn item ids are below it
/// ItemPacketWorldContainer
const PACKET_WORLD_CONTAINER: i32 = 0x6B;
/// Chat::LightBlue
const LIGHT_BLUE: u32 = 4;

const DOORS_LOCKED: u32 = 130;
const DOORS_CANT_PICK: u32 = 131;
const DOORS_INSUFFICIENT_SKILL: u32 = 132;
const SKILL_PICK_LOCK: usize = 35;
const DOORS_GM: u32 = 133;
const DOORS_SUCCESSFUL_PICK: u32 = 1457;
const DOORS_NO_PICK: u32 = 7564;

/// Doors (doors.cpp)
pub struct Door {
    /// the entity id (door_list's key)
    pub entity_id: u16,
    pub row: DoorRow,
    /// m_door_id (the C++ keeps a uint8)
    pub door_id: u8,
    pub open: bool,
    pub close_timer: Timer,
    pub triggered: bool,
    pub has_dest: bool,
    pub same_dest: bool,
}

impl Door {
    pub fn new(row: DoorRow) -> Door {
        let dest = row.dest_zone.to_lowercase();
        let has_dest = !dest.is_empty() && dest != "none";
        let same_dest = !row.dest_zone.is_empty()
            && !row.zone.is_empty()
            && row.dest_zone.eq_ignore_ascii_case(&row.zone);
        let mut close_timer = Timer::new(row.close_timer_ms.max(0) as u32);
        close_timer.disable();
        Door {
            entity_id: 0,
            door_id: row.doorid as u8,
            row,
            open: false,
            close_timer,
            triggered: false,
            has_dest,
            same_dest,
        }
    }

    fn invert(&self) -> bool {
        self.row.invert_state != 0
    }

    fn open_action(&self) -> u8 {
        if self.invert() {
            OPEN_INVDOOR
        } else {
            OPEN_DOOR
        }
    }

    fn close_action(&self) -> u8 {
        if self.invert() {
            CLOSE_INVDOOR
        } else {
            CLOSE_DOOR
        }
    }

    fn move_packet(&self, action: u8) -> Vec<u8> {
        vec![self.door_id, action]
    }

    /// The Door_Struct of MakeDoorSpawnPacket
    pub fn spawn_struct(&self) -> Door_Struct {
        let mut d: Door_Struct = zeroed();
        let name = self.row.name.as_bytes();
        for (i, b) in name.iter().take(32).enumerate() {
            d.name[i] = *b as i8;
        }
        d.xPos = self.row.pos_x;
        d.yPos = self.row.pos_y;
        d.zPos = self.row.pos_z;
        d.heading = self.row.heading;
        d.incline = self.row.incline as u32;
        d.size = self.row.size;
        d.doorId = self.door_id;
        d.opentype = self.row.opentype as u8;
        d.state_at_spawn = u8::from(if self.invert() { !self.open } else { self.open });
        d.invert_state = self.row.invert_state as u8;
        d.door_param = self.row.door_param as u32;
        d.unknown0052[9] = 1;
        d.unknown0052[11] = 1;
        d
    }

    /// Doors::ForceOpen: the OP_MoveDoor to send to every client, and the new state of the door
    pub fn force_open(&mut self, alt: bool) -> Vec<u8> {
        let packet = self.move_packet(self.open_action());
        let disable = self.row.disable_timer == 1;
        // the alt form always opens; the plain form toggles (a second call keeps the timer off)
        if alt || !self.open {
            if !disable {
                self.close_timer.start(0);
            }
            self.open = true;
        } else {
            self.close_timer.disable();
            if !disable {
                self.open = false;
            }
        }
        packet
    }

    /// Doors::ForceClose
    pub fn force_close(&mut self, alt: bool) -> Vec<u8> {
        let packet = self.move_packet(self.close_action());
        let disable = self.row.disable_timer == 1;
        if alt {
            if self.open {
                self.close_timer.trigger();
            }
        } else if !self.open {
            if !disable {
                self.close_timer.start(0);
            }
            self.open = true;
        } else {
            self.close_timer.disable();
            self.open = false;
        }
        packet
    }

    /// Doors::Process: the close timer. Returns the OP_MoveDoor to send, if any.
    fn process(&mut self) -> Option<Vec<u8>> {
        if self.close_timer.enabled() && self.close_timer.check() && self.open {
            let packet = (self.row.opentype == 40 || self.row.triggertype == 1)
                .then(|| self.move_packet(self.close_action()));
            self.triggered = false;
            self.close_timer.disable();
            self.open = false;
            return packet;
        }
        None
    }
}

/// Object (object.cpp)
pub struct Object {
    pub entity_id: u16,
    /// m_id: the object table id (0 for ground spawns)
    pub db_id: u32,
    pub kind: u32,
    pub icon: u32,
    pub data: Object_Struct,
    pub item: Option<ItemInstance>,
    pub display_name: String,
    pub ground_spawn: bool,
    bounds: [f32; 4],
    pub respawn_timer: Timer,
    pub decay_timer: Timer,
    /// the client using this tradeskill container
    pub user: Option<u16>,
    /// the client that used it before (a different one finds the container emptied, `last_user`)
    pub last_user: Option<u16>,
}

impl Object {
    pub(crate) fn blank(data: Object_Struct, kind: u32) -> Object {
        let mut respawn_timer = Timer::new(0);
        respawn_timer.disable();
        Object {
            entity_id: 0,
            db_id: 0,
            kind,
            icon: 0,
            data,
            item: None,
            display_name: String::new(),
            ground_spawn: false,
            bounds: [0.0; 4],
            respawn_timer,
            decay_timer: Timer::new(300_000),
            user: None,
            last_user: None,
        }
    }

    /// Object::Object(id, type, icon, object, inst, fix_z): an object with no item, built from a full
    /// `Object_Struct` (size, tilt and z stay as given; nothing is snapped to the ground). It has no
    /// decay timer. Add it with `Server::add_object`.
    pub fn from_struct(db_id: u32, kind: u32, icon: u32, data: Object_Struct) -> Object {
        let mut o = Object::blank(data, kind);
        o.db_id = db_id;
        o.icon = icon;
        o.decay_timer.disable();
        o
    }

    /// Object::Object(Client*, const ItemInstance*): a temporary object where the client stands
    /// (RoF2: at the client's z minus 0.625 of its size), named after the item's model. The decay
    /// timer runs (`StartDecay` follows in the caller). `zone_id` is the zone's id.
    pub fn dropped(item: ItemInstance, position: [f32; 4], size: f32, zone_id: u32) -> Object {
        let at = [
            position[0],
            position[1],
            position[2] - size * 0.625,
            position[3],
        ];
        Object::for_item(item, at, 300_000, zone_id)
    }

    /// Object::Object(item, x, y, z, heading, decay_time): a temporary object with an item (the
    /// quest `create_ground_object`); no decay timer for 0.
    pub fn for_item(item: ItemInstance, position: [f32; 4], decay_ms: u32, zone_id: u32) -> Object {
        let mut data: Object_Struct = zeroed();
        data.heading = position[3];
        data.x = position[0];
        data.y = position[1];
        data.z = position[2];
        data.zone_id = zone_id as u16;
        data.unknown024 = 0x7f001194;
        data.unknown076 = 0x0000d5fe;
        data.unknown084 = 0xFFFF_FFFF;
        let idfile = crate::pod::cstr(&item.item.IDFile);
        let mut o = Object::blank(data, OBJECT_TEMPORARY);
        if decay_ms > 0 {
            o.decay_timer.start(decay_ms);
        } else {
            o.decay_timer.disable();
        }
        // idfile + "_ACTORDEF" (the C++ copies at most sizeof(object_name) - len - 1 bytes of the
        // 10 byte suffix, NUL included), IT63_ACTORDEF without an idfile
        let mut name = [0u8; 32];
        if idfile.is_empty() {
            name[..13].copy_from_slice(b"IT63_ACTORDEF");
        } else {
            const SUFFIX: &[u8; 10] = b"_ACTORDEF\0";
            let len = idfile.len().min(31);
            name[..len].copy_from_slice(&idfile[..len]);
            let copy = (31 - len).min(SUFFIX.len());
            name[len..len + copy].copy_from_slice(&SUFFIX[..copy]);
        }
        for (i, b) in name.iter().enumerate() {
            o.data.object_name[i] = *b as i8;
        }
        o.item = Some(item);
        o
    }

    /// Object::Object(model, x, y, z, heading, type, decay_time): a world container with no item; no decay timer
    /// for 0; the name IT64_ACTORDEF without a model
    pub fn from_model(
        model: &str,
        position: [f32; 4],
        kind: u32,
        decay_ms: u32,
        zone_id: u32,
    ) -> Object {
        let mut data: Object_Struct = zeroed();
        data.heading = position[3];
        data.x = position[0];
        data.y = position[1];
        data.z = position[2];
        data.zone_id = zone_id as u16;
        data.unknown024 = 0x7f001194;
        data.unknown076 = 0x0000d5fe;
        data.unknown084 = 0xFFFF_FFFF;
        let mut o = Object::blank(data, kind);
        if decay_ms > 0 {
            o.decay_timer.start(decay_ms);
        } else {
            o.decay_timer.disable();
        }
        o.set_name(if model.is_empty() {
            "IT64_ACTORDEF"
        } else {
            model
        });
        o
    }

    /// Object::CreateSpawnPacket: the OP_GroundSpawn body (the emu struct)
    pub fn spawn_packet(&self) -> Vec<u8> {
        bytes(&self.data).to_vec()
    }

    /// ClickObject_Struct {drop_id, player_id}
    pub(crate) fn click_packet(drop_id: u32, player_id: u32) -> Vec<u8> {
        let mut b = drop_id.to_le_bytes().to_vec();
        b.extend(player_id.to_le_bytes());
        b
    }

    fn set_name(&mut self, name: &str) {
        let mut n = [0i8; 32];
        for (i, b) in name.bytes().take(31).enumerate() {
            n[i] = b as i8;
        }
        self.data.object_name = n;
    }
}

/// Strings::RemoveNumbers
fn strip_numbers(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_digit()).collect()
}

pub(crate) fn fix_object_z(map: Option<&eq_map::Map>, o: &mut Object) {
    fix_z(map, o)
}

fn fix_z(map: Option<&eq_map::Map>, o: &mut Object) {
    if let Some(map) = map {
        let (x, y, z) = (o.data.x, o.data.y, o.data.z);
        let mut dest = eq_map::Vec3::new(x, y, z + 5.0);
        let best = map.find_best_z(&mut dest, None);
        if best != eq_map::BEST_Z_INVALID {
            o.data.z = best;
        }
    }
}

impl Server {
    fn door_content_filter(&self) -> (String, u16) {
        // a fork's template version of an instance version, as for the spawn data and the zone points
        (self.content.filter_criteria(), self.content_version())
    }

    /// Zone::LoadGroundSpawns
    pub async fn load_ground_spawns(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let (zone_id, version, instance_id) = (z.zone_id, self.content_version(), z.instance_id);
        let crit = self.content.filter_criteria();
        let w = format!(
            "`zoneid` = {zone_id} AND (`version` = {version} OR `version` = -1) {crit} LIMIT 50"
        );
        let db = self.db.clone();
        let mut rows: Vec<GroundSpawnRow> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<GroundSpawnRow>().get_where(&mut c, &w).await
            }
            .await,
            "LoadGroundSpawns",
        );
        rows.retain(|r| self.hooks.load_ground_spawn(instance_id, r.id));
        let ids: Vec<u32> = rows.iter().map(|r| r.item).collect();
        self.load_items(ids).await;
        let mut added = 0u32;
        for r in rows {
            if !(1..crate::inventory::saylink_item_id()).contains(&r.item) {
                continue;
            }
            let Some(item) = self.get_item(r.item) else {
                continue;
            };
            for _ in 0..r.max_allowed {
                let inst = ItemInstance::create_base(item.clone(), 0, &mut self.items.serials);
                let mut o = Object::blank(zeroed(), OBJECT_TEMPORARY);
                o.ground_spawn = true;
                o.item = Some(inst);
                o.bounds = [r.max_x, r.min_x, r.max_y, r.min_y];
                o.respawn_timer = Timer::new(r.respawn_timer.saturating_mul(1000));
                o.respawn_timer.disable();
                o.decay_timer.disable();
                o.data.heading = r.heading;
                o.data.z = r.max_z;
                if let Some(z) = &self.zone {
                    o.data.zone_id = z.zone_id as u16;
                }
                o.set_name(&r.name);
                self.object_random_spawn(&mut o, false);
                if r.fix_z == 0 {
                    fix_z(
                        self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()),
                        &mut o,
                    );
                }
                o.data.unknown024 = 0x7f00_1194;
                o.data.unknown076 = 0x0000_d5fe;
                o.data.unknown084 = 0xFFFF_FFFF;
                self.add_object(o, false);
                added += 1;
            }
        }
        log!(
            Info,
            "Loaded [{added}] Ground Spawn{}",
            if added != 1 { "s" } else { "" }
        );
    }

    /// Object::RandomSpawn (the position inside the bounds; the optional packet to all clients)
    fn object_random_spawn(&mut self, o: &mut Object, send_packet: bool) {
        if !o.ground_spawn {
            return;
        }
        let [max_x, min_x, max_y, min_y] = o.bounds;
        if let Some(z) = self.zone.as_mut() {
            o.data.x = z.spawns.random.real(f64::from(min_x), f64::from(max_x)) as f32;
            o.data.y = z.spawns.random.real(f64::from(min_y), f64::from(max_y)) as f32;
            if o.data.z == eq_map::BEST_Z_INVALID
                && let Some(map) = z.spawns.map.as_ref()
            {
                let me = eq_map::Vec3::new(o.data.x, o.data.y, 0.0);
                let mut hit = eq_map::Vec3::ZERO;
                let best = map.find_closest_z(&me, Some(&mut hit));
                if best != eq_map::BEST_Z_INVALID {
                    o.data.z = best + 0.1;
                }
            }
        }
        o.respawn_timer.disable();
        if send_packet {
            log!(Info, "[objects] ground spawn {} respawns", o.entity_id);
            self.entity
                .queue_clients(None, false, OP_GroundSpawn, &o.spawn_packet());
        }
    }

    /// EntityList::AddObject
    pub fn add_object(&mut self, o: Object, send_spawn_packet: bool) -> u16 {
        let id = self.entity.get_free_id();
        self.add_object_with_id(o, id, send_spawn_packet)
    }

    /// `add_object` with the entity id given (a reserved one)
    pub fn add_object_with_id(&mut self, mut o: Object, id: u16, send_spawn_packet: bool) -> u16 {
        o.entity_id = id;
        o.data.drop_id = u32::from(id);
        if send_spawn_packet {
            self.entity
                .queue_clients(None, false, OP_GroundSpawn, &o.spawn_packet());
        }
        self.entity.objects.insert(id, o);
        id
    }

    /// EntityList::AddDoor
    pub fn add_door(&mut self, d: Door) -> u16 {
        let id = self.entity.get_free_id();
        self.add_door_with_id(d, id)
    }

    /// `add_door` with the entity id given (a reserved one)
    pub fn add_door_with_id(&mut self, mut d: Door, id: u16) -> u16 {
        d.entity_id = id;
        self.entity.doors.insert(id, d);
        id
    }

    /// Zone::LoadZoneObjects
    pub async fn load_zone_objects(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let (zone_id, version) = (z.zone_id, self.content_version());
        let crit = self.content.filter_criteria();
        let w = format!("zoneid = {zone_id} AND (version = {version} OR version = -1) {crit}");
        let db = self.db.clone();
        let rows: Vec<ObjectRow> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ObjectRow>().get_where(&mut c, &w).await
            }
            .await,
            "LoadZoneObjects",
        );
        let ids: Vec<u32> = rows
            .iter()
            .filter(|r| r.itemid > 0)
            .map(|r| r.itemid as u32)
            .collect();
        self.load_items(ids).await;
        // the contents of the world containers (LoadWorldContainer)
        let parents: Vec<u32> = rows
            .iter()
            .filter(|r| r.r#type as u32 != OBJECT_TEMPORARY)
            .map(|r| r.id as u32)
            .collect();
        let mut contents = self.world_container_rows(&parents).await;
        let n = rows.len();
        for e in rows {
            if e.r#type as u32 == OBJECT_STATIC_LOCKED {
                // a static object also becomes a door (id 1000000000 + id, door id -1)
                let zone_short = self
                    .store
                    .zone_name(e.zoneid)
                    .unwrap_or_default()
                    .to_string();
                if !zone_short.is_empty() {
                    let mut row = DoorRow {
                        zone: zone_short,
                        id: 1_000_000_000 + e.id,
                        doorid: -1,
                        pos_x: e.xpos,
                        pos_y: e.ypos,
                        pos_z: e.zpos,
                        heading: e.heading,
                        name: e.objectname.replace("_ACTORDEF", ""),
                        dest_zone: "NONE".into(),
                        incline: e.incline,
                        client_version_mask: 0xFFFF_FFFF,
                        ..DoorRow::default()
                    };
                    if e.size_percentage == 0.0 {
                        row.size = 100;
                    }
                    row.opentype = match e.solid_type {
                        0 => 31,
                        1 => 9,
                        other => other as i16,
                    };
                    self.add_door(Door::new(row));
                }
            }
            let mut data: Object_Struct = zeroed();
            data.zone_id = e.zoneid as u16;
            (data.x, data.y, data.z, data.heading) = (e.xpos, e.ypos, e.zpos, e.heading);
            data.object_type = e.r#type as u32;
            data.solid_type = e.solid_type as u16;
            data.incline = e.incline as u32;
            data.unknown024 = e.unknown24 as u32;
            data.unknown076 = e.unknown76 as u32;
            data.size = e.size;
            data.tilt_x = e.tilt_x;
            data.tilt_y = e.tilt_y;
            // FindBestZ replaces z even when it finds nothing (the C++ does the same)
            if let Some(map) = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()) {
                let mut p = eq_map::Vec3::new(data.x, data.y, data.z);
                data.z = map.find_best_z(&mut p, None);
            }
            let mut o = Object::blank(data, e.r#type as u32);
            o.db_id = e.id as u32;
            o.icon = e.icon as u32;
            o.set_name(&e.objectname);
            if e.itemid > 0
                && let Some(item) = self.get_item(e.itemid as u32)
            {
                o.item = Some(ItemInstance::create_base(item, 0, &mut self.items.serials));
            }
            if o.item.is_some() {
                o.decay_timer.start(300_000);
            } else {
                o.decay_timer.disable();
            }
            if o.kind != OBJECT_TEMPORARY {
                // a tradeskill container: no item id, or one that does not exist, is the world container
                let mut inst = o.item.take().unwrap_or_else(|| self.new_world_container());
                if inst.is_class_bag() {
                    let rows = contents.remove(&o.db_id).unwrap_or_default();
                    self.fill_world_container(&mut inst, &rows);
                }
                o.item = Some(inst);
                o.decay_timer.disable();
            }
            o.respawn_timer.disable();
            o.display_name = e.display_name.clone();
            let temporary_item = o.kind == OBJECT_TEMPORARY && e.itemid != 0;
            let id = self.add_object(o, false);
            if temporary_item {
                // RemoveObject: the entity is dropped at once and its id goes back to the pool
                self.remove_entity(id, None);
            }
        }
        log!(Info, "Loaded [{n}] world objects");
    }

    /// Zone::LoadZoneDoors (ZoneDatabase::LoadDoors)
    pub async fn load_zone_doors(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let (short, _) = (z.short_name.clone(), 0);
        let (crit, version) = self.door_content_filter();
        let w = format!(
            "zone = '{}' AND (version = {version} OR version = -1) {crit} ORDER BY doorid ASC",
            eq_db_repos::escape(&short)
        );
        let db = self.db.clone();
        let rows: Vec<DoorRow> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<DoorRow>().get_where(&mut c, &w).await
            }
            .await,
            "LoadDoors",
        );
        if rows.is_empty() {
            log!(Info, "No doors loaded");
            return;
        }
        for r in rows {
            // Fixed vs C++: a script's `eq.create_door` reads the table before the boot does, and the C++ then adds
            // every door a second time (zone.cpp:1203)
            if !self.entity.doors.values().any(|d| d.row.id == r.id) {
                self.add_door(Door::new(r));
            }
        }
    }

    /// EntityList::MakeDoorSpawnPacket: the OP_SpawnDoor body for a client (None: no doors for it)
    pub fn make_door_spawn_packet(&self) -> Option<Vec<u8>> {
        // the client version bit of a RoF2 client
        let mask_test: u32 = crate::client::BIT_ROF2;
        let doors: Vec<&Door> = self
            .entity
            .doors
            .values()
            .filter(|d| d.row.client_version_mask & mask_test != 0 && d.row.name.len() > 3)
            .collect();
        if doors.is_empty() || doors.len() > 500 {
            return None;
        }
        let mut out = Vec::with_capacity(doors.len() * 80);
        for d in doors {
            out.extend_from_slice(bytes(&d.spawn_struct()));
        }
        Some(out)
    }

    /// EntityList::SendZoneObjects
    pub fn send_zone_objects(&mut self, id: u16) {
        let packets: Vec<Vec<u8>> = self
            .entity
            .objects
            .values()
            .map(Object::spawn_packet)
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for p in packets {
                c.queue(OP_GroundSpawn, p);
            }
        }
    }

    /// EntityList::DoorProcess and ObjectProcess
    pub fn door_object_process(&mut self) {
        let mut moves = vec![];
        for d in self.entity.doors.values_mut() {
            if let Some(p) = d.process() {
                moves.push(p);
            }
        }
        for p in moves {
            self.entity.queue_clients(None, false, OP_MoveDoor, &p);
        }
        let ids: Vec<u16> = self.entity.objects.keys().copied().collect();
        for id in ids {
            let Some(mut o) = self.entity.objects.remove(&id) else {
                continue;
            };
            let mut keep = true;
            if o.kind == OBJECT_TEMPORARY && o.decay_timer.enabled() && o.decay_timer.check() {
                // the click removes the entity on the clients; the object is gone
                self.entity.queue_clients(
                    None,
                    false,
                    OP_ClickObject,
                    &Object::click_packet(u32::from(id), 0),
                );
                keep = false;
            } else {
                if o.ground_spawn && o.respawn_timer.check() {
                    self.object_random_spawn(&mut o, true);
                }
                if let Some(u) = o.user
                    && !self.entity.clients.contains_key(&u)
                {
                    o.user = None;
                }
            }
            if keep {
                self.entity.objects.insert(id, o);
            } else {
                self.entity.release_id(id);
            }
        }
    }

    /// EntityList::OpenDoorsNear + Doors::Open for an NPC that departs a waypoint: doors within 10
    /// units (and a few in z) that anyone may open swing open for the clients within 200 units.
    pub fn open_doors_near(&mut self, npc_id: u16) {
        let Some(n) = self.entity.npcs.get(&npc_id) else {
            return;
        };
        // Mob::SetCanOpenDoors(false) of an animal at spawn is this rule check
        // Mob::CanOpenDoors: animals only when NPC:AnimalsOpenDoors
        if n.bodytype == 21 && !self.rules.b("NPC:AnimalsOpenDoors") {
            return;
        }
        let p = n.position;
        let mut moves = vec![];
        for d in self.entity.doors.values_mut() {
            if d.open {
                continue;
            }
            let (dx, dy, dz) = (p[0] - d.row.pos_x, p[1] - d.row.pos_y, p[2] - d.row.pos_z);
            if !(dz * dz < 10.0 && dx * dx + dy * dy <= 100.0) {
                continue;
            }
            // Doors::Open: locked, triggered and teleport doors stay shut for NPCs
            let r = &d.row;
            if r.triggertype == 255
                || r.triggerdoor > 0
                || r.lockpick != 0
                || r.keyitem != 0
                || r.opentype == 59
                || r.opentype == 58
            {
                continue;
            }
            moves.push(d.move_packet(d.open_action()));
            if r.disable_timer != 1 {
                d.close_timer.start(0);
            }
            d.open = true;
        }
        let d2 = 200.0f32 * 200.0;
        for m in moves {
            for c in self.entity.clients.values_mut() {
                let (dx, dy, dz) = (
                    c.position[0] - p[0],
                    c.position[1] - p[1],
                    c.position[2] - p[2],
                );
                if dx * dx + dy * dy + dz * dz < d2 && c.connected() {
                    c.queue(OP_MoveDoor, m.clone());
                }
            }
        }
    }

    /// Mob::HandleDoorOpen: a moving NPC that comes within 20 units of a plain door opens it (the
    /// move goes to every client)
    pub fn handle_door_open(&mut self, npc_id: u16) {
        let Some(n) = self.entity.npcs.get(&npc_id) else {
            return;
        };
        if n.bodytype == 21 && !self.rules.b("NPC:AnimalsOpenDoors") {
            return;
        }
        let p = n.position;
        // the doors that open: the trigger door is looked up only for a door that has one (`GetDoorsByDoorID`)
        let opens: Vec<_> = self
            .entity
            .doors
            .iter()
            .filter(|(_, d)| {
                let r = &d.row;
                if r.keyitem != 0 || r.lockpick != 0 || d.open {
                    return false;
                }
                if r.name == "TOGGLE" || r.name == "PNDRESSER101" {
                    return false;
                }
                if r.triggerdoor > 0
                    && let Some(t) = self
                        .entity
                        .doors
                        .values()
                        .find(|x| x.door_id == r.triggerdoor as u8)
                    && strip_numbers(&t.row.name) != strip_numbers(&r.name)
                {
                    return false;
                }
                if r.door_param > 0 {
                    return false;
                }
                let (dx, dy, dz) = (p[0] - r.pos_x, p[1] - r.pos_y, p[2] - r.pos_z);
                dx * dx + dy * dy + dz * dz <= 400.0 && dz.abs() <= 10.0
            })
            .map(|(k, _)| *k)
            .collect();
        let mut moves = vec![];
        for k in opens {
            let Some(d) = self.entity.doors.get_mut(&k) else {
                continue;
            };
            // Doors::ForceOpen
            moves.push(d.move_packet(d.open_action()));
            if d.row.disable_timer != 1 {
                d.close_timer.start(0);
            }
            d.open = true;
        }
        for m in moves {
            self.entity.queue_clients(None, false, OP_MoveDoor, &m);
        }
    }

    /// Handle_OP_ClickDoor
    pub async fn handle_click_door(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Error,
                "Wrong size: OP_ClickDoor, size=[{}], expected [16]",
                d.len()
            );
            return;
        }
        let door_id = d[0];
        let Some(did) = (door_id != 0)
            .then(|| {
                self.entity
                    .doors
                    .values()
                    .find(|x| x.door_id == door_id)
                    .map(|x| x.entity_id)
            })
            .flatten()
        else {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    crate::inventory::chat_color::RED,
                    &format!("Unable to find door, please notify a GM (DoorID: {door_id})."),
                );
            }
            return;
        };
        // Range:MaxDistanceToClickDoors, NoZ. Out of range the click is still handled (client
        // controlled doors need it to reset linked doors), but it runs no scripts and a door
        // that sends the player elsewhere ignores it (upstream lets it teleport from anywhere)
        let within = match (self.entity.doors.get(&did), self.entity.clients.get(&id)) {
            (Some(d), Some(c)) => {
                let (dx, dy) = (c.position[0] - d.row.pos_x, c.position[1] - d.row.pos_y);
                (dx * dx + dy * dy).sqrt() < self.rules.i("Range:MaxDistanceToClickDoors") as f32
            }
            _ => false,
        };
        self.door_click(id, did, 0, within).await;
    }

    /// Doors::HandleClick
    async fn door_click(&mut self, sender: u16, did: u16, trigger: u8, within: bool) {
        let Some(door) = self.entity.doors.get(&did) else {
            return;
        };
        // EVENT_CLICK_DOOR (data: the door id)
        let door_no = door.door_id;
        if !within && door.has_dest {
            return;
        }
        // scripts only hear of clicks in range, and a script that handles the click ends it
        if within
            && self.quest_event_player_with(
                crate::quest::Event::ClickDoor,
                sender,
                &door_no.to_string(),
                None,
                Some(crate::quest::EntRef {
                    id: u32::from(door_no),
                    kind: crate::quest::EntKind::Null,
                }),
            ) != 0
        {
            return;
        }
        // EVENT_CLICK_DOOR of the zone script
        if within
            && self.quest_event_zone(
                crate::quest::Event::ClickDoor,
                &door_no.to_string(),
                0,
                eq_quest_lua::ZoneArgs {
                    other: Some(eq_quest_lua::EntRef::client(u32::from(sender))),
                    door: Some(u32::from(door_no)),
                    ..Default::default()
                },
            ) != 0
        {
            return;
        }
        let Some(door) = self.entity.doors.get(&did) else {
            return;
        };
        let Some(c) = self.entity.clients.get(&sender) else {
            return;
        };
        let row = door.row.clone();
        let (is_open, invert) = (door.open, door.invert());
        let (open_action, close_action) = (door.open_action(), door.close_action());
        let door_id = door.door_id;
        let (has_dest, same_dest) = (door.has_dest, door.same_dest);
        let disable_timer = row.disable_timer == 1;
        let gm = c.get_gm();
        let open_type = row.opentype as u8;
        let required_key = row.keyitem.max(0) as u32;
        let guild = row.guild as u32;

        // LDoN doors: world takes the player into the adventure
        if row.is_ldon_door != 0 {
            self.adventure_door_click(sender, row.id as u32).await;
            return;
        }
        // a dynamic zone switch: the Touch task activities, then the character's dynamic zones with that switch
        if row.dz_switch_id != 0 {
            self.handle_task_touch(sender, row.dz_switch_id).await;
            if self.try_move_pc_dz_switch(sender, row.dz_switch_id) {
                return;
            }
        }
        let Some(c) = self.entity.clients.get(&sender) else {
            return;
        };

        let cursor = c.items.inv.get(invslot::slotCursor);
        let cursor_id = cursor.map(|i| i.id());
        let cursor_is_pick = cursor.is_some_and(|i| i.item.ItemType == 12);
        let player_has_key = if self.rules.b("Doors:RequireKeyOnCursor") {
            cursor_id == Some(required_key) && cursor.is_some()
        } else {
            c.items.inv.has_item(required_key, 1, 0xFF) != -1
        };
        let mut player_key = if player_has_key { required_key } else { 0 };
        let pick_skill = c.skill_value(SKILL_PICK_LOCK, &self.rules) as i32;

        // KeyRingCheck is asked only when nothing is held to open the door with
        let on_ring = !player_has_key
            && cursor_id.is_none()
            && self.key_ring_check(sender, required_key).await;
        let no_key_ring = row.nokeyring != 0;
        let mut got_it = false;
        let mut action: Option<u8> = None;
        let toggled = |is_open: bool, open_type: u8| {
            if !is_open || open_type == 58 {
                open_action
            } else {
                close_action
            }
        };
        if row.triggertype == 255 {
            // only an object triggers this door
            if trigger == 1 {
                action = Some(toggled(is_open, open_type));
            } else {
                return;
            }
        }

        // zone flag for the destination
        if let Some(z) =
            self.store
                .zone_with_fallback(&self.rules, self.store.zone_id(&row.dest_zone), 0)
            && !z.flag_needed.is_empty()
            && crate::strings::is_number(&z.flag_needed)
            && crate::strings::to_int(&z.flag_needed) == 1
        {
            let has = self
                .entity
                .clients
                .get(&sender)
                .is_some_and(|c| c.zone_flags.contains(&(z.zoneidnumber as u32)));
            if !has && let Some(c) = self.entity.clients.get_mut(&sender) {
                if !gm {
                    c.message_string(LIGHT_BLUE, DOORS_LOCKED);
                } else {
                    c.message(0, "Your GM flag allows you to use this door.");
                }
            }
        }

        let sender_guild = self.entity.clients.get(&sender).map_or(0, |c| c.guild_id);
        let is_guild_door = guild > 0 && guild == sender_guild;
        let mut picked = false;
        let not_locked = required_key == 0 && row.lockpick == 0 && guild == 0;
        let open_and_openable = is_open && open_type == 58;
        if action.is_none() {
            if not_locked || open_and_openable || is_guild_door {
                action = Some(toggled(is_open, open_type));
            } else {
                if guild > 0 {
                    let name = self.guilds.get_guild_name(guild).map(str::to_owned);
                    if let Some(c) = self.entity.clients.get_mut(&sender) {
                        if !gm {
                            let text = match &name {
                                Some(n) => {
                                    format!("Only members of the <{n}> guild may enter here.")
                                }
                                None => "Door is locked by an unknown guild.".to_string(),
                            };
                            c.message(LIGHT_BLUE, &text);
                            return;
                        }
                        let tail = name
                            .map(|n| format!(" assigned to the <{n}> guild"))
                            .unwrap_or_default();
                        c.message(
                            0,
                            &format!("Your GM flag allows you to use this door{tail}."),
                        );
                    }
                }
                let Some(c) = self.entity.clients.get_mut(&sender) else {
                    return;
                };
                if cursor_id.is_none() && !is_open {
                    c.message(LIGHT_BLUE, "This is locked...");
                }
                if gm {
                    c.message_string(LIGHT_BLUE, DOORS_GM);
                    action = Some(toggled(is_open, open_type));
                } else if player_key != 0 {
                    if required_key != 0 && required_key == player_key {
                        got_it = true;
                        action = Some(toggled(is_open, open_type));
                    }
                } else if cursor_id.is_some() {
                    if pick_skill > 0 {
                        if cursor_is_pick {
                            // "Stop full scale mad spamming": one pick a second
                            if !c.pick_lock_timer.check() {
                                return;
                            }
                            if i32::from(row.lockpick) <= pick_skill {
                                c.pick_lock_timer.start(1000);
                                if !is_open {
                                    picked = true;
                                    action = Some(open_action);
                                    c.message_string(LIGHT_BLUE, DOORS_SUCCESSFUL_PICK);
                                } else {
                                    action = Some(close_action);
                                }
                            } else {
                                c.message_string(LIGHT_BLUE, DOORS_INSUFFICIENT_SKILL);
                                return;
                            }
                        } else {
                            c.message_string(LIGHT_BLUE, DOORS_NO_PICK);
                            return;
                        }
                    } else {
                        c.message_string(LIGHT_BLUE, DOORS_CANT_PICK);
                        return;
                    }
                } else if on_ring && required_key != 0 {
                    player_key = required_key;
                    c.message(LIGHT_BLUE, "You got it open!");
                    action = Some(toggled(is_open, open_type));
                } else {
                    c.message_string(LIGHT_BLUE, DOORS_LOCKED);
                    return;
                }
            }
        }
        if picked {
            self.check_increase_skill(sender, SKILL_PICK_LOCK, None, 1);
        }
        if got_it {
            if !no_key_ring {
                self.key_ring_add(sender, player_key).await;
            }
            if let Some(c) = self.entity.clients.get_mut(&sender) {
                c.message(LIGHT_BLUE, "You got it open!");
            }
        }
        // a locked door the player could not open stops above; `action` is None only when a wrong
        // key item was offered
        let Some(action) = action else { return };

        let packet = vec![door_id, action];
        self.entity
            .queue_clients(Some(sender), false, OP_MoveDoor, &packet);
        let mut now_open = None;
        if let Some(d) = self.entity.doors.get_mut(&did) {
            if !d.open || open_type == 58 {
                if !disable_timer {
                    d.close_timer.start(0);
                }
                if !has_dest {
                    d.open = true;
                }
            } else {
                d.close_timer.disable();
                if !disable_timer {
                    d.open = false;
                }
            }
            now_open = Some(d.open);
        }
        let _ = now_open;

        // a door that closed does nothing more
        if (action == CLOSE_DOOR && !invert) || (action == CLOSE_INVDOOR && invert) {
            return;
        }

        // linked doors
        if row.triggerdoor != 0 {
            let linked = self
                .entity
                .doors
                .values()
                .find(|x| x.door_id == row.triggerdoor as u8)
                .map(|x| (x.entity_id, x.triggered));
            let t = if row.triggertype == 1 { 1 } else { 0 };
            match linked {
                Some((lid, false)) => {
                    if let Some(d) = self.entity.doors.get_mut(&did) {
                        d.triggered = true;
                    }
                    Box::pin(self.door_click(sender, lid, t, true)).await;
                }
                _ => {
                    if let Some(d) = self.entity.doors.get_mut(&did) {
                        d.triggered = false;
                    }
                }
            }
        }

        // teleport doors
        if (57..=58).contains(&open_type) && has_dest {
            let mut has_key_required = required_key != 0 && required_key == player_key;
            if gm && !has_key_required {
                has_key_required = true;
                if let Some(c) = self.entity.clients.get_mut(&sender) {
                    c.message(
                        0,
                        "Your GM flag allows you to open this door without a key.",
                    );
                }
            }
            let (zone_id, cur_zone, cur_instance) = {
                let z = self.zone.as_ref();
                (
                    self.store.zone_id(&row.dest_zone),
                    z.map_or(0, |z| z.zone_id),
                    z.map_or(0, |z| z.instance_id),
                )
            };
            let dest = [row.dest_x, row.dest_y, row.dest_z, row.dest_heading];
            // open before this click: the door state was updated above; the C++ tests the old one
            if same_dest && required_key == 0 {
                self.move_pc(sender, cur_zone, cur_instance, dest);
            } else if (!is_open || open_type == 58) && has_key_required {
                if !no_key_ring {
                    self.key_ring_add(sender, player_key).await;
                }
                if zone_id == cur_zone {
                    self.move_pc(sender, cur_zone, cur_instance, dest);
                } else {
                    self.move_pc(sender, zone_id, row.dest_instance, dest);
                }
            }
            if (!is_open || open_type == 58) && required_key == 0 {
                if zone_id == cur_zone {
                    self.move_pc(sender, cur_zone, cur_instance, dest);
                } else {
                    self.move_pc(sender, zone_id, row.dest_instance, dest);
                }
            }
        }
        // open type 40 in Corathus Creep: Client::SendEvolveXPTransferWindow (EvolveItemToggle
        // action 1)
        if open_type == 40 && self.zone.as_ref().is_some_and(|z| z.zone_id == 365) {
            let mut p = vec![0u8; 24];
            p[0] = 1;
            if let Some(c) = self.entity.clients.get_mut(&sender) {
                c.queue(eq_rof2::ops::OP_EvolveItem, p);
            }
        }
    }

    /// Client::MovePC(zone, instance, x, y, z, heading) with ZoneSolicited: ProcessMovePC then
    /// ZonePC's OP_RequestClientZoneChange (the client answers with OP_ZoneChange)
    pub fn move_pc(&mut self, id: u16, zone_id: u32, instance_id: u32, to: [f32; 4]) {
        self.move_pc_mode(
            id,
            zone_id,
            instance_id,
            to,
            crate::client::ZoneMode::ZoneSolicited,
        );
    }

    /// Client::MovePC(.., zm): the zone mode decides how zoning.rs picks the destination
    pub fn move_pc_mode(
        &mut self,
        id: u16,
        zone_id: u32,
        instance_id: u32,
        to: [f32; 4],
        mode: crate::client::ZoneMode,
    ) {
        // zone 0 is "here": the current zone and its instance, as the C++ callers pass
        // zone->GetZoneID(), zone->GetInstanceID() (instance 0 would send an instanced client out)
        let (zone_id, instance_id) = if zone_id == 0 {
            self.zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id))
        } else {
            (zone_id, instance_id)
        };
        // before ZonePC: the pet goes by the caller's point, also when the mode replaces it for the client
        if self.move_within_zone(id, zone_id, instance_id, to, mode) {
            return;
        }
        // ZonePC: -1 is the public copy, which the shard pick leaves alone
        let public = instance_id == u32::MAX;
        let instance_id = if public { 0 } else { instance_id };
        // ZonePC: the safe-coords modes ask for the target zone's safe point, and the request carries it (a request for
        // the client's own zone is a move inside it)
        let mut to = to;
        if matches!(
            mode,
            crate::client::ZoneMode::ZoneToSafeCoords | crate::client::ZoneMode::EvacToSafeCoords
        ) {
            let version = self.zone.as_ref().map_or(0, |z| z.instance_version);
            if let Some(row) =
                self.store
                    .zone_with_fallback(&self.rules, zone_id, i32::from(version))
            {
                to = [row.safe_x, row.safe_y, row.safe_z, row.safe_heading];
            }
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.shard_skip = public;
        c.zone_mode = mode;
        c.zone_summon_location = to;
        c.zonesummon_id = zone_id as u16;
        c.zonesummon_ignorerestrictions = 0;
        // ProcessMovePC says why the client moves (zoning.cpp:722-737); Rewind only comes through zone_pc
        match mode {
            crate::client::ZoneMode::SummonPC => c.message_string(
                crate::worldserver::chat::YELLOW,
                crate::spell_last::PLAYER_SUMMONED,
            ),
            crate::client::ZoneMode::GMSummon => c.message(
                crate::worldserver::chat::YELLOW,
                "You have been summoned by a GM!",
            ),
            _ => {}
        }
        // RequestClientZoneChange_Struct {zone_id u16, instance_id u16, y, x, z, heading, type}
        let mut b = (zone_id as u16).to_le_bytes().to_vec();
        b.extend((instance_id as u16).to_le_bytes());
        for v in [to[1], to[0], to[2], to[3]] {
            b.extend(v.to_le_bytes());
        }
        b.extend(1u32.to_le_bytes());
        c.queue(OP_RequestClientZoneChange, b);
        // ZonePC: the bind modes move the server's position to the bind first: x, y and z only
        // (`m_Position.x = m_pp.binds[0].x` ..., the heading stays: the success action of a Gate carries it)
        if matches!(
            mode,
            crate::client::ZoneMode::GateToBindPoint | crate::client::ZoneMode::ZoneToBindPoint
        ) {
            c.position[..3].copy_from_slice(&to[..3]);
        }
        // and a summon the whole position (zoning.cpp:903-905)
        if mode == crate::client::ZoneMode::SummonPC {
            c.position = to;
        }
    }

    /// Handle_OP_CreateObject (registered upstream for OP_GroundSpawn, which is what the client
    /// sends when the cursor item is dropped on the ground): `DropItem(slotCursor)`.
    pub async fn handle_create_object(&mut self, id: u16) {
        self.drop_item(id, invslot::slotCursor, true).await;
    }

    /// Client::DropItem: the item leaves the slot and becomes a temporary object at the client's
    /// feet that decays after 5 minutes. A no-drop item is deleted (not saved, no packet), as
    /// upstream does for a hacked client, with the DROPPED_ITEM / POSSIBLE_HACK player
    /// events and EVENT_DROP_ITEM(_CLIENT) (a quest that handles the drop).
    pub async fn drop_item(&mut self, id: u16, slot: i16, recurse: bool) {
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        log!(
            Inventory,
            "[{}] (char_id: [{}]) Attempting to drop item from slot [{slot}] on the ground",
            String::from_utf8_lossy(&cl.name),
            cl.character_id
        );
        if self
            .transfer_blocked(id, crate::transfer_check::Transfer::GroundDrop, None, true)
            .await
        {
            self.send_cursor_buffer(id).await;
            return;
        }
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        if cl.items.inv.check_no_drop(slot, recurse) && !self.can_trade_fv_no_drop_item(id) {
            if let Some(cl) = self.entity.clients.get_mut(&id)
                && let Some(inst) = cl.items.inv.get(slot)
            {
                log!(
                    Inventory,
                    "Tried to drop an item on the ground that was no-drop! item_name [{}] item_id ({})",
                    inst.item.name(),
                    { inst.item.ID }
                );
                let msg = format!(
                    "Tried to drop an item on the ground that was no-drop! item_name [{}] item_id ({})",
                    inst.item.name(),
                    { inst.item.ID }
                );
                cl.items.inv.delete_item(slot, 0);
                self.pe_possible_hack(id, &msg);
                // (upstream stops here: the client keeps the item until it relogs)
                if slot == invslot::slotCursor {
                    self.send_cursor_buffer(id).await;
                    self.inv_save(id, crate::inventory::Save::Cursor).await;
                } else {
                    self.inv_save(id, crate::inventory::Save::Clear(slot)).await;
                }
            } else {
                log!(
                    Inventory,
                    "Error in InventoryProfile::CheckNoDrop() - returned 'true' for empty slot"
                );
            }
            return;
        }
        let popped = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|cl| cl.items.inv.pop_item(slot));
        if let Some(i) = &popped {
            self.pe_dropped(id, slot, i);
        }
        let Some(inst) = popped else {
            log!(Inventory, "DropItem() - No item found in slot [{slot}]");
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message(
                    crate::inventory::chat_color::RED,
                    &format!("Error: Item not found in slot {slot}."),
                );
            }
            return;
        };
        // EVENT_DROP_ITEM (the item's script) and EVENT_DROP_ITEM_CLIENT: a script that answers non-zero
        // keeps the item off the ground (it is gone)
        let mut handled = false;
        if self.quest_item_has_sub(&inst, crate::quest::Event::DropItem) {
            handled = self
                .quest_event_item(id, &inst, crate::quest::Event::DropItem, "", slot as u32)
                .0
                != 0;
        }
        if !handled {
            handled = self.quest_event_player_ex(
                crate::quest::Event::DropItemClient,
                id,
                &slot.to_string(),
                slot as u32,
                Some(crate::item_scripts::item_info(&inst)),
                None,
            ) != 0;
        }
        if slot == invslot::slotCursor {
            self.send_cursor_buffer(id).await;
            self.inv_save(id, crate::inventory::Save::Cursor).await;
        } else {
            self.inv_save(id, crate::inventory::Save::Clear(slot)).await;
        }
        if handled {
            return;
        }
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        let (position, size) = (cl.position, cl.size);
        let name = String::from_utf8_lossy(&cl.name).into_owned();
        let item_name = inst.item.name().to_string();
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let mut o = Object::dropped(inst, position, size, zone_id);
        fix_z(
            self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()),
            &mut o,
        );
        // AddObject(object, true), StartDecay
        self.add_object(o, true);
        log!(
            Inventory,
            "[{name}] dropped [{item_name}] from slot [{slot}]"
        );
    }

    /// Handle_OP_ClickObject
    pub async fn handle_click_object(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Invalid size on ClickObject_Struct: Expected [8], Got [{}]",
                d.len()
            );
            return;
        }
        let drop_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Ok(oid) = u16::try_from(drop_id) else {
            return;
        };
        let Some(o) = self.entity.objects.get(&oid) else {
            return;
        };
        // upstream has no range test here; a client far away must not pick up or open things
        // (Range:MaxDistanceToClickDoors is the nearest rule)
        let range = self.rules.i("Range:MaxDistanceToClickDoors") as f32;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // a dead or zoning client uses nothing
        // (nor one whose logout save is made: nothing would close the container before world's read)
        if c.combat.dead || c.zoning || c.logout_saved {
            return;
        }
        let (dx, dy, dz) = (
            c.position[0] - o.data.x,
            c.position[1] - o.data.y,
            c.position[2] - o.data.z,
        );
        if (dx * dx + dy * dy + dz * dz).sqrt() > range {
            log!(
                Debug,
                "OP_ClickObject from [{id}] refused: object [{oid}] is out of reach ({:.1} > {range})",
                (dx * dx + dy * dy + dz * dz).sqrt()
            );
            return;
        }
        self.object_click(id, oid, d).await;
        // EVENT_CLICK_OBJECT (the drop id is the data, the clicker's id the extra data)
        self.quest_event_player_ex(
            crate::quest::Event::ClickObject,
            id,
            &drop_id.to_string(),
            u32::from(id),
            None,
            None,
        );
    }

    /// Object::HandleClick
    async fn object_click(&mut self, sender: u16, oid: u16, click: &[u8]) {
        // an item another player dropped (a ground spawn is the zone's, not a player's)
        let dropped_item = self
            .entity
            .objects
            .get(&oid)
            .is_some_and(|o| o.kind == OBJECT_TEMPORARY && !o.ground_spawn && o.item.is_some());
        if dropped_item
            && self
                .transfer_blocked(
                    sender,
                    crate::transfer_check::Transfer::GroundPickup,
                    None,
                    true,
                )
                .await
        {
            return;
        }
        let Some(o) = self.entity.objects.get_mut(&oid) else {
            return;
        };
        if o.ground_spawn {
            // already picked up and waiting to respawn: a second click gets nothing (upstream
            // hands the item out again)
            if o.respawn_timer.enabled() {
                return;
            }
            o.respawn_timer.start(0);
            log!(
                Info,
                "[objects] ground spawn {oid} picked up, respawn in {} ms",
                o.respawn_timer.duration()
            );
        }
        if o.kind == OBJECT_TEMPORARY {
            // a dropped item stays on the ground when the client already has a lore duplicate
            // (upstream destroys it)
            if !o.ground_spawn
                && o.item.as_ref().is_some_and(|i| {
                    self.entity.clients.get(&sender).is_some_and(|c| {
                        crate::inventory::check_lore_conflict(&c.items.inv, &i.item)
                    })
                })
            {
                if let Some(c) = self.entity.clients.get_mut(&sender) {
                    c.message(
                        crate::inventory::chat_color::YELLOW,
                        "Duplicate lore item detected",
                    );
                }
                return;
            }
            // pickup: the item goes to the cursor (unless it is a lore duplicate). It stays on the object until
            // the scripts have had their say
            let ground_spawn = o.ground_spawn;
            let item = o.item.clone();
            o.user = None;
            let mut duplicate_lore = false;
            if let Some(mut inst) = item {
                // a lore duplicate in the bank is deleted, else the new one is not kept
                duplicate_lore = self.entity.clients.get(&sender).is_some_and(|c| {
                    crate::inventory::check_lore_conflict(&c.items.inv, &inst.item)
                });
                inst.current_slot = invslot::slotCursor;
                let info = crate::quest::ItemInfo {
                    id: inst.id(),
                    charges: i32::from(inst.charges),
                    name: crate::item_data::ItemDataExt::name(&*inst.item),
                    stackable: inst.item.Stackable != 0,
                    ..Default::default()
                };
                let item_id = info.id;
                self.pe_ground_pickup(sender, item_id, &info.name);
                // EVENT_PLAYER_PICKUP (the item id, the object), the player's script, then the zone's
                // (EventZone with the item and the client): a non-zero return sends the click with no drop id
                // and leaves the object alone
                let zone_info = info.clone();
                if self.quest_event_player_ex(
                    crate::quest::Event::PlayerPickup,
                    sender,
                    &item_id.to_string(),
                    u32::from(oid),
                    Some(info),
                    None,
                ) != 0
                    || self.quest_event_zone(
                        crate::quest::Event::PlayerPickup,
                        &item_id.to_string(),
                        u32::from(oid),
                        eq_quest_lua::ZoneArgs {
                            other: Some(eq_quest_lua::EntRef::client(u32::from(sender))),
                            item: Some(zone_info),
                            ..Default::default()
                        },
                    ) != 0
                {
                    let mut c = click.to_vec();
                    c[..4].copy_from_slice(&0u32.to_le_bytes());
                    self.entity.queue_clients(None, false, OP_ClickObject, &c);
                    if let Some(o) = self.entity.objects.get_mut(&oid) {
                        o.user = None;
                        // a refused ground spawn was not taken: it can be clicked again
                        if ground_spawn {
                            o.respawn_timer.disable();
                        }
                    }
                    return;
                }
                if !ground_spawn && let Some(o) = self.entity.objects.get_mut(&oid) {
                    o.item = None;
                }
                if !duplicate_lore {
                    self.put_item_in_inventory(sender, invslot::slotCursor, inst.clone(), false)
                        .await;
                }
                // the client is told about the item either way
                self.send_item_packet(sender, invslot::slotCursor, &inst, packet_type::TRADE);
                self.check_item_discoverability(sender, item_id).await;
            }
            // the click goes to every client (it removes the entity there)
            self.entity
                .queue_clients(None, false, OP_ClickObject, click);
            let respawn_now = duplicate_lore;
            if let Some(o) = self.entity.objects.get(&oid)
                && !o.ground_spawn
            {
                self.remove_entity(oid, None);
            } else if respawn_now && let Some(o) = self.entity.objects.get_mut(&oid) {
                o.respawn_timer.trigger();
            }
            if duplicate_lore && let Some(c) = self.entity.clients.get_mut(&sender) {
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    "Duplicate lore item detected",
                );
            }
            return;
        }
        // a tradeskill container
        let Some(o) = self.entity.objects.get_mut(&oid) else {
            return;
        };
        let busy = o.user.is_some_and(|u| u != sender);
        let drop_id = if busy {
            u32::MAX
        } else {
            u32::from_le_bytes([click[0], click[1], click[2], click[3]])
        };
        // ClickObjectAction_Struct {player_id, drop_id, open, type, unknown16, icon, unknown24, name[64]}
        let mut b = u32::from(sender).to_le_bytes().to_vec();
        b.extend(drop_id.to_le_bytes());
        b.extend(u32::from(!busy).to_le_bytes());
        b.extend(o.kind.to_le_bytes());
        b.extend(0x0au32.to_le_bytes());
        b.extend(o.icon.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        let mut name = [0u8; 64];
        let n = o.display_name.as_bytes();
        name[..n.len().min(63)].copy_from_slice(&n[..n.len().min(63)]);
        b.extend(name);
        let first_user = o.user.is_none();
        if let Some(c) = self.entity.clients.get_mut(&sender) {
            c.queue(OP_ClickObjectAction, b);
            if busy {
                c.message(0, "Someone else is using that. Try again later.");
            }
        }
        // the object already has a user: done; else the clicker starts using it and sees its items
        if first_user {
            self.open_world_container(sender, oid).await;
        }
    }

    /// Handle_OP_ClickObjectAction (a close, or the 0 sized close of RoF)
    pub async fn handle_click_object_action(&mut self, id: u16, d: &[u8]) {
        if d.is_empty() {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.queue(OP_FinishWindow, vec![]);
                c.queue(OP_FinishWindow2, vec![]);
            }
            self.close_object_of(id).await;
            return;
        }
        if d.len() != 92 {
            log!(
                Error,
                "Invalid size on OP_ClickObjectAction: Expected [92], Got [{}]",
                d.len()
            );
            return;
        }
        let drop_id = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let open = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
        if let Ok(oid) = u16::try_from(drop_id)
            && self.entity.objects.contains_key(&oid)
        {
            if open == 0 {
                self.close_object_of(id).await;
            } else {
                log!(Error, "Unsupported action [{open}] in OP_ClickObjectAction");
            }
        } else {
            log!(Error, "Invalid object [{drop_id}] in OP_ClickObjectAction");
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_FinishWindow, vec![]);
            c.queue(OP_FinishWindow2, vec![]);
        }
    }
}

#[allow(dead_code)]
const _: i32 = PACKET_WORLD_CONTAINER;

#[cfg(test)]
mod tests {
    use super::*;

    /// LoadZoneObjects puts a table object on the floor under it (FindBestZ) and Object::Object does not
    /// FixZ it after that (object.cpp:84, fix_z is on by default).
    /// Before, FixZ then lifted it onto a floor a few units above.
    #[tokio::test]
    async fn a_table_object_stays_on_the_floor_under_it() {
        crate::itest::with_scratch(&[("object", "id = 0")], |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, zoneid, version, type, xpos, ypos, zpos) VALUES (1, 2, 0, 1, 50, 50, 1)",
                db.t("object")
            ))
            .await;
            let (mut s, _) = zone_server();
            s.db = db;
            s.zone.as_mut().unwrap().spawns.map = Some(crate::movement::tests::floors(&[0., 3.]));
            s.load_zone_objects().await;
            let z: Vec<f32> = s.entity.objects.values().map(|o| o.data.z).collect();
            assert_eq!(z, [0.]);
        })
        .await;
    }

    #[test]
    fn from_struct_keeps_the_struct_and_has_no_decay() {
        let mut d: Object_Struct = zeroed();
        d.z = 12.5;
        d.size = 150.0;
        let o = Object::from_struct(7, OBJECT_STATIC_LOCKED, 3, d);
        assert_eq!((o.db_id, o.kind, o.icon), (7, OBJECT_STATIC_LOCKED, 3));
        assert_eq!((o.data.z, o.data.size), (12.5, 150.0));
        assert!(!o.decay_timer.enabled() && o.item.is_none());
    }

    fn row(f: impl FnOnce(&mut DoorRow)) -> DoorRow {
        let mut r = DoorRow {
            zone: "qeynos".into(),
            name: "DOOR1".into(),
            doorid: 7,
            client_version_mask: 0xFFFF_FFFF,
            size: 100,
            ..DoorRow::default()
        };
        f(&mut r);
        r
    }

    #[test]
    fn spawn_struct_matches_make_door_spawn_packet() {
        let mut d = Door::new(row(|r| {
            r.pos_x = 1.5;
            r.pos_y = -2.5;
            r.pos_z = 3.0;
            r.heading = 128.0;
            r.opentype = 5;
            r.incline = 12;
            r.door_param = 9;
        }));
        let s = d.spawn_struct();
        let (x, y, z, id, ot) = (s.xPos, s.yPos, s.zPos, s.doorId, s.opentype);
        assert_eq!((x, y, z, id, ot), (1.5, -2.5, 3.0, 7, 5));
        assert_eq!(&bytes(&s)[..5], b"DOOR1");
        assert_eq!(bytes(&s).len(), 80);
        assert_eq!((s.unknown0052[9], s.unknown0052[11]), (1, 1));
        // an inverted door that is closed starts "open" for the client
        d.row.invert_state = 1;
        assert_eq!(d.spawn_struct().state_at_spawn, 1);
        d.open = true;
        assert_eq!(d.spawn_struct().state_at_spawn, 0);
    }

    #[test]
    fn close_timer_closes_open_doors_and_reports_the_move() {
        let mut d = Door::new(row(|r| {
            r.opentype = 40;
            r.close_timer_ms = 1000;
        }));
        crate::timer::set_for_test(0);
        d.open = true;
        d.close_timer.start(1000);
        assert!(d.process().is_none());
        crate::timer::set_for_test(1500);
        assert_eq!(d.process(), Some(vec![7, CLOSE_DOOR]));
        assert!(!d.open && !d.close_timer.enabled());
        // other door types close without telling the clients
        let mut d = Door::new(row(|r| r.opentype = 5));
        d.open = true;
        d.close_timer.start(1000);
        crate::timer::set_for_test(3000);
        assert!(d.process().is_none());
        assert!(!d.open);
    }

    fn zone_server() -> (crate::Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn click(door_id: u8) -> Vec<u8> {
        let mut b = vec![0u8; 16];
        b[0] = door_id;
        b
    }

    fn sent(s: &mut crate::Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .map(|(_, b)| b.clone())
            .collect()
    }

    #[tokio::test]
    async fn clicking_an_unlocked_door_toggles_it_and_the_timer_closes_it() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| r.close_timer_ms = 5000)));
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
        assert!(s.entity.doors.values().next().unwrap().open);
        // a second click closes it
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(
            sent(&mut s, id, OP_MoveDoor).last().unwrap(),
            &vec![7, CLOSE_DOOR]
        );
        assert!(!s.entity.doors.values().next().unwrap().open);
        // an unknown door id is a message, not a packet
        s.handle_click_door(id, &click(99)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor).len(), 2);
    }

    /// Handle_OP_ClickDoor: what EVENT_CLICK_DOOR changes about the door counts for the click that raised it.
    /// Before, `e.door:SetLockPick(0)` applied after the click, which found the door still locked.
    #[tokio::test]
    async fn a_lockpick_set_by_the_click_event_counts_for_that_click() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| r.lockpick = 100)));
        let dir = std::env::temp_dir().join(format!("zz_click_lockpick_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_click_door(e) e.door:SetLockPick(0) end",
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
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Doors::HandleClick: an open type 40 door in Corathus Creep opens the evolving item XP
    /// transfer window (Client::SendEvolveXPTransferWindow). Before, nothing.
    #[tokio::test]
    async fn the_corathus_door_opens_the_evolve_xp_window() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| r.opentype = 40)));
        s.add_door(Door::new(row(|r| {
            r.opentype = 40;
            r.doorid = 8;
        })));
        s.handle_click_door(id, &click(7)).await;
        assert!(
            sent(&mut s, id, eq_rof2::ops::OP_EvolveItem).is_empty(),
            "another zone"
        );
        s.zone.as_mut().unwrap().zone_id = 365;
        s.handle_click_door(id, &click(8)).await;
        let p = sent(&mut s, id, eq_rof2::ops::OP_EvolveItem);
        assert_eq!(p.len(), 1);
        assert_eq!(&p[0][..4], &1u32.to_le_bytes());
    }

    #[tokio::test]
    async fn locked_doors_need_the_key_a_gm_or_a_guild() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| r.keyitem = 1234)));
        s.handle_click_door(id, &click(7)).await;
        assert!(sent(&mut s, id, OP_MoveDoor).is_empty());
        // DOORS_LOCKED goes out as a string id
        let msgs = sent(&mut s, id, OP_SimpleMessage);
        assert!(msgs.iter().any(|m| m[..4] == DOORS_LOCKED.to_le_bytes()));
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
    }

    /// doors.cpp:250: with Doors:RequireKeyOnCursor a key in a bag slot does not open the door, the cursor's does.
    #[tokio::test]
    async fn the_key_on_cursor_rule_needs_the_key_in_hand() {
        for (rule, slot, opens) in [
            ("false", 23, true),
            ("true", 23, false),
            ("true", invslot::slotCursor, true),
        ] {
            let (mut s, id) = zone_server();
            s.rules.set("Doors:RequireKeyOnCursor", rule);
            s.add_door(Door::new(row(|r| r.keyitem = 1234)));
            let mut key: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            key.ID = 1234;
            let mut serials = crate::item_instance::Serials::default();
            let key = ItemInstance::create_base(std::sync::Arc::new(key), 1, &mut serials);
            let inv = &mut s.entity.clients.get_mut(&id).unwrap().items.inv;
            inv.put_item(slot, key);
            s.handle_click_door(id, &click(7)).await;
            let opened = !sent(&mut s, id, OP_MoveDoor).is_empty();
            assert_eq!(opened, opens, "rule {rule}, slot {slot}");
        }
    }

    /// `Doors::HandleClick`: a guild door tells an outsider "Only members of the <guild> guild may enter here." and a
    /// GM that "Your GM flag allows you to use this door assigned to the <guild> guild.". Before, it said the door was
    /// locked by an unknown guild, and a GM was told nothing.
    #[tokio::test]
    async fn a_guild_door_names_its_guild() {
        let (mut s, id) = zone_server();
        s.guilds.guilds.insert(
            5,
            crate::guilds::Guild {
                id: 5,
                name: "Dawn".into(),
                ..Default::default()
            },
        );
        s.add_door(Door::new(row(|r| r.guild = 5)));
        let said = |s: &mut Server, text: &str| {
            let t = text.as_bytes().to_vec();
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(t.len()).any(|w| w == &t[..]))
        };
        s.handle_click_door(id, &click(7)).await;
        assert!(said(
            &mut s,
            "Only members of the <Dawn> guild may enter here."
        ));
        assert!(sent(&mut s, id, OP_MoveDoor).is_empty());
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        s.handle_click_door(id, &click(7)).await;
        assert!(said(
            &mut s,
            "Your GM flag allows you to use this door assigned to the <Dawn> guild."
        ));
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
    }

    /// A key on the key ring opens the locked door; with it, a clicked door never adds a key that
    /// is not held, and a `nokeyring` door's key stays off the ring.
    #[tokio::test]
    async fn a_key_on_the_key_ring_opens_a_locked_door() {
        crate::itest::with_scratch(&[("keyring", "")], |db| async move {
            crate::timer::set_for_test(0);
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.character_id = 4242;
            let id = s.entity.add_client(c);
            s.add_door(Door::new(row(|r| r.keyitem = 1234)));
            s.handle_click_door(id, &click(7)).await;
            assert!(sent(&mut s, id, OP_MoveDoor).is_empty(), "no key yet");
            assert!(!s.key_ring_check(id, 1234).await);
            assert!(s.key_ring_add(id, 1234).await);
            assert!(!s.key_ring_add(id, 1234).await, "not twice");
            assert!(!s.key_ring_add(id, 0).await, "not item 0");
            s.handle_click_door(id, &click(7)).await;
            assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
            let rows = db
                .raw(&format!("SELECT item_id FROM {}", db.t("keyring")))
                .await;
            assert_eq!(rows.len(), 1);
        })
        .await;
    }

    /// F-DOOR-1: a teleport door does nothing for a client that is not next to it.
    #[tokio::test]
    async fn a_teleport_door_ignores_a_click_from_afar() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| {
            r.opentype = 57;
            r.dest_zone = "qeynos2".into();
            r.pos_x = 5000.0;
            (r.dest_x, r.dest_y, r.dest_z) = (10.0, 20.0, 30.0);
        })));
        s.handle_click_door(id, &click(7)).await;
        assert!(sent(&mut s, id, OP_RequestClientZoneChange).is_empty());
        assert!(sent(&mut s, id, OP_MoveDoor).is_empty());
        // next to it the same click works
        s.entity.clients.get_mut(&id).unwrap().position = [4990.0, 0.0, 0.0, 0.0];
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_RequestClientZoneChange).len(), 1);
    }

    #[tokio::test]
    async fn teleport_doors_ask_the_client_to_zone() {
        let (mut s, id) = zone_server();
        s.add_door(Door::new(row(|r| {
            r.opentype = 57;
            r.dest_zone = "qeynos2".into();
            (r.dest_x, r.dest_y, r.dest_z, r.dest_heading) = (10.0, 20.0, 30.0, 64.0);
        })));
        s.handle_click_door(id, &click(7)).await;
        let rq = sent(&mut s, id, OP_RequestClientZoneChange);
        assert_eq!(rq.len(), 1);
        let b = &rq[0];
        // zone, instance, y, x, z, heading, type
        assert_eq!(b[..2], 2u16.to_le_bytes());
        assert_eq!(b[4..8], 20.0f32.to_le_bytes());
        assert_eq!(b[8..12], 10.0f32.to_le_bytes());
        let c = &s.entity.clients[&id];
        assert_eq!(c.zone_summon_location, [10.0, 20.0, 30.0, 64.0]);
    }

    #[test]
    fn the_door_packet_skips_short_names_and_other_clients() {
        let (mut s, _) = zone_server();
        s.add_door(Door::new(row(|_| {})));
        s.add_door(Door::new(row(|r| {
            r.name = "ABC".into();
            r.doorid = 8;
        })));
        s.add_door(Door::new(row(|r| {
            r.doorid = 9;
            r.client_version_mask = 1;
        })));
        let p = s.make_door_spawn_packet().unwrap();
        assert_eq!(p.len(), 80);
        assert_eq!(p[60], 7);
    }

    fn drop_item_data(
        no_drop: u8,
        idfile: &str,
    ) -> std::sync::Arc<eq_rof2::structs::emu::ItemData> {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 13;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.NoDrop = no_drop;
        for (i, b) in idfile.bytes().enumerate() {
            d.IDFile[i] = b as i8;
        }
        std::sync::Arc::new(d)
    }

    /// Client::DropItem and Object::Object(Client*, item): OP_GroundSpawn from the client drops the
    /// cursor item as a temporary object at the client's feet, which anyone in range picks up.
    /// eq.create_ground_object and Mob:DoAnim as a quest asks for them.
    #[tokio::test]
    async fn quests_create_ground_objects_and_play_animations() {
        use eq_quest_lua::HostAction;
        let (mut s, id) = zone_server();
        let mut src = crate::item_data::DbItems::default();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 84090;
        d.MaxCharges = 3;
        src.insert(d);
        s.items.source = Box::new(src);
        // a floor at z = 0 under the object, which the C++ does not put it on (object.h:137)
        s.zone.as_mut().unwrap().spawns.map = Some(crate::movement::tests::floor());
        let pos = [1.0, 2.0, 3.0, 4.0];
        s.quest_do(HostAction::CreateGroundObject {
            item: 84090,
            pos,
            decay_ms: 60_000,
        })
        .await;
        // an unknown item makes nothing
        s.quest_do(HostAction::CreateGroundObject {
            item: 5,
            pos,
            decay_ms: 0,
        })
        .await;
        assert_eq!(s.entity.objects.len(), 1);
        let (oid, o) = s.entity.objects.iter().next().unwrap();
        assert_eq!(
            ({ o.data.x }, { o.data.y }, { o.data.z }, { o.data.heading }),
            (1.0, 2.0, 3.0, 4.0)
        );
        assert_eq!(o.item.as_ref().unwrap().charges, 3);
        assert!(o.decay_timer.enabled());
        assert_eq!({ o.data.drop_id }, u32::from(*oid));
        let spawn = o.spawn_packet();
        let oid = *oid;
        assert!(sent(&mut s, id, OP_GroundSpawn).contains(&spawn));
        // a ground object picked up by a client disappears like a dropped one
        let mut click = u32::from(oid).to_le_bytes().to_vec();
        click.extend(u32::from(id).to_le_bytes());
        s.entity.clients.get_mut(&id).unwrap().position = [1.0, 2.0, 3.0, 0.0];
        s.handle_click_object(id, &click).await;
        assert!(!s.entity.objects.contains_key(&oid));
    }

    /// `Doors::HandleClick`: a lock pick opens a door its holder's skill reaches, the first open
    /// rolls for a Pick Lock skill-up, and the pick timer drops a second click inside the second.
    #[tokio::test]
    async fn picking_a_lock_trains_pick_lock_and_waits_a_second() {
        let (mut s, id) = zone_server();
        crate::timer::set_for_test(5000);
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[0.0]));
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 13010;
        d.ItemType = 12;
        let pick = ItemInstance::create_base(std::sync::Arc::new(d), 0, &mut s.items.serials);
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.class_ = 9;
            c.level = 20;
            c.pp.skills[35] = 50;
            c.items.inv.cursor.push_back(pick);
        }
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((9, 20, 35), 105);
        s.add_door(Door::new(row(|r| r.lockpick = 60)));
        s.handle_click_door(id, &click(7)).await;
        assert!(sent(&mut s, id, OP_MoveDoor).is_empty(), "skill 50 < 60");
        assert_eq!({ s.entity.clients[&id].pp.skills[35] }, 50);
        s.entity.doors.values_mut().next().unwrap().row.lockpick = 40;
        crate::timer::set_for_test(7000);
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
        assert_eq!({ s.entity.clients[&id].pp.skills[35] }, 51, "the skill-up");
        // the same second: the click is dropped
        crate::timer::set_for_test(7500);
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor).len(), 1);
        // a second later the pick closes the door, without another roll
        crate::timer::set_for_test(8100);
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(
            sent(&mut s, id, OP_MoveDoor).last().unwrap(),
            &vec![7, CLOSE_DOOR]
        );
        assert_eq!({ s.entity.clients[&id].pp.skills[35] }, 51);
    }

    /// `Doors::HandleClick` reads `GetSkill`: a worn Pick Lock modifier opens a harder lock. Before, the door
    /// stayed shut.
    #[tokio::test]
    async fn a_pick_lock_modifier_opens_a_harder_door() {
        let (mut s, id) = zone_server();
        crate::timer::set_for_test(5000);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 13010;
        d.ItemType = 12;
        let pick = ItemInstance::create_base(std::sync::Arc::new(d), 0, &mut s.items.serials);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.class_ = 9;
        c.level = 20;
        c.pp.skills[35] = 50;
        c.items.inv.cursor.push_back(pick);
        crate::bonuses::wear_skill_mod(&mut s, id, 35, 20);
        s.add_door(Door::new(row(|r| r.lockpick = 60)));
        s.handle_click_door(id, &click(7)).await;
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
    }

    #[tokio::test]
    async fn dropping_the_cursor_item_makes_an_object_that_can_be_picked_up() {
        let (mut s, id) = zone_server();
        let item = ItemInstance::create_base(drop_item_data(1, "IT10"), 0, &mut s.items.serials);
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.position = [10.0, 20.0, 30.0, 64.0];
            c.size = 6.0;
            c.items.inv.cursor.push_back(item);
        }
        s.handle_create_object(id).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        assert!(c.items.inv.cursor.is_empty());
        assert_eq!(s.entity.objects.len(), 1);
        let (oid, o) = s.entity.objects.iter().next().unwrap();
        let oid = *oid;
        assert_eq!(o.kind, OBJECT_TEMPORARY);
        assert!(!o.ground_spawn && o.decay_timer.enabled());
        assert_eq!({ o.data.drop_id }, u32::from(oid));
        assert_eq!(
            ({ o.data.x }, { o.data.y }, { o.data.heading }),
            (10.0, 20.0, 64.0)
        );
        assert_eq!({ o.data.z }, 30.0 - 6.0 * 0.625);
        assert_eq!({ o.data.zone_id }, 2);
        assert_eq!(
            crate::pod::cstr(&o.data.object_name),
            b"IT10_ACTORDEF".to_vec()
        );
        assert_eq!({ o.data.unknown084 }, 0xFFFF_FFFF);
        let spawn = o.spawn_packet();
        assert!(
            sent(&mut s, id, OP_GroundSpawn).contains(&spawn),
            "every client gets the spawn packet"
        );
        // the same client picks it up again; the object and its entity are gone
        let mut click = u32::from(oid).to_le_bytes().to_vec();
        click.extend(u32::from(id).to_le_bytes());
        s.handle_click_object(id, &click).await;
        assert_eq!(s.entity.clients[&id].items.inv.cursor.len(), 1);
        assert!(s.entity.objects.is_empty());
        // and a dropped object decays after five minutes
        let item = s
            .entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .cursor
            .pop_front()
            .unwrap();
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .cursor
            .push_back(item);
        s.handle_create_object(id).await;
        crate::timer::set_for_test(299_000);
        s.door_object_process();
        assert_eq!(s.entity.objects.len(), 1);
        crate::timer::set_for_test(301_000);
        s.door_object_process();
        assert!(s.entity.objects.is_empty());
    }

    /// A no-drop item (or an attuned one) is deleted from the client's inventory, no object is made;
    /// an empty cursor only tells the client.
    #[tokio::test]
    async fn dropping_a_no_drop_item_deletes_it_and_an_empty_cursor_makes_nothing() {
        let (mut s, id) = zone_server();
        s.handle_create_object(id).await;
        assert!(s.entity.objects.is_empty());
        let item = ItemInstance::create_base(drop_item_data(0, ""), 0, &mut s.items.serials);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .cursor
            .push_back(item);
        s.handle_create_object(id).await;
        assert!(s.entity.objects.is_empty());
        assert!(s.entity.clients[&id].items.inv.cursor.is_empty());
    }

    #[test]
    fn a_dropped_object_without_a_model_is_named_like_upstream() {
        let mut serials = Default::default();
        let o = Object::dropped(
            ItemInstance::create_base(drop_item_data(1, ""), 0, &mut serials),
            [0.0; 4],
            0.0,
            1,
        );
        assert_eq!(
            crate::pod::cstr(&o.data.object_name),
            b"IT63_ACTORDEF".to_vec()
        );
        // a long model name keeps what fits in 31 bytes, as the C++ memcpy does
        let long = "A".repeat(25);
        let o = Object::dropped(
            ItemInstance::create_base(drop_item_data(1, &long), 0, &mut serials),
            [0.0; 4],
            0.0,
            1,
        );
        assert_eq!(
            crate::pod::cstr(&o.data.object_name),
            format!("{long}_ACTOR").into_bytes()
        );
    }

    #[tokio::test]
    async fn ground_spawn_pickup_gives_the_item_and_starts_the_respawn_timer() {
        let (mut s, id) = zone_server();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 13;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let item = std::sync::Arc::new(d);
        let mut o = Object::blank(zeroed(), OBJECT_TEMPORARY);
        o.ground_spawn = true;
        o.item = Some(ItemInstance::create_base(item, 0, &mut s.items.serials));
        o.respawn_timer = Timer::new(30_000);
        o.respawn_timer.disable();
        let oid = s.add_object(o, false);
        assert_eq!({ s.entity.objects[&oid].data.drop_id }, u32::from(oid));
        let mut click = u32::from(oid).to_le_bytes().to_vec();
        click.extend(u32::from(id).to_le_bytes());
        s.handle_click_object(id, &click).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        assert!(
            c.outbox.iter().any(|(op, _)| *op == OP_ItemPacket),
            "item sent to the cursor"
        );
        assert_eq!(c.items.inv.cursor.len(), 1);
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == OP_ClickObject && *b == click)
        );
        // a ground spawn stays (hidden by the click) and respawns after its timer
        assert!(s.entity.objects[&oid].respawn_timer.enabled());
        let before = sent(&mut s, id, OP_GroundSpawn).len();
        crate::timer::set_for_test(20_000);
        s.door_object_process();
        assert_eq!(
            sent(&mut s, id, OP_GroundSpawn).len(),
            before,
            "not before 30 s"
        );
        crate::timer::set_for_test(31_000);
        s.door_object_process();
    }

    /// F-OBJ-1: a ground spawn gives one item per respawn, and only to a client in range.
    #[tokio::test]
    async fn a_ground_spawn_cannot_be_picked_up_twice_or_from_afar() {
        let (mut s, id) = zone_server();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 13;
        d.Slots = 0xfff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let item = std::sync::Arc::new(d);
        let mut o = Object::blank(zeroed(), OBJECT_TEMPORARY);
        o.ground_spawn = true;
        o.data.x = 5000.0;
        o.item = Some(ItemInstance::create_base(item, 0, &mut s.items.serials));
        o.respawn_timer = Timer::new(30_000);
        o.respawn_timer.disable();
        let oid = s.add_object(o, false);
        let mut click = u32::from(oid).to_le_bytes().to_vec();
        click.extend(u32::from(id).to_le_bytes());
        // far away: nothing
        s.handle_click_object(id, &click).await;
        assert!(s.entity.clients[&id].items.inv.cursor.is_empty());
        // in range: one item; the same click again gives nothing
        s.entity.objects.get_mut(&oid).unwrap().data.x = 5.0;
        s.handle_click_object(id, &click).await;
        s.handle_click_object(id, &click).await;
        s.handle_click_object(id, &click).await;
        assert_eq!(s.entity.clients[&id].items.inv.cursor.len(), 1);
        // after the respawn it can be picked up again
        crate::timer::set_for_test(31_000);
        s.door_object_process();
        s.handle_click_object(id, &click).await;
        assert_eq!(s.entity.clients[&id].items.inv.cursor.len(), 2);
    }

    /// F-OBJ-2 / F-ENT-1: the client's entity id is scrubbed from the container it used and from
    /// the actions scripts queued for it.
    #[test]
    fn removing_a_client_frees_its_container_and_queued_script_actions() {
        let (mut s, id) = zone_server();
        let mut o = Object::blank(zeroed(), 12);
        o.user = Some(id);
        let oid = s.add_object(o, false);
        s.quest_pending
            .push(crate::quest::Action::AddExp(u32::from(id), 5));
        s.quest_pending
            .push(crate::quest::Action::AddExp(u32::from(id) + 1, 5));
        s.remove_entity(id, None);
        assert_eq!(s.entity.objects[&oid].user, None);
        assert_eq!(s.quest_pending.len(), 1);
    }

    #[test]
    fn temporary_objects_decay_and_free_their_id() {
        let (mut s, id) = zone_server();
        let mut o = Object::blank(zeroed(), OBJECT_TEMPORARY);
        o.decay_timer = Timer::new(1000);
        let oid = s.add_object(o, false);
        crate::timer::set_for_test(5000);
        s.door_object_process();
        assert!(s.entity.objects.is_empty());
        let c = s.entity.clients.get_mut(&id).unwrap();
        let expect = Object::click_packet(u32::from(oid), 0);
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == OP_ClickObject && *b == expect)
        );
        assert_eq!(s.entity.free_ids.back(), Some(&oid));
    }

    #[test]
    fn tradeskill_container_click_opens_it_for_one_user() {
        let (mut s, id) = zone_server();
        let mut o = Object::blank(zeroed(), 17);
        o.icon = 99;
        o.display_name = "Forge".into();
        let oid = s.add_object(o, false);
        let mut click = u32::from(oid).to_le_bytes().to_vec();
        click.extend(u32::from(id).to_le_bytes());
        // (not async: the container branch has no awaits that matter; drive it on a runtime)
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(s.handle_click_object(id, &click));
        let acts = sent(&mut s, id, OP_ClickObjectAction);
        assert_eq!(acts.len(), 1);
        let a = &acts[0];
        assert_eq!(a[8..12], 1u32.to_le_bytes(), "open");
        assert_eq!(a[12..16], 17u32.to_le_bytes(), "type");
        assert_eq!(s.entity.objects[&oid].user, Some(id));
        // closing it clears the user
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(s.handle_click_object_action(id, &[]));
        assert_eq!(s.entity.objects[&oid].user, None);
        assert_eq!(sent(&mut s, id, OP_ClearObject).len(), 1);
    }

    /// `Mob::AI_Process` scans for doors whenever the mob is moving (mob_ai.cpp:983-987), not only on its waypoint path: an NPC in
    /// pursuit of a client and a pet at its owner's heel open the doors they come to.
    #[tokio::test]
    async fn an_npc_in_pursuit_opens_the_door_it_comes_to() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        for (pet, follow) in [(false, false), (true, false), (false, true)] {
            let (mut s, id) = zone_server();
            s.add_door(Door::new(row(|r| {
                r.pos_x = 5.0;
                r.pos_y = 5.0;
            })));
            let mut n = Npc::new(
                std::sync::Arc::new(NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    level: 10,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            );
            n.moving = true;
            if follow {
                // `eq.follow`: it walks after a mob
                n.follow_id = id;
                n.follow_distance = 0;
            } else if pet {
                n.pet = Some(crate::pets::PetState::new(
                    id,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                ));
            } else {
                n.combat.hate.add(id, 100, 0);
                n.combat.target = Some(id);
            }
            let npc = s.add_npc(n);
            crate::timer::set_for_test(crate::timer::current_time() + 10_000);
            s.npc_process_all().await;
            assert!(
                s.entity.doors.values().any(|d| d.open),
                "pet {pet} follow {follow}: {} {}",
                s.entity.npcs[&npc].moving,
                s.entity.doors.len()
            );
        }
    }

    #[test]
    fn npcs_open_plain_doors_they_walk_to() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, id) = zone_server();
        // a plain door, a locked one, a door far away
        s.add_door(Door::new(row(|r| {
            r.pos_x = 5.0;
            r.pos_y = 5.0;
        })));
        s.add_door(Door::new(row(|r| {
            r.doorid = 8;
            r.keyitem = 55;
            r.pos_x = 5.0;
        })));
        s.add_door(Door::new(row(|r| {
            r.doorid = 9;
            r.pos_x = 500.0;
        })));
        let npc = s.add_npc(Npc::new(
            std::sync::Arc::new(NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        s.handle_door_open(npc);
        assert_eq!(sent(&mut s, id, OP_MoveDoor), vec![vec![7, OPEN_DOOR]]);
        // it is open now: a second scan does nothing
        s.handle_door_open(npc);
        s.open_doors_near(npc);
        assert_eq!(sent(&mut s, id, OP_MoveDoor).len(), 1);
        let open: Vec<u8> = s
            .entity
            .doors
            .values()
            .filter(|d| d.open)
            .map(|d| d.door_id)
            .collect();
        assert_eq!(open, vec![7]);
    }

    #[test]
    fn destination_helpers() {
        let d = Door::new(row(|r| r.dest_zone = "QEYNOS".into()));
        assert!(d.has_dest && d.same_dest);
        let d = Door::new(row(|r| r.dest_zone = "none".into()));
        assert!(!d.has_dest);
    }

    /// `Object::HandleClick`: EVENT_PLAYER_PICKUP runs before the item is given; a script that returns non-zero
    /// keeps it on the ground.
    #[tokio::test]
    async fn a_script_refuses_a_pickup_before_the_item_is_given() {
        let (mut s, id) = zone_server();
        let dir = std::env::temp_dir().join(format!("zz_pickup_refused_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_player_pickup(e) return 1 end",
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
        let mut oids = vec![];
        for ground_spawn in [false, true] {
            let mut o = Object::blank(zeroed(), OBJECT_TEMPORARY);
            o.ground_spawn = ground_spawn;
            o.item = Some(ItemInstance::create_base(
                drop_item_data(1, ""),
                0,
                &mut s.items.serials,
            ));
            o.respawn_timer = Timer::new(30_000);
            o.respawn_timer.disable();
            oids.push(s.add_object(o, false));
        }
        for oid in oids {
            let mut click = u32::from(oid).to_le_bytes().to_vec();
            click.extend(u32::from(id).to_le_bytes());
            s.handle_click_object(id, &click).await;
            assert!(s.entity.clients[&id].items.inv.cursor.is_empty());
            assert!(sent(&mut s, id, OP_ItemPacket).is_empty());
            let o = &s.entity.objects[&oid];
            assert!(o.item.is_some(), "still on the ground");
            assert!(!o.respawn_timer.enabled(), "it can be clicked again");
        }
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
