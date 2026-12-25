//! `Lua_EntityList`.

use super::*;

/// `Lua_EntityList`
pub(crate) struct EntityList {
    pub(crate) host: Rc<dyn QuestHost>,
    /// the running script's state (the NPCs this event has spawned); None for a list made outside an event
    pub(crate) inner: Option<Weak<Inner>>,
}

impl EntityList {
    /// An NPC this event has spawned (made once the event returns): found by its entity id
    fn reserved_id(&self, id: u32) -> bool {
        id != 0
            && self
                .inner
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|i| i.st.borrow().reserved.iter().any(|&(r, _)| r == id))
    }

    /// The first NPC of this type this event has spawned
    fn reserved_of_type(&self, npc_type: u32) -> Option<EntRef> {
        if npc_type == 0 {
            return None;
        }
        self.inner.as_ref().and_then(Weak::upgrade).and_then(|i| {
            i.st.borrow()
                .reserved
                .iter()
                .find(|&&(_, t)| t == npc_type)
                .map(|&(id, _)| EntRef::npc(id))
        })
    }

    /// How many NPCs of these types this event has spawned
    fn reserved_of_types(&self, types: &[u32]) -> usize {
        self.inner.as_ref().and_then(Weak::upgrade).map_or(0, |i| {
            i.st.borrow()
                .reserved
                .iter()
                .filter(|(_, t)| types.contains(t))
                .count()
        })
    }

    pub(crate) fn list(&self, lua: &Lua, refs: Vec<EntRef>) -> mlua::Result<mlua::Table> {
        let t = lua.create_table()?;
        let entries = lua.create_table()?;
        for (i, r) in refs.into_iter().enumerate() {
            entries.set(i + 1, mk(lua, &self.host, r)?)?;
        }
        iterable(lua, &entries)?;
        t.set("entries", entries)?;
        Ok(t)
    }
}

impl UserData for EntityList {
    // Lua_Ptr's `valid` / `null`: the entity list always exists
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, _| Ok(true));
        f.add_field_method_get("null", |_, _| Ok(false));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["EntityList"], key)
        });
        crate::entity_list_api::add_methods(m);
        crate::bot_api::add_entity_list_methods(m);
        let by_type = |h: &Rc<dyn QuestHost>, id: u32| {
            h.entities(EntKind::Npc)
                .into_iter()
                .find(|r| h.npc_type_id(r.id) == id)
        };
        // GetNPCByID(id): the NPC with that entity id (npc_list only)
        // GetRaidByClient(client): the raid the client is in (a null raid otherwise)
        m.add_method("GetRaidByClient", |lua, l, c: Option<AnyUserData>| {
            let i = c
                .and_then(|o| o.borrow::<Ent>().ok().map(|t| t.r))
                .filter(|t| t.kind == EntKind::Client)
                .and_then(|t| l.host.mob(t.id))
                .unwrap_or_default();
            lua.create_userdata(Raid {
                host: l.host.clone(),
                id: i.raid_id,
                members: i.raid_members.clone(),
            })
        });
        m.add_method("GetNPCByID", |lua, l, id: u32| {
            let r = npc_list(&l.host)
                .into_iter()
                .find(|r| id != 0 && r.id == id)
                .or_else(|| {
                    // an NPC this event has spawned: made once it returns
                    (id != 0 && l.reserved_id(id)).then(|| EntRef::npc(id))
                });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        // GetMob(id | name) and GetMobID(id): EntityList::GetMob, a mob (mob_list: NPCs and
        // clients) and then a corpse; the name compared case-blind with GetName
        let get_mob = |h: &Rc<dyn QuestHost>, key: Value| -> Option<EntRef> {
            let kinds = [EntKind::Npc, EntKind::Client, EntKind::Corpse];
            match key {
                Value::String(name) => {
                    let name = name.to_string_lossy();
                    let named = |r: &EntRef| {
                        h.mob(r.id)
                            .is_some_and(|i| i.name.eq_ignore_ascii_case(&name))
                    };
                    let mobs = h
                        .entities(EntKind::Npc)
                        .into_iter()
                        .chain(h.entities(EntKind::Client));
                    let mut mobs: Vec<EntRef> = mobs.collect();
                    mobs.sort_by_key(|r| r.id);
                    mobs.into_iter()
                        .find(named)
                        .or_else(|| h.entities(EntKind::Corpse).into_iter().find(named))
                }
                v => {
                    let id = match v {
                        Value::Integer(i) => i as u32,
                        Value::Number(n) => n as u32,
                        _ => 0,
                    } & 0xFFFF;
                    if id == 0 {
                        return None;
                    }
                    kinds
                        .into_iter()
                        .flat_map(|k| h.entities(k))
                        .find(|r| r.id == id)
                }
            }
        };
        // GetMob(id | name) and GetMobID(id) are both EntityList::GetMob: an NPC this event has spawned is found by its id
        let find_mob = move |l: &EntityList, key: Value| -> EntRef {
            let id = match &key {
                Value::Integer(n) => *n as u32,
                Value::Number(n) => *n as u32,
                _ => 0,
            } & 0xFFFF;
            get_mob(&l.host, key)
                .or_else(|| l.reserved_id(id).then(|| EntRef::npc(id)))
                .unwrap_or(null())
        };
        m.add_method("GetMob", move |lua, l, key: Value| {
            mk(lua, &l.host, find_mob(l, key))
        });
        m.add_method("GetMobID", move |lua, l, id: u32| {
            mk(lua, &l.host, find_mob(l, Value::Integer(i64::from(id))))
        });
        m.add_method("GetMobByNpcTypeID", move |lua, l, id: u32| {
            let r = by_type(&l.host, id).or_else(|| l.reserved_of_type(id));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetNPCByNPCTypeID", move |lua, l, id: u32| {
            let r = npc_list(&l.host)
                .into_iter()
                .find(|r| id != 0 && l.host.npc_type_id(r.id) == id)
                .or_else(|| l.reserved_of_type(id));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("IsMobSpawnedByNpcTypeID", move |_, l, id: u32| {
            Ok(id != 0
                && (l.reserved_of_types(&[id]) != 0
                    || npc_list(&l.host)
                        .into_iter()
                        .any(|r| l.host.npc_type_id(r.id) == id)))
        });
        // FilteredMessageClose(sender, skip_sender, distance, type, filter, message)
        m.add_method(
            "FilteredMessageClose",
            |_,
             l,
             (sender, skip_sender, dist, typ, filter, text): (
                AnyUserData,
                bool,
                f32,
                u32,
                i32,
                String,
            )| {
                if let Ok(s) = sender.borrow::<Ent>()
                    && s.r.kind != EntKind::Null
                {
                    l.host.act(HostAction::MobOp {
                        id: s.r.id,
                        op: MobOp::FilteredMessageClose {
                            skip_sender,
                            dist,
                            typ,
                            filter,
                            text,
                        },
                    });
                }
                Ok(())
            },
        );
        // MessageClose(sender, skip_sender, distance, type, message)
        m.add_method(
            "MessageClose",
            |_, l, (sender, skip_sender, dist, ty, msg): (AnyUserData, bool, f32, u32, String)| {
                if let Ok(s) = sender.borrow::<Ent>()
                    && s.r.kind != EntKind::Null
                {
                    let msg = crate::saylink_inject::inject_if(
                        &*l.host,
                        "Chat:AutoInjectSaylinksToClientMessage",
                        msg,
                    );
                    l.host.act(HostAction::MessageClose {
                        sender: s.r.id,
                        skip_sender,
                        dist,
                        ty,
                        msg,
                    });
                }
                Ok(())
            },
        );
        // MessageGroup(sender, skip_close, type, message): every other client within 100 of the sender
        // (nobody close when skip_close) or in the sender's group (the C++ compares the group pointers:
        // two ungrouped clients count as the same group)
        m.add_method(
            "MessageGroup",
            |_, l, (sender, skip_close, ty, msg): (AnyUserData, bool, u32, String)| {
                let Some(s) = sender.borrow::<Ent>().ok().map(|s| s.r) else {
                    return Ok(());
                };
                let Some(si) = l.host.mob(s.id).filter(|_| s.kind != EntKind::Null) else {
                    return Ok(());
                };
                let max = if skip_close { 0.0 } else { 100.0 };
                for r in l.host.entities(EntKind::Client) {
                    let Some(i) = l.host.mob(r.id) else { continue };
                    let d = (0..3)
                        .map(|k| (i.pos[k] - si.pos[k]).powi(2))
                        .sum::<f32>()
                        .sqrt();
                    if r.id != s.id && (d <= max || i.group_id == si.group_id) {
                        l.host.mob_message(r.id, ty, &msg);
                    }
                }
                Ok(())
            },
        );
        // FindDoor(door_id) / GetDoorsByDoorID(door_id): the door with that GetDoorID
        // GetDoorsList: every door of the zone (an iterable list of Door objects)
        m.add_method("GetDoorsList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.door_ids().into_iter().enumerate() {
                entries.set(i + 1, crate::data_api::door_object(lua, &l.host, id)?)?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        for name in ["FindDoor", "GetDoorsByDoorID"] {
            m.add_method(name, |lua, l, id: u32| {
                crate::data_api::door_object(lua, &l.host, id)
            });
        }
        // GetNPCBySpawnID(id): EntityList::GetNPCBySpawnID matches the NPC's spawn GROUP id, and 0 finds none
        m.add_method("GetNPCBySpawnID", |lua, l, spawn_id: u32| {
            let found = npc_list(&l.host).into_iter().find(|r| {
                spawn_id != 0
                    && l.host
                        .mob_info(r.id)
                        .is_some_and(|i| i.spawn_group_id == spawn_id)
            });
            mk(lua, &l.host, found.unwrap_or_else(null))
        });
        // GetObjectList / GetSpawnList: iterable lists; GetObjectByID (entity id), GetObjectByDBID
        m.add_method("GetObjectList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.object_ids().into_iter().enumerate() {
                entries.set(i + 1, crate::object_api::object(lua, &l.host, id)?)?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        m.add_method("GetSpawnList", |lua, l, ()| {
            let t = lua.create_table()?;
            let entries = lua.create_table()?;
            for (i, id) in l.host.spawn_ids().into_iter().enumerate() {
                entries.set(
                    i + 1,
                    lua.create_userdata(Spawn {
                        host: l.host.clone(),
                        id,
                    })?,
                )?;
            }
            iterable(lua, &entries)?;
            t.set("entries", entries)?;
            Ok(t)
        });
        m.add_method("GetObjectByID", |lua, l, id: u32| {
            crate::object_api::object(lua, &l.host, id)
        });
        m.add_method("GetObjectByDBID", |lua, l, db_id: u32| {
            let id = l
                .host
                .object_ids()
                .into_iter()
                .find(|&i| l.host.object_info(i).is_some_and(|o| o.db_id == db_id))
                .unwrap_or(0);
            crate::object_api::object(lua, &l.host, id)
        });
        m.add_method("GetSpawnByID", |lua, l, id: u32| {
            lua.create_userdata(Spawn {
                host: l.host.clone(),
                id,
            })
        });
        // GetGroupByClient(client): that client's group (an empty one when it has none)
        m.add_method("GetGroupByClient", |lua, l, c: Option<AnyUserData>| {
            let i = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .and_then(|r| l.host.mob(r.id))
                .filter(|i| i.group_id != 0);
            lua.create_userdata(Group {
                host: l.host.clone(),
                id: i.as_ref().map_or(0, |i| i.group_id),
                members: i.map_or(vec![], |i| i.group_members.clone()),
            })
        });
        // GetCorpseByOwner(client): the player corpse of that character
        m.add_method("GetCorpseByOwner", |lua, l, c: Option<AnyUserData>| {
            let cid = c
                .and_then(|c| c.borrow::<Ent>().ok().map(|c| c.r))
                .and_then(|r| l.host.mob(r.id))
                .map_or(0, |i| i.character_id);
            let r = l.host.entities(EntKind::Corpse).into_iter().find(|r| {
                cid != 0
                    && l.host
                        .mob(r.id)
                        .is_some_and(|i| i.player_corpse && i.character_id == cid)
            });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        // GetGroupByID(id): the group of a client in the zone that is in it (an empty group otherwise)
        m.add_method("GetGroupByID", |lua, l, id: u32| {
            let found = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .filter_map(|r| l.host.mob(r.id))
                .find(|i| id != 0 && i.group_id == id);
            lua.create_userdata(Group {
                host: l.host.clone(),
                id: found.as_ref().map_or(0, |i| i.group_id),
                members: found.map_or(vec![], |i| i.group_members.clone()),
            })
        });
        m.add_method("GetClientByCharID", |lua, l, cid: u32| {
            let r = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| l.host.mob(r.id).is_some_and(|i| i.character_id == cid));
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetClientByID", |lua, l, id: u32| {
            let r = l
                .host
                .entities(EntKind::Client)
                .into_iter()
                .find(|r| r.id == id);
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetClientByName", |lua, l, name: String| {
            let r = l.host.entities(EntKind::Client).into_iter().find(|r| {
                l.host
                    .mob(r.id)
                    .is_some_and(|i| i.name.eq_ignore_ascii_case(&name))
            });
            mk(lua, &l.host, r.unwrap_or(null()))
        });
        m.add_method("GetNPCList", |lua, l, ()| l.list(lua, npc_list(&l.host)));
        m.add_method("GetClientList", |lua, l, ()| {
            l.list(lua, l.host.entities(EntKind::Client))
        });
        // GetCorpseList / GetMobList (mob_list: NPCs and clients, by entity id here)
        m.add_method("GetCorpseList", |lua, l, ()| {
            l.list(lua, l.host.entities(EntKind::Corpse))
        });
        m.add_method("GetMobList", |lua, l, ()| {
            let mut v = l.host.entities(EntKind::Npc);
            v.extend(l.host.entities(EntKind::Client));
            v.sort_by_key(|r| r.id);
            l.list(lua, v)
        });
        // GetCorpseByID(id): corpse_list only
        m.add_method("GetCorpseByID", |lua, l, id: u32| {
            let r = l
                .host
                .entities(EntKind::Corpse)
                .into_iter()
                .find(|r| id != 0 && r.id == id);
            mk(lua, &l.host, r.unwrap_or(null()))
        });
    }
}
