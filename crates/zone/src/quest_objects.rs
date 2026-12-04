//! The ground objects and spawn points a script reads (`Lua_Object`, `Lua_Spawn`) and the object changes it makes.

use eq_quest_lua::{ObjectInfo, ObjectOp, SpawnInfo};
use eq_rof2::ops::{OP_ClickObject, OP_GroundSpawn};

use crate::Server;
use crate::doors::Object;

impl Server {
    pub(crate) fn quest_object_info(&self, id: u32) -> Option<ObjectInfo> {
        let o = self.entity.objects.get(&u16::try_from(id).ok()?)?;
        Some(ObjectInfo {
            id,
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
            ObjectOp::Repop => self.repop_object(id),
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
