//! `Lua_Spawn`.

use super::*;

/// `Lua_Spawn`: a spawn point by its spawn2 id
pub(crate) struct Spawn {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
}

impl UserData for Spawn {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        // GetSpawnByID answers a null spawn for a point the zone does not have
        f.add_field_method_get("valid", |_, s| Ok(s.host.spawn_info(s.id).is_some()));
        f.add_field_method_get("null", |_, s| Ok(s.host.spawn_info(s.id).is_none()));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Spawn"], key)
        });
        m.add_method("GetID", |_, s, ()| Ok(s.id));
        // the getters read the zone's spawn point; a point that is not there answers 0
        macro_rules! read {
            ($name:literal, |$i:ident| $body:expr) => {
                m.add_method($name, |_, s, ()| {
                    Ok(s.host
                        .spawn_info(s.id)
                        .map_or_else(Default::default, |$i| $body))
                });
            };
        }
        read!("Enabled", |i| i.enabled);
        read!("GetVariance", |i| i.variance);
        read!("RespawnTimer", |i| i.respawn_time);
        read!("SpawnGroupID", |i| i.spawn_group_id);
        read!("CurrentNPCID", |i| i.current_npc_id);
        read!("GetSpawnCondition", |i| i.condition_id);
        read!("GetKillCount", |i| i.kill_count);
        read!("GetX", |i| i.pos[0]);
        read!("GetY", |i| i.pos[1]);
        read!("GetZ", |i| i.pos[2]);
        read!("GetHeading", |i| i.pos[3]);
        // Spawn2::SetTimer(duration): the point's respawn timer runs for that many ms from now
        m.add_method("SetTimer", |_, s, ms: u32| {
            s.host.act(HostAction::UpdateSpawnTimer {
                spawn2_id: s.id,
                ms,
            });
            Ok(())
        });
        for (name, op) in [
            ("SetVariance", SpawnOp::SetVariance as fn(u32) -> SpawnOp),
            ("SetRespawnTimer", SpawnOp::SetRespawnTimer),
            ("SetCurrentNPCID", SpawnOp::SetCurrentNpcId),
        ] {
            m.add_method(name, move |_, s, v: u32| {
                s.host.act(HostAction::SpawnOp {
                    spawn2_id: s.id,
                    op: op(v),
                });
                Ok(())
            });
        }
        // SetNPCPointer(npc): the point's NPC is that one
        m.add_method("SetNPCPointer", |_, s, npc: Option<AnyUserData>| {
            let id = npc
                .and_then(|n| n.borrow::<Ent>().ok().map(|e| e.r.id))
                .unwrap_or(0);
            s.host.act(HostAction::SpawnOp {
                spawn2_id: s.id,
                op: SpawnOp::SetNpcPointer(id),
            });
            Ok(())
        });
        // NPCPointerValid(): the point's `npcthis` is set (Reset, Depop and the NPC's death clear it)
        read!("NPCPointerValid", |i| i.npc_pointer);
        // Repop() / Repop(delay)
        m.add_method("Repop", |_, s, delay: Option<u32>| {
            s.host.act(HostAction::SpawnOp {
                spawn2_id: s.id,
                op: SpawnOp::Repop(delay.unwrap_or(0)),
            });
            Ok(())
        });
        for (name, op) in [
            ("Depop", SpawnOp::Depop),
            ("Reset", SpawnOp::Reset),
            ("ForceDespawn", SpawnOp::ForceDespawn),
            ("Enable", SpawnOp::Enable(true)),
            ("Disable", SpawnOp::Enable(false)),
            ("LoadGrid", SpawnOp::LoadGrid),
        ] {
            m.add_method(name, move |_, s, ()| {
                s.host.act(HostAction::SpawnOp {
                    spawn2_id: s.id,
                    op: op.clone(),
                });
                Ok(())
            });
        }
    }
}
