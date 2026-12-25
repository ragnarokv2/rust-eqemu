//! `Lua_Raid`.

use super::*;

/// `Lua_Raid`: the raid the zone sent with the client (id 0 = a null raid)
pub(crate) struct Raid {
    pub(crate) host: Rc<dyn QuestHost>,
    pub(crate) id: u32,
    pub(crate) members: Vec<(String, u32, u32)>,
}

impl UserData for Raid {
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, r| Ok(r.id != 0));
        f.add_field_method_get("null", |_, r| Ok(r.id == 0));
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_meta_method(mlua::MetaMethod::Index, |lua, _, key: Value| {
            crate::bindings::class_lookup(lua, &["Raid"], key)
        });
        crate::group_api::add_raid_methods(m);
        crate::group_api::add_raid_actions(m);
        // Lua_Raid::BalanceHP(penalty, group_id) calls Raid::BalanceHP without a caster, which
        // returns at once: nothing happens.
        m.add_method("BalanceHP", |_, _, _: (i32, u32)| Ok(()));
        m.add_method("GetID", |_, r, ()| Ok(r.id));
        m.add_method(
            "DoesAnyMemberHaveExpeditionLockout",
            |_, r, (expedition, event, _max): (String, String, Option<i32>)| {
                Ok(any_member_has_lockout(
                    &r.host,
                    true,
                    r.id,
                    &expedition,
                    &event,
                ))
            },
        );
        m.add_method("RaidCount", |_, r, ()| Ok(r.members.len()));
        // GroupCount(group_id)
        m.add_method("GroupCount", |_, r, g: u32| {
            Ok(r.members.iter().filter(|m| m.2 == g).count())
        });
        // GetMember(index): the member in that slot, a null object when it is not in this zone
        m.add_method("GetMember", |lua, r, i: usize| {
            let id = r.members.get(i).map_or(0, |m| m.1);
            mk(
                lua,
                &r.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&r.host, id)
                },
            )
        });
        // GetGroup(client | name): the raid group number, 0xFFFFFFFF when none
        // GetGroupNumber(member_index): the raid group of that member, -1 when none or out of range
        m.add_method("GetGroupNumber", |_, r, i: i64| {
            Ok(usize::try_from(i)
                .ok()
                .filter(|&i| i < 72)
                .and_then(|i| r.members.get(i))
                .map_or(-1, |m| if m.2 == u32::MAX { -1 } else { m.2 as i64 }))
        });
        // IsRaidMember(name | client)
        m.add_method("IsRaidMember", |_, r, who: Value| {
            let name = match who {
                Value::String(s) => s.to_str()?.to_string(),
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .and_then(|e| e.host.mob(e.r.id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(!name.is_empty() && r.members.iter().any(|m| m.0.eq_ignore_ascii_case(&name)))
        });
        // GetHighestLevel: the highest level of the members in the zone (1 for none)
        m.add_method("GetHighestLevel", |_, r, ()| {
            Ok(r.members
                .iter()
                .filter_map(|m| r.host.mob(m.1))
                .map(|i| i.level)
                .max()
                .unwrap_or(1)
                .max(1))
        });
        // GetClientByIndex(i): the client in that slot (null when out of range or elsewhere)
        m.add_method("GetClientByIndex", |lua, r, i: i64| {
            let id = usize::try_from(i)
                .ok()
                .and_then(|i| r.members.get(i))
                .map_or(0, |m| m.1);
            mk(
                lua,
                &r.host,
                if id == 0 {
                    null()
                } else {
                    kind_of(&r.host, id)
                },
            )
        });
        // TeleportRaid(sender, zone, instance, x, y, z, h) and TeleportGroup(..., group_id)
        for name in ["TeleportRaid", "TeleportGroup"] {
            m.add_method(
                name,
                move |_,
                      r,
                      (sender, zone_id, instance_id, x, y, z, h, group): (
                    Option<AnyUserData>,
                    u32,
                    u32,
                    f32,
                    f32,
                    f32,
                    f32,
                    Option<u32>,
                )| {
                    // Raid::TeleportRaid / TeleportGroup move every client of the raid (group), the sender
                    // too (unlike Group::TeleportGroup)
                    let _ = sender;
                    for m in r
                        .members
                        .iter()
                        .filter(|m| m.1 != 0 && (name == "TeleportRaid" || group == Some(m.2)))
                    {
                        if r.host
                            .mob(m.1)
                            .is_some_and(|i| i.kind == Some(EntKind::Client))
                        {
                            r.host.act(HostAction::MovePcInstance {
                                client: m.1,
                                zone_id,
                                instance_id,
                                pos: [x, y, z, h],
                            });
                        }
                    }
                    Ok(())
                },
            );
        }
        m.add_method("GetGroup", |_, r, who: Value| {
            let name = match who {
                Value::String(s) => s.to_str()?.to_string(),
                Value::UserData(u) => u
                    .borrow::<Ent>()
                    .ok()
                    .and_then(|e| e.host.mob(e.r.id))
                    .map(|i| i.name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(r.members
                .iter()
                .find(|m| m.0.eq_ignore_ascii_case(&name))
                .map_or(u32::MAX, |m| m.2))
        });
    }
}
