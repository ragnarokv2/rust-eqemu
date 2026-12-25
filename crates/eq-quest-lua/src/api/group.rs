//! `Lua_Group`.

use super::*;

/// `Lua_Group`: the members the zone sent with the client
pub(crate) struct Group {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
    pub(crate) members: Vec<u32>,
}

impl UserData for Group {
    // Lua_Ptr's `null` / `valid`: GetGroup of an ungrouped client is a null group, not nil
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, g| Ok(g.id != 0));
        f.add_field_method_get("null", |_, g| Ok(g.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Group"], key)
        });
        crate::group_api::add_group_methods(m);
        m.add_method("GetID", |_, g, ()| Ok(g.id));
        m.add_method(
            "DoesAnyMemberHaveExpeditionLockout",
            |_, g, (expedition, event, _max): (String, String, Option<i32>)| {
                Ok(any_member_has_lockout(
                    &g.host,
                    false,
                    g.id,
                    &expedition,
                    &event,
                ))
            },
        );
        m.add_method("GroupCount", |_, g, ()| Ok(g.members.len()));
        // GetHighestLevel: the highest level in the zone (1 for none, as the C++)
        m.add_method("GetHighestLevel", |_, g, ()| {
            Ok(g.members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .max()
                .unwrap_or(1)
                .max(1))
        });
        // GetAverageLevel: the mean level of the members in the zone, rounded (0 for none)
        m.add_method("GetAverageLevel", |_, g, ()| {
            let levels: Vec<i32> = g
                .members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .collect();
            Ok(if levels.is_empty() {
                0
            } else {
                (f64::from(levels.iter().sum::<i32>()) / levels.len() as f64 + 0.5) as u32
            })
        });
        // TeleportGroup(sender, zone_id, instance_id, x, y, z, h): every client member but the sender
        m.add_method(
            "TeleportGroup",
            |_,
             g,
             (sender, zone_id, instance_id, x, y, z, h): (
                Option<AnyUserData>,
                u32,
                u32,
                f32,
                f32,
                f32,
                f32,
            )| {
                let sender = sender
                    .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r.id))
                    .unwrap_or(0);
                for &m in g.members.iter().filter(|&&m| m != 0 && m != sender) {
                    if g.host
                        .mob(m)
                        .is_some_and(|i| i.kind == Some(EntKind::Client))
                    {
                        g.host.act(HostAction::MovePcInstance {
                            client: m,
                            zone_id,
                            instance_id,
                            pos: [x, y, z, h],
                        });
                    }
                }
                Ok(())
            },
        );
        // GetLowestLevel: the lowest level of the members in the zone (255 for none, as the C++)
        m.add_method("GetLowestLevel", |_, g, ()| {
            Ok(g.members
                .iter()
                .filter_map(|&m| g.host.mob(m))
                .map(|i| i.level)
                .min()
                .unwrap_or(255))
        });
        // GetMember(index): the member in that slot, a null object when it is not in this zone
        m.add_method("GetMember", |lua, g, i: usize| {
            let id = g.members.get(i).copied().unwrap_or(0);
            mk(
                lua,
                &g.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&g.host, id)
                },
            )
        });
        // IsGroupMember(mob) / IsGroupMember(name) (lua_group.cpp:37-44): the name form is a strcmp
        // over the group's member names, in the zone or not
        m.add_method("IsGroupMember", |_, g, o: Value| {
            Ok(match o {
                Value::String(n) => {
                    let n = n.to_str()?.to_string();
                    g.id != 0
                        && g.host
                            .mob_get_str(0, "Group:MemberNames", [f64::from(g.id), 0.0])
                            .is_some_and(|l| l.split('\n').any(|m| m == n))
                }
                Value::UserData(u) => {
                    let id = u.borrow::<Ent>().map(|e| e.r.id).unwrap_or(0);
                    id != 0 && g.members.contains(&id)
                }
                _ => false,
            })
        });
    }
}
