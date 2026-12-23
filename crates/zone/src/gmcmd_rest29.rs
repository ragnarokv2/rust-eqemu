//! #door (zone/gm_commands/door.cpp and door_manipulation.cpp, upstream 1d9cb5c): the builder tool that creates a
//! door from a model, moves, turns and resizes it with the saylink menus (plain text here: `label (#cmd)`), and
//! saves it into `doors`. The door a GM works on is kept per client (`Server::gm_tools`, the C++
//! `Client::GetDoorToolEntityId`).
//! Not ported: the `tool_game_objects` model table download of `#door` (the table must exist; the model lists
//! read it), and the
//! `LoadZoneDoors` reload `EntityList::CreateDoor` does (the new door is added to the doors in memory). The line of
//! sight test `Doors::IsDoorBetween` is `is_door_between` (los_cheat.rs); `drawbox` only draws the box corners, and
//! upstream's `drawbox` drops the test's answer too.

use std::collections::HashMap;

use eq_db_repos::tables::doors::Doors as DoorRow;
use eq_rof2::ops::{OP_RemoveAllDoors, OP_SpawnDoor};

use crate::Server;
use crate::doors::Door;
use crate::gmcmd::{Sep, to_int};

/// The builder tools' per-client state (`Client::m_door_tool_entity_id`, the object tool's selection).
#[derive(Default)]
pub struct GmTools {
    pub door: HashMap<u16, u16>,
    pub object: HashMap<u16, u16>,
    /// the marker NPCs of `#grid show` and the grid each belongs to (the C++ entity variable `grid_id`)
    pub grid_nodes: HashMap<u16, i32>,
}

impl GmTools {
    /// The client is gone from the zone: its selections go with it (they are members of the `Client` in the
    /// C++). The entity id is given out again, and the next client on it would edit what this one selected.
    pub(crate) fn forget(&mut self, id: u16) {
        self.door.remove(&id);
        self.object.remove(&id);
    }

    /// The client got a new entity id (its corpse keeps the old one): the selections follow the client.
    pub(crate) fn rekey(&mut self, old: u16, new: u16) {
        if let Some(e) = self.door.remove(&old) {
            self.door.insert(new, e);
        }
        if let Some(e) = self.object.remove(&old) {
            self.object.insert(new, e);
        }
    }
}

fn link(cmd: &str, label: &str) -> String {
    format!("{label} ({cmd})")
}

const LINE: &str = "------------------------------------------------";

impl Server {
    /// EntityList::DespawnAllDoors + RespawnAllDoors
    pub(crate) fn respawn_all_doors(&mut self) {
        self.entity
            .queue_clients(None, false, OP_RemoveAllDoors, &[]);
        if let Some(p) = self.make_door_spawn_packet() {
            self.entity.queue_clients(None, false, OP_SpawnDoor, &p);
        }
    }

    fn door_header(&mut self, id: u16) {
        self.gm_msg(id, LINE);
        self.gm_msg(id, "# Door Commands");
        self.gm_msg(id, LINE);
    }

    pub(crate) async fn cmd_door(&mut self, id: u16, sep: &Sep) {
        let (arg1, arg2, arg3) = (sep.a(1), sep.a(2), sep.a(3));
        // the model tables the C++ downloads when they are missing
        if self
            .db
            .raw(&format!(
                "SHOW TABLES LIKE '{}'",
                self.db.t("tool_game_objects")
            ))
            .await
            .is_empty()
        {
            self.gm_msg(
                id,
                "Table [tool_game_objects] does not exist and is not downloaded by this server: the model lists are empty.",
            );
        }
        let eid = self.gm_tools.door.get(&id).copied().unwrap_or(0);
        let has_door = self.entity.doors.contains_key(&eid);

        if arg1 == "drawbox" && has_door {
            let size = if sep.is_number(2) && sep.a(2).parse::<f32>().unwrap_or(0.0) > 0.0 {
                sep.a(2).parse::<f32>().unwrap_or(15.0) as u16
            } else {
                15
            };
            let depth = if sep.is_number(3) && sep.a(3).parse::<f32>().unwrap_or(0.0) > 0.0 {
                sep.a(3).parse::<f32>().unwrap_or(5.0)
            } else {
                5.0
            };
            let here = self.gm_position(crate::gmcmd_cmds::Tgt::Client(id));
            let to = match self.gm_target(id) {
                Some(t) => self.gm_position(t),
                None => here,
            };
            self.door_draw_box(eid, here, to, size, depth);
        }

        if arg1 == "edit" {
            self.door_edit(id, eid, &arg2, &arg3);
        }

        if arg1 == "create" {
            let model = arg2.to_uppercase();
            let pos = self.gm_position(crate::gmcmd_cmds::Tgt::Client(id));
            let new_eid = self.create_door(&model, pos, 58, 100, None).await;
            self.gm_msg(
                id,
                &format!("Creating door entity_id [{new_eid}] with model [{model}]"),
            );
            self.gm_tools.door.insert(id, new_eid);
        }

        if arg1 == "model" && has_door {
            let model: String = arg2.to_uppercase().chars().take(31).collect();
            if let Some(d) = self.entity.doors.get_mut(&eid) {
                d.row.name = model;
            }
            self.respawn_all_doors();
        }

        if arg1 == "changemodelqueue" {
            self.gm_msg(
                id,
                &format!(
                    "#door model <modelname> | Changes door model for selected door or select from [{}] or [{}]",
                    link("#door showmodelszone", "local zone"),
                    link("#door showmodelsglobal", "global")
                ),
            );
        }

        if has_door && sep.is_number(2) {
            let v = to_int(&arg2) as i32;
            let mut changed = true;
            if let Some(d) = self.entity.doors.get_mut(&eid) {
                match arg1.as_str() {
                    "opentype" => d.row.opentype = v as i16,
                    "setincline" => d.row.incline = v,
                    "setinvertstate" => d.row.invert_state = v,
                    "setinclineinc" => d.row.incline += v,
                    _ => changed = false,
                }
            }
            if changed {
                self.respawn_all_doors();
            }
        }

        if has_door && arg1 == "save" {
            self.door_save(eid).await;
            self.gm_msg(id, "Door saved");
        }

        if arg1 == "setinclineinc" {
            self.door_incline_menu(id);
        }

        if arg1 == "showmodelsglobal" {
            let rows = self
                .db
                .raw(&format!(
                    "SELECT object_name, file_from FROM `{}` WHERE object_name LIKE '%IT%' AND zoneid = 0 AND object_name NOT LIKE '%OBJ%' GROUP BY file_from",
                    self.db.t("tool_game_objects")
                ))
                .await;
            if rows.is_empty() {
                self.gm_msg(id, "There are no models to display...");
            }
            self.gm_msg(id, LINE);
            self.gm_msg(id, "# Models (Global)");
            self.gm_msg(id, LINE);
            // DisplayModelsFromFileResults: one link per model file
            let links: Vec<String> = rows
                .iter()
                .map(|r| {
                    let file = eq_db_repos::latin1_decode(r[1].as_deref().unwrap_or_default());
                    format!(
                        "[{}] ",
                        link(&format!("#door showmodelsfromfile {file}"), &file)
                    )
                })
                .collect();
            self.door_send_links(id, &links);
        }

        if arg1 == "showmodelszone" {
            let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
            let rows = self
                .db
                .raw(&format!(
                    "SELECT object_name FROM `{}` WHERE zoneid = {zone_id}",
                    self.db.t("tool_game_objects")
                ))
                .await;
            if rows.is_empty() {
                self.gm_msg(id, "There are no models for this zone...");
            }
            self.gm_msg(id, LINE);
            self.gm_msg(id, "# Models from zone");
            self.gm_msg(id, LINE);
            self.door_model_links(id, &rows);
        }

        if arg1 == "showmodelsfromfile" && !arg2.is_empty() {
            let rows = self
                .db
                .raw(&format!(
                    "SELECT object_name FROM `{}` WHERE file_from = '{}'",
                    self.db.t("tool_game_objects"),
                    eq_db_repos::escape(&arg2)
                ))
                .await;
            if rows.is_empty() {
                self.gm_msg(id, "There are no models for this zone...");
            }
            self.gm_msg(id, LINE);
            self.gm_msg(id, &format!("# Models from file name [{arg2}]"));
            self.gm_msg(id, LINE);
            self.door_model_links(id, &rows);
        }

        if arg1.is_empty() {
            self.door_header(id);
            for l in [
                "#door create <modelname> | Creates a door from a model. (Example IT78 creates a campfire)".to_string(),
                "#door setinvertstate [0|1] | Sets selected door invert state".to_string(),
                "#door setincline <incline> | Sets selected door incline".to_string(),
                "#door opentype <opentype> | Sets selected door opentype".to_string(),
                format!(
                    "{} <door_size> <door_depth> | Draws a box for the door, default size = 15, depth = 5 if none defined",
                    link("#door drawbox", "#door drawbox")
                ),
                format!(
                    "#door model <modelname> | Changes door model for selected door or select from [{}] or [{}]",
                    link("#door showmodelszone", "local zone"),
                    link("#door showmodelsglobal", "global")
                ),
                "#door showmodelsfromfile <file.eqg|file.s3d> | Shows models from s3d or eqg file. Example tssequip.eqg or wallet01.eqg".to_string(),
                format!(
                    "{} | Shows available models in the current zone that you are in",
                    link("#door showmodelszone", "#door showmodelszone")
                ),
                format!(
                    "{} | Shows available models globally by first listing all global model files",
                    link("#door showmodelsglobal", "#door showmodelsglobal")
                ),
                "#door save | Creates database entry for selected door".to_string(),
                format!(
                    "{} - Brings up editing interface for selected door",
                    link("#door edit", "#door edit")
                ),
                format!("{} - lists doors in zone", link("#list doors", "#list doors")),
            ] {
                self.gm_msg(id, &l);
            }
        }
    }

    /// DoorManipulation::DisplayModelsFromFileResults / DisplayObjectResultToClient: the links in messages of at
    /// most 2000 characters
    fn door_send_links(&mut self, id: u16, links: &[String]) {
        let mut buf: Vec<&str> = vec![];
        let mut len = 0;
        for l in links {
            buf.push(l);
            len += l.len();
            if len > 2000 {
                let m = buf.concat();
                self.gm_msg(id, &m);
                buf.clear();
                len = 0;
            }
        }
        if !buf.is_empty() {
            let m = buf.join(" ");
            self.gm_msg(id, &m);
        }
    }

    fn door_model_links(&mut self, id: u16, rows: &[Vec<Option<Vec<u8>>>]) {
        let links: Vec<String> = rows
            .iter()
            .map(|r| {
                let n = eq_db_repos::latin1_decode(r[0].as_deref().unwrap_or_default());
                format!("[{}] ", link(&format!("#door model {n}"), &n))
            })
            .collect();
        self.door_send_links(id, &links);
    }

    fn door_incline_menu(&mut self, id: u16) {
        let normal: Vec<String> = [
            (0.01f32, "Upright"),
            (63.75, "45 Degrees"),
            (130.0, "90 Degrees"),
            (192.5, "135 Degrees"),
            (255.0, "180 Degrees"),
            (321.25, "225 Degrees"),
            (385.0, "270 Degrees"),
            (448.75, "315 Degrees"),
            (512.5, "360 Degrees"),
        ]
        .iter()
        .map(|(v, n)| link(&format!("#door setincline {v}"), n))
        .collect();
        let pos: Vec<String> = (0..=10)
            .map(|i| {
                let v: i32 = if i == 0 { 1 } else { i * 10 };
                link(&format!("#door setinclineinc {v}"), &v.abs().to_string())
            })
            .collect();
        let neg: Vec<String> = (-10..=0)
            .map(|i| {
                let v: i32 = if i == 0 { -1 } else { i * 10 };
                link(&format!("#door setinclineinc {v}"), &v.abs().to_string())
            })
            .collect();
        self.gm_msg(id, &format!("[Incline] [{}]", normal.join(" | ")));
        self.gm_msg(
            id,
            &format!(
                "[Incline Increments] [{}] - | + [{}]",
                neg.join(" | "),
                pos.join(" | ")
            ),
        );
    }

    /// `#door edit`: a move or size step (`move_x`, `move_y`, `move_z`, `move_h`, `set_size` with a number), or the menu
    fn door_edit(&mut self, id: u16, eid: u16, arg2: &str, arg3: &str) {
        let Some(d) = self.entity.doors.get(&eid) else {
            self.gm_msg(id, "Door selection invalid...");
            return;
        };
        let is_num = !arg3.is_empty() && arg3.parse::<f32>().is_ok();
        if is_num {
            let v = arg3.parse::<f32>().unwrap_or(0.0);
            let (mut x, mut y, mut z, mut h, mut size) = (0.0, 0.0, 0.0, 0.0, 0.0);
            match arg2 {
                "move_x" => x = v,
                "move_y" => y = v,
                "move_z" => z = v,
                "move_h" => h = v,
                "set_size" => size = v,
                _ => {}
            }
            let (px, py, pz, ph) = (d.row.pos_x, d.row.pos_y, d.row.pos_z, d.row.heading);
            let new_size = (f32::from(d.row.size) + size) as u16;
            if let Some(d) = self.entity.doors.get_mut(&eid) {
                d.row.pos_x = px + x;
                d.row.pos_y = py + y;
                d.row.pos_z = pz + z;
                d.row.heading = ph + h;
                d.row.size = new_size;
            }
            self.respawn_all_doors();
            // the helper nodes of the four sides
            let (dx, dy, dz, dh) = (px + x, py + y, pz + z, ph + h);
            for (name, off, xaxis) in [
                ("-X", -15.0, true),
                ("+X", 15.0, true),
                ("-Y", -15.0, false),
                ("+Y", 15.0, false),
            ] {
                let existing = self
                    .entity
                    .npcs
                    .iter()
                    .find(|(_, n)| n.name.windows(2).any(|w| w == name.as_bytes()))
                    .map(|(i, _)| *i);
                let pos = if xaxis {
                    [dx + off, dy, dz, dh]
                } else {
                    [dx, dy + off, dz, dh]
                };
                match existing {
                    Some(nid) => {
                        let heading = self.entity.npcs.get(&nid).map_or(0.0, |n| n.position[3]);
                        self.gm_move_npc(nid, [pos[0], pos[1], pos[2], heading]);
                    }
                    None => {
                        self.spawn_node_npc(name, "", pos, false);
                    }
                }
            }
            return;
        }
        let (name, open_type, invert) = (d.row.name.clone(), d.row.opentype, d.row.invert_state);
        self.gm_msg(
            id,
            &format!(
                "Door Selected ID [{eid}] Name [{name}] OpenType [{open_type}] Invertstate [{invert} | {}/{}] ",
                link("#door setinvertstate 0", "0"),
                link("#door setinvertstate 1", "1")
            ),
        );
        let xyz = ["0.1", "1", "5", "10", "25", "50", "100"];
        let side = |what: &str, vals: &[&str]| -> (String, String) {
            let pos = vals
                .iter()
                .map(|v| link(&format!("#door edit {what} {v}"), v))
                .collect::<Vec<_>>()
                .join(" | ");
            let neg = vals
                .iter()
                .rev()
                .map(|v| link(&format!("#door edit {what} -{v}"), v))
                .collect::<Vec<_>>()
                .join(" | ");
            (neg, pos)
        };
        let (xn, xp) = side("move_x", &xyz);
        let (yn, yp) = side("move_y", &xyz);
        let (zn, zp) = side("move_z", &xyz);
        let (hn, hp) = side("move_h", &["1", "5", "32.5", "63.75", "130"]);
        let (sn, sp) = side("set_size", &["1", "5", "10", "25", "50", "100", "1000"]);
        for l in [
            format!(
                "Name [{name}] [{}] [{}] [{}]",
                link("#door save", "Save"),
                link("#door changemodelqueue", "Change Model"),
                link("#door setinclineinc", "Incline")
            ),
            format!("[{xn}] - [X] + [{xp}]"),
            format!("[{yn}] - [Y] + [{yp}]"),
            format!("[{zn}] - [Z] + [{zp}]"),
            format!("[{hn}] - [H] + [{hp}]"),
            format!("[{sn}] - [Size] + [{sp}]"),
        ] {
            self.gm_msg(id, &l);
        }
    }

    /// Doors::IsDoorBetween(.., draw_box = true): the marker NPCs of the box around the door
    fn door_draw_box(&mut self, eid: u16, a: [f32; 4], c: [f32; 4], size: u16, depth: f32) {
        let Some(d) = self.entity.doors.get(&eid) else {
            return;
        };
        let loc = [d.row.pos_x, d.row.pos_y, d.row.pos_z, d.row.heading];
        let (half_depth, size_f) = (depth * 0.5, f32::from(size));
        let rad = (loc[3] % 512.0) * (std::f32::consts::PI / 256.0);
        let (s, co) = (-rad).sin_cos();
        let rot = |x: f32, y: f32| (co * x - s * y, s * x + co * y);
        let (ox, oy) = rot(-(size_f * 0.75), half_depth * 0.5);
        let center = [loc[0] + ox, loc[1] + oy, loc[2]];
        let corner = |x: f32, y: f32| {
            let (rx, ry) = rot(x, y);
            [center[0] + rx, center[1] + ry, center[2], 0.0]
        };
        let nodes = [
            ("loc_a", a),
            ("door_anchor", loc),
            ("loc_c", c),
            ("box_corner_one", corner(size_f, -half_depth)),
            ("box_corner_two", corner(-size_f, -half_depth)),
            ("box_corner_three", corner(-size_f, half_depth)),
            ("box_corner_four", corner(size_f, half_depth)),
            ("box_center", [center[0], center[1], center[2], 0.0]),
        ];
        for (n, p) in nodes {
            self.spawn_node_npc(n, "", p, true);
        }
    }

    /// EntityList::CreateDoor(model, position, opentype, size)
    pub(crate) async fn create_door(
        &mut self,
        model: &str,
        pos: [f32; 4],
        opentype: i16,
        size: u16,
        entity_id: Option<u16>,
    ) -> u16 {
        let doors = self.db.t("doors");
        let (zone, version) = self
            .zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_version))
            .unwrap_or_default();
        let db_id = self
            .scalar(format!("SELECT COALESCE(MAX(id), 0) + 1 FROM {doors}"))
            .await as i32;
        // past the doors of the zone, which are read with the content version
        let door_id = self
            .scalar(format!(
                "SELECT COALESCE(MAX(doorid), 0) + 1 FROM {doors} WHERE zone = '{}' AND (version = {} OR version = -1)",
                eq_db_repos::escape(&zone),
                self.content_version()
            ))
            .await as i16;
        let row = DoorRow {
            id: db_id,
            doorid: door_id,
            zone,
            version: version as i16,
            name: model.chars().take(31).collect(),
            pos_x: pos[0],
            pos_y: pos[1],
            pos_z: pos[2],
            heading: pos[3],
            opentype,
            size,
            dest_zone: "NONE".into(),
            client_version_mask: u32::MAX,
            close_timer_ms: 5000,
            ..DoorRow::default()
        };
        // RemoveAllDoors + LoadZoneDoors before the add: a door an earlier call made (it is in no table) is gone,
        // and the doors of the table are fresh
        self.entity.doors.clear();
        self.load_zone_doors().await;
        let eid = match entity_id {
            Some(id) => {
                self.entity.take_reserved(id);
                self.add_door_with_id(Door::new(row), id)
            }
            None => self.add_door(Door::new(row)),
        };
        self.respawn_all_doors();
        eid
    }

    /// Doors::CreateDatabaseEntry: an update of the row that exists for this door id, else an insert
    pub(crate) async fn door_save(&mut self, eid: u16) {
        let Some(d) = self.entity.doors.get(&eid) else {
            return;
        };
        let r = d.row.clone();
        let doors = self.db.t("doors");
        let zone = eq_db_repos::escape(&r.zone);
        let count = self
            .scalar(format!(
                "SELECT COALESCE(MAX(doorid), 0) FROM {doors} WHERE zone = '{zone}' AND (version = {} OR version = -1)",
                r.version
            ))
            .await;
        if count >= 255 {
            return;
        }
        let exists = !self
            .db
            .raw(&format!(
                "SELECT id FROM {doors} WHERE zone = '{zone}' AND (version = {} OR version = -1) AND doorid = {}",
                r.version, r.doorid
            ))
            .await
            .is_empty();
        let name = eq_db_repos::escape(&r.name);
        let sql = if exists {
            format!(
                "UPDATE {doors} SET name = '{name}', pos_x = {}, pos_y = {}, pos_z = {}, heading = {}, opentype = {}, \
                 guild = {}, lockpick = {}, keyitem = {}, door_param = {}, invert_state = {}, incline = {}, size = {} \
                 WHERE zone = '{zone}' AND (version = {} OR version = -1) AND doorid = {}",
                r.pos_x,
                r.pos_y,
                r.pos_z,
                r.heading,
                r.opentype,
                r.guild,
                r.lockpick,
                r.keyitem,
                r.door_param as u8,
                r.invert_state as u8,
                r.incline,
                r.size,
                r.version,
                r.doorid
            )
        } else {
            format!(
                "INSERT INTO {doors} (id, doorid, zone, version, name, pos_x, pos_y, pos_z, heading, opentype, guild, \
                 lockpick, keyitem, door_param, invert_state, incline, size) VALUES ({}, {}, '{zone}', {}, '{name}', \
                 {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                r.id,
                r.doorid,
                r.version,
                r.pos_x,
                r.pos_y,
                r.pos_z,
                r.heading,
                r.opentype,
                r.guild,
                r.lockpick,
                r.keyitem,
                r.door_param as u8,
                r.invert_state as u8,
                r.incline,
                r.size
            )
        };
        if self.db.raw_ok(&sql).await.is_none() {
            crate::log!(
                Error,
                "Failed to save door in Zone [{}] Version [{}] Database ID [{}] ID [{}]",
                r.zone,
                r.version,
                r.id,
                r.doorid
            );
        }
    }
}

const OBJ_STATIC_LOCKED: u32 = 0;
const OBJ_TEMPORARY: u32 = 1;
const OBJ_STATIC_UNLOCKED: u32 = 255;

const TEMP_NOTE: &str = "Note: Object Type 1 is used for temporarily spawned ground spawns and dropped items, which are not supported with #object. See the 'ground_spawns' table in the database.";

impl Server {
    /// #object add|delete|edit|icon|incline|model|move|rotate|save|size|solid_type|type|undo
    /// (zone/gm_commands/object_manipulation.cpp). Fixed vs C++: a selected object that is no longer in the zone
    /// dereferenced a null pointer (`o->GetDBID()` before the `!o` test); it answers "You do not have a valid selected
    /// object." The `!o` branches that read the row from the database are therefore not reachable and not ported.
    pub(crate) async fn cmd_object(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_ascii_lowercase();
        let known = [
            "add",
            "delete",
            "edit",
            "icon",
            "incline",
            "model",
            "move",
            "rotate",
            "save",
            "size",
            "solid_type",
            "type",
            "undo",
        ];
        if sep.argnum == 0 || !known.contains(&sub.as_str()) {
            self.object_subcommands(id);
            return;
        }
        if sub == "add" {
            self.object_add(id, sep).await;
            return;
        }
        let eid = self.gm_tools.object.get(&id).copied().unwrap_or(0);
        if eid == 0 {
            self.gm_msg(id, "You do not have a selected object.");
            return;
        }
        if !self.entity.objects.contains_key(&eid) {
            self.gm_msg(id, "You do not have a valid selected object.");
            return;
        }
        let db_id = self.entity.objects[&eid].db_id;
        match sub.as_str() {
            "delete" => {
                self.close_object_user(eid).await;
                self.object_despawn(eid);
                self.entity.objects.remove(&eid);
                let zone = self
                    .zone
                    .as_ref()
                    .map_or((0, 0), |z| (z.zone_id, z.instance_version));
                let n = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM {} WHERE id = {db_id} AND zoneid = {} AND version = {}",
                        self.db.t("object"),
                        zone.0,
                        zone.1
                    ))
                    .await;
                if !self
                    .gm_write(
                        id,
                        &format!(
                            "DELETE FROM {} WHERE id = {db_id} AND zoneid = {} AND version = {}",
                            self.db.t("object"),
                            zone.0,
                            zone.1
                        ),
                    )
                    .await
                {
                    return;
                }
                self.gm_msg(
                    id,
                    &if n > 0 {
                        format!("Successfully deleted Object ID {db_id}.")
                    } else {
                        format!("Failed to delete Object ID {db_id}.")
                    },
                );
            }
            "edit" => self.object_edit_menu(id, eid),
            "icon" | "incline" | "model" | "size" | "solid_type" | "type" => {
                self.object_property(id, eid, db_id, &sub, sep);
            }
            "move" => {
                if sep.argnum < 2 {
                    self.gm_msg(
                        id,
                        "Usage: #object move [X] [Y] [Z] | Move the selected object",
                    );
                    return;
                }
                let me = self.gm_position(crate::gmcmd_cmds::Tgt::Client(id));
                let f = |i: usize| sep.a(i).parse::<f32>().unwrap_or(0.0);
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    let x = if sep.a(2).parse::<f32>().is_ok() {
                        f(2)
                    } else {
                        0.0
                    };
                    o.data.x = x;
                    if sep.argnum >= 3 {
                        o.data.y = f(3);
                    }
                    if sep.argnum >= 4 {
                        o.data.z = f(4);
                    }
                    let _ = me;
                }
                self.repop_object(eid);
            }
            "rotate" => {
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Usage: #object rotate [Heading] | Rotate the selected object",
                    );
                    return;
                }
                let h = sep.a(2).parse::<f32>().unwrap_or(0.0);
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.data.heading = h;
                }
                self.repop_object(eid);
            }
            "save" => self.object_save(id, eid).await,
            _ => self.object_undo(id, eid, db_id).await,
        }
    }

    fn object_despawn(&mut self, eid: u16) {
        if let Some(o) = self.entity.objects.get(&eid) {
            let gone = crate::doors::Object::click_packet(o.data.drop_id, 0);
            self.entity
                .queue_clients(None, false, eq_rof2::ops::OP_ClickObject, &gone);
        }
    }

    fn object_subcommands(&mut self, id: u16) {
        self.gm_msg(id, LINE);
        self.gm_msg(id, "# Object Commands");
        self.gm_msg(id, LINE);
        for l in [
            "Usage: #object add [Type] [Model] [Icon] [Size] [Solid Type] [Incline] | Add an object",
            "Note: Model must start with a letter, max length 16. Solid Types | 0 (Solid), 1 (Sometimes Non-Solid)",
            "Note: Only objects saved in the database can be copied to another instance",
            "Usage: #object delete | Delete the selected object",
            "Usage: #object edit | Edit the selected object",
            "Note: Static Object (Type 0) Properties: model, type, size, solid_type, incline",
            "Note: Tradeskill Object (Type 2+) Properties: model, type, icon",
            "Usage: #object icon [Icon] | Edit the selected object's icon",
            "Usage: #object incline [Incline] | Edit the selected object's incline",
            "Usage: #object model [Model] | Edit the selected object's model",
            "Usage: #object move [0|X] [Y] [Z] [H] | Move the selected object",
            "Note: Using 0 for X moves the object to your position, heading is optional",
            "Usage: #object rotate [Heading] | Rotate the selected object",
            "Usage: #object save | Save the selected object",
            "Usage: #object size [Size] | Edit the selected object's size",
            "Usage: #object solid_type [Solid Type] | Edit the selected object's solid type",
            "Usage: #object type [Type] | Edit the selected object's type",
            "Usage: #object undo | Reload the selected object from the database",
        ] {
            self.gm_msg(id, l);
        }
    }

    async fn object_add(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(
                id,
                "Usage: #object add [Type] [Model] [Icon] [Size] [Solid Type] [Incline] | Add an object",
            );
            self.gm_msg(
                id,
                "Note: Model must start with a letter, max length 16. Solid Types | 0 (Solid), 1 (Sometimes Non-Solid)",
            );
            return;
        }
        let asked = to_int(&sep.a(2)) as u32;
        // kept C++ quirk: type 0 becomes 255 before the type 0 note is tested, so that note never prints
        let kind = if asked == OBJ_STATIC_LOCKED {
            OBJ_STATIC_UNLOCKED
        } else {
            asked
        };
        if kind == OBJ_TEMPORARY {
            self.gm_msg(id, TEMP_NOTE);
            return;
        }
        let name = sep.a(3).replace('\'', "").to_uppercase();
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            self.gm_msg(id, "Model name must start with a letter.");
            return;
        }
        let icon = to_int(&sep.a(4)) as u32;
        let size = sep.a(5).parse::<f32>().unwrap_or(0.0);
        let solid = to_int(&sep.a(6)) as u16;
        let incline = to_int(&sep.a(7)) as u32;
        let (zone_id, version) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_version));
        let me = self.gm_position(crate::gmcmd_cmds::Tgt::Client(id));
        let near = self
            .db
            .raw(&format!(
                "SELECT id, objectname, xpos, ypos, zpos, heading FROM {} WHERE zoneid = {zone_id} AND (version = {version} OR version = -1) \
                 AND xpos BETWEEN {:.2} AND {:.2} AND ypos BETWEEN {:.2} AND {:.2} AND zpos BETWEEN {:.2} AND {:.2}",
                self.db.t("object"),
                me[0] - 0.2,
                me[0] + 0.2,
                me[1] - 0.2,
                me[1] + 0.2,
                me[2] - 0.2,
                me[2] + 0.2
            ))
            .await;
        for r in &near {
            let c = |i: usize| eq_db_repos::latin1_decode(r[i].as_deref().unwrap_or_default());
            let f = |i: usize| c(i).parse::<f32>().unwrap_or(0.0);
            self.gm_msg(
                id,
                &format!(
                    "ID: {} Name: {} XYZ: {:.2}, {:.2}, {:.2} Heading: {:.2}",
                    c(0),
                    c(1),
                    f(2),
                    f(3),
                    f(4),
                    f(5)
                ),
            );
        }
        if !near.is_empty() {
            self.gm_msg(id, "An object already exists at this location.");
            return;
        }
        let object_id = self
            .scalar(format!(
                "SELECT COALESCE(MAX(id), 0) + 1 FROM {}",
                self.db.t("object")
            ))
            .await as u32;
        let mut od: eq_rof2::structs::emu::Object_Struct = eq_rof2::pod::zeroed();
        od.incline = incline;
        od.object_type = kind;
        od.size = size;
        od.solid_type = solid;
        od.x = me[0];
        od.y = me[1];
        od.z = me[2];
        od.heading = me[3];
        od.zone_id = zone_id as u16;
        od.zone_instance = version;
        crate::pod::strn0cpy(
            &mut od.object_name,
            name.chars().take(31).collect::<String>().as_bytes(),
        );
        let o = crate::doors::Object::from_struct(object_id, kind, icon, od);
        let eid = self.add_object(o, true);
        // the GM steps back out of the object
        let offset = 10.0 * (me[3] / 256.0 * std::f32::consts::PI).sin();
        self.move_pc(
            id,
            zone_id,
            0,
            [me[0] - offset, me[1] - offset, me[2], me[3]],
        );
        self.gm_msg(
            id,
            &format!(
                "Spawned object ID {object_id} at {:.2}, {:.2}, {:.2}, {:.2}. You can {} it if you'd like.",
                me[0],
                me[1],
                me[2],
                me[3],
                link(&format!("#object save {object_id}"), "save")
            ),
        );
        self.gm_tools.object.insert(id, eid);
    }

    fn object_edit_menu(&mut self, id: u16, eid: u16) {
        let Some(o) = self.entity.objects.get(&eid) else {
            return;
        };
        let (x, y, z, h, size, db_id) = (
            o.data.x,
            o.data.y,
            o.data.z,
            o.data.heading,
            o.data.size,
            o.db_id,
        );
        let name = eq_db_repos::latin1_decode(&crate::pod::cstr(&o.data.object_name));
        self.gm_msg(
            id,
            &format!("Object Selected ID [{eid}] Database ID [{db_id}]"),
        );
        let xyz = ["0.1", "1", "5", "10", "25", "50", "100"];
        let sizes = ["1", "5", "10", "25", "50", "100", "1000"];
        let mk = |cmd: &dyn Fn(f32) -> String, vals: &[&str], base: f32| {
            let pos = vals
                .iter()
                .map(|v| link(&cmd(base + v.parse::<f32>().unwrap_or(0.0)), v))
                .collect::<Vec<_>>()
                .join(" | ");
            let neg = vals
                .iter()
                .rev()
                .map(|v| link(&cmd(base - v.parse::<f32>().unwrap_or(0.0)), v))
                .collect::<Vec<_>>()
                .join(" | ");
            (neg, pos)
        };
        let (xn, xp) = mk(&|v| format!("#object move {v:.2} {y:.2} {z:.2}"), &xyz, x);
        let (yn, yp) = mk(&|v| format!("#object move {x:.2} {v:.2} {z:.2}"), &xyz, y);
        let (zn, zp) = mk(&|v| format!("#object move {x:.2} {y:.2} {v:.2}"), &xyz, z);
        let (hn, hp) = mk(&|v| format!("#object rotate {v:.2}"), &xyz, h);
        let (sn, sp) = mk(&|v| format!("#object size {v:.2}"), &sizes, size);
        for l in [
            format!(
                "Name [{name}] [{}] [{}] [{}]",
                link("#object save", "Save"),
                link("#object undo", "Undo"),
                link("#object delete", "Delete")
            ),
            format!("[{xn}] - [X] + [{xp}]"),
            format!("[{yn}] - [Y] + [{yp}]"),
            format!("[{zn}] - [Z] + [{zp}]"),
            format!("[{hn}] - [H] + [{hp}]"),
            format!("[{sn}] - [Size] + [{sp}]"),
        ] {
            self.gm_msg(id, &l);
        }
    }

    fn object_property(&mut self, id: u16, eid: u16, db_id: u32, sub: &str, sep: &Sep) {
        let save = link(&format!("#object save {db_id}"), "save");
        let (kind, icon_before) = {
            let o = &self.entity.objects[&eid];
            (o.data.object_type, o.icon)
        };
        let not_static = |what: &str| {
            format!(
                "Object ID {db_id} is not a static object and does not support the '{what}' property."
            )
        };
        match sub {
            "icon" => {
                if kind <= OBJ_TEMPORARY || kind == OBJ_STATIC_UNLOCKED {
                    self.gm_msg(id, &format!("Object ID {db_id} is not a Tradeskill Object and does not support the 'icon' property."));
                    return;
                }
                if !sep.is_number(2) {
                    self.gm_msg(id, "Invalid icon specified. Please enter a valid icon.");
                    return;
                }
                let icon = to_int(&sep.a(2)) as u32;
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.icon = icon;
                }
                self.gm_msg(id, &format!("Object ID {db_id} icon set to {icon}."));
            }
            "incline" => {
                if kind != OBJ_STATIC_UNLOCKED {
                    self.gm_msg(id, &not_static("incline"));
                    return;
                }
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Invalid incline specified. Please enter a valid incline.",
                    );
                    return;
                }
                let v = to_int(&sep.a(2)) as u32;
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.data.incline = v;
                }
                self.gm_msg(id, &format!("Object ID {db_id} set to {v} incline. You will need to {save} to retain this change."));
            }
            "model" => {
                let name = sep.plus(2);
                if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    self.gm_msg(id, "Model names must begin with a letter.");
                    return;
                }
                // kept C++ quirk: the copy goes into a local struct, the object keeps its model
                self.gm_msg(
                    id,
                    &format!("Object ID {db_id} is now using model '{name}'"),
                );
            }
            "size" => {
                if kind != OBJ_STATIC_UNLOCKED {
                    self.gm_msg(id, &not_static("size"));
                    return;
                }
                if !sep.is_number(2) {
                    self.gm_msg(id, "Invalid size specified. Please provide a valid size.");
                    return;
                }
                let mut v = sep.a(2).parse::<f32>().unwrap_or(0.0);
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.data.size = v;
                }
                if v == 0.0 {
                    v = 100.0;
                }
                self.gm_msg(id, &format!("Object ID {db_id} set to {v:.2} size. You will need to {save} to retain this change."));
            }
            "solid_type" => {
                if kind != OBJ_STATIC_UNLOCKED {
                    self.gm_msg(id, &not_static("solid_type"));
                    return;
                }
                if !sep.is_number(2) {
                    self.gm_msg(
                        id,
                        "Invalid solid type specified. Please provide a valid solid type.",
                    );
                    return;
                }
                let v = to_int(&sep.a(2)) as u16;
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.data.solid_type = v;
                }
                self.gm_msg(id, &format!("Object ID {db_id} set to solid type {v}. You will need to {save} to retain this change."));
            }
            _ => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "Invalid type specified. Please enter a valid type.");
                    return;
                }
                let t = to_int(&sep.a(2)) as u32;
                if t == OBJ_STATIC_LOCKED {
                    self.gm_msg(id, &format!("Note: Static Objects will not reflect property changes until you {save}."));
                    return;
                } else if t == OBJ_TEMPORARY {
                    self.gm_msg(id, TEMP_NOTE);
                    return;
                }
                if let Some(o) = self.entity.objects.get_mut(&eid) {
                    o.kind = t;
                    o.data.object_type = t;
                }
                self.gm_msg(id, &format!("Object ID {db_id} set to type {t}."));
            }
        }
        let _ = icon_before;
        self.repop_object(eid);
    }

    async fn object_save(&mut self, id: u16, eid: u16) {
        let Some(o) = self.entity.objects.get(&eid) else {
            return;
        };
        let (mut object_id, kind, icon, d) = (o.db_id, o.kind, o.icon, o.data);
        let name = eq_db_repos::escape(&eq_db_repos::latin1_decode(&crate::pod::cstr(
            &d.object_name,
        )));
        let (zone_id, version, short) = self
            .zone
            .as_ref()
            .map(|z| (z.zone_id, z.instance_version, z.short_name.clone()))
            .unwrap_or_default();
        let table = self.db.t("object");
        let existing = self
            .db
            .raw(&format!(
                "SELECT zoneid, version FROM {table} WHERE id = {object_id}"
            ))
            .await;
        let mut is_new = true;
        if let Some(r) = existing.first() {
            let (z, v) = (
                to_int(&eq_db_repos::latin1_decode(
                    r[0].as_deref().unwrap_or_default(),
                )) as u32,
                to_int(&eq_db_repos::latin1_decode(
                    r[1].as_deref().unwrap_or_default(),
                )) as u16,
            );
            is_new = false;
            if z != 0 && z != zone_id {
                object_id = 0;
            }
            if object_id > 0 && v != version {
                object_id = 0;
            }
        }
        is_new |= object_id == 0;
        let mut kind = kind;
        if kind == OBJ_STATIC_UNLOCKED {
            kind = OBJ_STATIC_LOCKED;
        }
        let size = if d.size == 0.0 { 0.0 } else { d.size };
        let cols = format!(
            "xpos = {}, ypos = {}, zpos = {}, heading = {}, objectname = '{name}', type = {kind}, icon = {icon}, \
             size_percentage = {size}, solid_type = {}, incline = {}",
            { d.x },
            { d.y },
            { d.z },
            { d.heading },
            { d.solid_type },
            { d.incline }
        );
        // 0 failed, 1 saved, 2 created
        let updated = if !is_new {
            i32::from(
                self.db
                    .raw_ok(&format!("UPDATE {table} SET {cols} WHERE id = {object_id}"))
                    .await
                    .is_some(),
            )
        } else if object_id == 0 {
            let ok = self
                .db
                .raw_ok(&format!(
                    "INSERT INTO {table} SET {cols}, zoneid = {zone_id}, version = {version}"
                ))
                .await
                .is_some();
            if ok {
                object_id = self
                    .scalar(format!("SELECT COALESCE(MAX(id), 0) FROM {table}"))
                    .await as u32;
            }
            if ok { 2 } else { 0 }
        } else {
            i32::from(
                self.db
                    .raw_ok(&format!(
                        "INSERT INTO {table} SET id = {object_id}, {cols}, zoneid = {zone_id}, version = {version}"
                    ))
                    .await
                    .is_some(),
            )
        };
        if updated == 0 {
            self.gm_msg(id, &format!("Object ID {object_id} could not be saved."));
            return;
        }
        if is_new {
            self.gm_msg(
                id,
                &if updated == 1 {
                    format!("Object ID {object_id} has been saved.")
                } else {
                    format!("Object ID {object_id} has been created.")
                },
            );
            return;
        }
        self.gm_msg(id, &format!("Object ID {object_id} has been saved."));
        if kind == OBJ_STATIC_LOCKED {
            // a locked static object is a door from now on
            self.close_object_user(eid).await;
            self.object_despawn(eid);
            self.entity.objects.remove(&eid);
            let mut opentype = d.solid_type as i16;
            if opentype == 0 {
                opentype = 31;
            } else if opentype == 1 {
                opentype = 9;
            }
            let row = DoorRow {
                zone: short,
                id: 1_000_000_000 + object_id as i32,
                doorid: -1,
                pos_x: d.x,
                pos_y: d.y,
                pos_z: d.z,
                heading: d.heading,
                name: eq_db_repos::latin1_decode(&crate::pod::cstr(&d.object_name))
                    .replace("_ACTORDEF", ""),
                dest_zone: "NONE".into(),
                size: if d.size == 0.0 { 100 } else { d.size as u16 },
                opentype,
                incline: d.incline as i32,
                client_version_mask: u32::MAX,
                ..DoorRow::default()
            };
            let door = Door::new(row);
            let packet = eq_rof2::pod::bytes(&door.spawn_struct()).to_vec();
            self.add_door(door);
            self.entity
                .queue_clients(None, false, OP_SpawnDoor, &packet);
            self.gm_msg(
                id,
                &format!("Object ID {object_id} is now a static object and cannot be edited. Use '#object edit' to edit it again."),
            );
        }
    }

    async fn object_undo(&mut self, id: u16, eid: u16, db_id: u32) {
        if self.entity.objects[&eid].kind == OBJ_TEMPORARY {
            self.gm_msg(id, TEMP_NOTE);
            return;
        }
        self.close_object_user(eid).await;
        self.object_despawn(eid);
        self.entity.objects.remove(&eid);
        let rows = self
            .db
            .raw(&format!(
                "SELECT xpos, ypos, zpos, heading, objectname, type, icon, size_percentage, solid_type, incline FROM {} WHERE id = {db_id}",
                self.db.t("object")
            ))
            .await;
        let Some(r) = rows.first() else {
            self.gm_msg(id, &format!("Object ID {db_id} does not exist."));
            return;
        };
        let c = |i: usize| eq_db_repos::latin1_decode(r[i].as_deref().unwrap_or_default());
        let f = |i: usize| c(i).parse::<f32>().unwrap_or(0.0);
        let mut od: eq_rof2::structs::emu::Object_Struct = eq_rof2::pod::zeroed();
        od.x = f(0);
        od.y = f(1);
        od.z = f(2);
        od.heading = f(3);
        crate::pod::strn0cpy(&mut od.object_name, c(4).as_bytes());
        let mut kind = to_int(&c(5)) as u32;
        od.size = f(7);
        od.solid_type = to_int(&c(8)) as u16;
        od.incline = to_int(&c(9)) as u32;
        if kind == OBJ_STATIC_UNLOCKED {
            kind = OBJ_STATIC_LOCKED;
        }
        od.object_type = kind;
        let o = crate::doors::Object::from_struct(db_id, kind, to_int(&c(6)) as u32, od);
        let new_eid = self.add_object(o, true);
        self.gm_tools.object.insert(id, new_eid);
        self.gm_msg(id, &format!("Object ID {db_id} reloaded from database."));
    }
}
#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    /// The door and object selections belong to the client: they follow it to the entity id its death
    /// gives it and are gone when it leaves the zone.
    #[tokio::test]
    async fn the_tool_selections_follow_the_client_and_leave_with_it() {
        let (mut s, a, _b) = gm();
        run(&mut s, a, "#door create it78").await;
        let door = s.gm_tools.door[&a];
        s.gm_tools.object.insert(a, 77);
        let new = s.entity.rekey_client(a).unwrap();
        s.gm_tools.rekey(a, new);
        assert_eq!(s.gm_tools.door.get(&new), Some(&door));
        assert_eq!(s.gm_tools.object.get(&new), Some(&77));
        assert!(!s.gm_tools.door.contains_key(&a) && !s.gm_tools.object.contains_key(&a));
        assert!(s.remove_entity(new, None).client.is_some());
        assert!(s.gm_tools.door.is_empty() && s.gm_tools.object.is_empty());
    }

    #[tokio::test]
    async fn door_menus_and_edits() {
        let (mut s, a, _b) = gm();
        let r = run(&mut s, a, "#door").await;
        assert!(r.iter().any(|l| l == "# Door Commands"), "{r:?}");
        assert!(
            run(&mut s, a, "#door edit")
                .await
                .contains(&"Door selection invalid...".to_string())
        );
        let r = run(&mut s, a, "#door create it78").await;
        assert!(r.iter().any(|l| l.ends_with("with model [IT78]")), "{r:?}");
        let eid = s.gm_tools.door[&a];
        assert_eq!(s.entity.doors[&eid].row.name, "IT78");
        let r = run(&mut s, a, "#door edit").await;
        assert!(
            r.iter().any(|l| l.starts_with("Door Selected ID [")),
            "{r:?}"
        );
        assert!(r.iter().any(|l| l.contains("- [X] +")));
        s.entity.doors.get_mut(&eid).unwrap().row.pos_x = 10.0;
        run(&mut s, a, "#door edit move_x 5").await;
        assert_eq!(s.entity.doors[&eid].row.pos_x, 15.0);
        run(&mut s, a, "#door edit set_size 20").await;
        assert_eq!(s.entity.doors[&eid].row.size, 120);
        run(&mut s, a, "#door opentype 7").await;
        assert_eq!(s.entity.doors[&eid].row.opentype, 7);
        run(&mut s, a, "#door setinclineinc 10").await;
        run(&mut s, a, "#door setinclineinc 10").await;
        assert_eq!(s.entity.doors[&eid].row.incline, 20);
        run(&mut s, a, "#door model it99").await;
        assert_eq!(s.entity.doors[&eid].row.name, "IT99");
        // the four helper nodes exist after a move
        let nodes = s.entity.npcs.values().filter(|n| n.race == 127).count();
        assert_eq!(nodes, 4);
    }

    #[tokio::test]
    async fn object_tool_adds_edits_and_deletes() {
        let (mut s, a, _b) = gm();
        assert_eq!(run(&mut s, a, "#object").await.len(), 21);
        assert_eq!(
            run(&mut s, a, "#object rotate 5").await,
            ["You do not have a selected object."]
        );
        assert_eq!(
            run(&mut s, a, "#object add 1 forge").await,
            [super::TEMP_NOTE]
        );
        assert_eq!(
            run(&mut s, a, "#object add 2 1bad").await,
            ["Model name must start with a letter."]
        );
        let r = run(&mut s, a, "#object add 2 forge 12 100 0 0").await;
        assert!(r[0].starts_with("Spawned object ID "), "{r:?}");
        let eid = s.gm_tools.object[&a];
        assert_eq!(s.entity.objects[&eid].kind, 2);
        assert_eq!({ s.entity.objects[&eid].data.object_name[0] }, b'F' as i8);
        let r = run(&mut s, a, "#object edit").await;
        assert!(r[0].starts_with("Object Selected ID ["), "{r:?}");
        run(&mut s, a, "#object rotate 77").await;
        assert_eq!({ s.entity.objects[&eid].data.heading }, 77.0);
        run(&mut s, a, "#object move 1 2 3").await;
        assert_eq!(
            ({ s.entity.objects[&eid].data.x }, {
                s.entity.objects[&eid].data.z
            }),
            (1.0, 3.0)
        );
        let r = run(&mut s, a, "#object icon 55").await;
        assert!(r[0].ends_with("icon set to 55."), "{r:?}");
        assert_eq!(s.entity.objects[&eid].icon, 55);
        let r = run(&mut s, a, "#object size 5").await;
        assert!(
            r[0].ends_with("does not support the 'size' property."),
            "{r:?}"
        );
        run(&mut s, a, "#object delete").await;
        assert!(!s.entity.objects.contains_key(&eid));
    }
}
