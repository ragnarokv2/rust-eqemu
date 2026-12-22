//! The ground objects and spawn points a script reads (`Lua_Object`, `Lua_Spawn`) and the object changes it makes.

use eq_quest_lua::{ObjectInfo, ObjectOp, SpawnInfo};
use eq_rof2::ops::{OP_ClickObject, OP_GroundSpawn};

use crate::Server;
use crate::doors::Object;

impl Server {
    pub(crate) fn quest_object_info(&self, id: u32) -> Option<ObjectInfo> {
        let o = self.entity.objects.get(&u16::try_from(id).ok()?)?;
        Some(ObjectInfo {
            id: u32::from(o.entity_id),
            db_id: o.db_id,
            kind: o.kind,
            icon: o.icon,
            item_id: o.item.as_ref().map_or(0, |i| i.item.ID),
            model: String::from_utf8_lossy(&crate::pod::cstr_u8(
                &o.data.object_name.map(|b| b as u8),
            ))
            .into_owned(),
            pos: [o.data.x, o.data.y, o.data.z, o.data.heading],
            ground_spawn: o.ground_spawn,
        })
    }

    pub(crate) fn quest_spawn_info(&self, spawn2_id: u32) -> Option<SpawnInfo> {
        let s = self
            .zone
            .as_ref()?
            .spawns
            .spawn2_list
            .iter()
            .find(|s| s.spawn2_id == spawn2_id)?;
        Some(SpawnInfo {
            spawn2_id,
            pos: [s.x, s.y, s.z, s.heading],
            respawn_time: s.respawn_time,
            variance: s.variance,
            spawn_group_id: s.spawngroup_id,
            current_npc_id: s.current_npc_id,
            condition_id: u32::from(s.condition_id),
            kill_count: s.killcount,
            enabled: s.enabled,
            npc_pointer: s.npc.is_some(),
        })
    }

    /// `CreateDeSpawnPacket` + `CreateSpawnPacket` to every client: the object appears again
    pub(crate) fn repop_object(&mut self, id: u16) {
        let Some(o) = self.entity.objects.get(&id) else {
            return;
        };
        let (gone, back) = (Object::click_packet(o.data.drop_id, 0), o.spawn_packet());
        self.entity
            .queue_clients(None, false, OP_ClickObject, &gone);
        self.entity
            .queue_clients(None, false, OP_GroundSpawn, &back);
    }

    pub(crate) async fn quest_object_op(&mut self, id: u16, op: ObjectOp) {
        if !self.entity.objects.contains_key(&id) {
            return;
        }
        match op {
            ObjectOp::Pos { x, y, z, h } => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    o.data.x = x.unwrap_or(o.data.x);
                    o.data.y = y.unwrap_or(o.data.y);
                    o.data.z = z.unwrap_or(o.data.z);
                    o.data.heading = h.unwrap_or(o.data.heading);
                }
                self.repop_object(id);
            }
            ObjectOp::SetType(v) => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    (o.kind, o.data.object_type) = (v, v);
                }
            }
            ObjectOp::SetIcon(v) => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    o.icon = v;
                }
            }
            ObjectOp::SetModel(name) => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    // strn0cpy into the 32 byte name
                    o.data.object_name = [0; 32];
                    for (d, b) in o.data.object_name.iter_mut().zip(name.bytes().take(31)) {
                        *d = b as i8;
                    }
                }
                self.repop_object(id);
            }
            ObjectOp::SetItemId(item) => {
                let inst = if item == 0 {
                    None
                } else {
                    self.load_items(vec![item]).await;
                    self.get_item(item).map(|data| {
                        let charges = data.MaxCharges;
                        crate::item_instance::ItemInstance::create_base(
                            data,
                            charges,
                            &mut self.items.serials,
                        )
                    })
                };
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    o.item = inst;
                }
            }
            ObjectOp::DeleteItem(index) => {
                // Object::DeleteItem: only a container (a bag) loses the item, and the object is saved
                let bag = self
                    .entity
                    .objects
                    .get_mut(&id)
                    .and_then(|o| o.item.as_mut())
                    .filter(|i| i.is_class_bag());
                if let Some(inst) = bag {
                    // EQ::ItemInstance::DeleteItem
                    inst.contents.remove(&index);
                    self.save_world_container(id, 0).await;
                }
            }
            ObjectOp::ClearUser => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    o.user = None;
                }
            }
            ObjectOp::Close => {
                if let Some(u) = self.entity.objects.get(&id).and_then(|o| o.user) {
                    self.close_object_of(u).await;
                }
            }
            ObjectOp::StartDecay => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    let ms = o.decay_timer.duration();
                    o.decay_timer.start(ms);
                }
            }
            ObjectOp::Depop => {
                self.close_object_user(id).await;
                let drop_id = self.entity.objects.get(&id).map_or(0, |o| o.data.drop_id);
                self.entity.queue_clients(
                    None,
                    false,
                    OP_ClickObject,
                    &Object::click_packet(drop_id, 0),
                );
                self.entity.objects.remove(&id);
                self.entity.release_id(id);
            }
            // Object::Delete: the row goes (nothing for an object without one), the object stays; reset_state
            // closes it and empties it (Object::ResetState)
            ObjectOp::Delete(reset) => {
                let db_id = self.entity.objects.get(&id).map_or(0, |o| o.db_id);
                if db_id != 0 {
                    let db = self.db.clone();
                    let r = async {
                        let mut c = db.conn().await?;
                        db.repo::<eq_db_repos::tables::object::Object>()
                            .delete_one(&mut c, db_id as i32)
                            .await
                    }
                    .await;
                    crate::db::ok(r.map(|_| ()), "DeleteObject");
                }
                if reset {
                    if let Some(u) = self.entity.objects.get(&id).and_then(|o| o.user) {
                        self.close_object_of(u).await;
                    }
                    if let Some(o) = self.entity.objects.get_mut(&id) {
                        o.item = None;
                        (o.db_id, o.kind, o.icon) = (0, 0, 0);
                        o.data = eq_rof2::pod::zeroed();
                    }
                }
            }
            ObjectOp::Repop => self.repop_object(id),
            ObjectOp::Save => self.save_object(id).await,
            // Object::SetID: Entity::SetID and the drop id. The entity list keeps the object under its
            // first id, as upstream's does.
            ObjectOp::SetId(new_id) => {
                if let Some(o) = self.entity.objects.get_mut(&id) {
                    o.entity_id = new_id;
                    o.data.drop_id = u32::from(new_id);
                }
            }
        }
    }

    /// `Object::Save`: `ZoneDatabase::UpdateObject` of an object with a row (the row of a plain item, the
    /// contents of a container; nothing for an empty object), else `AddObject` (the new row's id becomes
    /// the object's, a container's contents follow).
    pub(crate) async fn save_object(&mut self, id: u16) {
        use eq_db_repos::tables::object::Object as Row;
        let Some(o) = self.entity.objects.get(&id) else {
            return;
        };
        let (db_id, d) = (o.db_id, o.data);
        let item = o
            .item
            .as_ref()
            .map(|i| (i.id() as i32, i.charges.max(0) as u16, i.is_class_bag()));
        let fill = |r: &mut Row| {
            r.zoneid = u32::from(d.zone_id);
            (r.xpos, r.ypos, r.zpos, r.heading) = (d.x, d.y, d.z, d.heading);
            (r.itemid, r.charges) = item.map_or((0, 0), |(i, c, _)| (i, c));
            r.objectname = eq_db_repos::latin1_decode(&crate::pod::cstr(&d.object_name));
        };
        let (kind, icon) = (o.kind as i32, o.icon as i32);
        let bag = item.is_some_and(|i| i.2);
        let db = self.db.clone();
        if db_id != 0 {
            if item.is_some() && !bag {
                let r = async {
                    let mut c = db.conn().await?;
                    let repo = db.repo::<Row>();
                    let mut row = repo.find_one(&mut c, db_id as i32).await?;
                    fill(&mut row);
                    (row.r#type, row.icon) = (kind, icon);
                    (row.size, row.tilt_x, row.tilt_y) = (d.size, d.tilt_x, d.tilt_y);
                    repo.update_one(&mut c, &row).await
                }
                .await;
                crate::db::ok(r.map(|_| ()), "UpdateObject");
            }
        } else {
            let mut row = Row::default();
            fill(&mut row);
            (row.r#type, row.icon) = (kind, icon);
            let r = async {
                let mut c = db.conn().await?;
                db.repo::<Row>().insert_one(&mut c, row).await
            }
            .await;
            let new_id = r.map_or(0, |r| r.id as u32);
            if new_id == 0 {
                return;
            }
            if let Some(o) = self.entity.objects.get_mut(&id) {
                o.db_id = new_id;
            }
        }
        if bag {
            self.save_world_container(id, 0).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use eq_rof2::ops::{OP_ClickObject, OP_GroundSpawn, OP_RemoveAllDoors, OP_SpawnDoor};
    use eq_rof2::structs::emu::Object_Struct;

    use crate::client::{Client, ClientState, ConnState};
    use crate::doors::{Door, Object};

    fn server_with_client() -> (crate::Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn sent(s: &crate::Server, id: u16) -> Vec<eq_rof2::EmuOp> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .map(|&(op, _)| op)
            .collect()
    }

    /// Object:SetLocation / SetModelName / SetType / SetIcon / Depop: the clients see the object again, the
    /// getters answer the new values, a depop frees the entity id.
    #[tokio::test]
    async fn a_script_changes_and_removes_an_object() {
        use eq_quest_lua::ObjectOp;
        let (mut s, cid) = server_with_client();
        let mut data: Object_Struct = eq_rof2::pod::zeroed();
        data.x = 1.0;
        let id = s.add_object(Object::from_struct(7, 2, 3, data), false);
        s.quest_object_op(
            id,
            ObjectOp::Pos {
                x: Some(5.0),
                y: None,
                z: Some(9.0),
                h: None,
            },
        )
        .await;
        let i = s.quest_object_info(u32::from(id)).unwrap();
        assert_eq!(
            (i.pos, i.db_id, i.kind, i.icon, i.item_id),
            ([5.0, 0.0, 9.0, 0.0], 7, 2, 3, 0)
        );
        assert_eq!(sent(&s, cid), [OP_ClickObject, OP_GroundSpawn]);
        s.quest_object_op(
            id,
            ObjectOp::SetModel("A_VERY_LONG_MODEL_NAME_THAT_CUTS_OFF_AT_31".into()),
        )
        .await;
        s.quest_object_op(id, ObjectOp::SetType(4)).await;
        s.quest_object_op(id, ObjectOp::SetIcon(8)).await;
        let i = s.quest_object_info(u32::from(id)).unwrap();
        assert_eq!(
            (i.model.as_str(), i.kind, i.icon),
            ("A_VERY_LONG_MODEL_NAME_THAT_CUT", 4, 8)
        );
        s.quest_object_op(id, ObjectOp::Depop).await;
        assert!(s.quest_object_info(u32::from(id)).is_none());
        assert_eq!(sent(&s, cid).last(), Some(&OP_ClickObject));
    }

    /// Lua `Object:Save()` / `VarSave()` (Object::Save): a new object gets its row (and the row id), a saved
    /// object holding an item has its row rewritten. Before, both calls were nil and nothing was written.
    #[tokio::test]
    async fn a_script_saves_an_object_row() {
        use crate::itest::{PREFIX, server, with_scratch};
        use eq_quest_lua::ObjectOp;
        use mysql_async::prelude::Queryable;
        with_scratch(&[("object", "id = 0")], |db| async move {
            let (mut s, _) = server(0, db.clone(), vec![]);
            let mut data: Object_Struct = eq_rof2::pod::zeroed();
            (data.x, data.zone_id) = (5.0, 2);
            data.object_name[..4]
                .copy_from_slice(&[b'I' as i8, b'T' as i8, b'6' as i8, b'3' as i8]);
            let id = s.add_object(Object::from_struct(0, 1, 2, data), false);
            s.quest_object_op(id, ObjectOp::Save).await;
            let db_id = s.quest_object_info(u32::from(id)).unwrap().db_id;
            assert_ne!(db_id, 0);
            let mut c = db.conn().await.unwrap();
            let row: Option<(f32, String, u32)> = c
                .query_first(format!(
                    "SELECT xpos, objectname, zoneid FROM {PREFIX}object WHERE id = {db_id}"
                ))
                .await
                .unwrap();
            assert_eq!(row, Some((5.0, "IT63".to_string(), 2)));
            // with an item in it, a moved object's row follows
            let item = crate::item_instance::test_item(77, |_| {});
            let inst = crate::item_instance::ItemInstance::new(item, 1, &mut s.items.serials);
            let o = s.entity.objects.get_mut(&id).unwrap();
            (o.item, o.data.x) = (Some(inst), 9.0);
            s.quest_object_op(id, ObjectOp::Save).await;
            let row: Option<(f32, i32)> = c
                .query_first(format!(
                    "SELECT xpos, itemid FROM {PREFIX}object WHERE id = {db_id}"
                ))
                .await
                .unwrap();
            assert_eq!(row, Some((9.0, 77)));
        })
        .await;
    }

    /// Lua `Object:SetID(id)`: the object's id and the drop id the clients click it by. Before, the call was nil.
    #[tokio::test]
    async fn a_script_sets_an_objects_id() {
        use eq_quest_lua::ObjectOp;
        let (mut s, _) = server_with_client();
        let data: Object_Struct = eq_rof2::pod::zeroed();
        let id = s.add_object(Object::from_struct(0, 1, 2, data), false);
        s.quest_object_op(id, ObjectOp::SetId(1234)).await;
        let o = &s.entity.objects[&id];
        assert_eq!((o.entity_id, { o.data.drop_id }), (1234, 1234));
    }

    /// Door:SetName / SetSize / SetLocation send the doors again; SetNoKeyring does not.
    #[test]
    fn a_script_edits_a_door_and_the_clients_get_the_doors_again() {
        use eq_db_repos::tables::doors::Doors as DoorRow;
        use eq_quest_lua::DoorOp;
        let (mut s, cid) = server_with_client();
        let row = DoorRow {
            name: "DOOR1".into(),
            doorid: 7,
            client_version_mask: 0xFFFF_FFFF,
            size: 100,
            ..DoorRow::default()
        };
        s.add_door(Door::new(row));
        s.quest_door_op(7, DoorOp::SetNoKeyring(1));
        assert!(sent(&s, cid).is_empty());
        s.quest_door_op(7, DoorOp::SetName("NEWNAME".into()));
        s.quest_door_op(
            7,
            DoorOp::SetPos {
                x: Some(1.0),
                y: None,
                z: Some(3.0),
            },
        );
        s.quest_door_op(7, DoorOp::SetSize(50));
        s.quest_door_op(7, DoorOp::SetHeading(128.0));
        assert_eq!(
            sent(&s, cid),
            [
                OP_RemoveAllDoors,
                OP_SpawnDoor,
                OP_RemoveAllDoors,
                OP_SpawnDoor,
                OP_RemoveAllDoors,
                OP_SpawnDoor,
                OP_RemoveAllDoors,
                OP_SpawnDoor
            ]
        );
        assert_eq!(s.entity.doors.values().next().unwrap().row.heading, 128.0);
        let d = s.entity.doors.values().next().unwrap();
        assert_eq!(
            (
                d.row.name.as_str(),
                d.row.pos_x,
                d.row.pos_z,
                d.row.size,
                d.row.nokeyring
            ),
            ("NEWNAME", 1.0, 3.0, 50, 1)
        );
    }
}
