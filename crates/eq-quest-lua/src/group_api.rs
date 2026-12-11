//! The `Lua_Group` and `Lua_Raid` calls that read who leads and what role a member has, and the two that
//! act on a group (`DisbandGroup`, `GroupMessage`). The zone answers by `QuestHost::mob_get` with the
//! mob id 0, the key `Group:<name>` / `Raid:<name>` and the group or raid id as the first argument.
//! `Raid:BalanceHP` is bound as the no-op the C++ call is (no caster); the rest of the group and raid calls are in `api.rs`.

use mlua::{AnyUserData, UserDataMethods, Value};

use crate::api::{Group, Raid, kind_of, mk};
use crate::bindings::Ent;
use crate::host::{EntKind, GroupOp, HostAction};

fn ent_of(o: Option<AnyUserData>) -> Option<crate::host::EntRef> {
    o.and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
        .filter(|r| r.kind != EntKind::Null)
}

pub(crate) fn add_group_methods<M: UserDataMethods<Group>>(m: &mut M) {
    m.add_method("GetLeader", |lua, g, ()| {
        let id = if g.id == 0 {
            0
        } else {
            g.host
                .mob_get(0, "Group:GetLeader", [f64::from(g.id), 0.0])
                .unwrap_or(0.0) as u32
        };
        mk(lua, &g.host, kind_of(&g.host, id))
    });
    // GetLeaderName: the name saved for the group's leader ("" without a group)
    m.add_method("GetLeaderName", |_, g, ()| {
        Ok(if g.id == 0 {
            String::new()
        } else {
            g.host
                .mob_get_str(0, "Group:GetLeaderName", [f64::from(g.id), 0.0])
                .unwrap_or_default()
        })
    });
    // IsLeader(name) / IsLeader(mob): Group::IsLeader(const char*) is true for ANY member of that name (strcmp
    // over membername, kept as upstream); Group::IsLeader(Mob*) is the leader check
    m.add_method("IsLeader", |_, g, who: mlua::Value| {
        if g.id == 0 {
            return Ok(false);
        }
        let gid = [f64::from(g.id), 0.0];
        Ok(match who {
            mlua::Value::String(n) => {
                let n = n.to_str()?.to_string();
                g.host
                    .mob_get_str(0, "Group:MemberNames", gid)
                    .is_some_and(|l| l.split('\n').any(|m| m == n))
            }
            mlua::Value::UserData(u) => {
                let name = ent_of(Some(u))
                    .and_then(|r| g.host.mob(r.id))
                    .map(|i| i.name.clone());
                name.is_some_and(|name| {
                    g.host
                        .mob_get_str(0, "Group:GetLeaderName", gid)
                        .is_some_and(|l| l.eq_ignore_ascii_case(&name))
                })
            }
            _ => false,
        })
    });
    // GetMemberRole(mob) / GetMemberRole(name) (lua_group.cpp:142-149); the name is case-insensitive
    m.add_method("GetMemberRole", |_, g, member: mlua::Value| {
        if g.id == 0 {
            return Ok(0);
        }
        Ok(match member {
            mlua::Value::String(n) => {
                let n = n.to_str()?.to_string();
                g.host
                    .mob_get_str(0, "Group:MemberRoles", [f64::from(g.id), 0.0])
                    .and_then(|l| {
                        l.lines().find_map(|row| {
                            let (name, role) = row.split_once('\t')?;
                            name.eq_ignore_ascii_case(&n)
                                .then(|| role.parse::<u32>().unwrap_or(0))
                        })
                    })
                    .unwrap_or(0)
            }
            mlua::Value::UserData(u) => {
                let id = ent_of(Some(u)).map_or(0, |r| r.id);
                if id == 0 {
                    0
                } else {
                    g.host
                        .mob_get(0, "Group:GetMemberRole", [f64::from(g.id), f64::from(id)])
                        .unwrap_or(0.0) as u32
                }
            }
            _ => 0,
        })
    });
    // GetTotalGroupDamage(mob): the damage the members in the zone did to it (its hate list)
    m.add_method("GetTotalGroupDamage", |_, g, other: Option<AnyUserData>| {
        let id = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
            .filter(|r| r.kind != EntKind::Null)
            .map_or(0, |r| r.id);
        Ok(if g.id == 0 || id == 0 {
            0
        } else {
            g.host
                .mob_get(
                    0,
                    "Group:GetTotalGroupDamage",
                    [f64::from(g.id), f64::from(id)],
                )
                .unwrap_or(0.0) as u32
        })
    });
    m.add_method("DisbandGroup", |_, g, ()| {
        if g.id != 0 {
            g.host.act(HostAction::GroupOp(GroupOp::Disband(g.id)));
        }
        Ok(())
    });
    m.add_method(
        "GroupMessage",
        // GroupMessage(sender, message) or GroupMessage(sender, language, message) (lua_group.cpp:57, 62)
        |_, g, (sender, a, b): (Option<AnyUserData>, Value, Option<String>)| {
            let (language, msg) = match (a, b) {
                (Value::Integer(n), Some(m)) => (n as u8, m),
                (Value::Number(n), Some(m)) => (n as u8, m),
                (_, Some(m)) => (0, m),
                (Value::String(s), None) => (0, s.to_string_lossy().to_string()),
                (Value::Integer(n), None) => (0, n.to_string()),
                (Value::Number(n), None) => (0, n.to_string()),
                _ => (0, String::new()),
            };
            let s = sender
                .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
                .filter(|r| r.kind == EntKind::Client);
            if let (true, Some(s)) = (g.id != 0, s) {
                g.host.act(HostAction::GroupOp(GroupOp::Message {
                    sender: s.id,
                    language,
                    msg,
                }));
            }
            Ok(())
        },
    );
    m.add_method(
        "SplitExp",
        |_, g, (exp, mob): (u64, Option<AnyUserData>)| {
            if let (true, Some(m)) = (g.id != 0, ent_of(mob)) {
                g.host.act(HostAction::GroupOp(GroupOp::SplitExp {
                    raid: false,
                    id: g.id,
                    exp,
                    mob: m.id,
                }));
            }
            Ok(())
        },
    );
    m.add_method("SetLeader", |_, g, mob: Option<AnyUserData>| {
        if let (true, Some(m)) = (g.id != 0, ent_of(mob)) {
            g.host.act(HostAction::GroupOp(GroupOp::SetLeader {
                gid: g.id,
                mob: m.id,
            }));
        }
        Ok(())
    });
    m.add_method(
        "CastGroupSpell",
        |_, g, (caster, spell): (Option<AnyUserData>, u32)| {
            if let (true, Some(c)) = (g.id != 0, ent_of(caster)) {
                g.host.act(HostAction::GroupOp(GroupOp::CastGroupSpell {
                    raid: false,
                    id: g.id,
                    caster: c.id,
                    spell,
                    group: 0,
                }));
            }
            Ok(())
        },
    );
    // SplitMoney(c, s, g, p[, splitter]): the C++ default splitter is null and the call returns at once, so only
    // the five argument form does anything (a client that is in the group)
    m.add_method(
        "SplitMoney",
        |_, g, (c, s, gd, p, splitter): (u32, u32, u32, u32, Option<AnyUserData>)| {
            let sp = splitter
                .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
                .filter(|r| r.kind == EntKind::Client);
            if let (true, Some(sp)) = (g.id != 0, sp) {
                g.host.act(HostAction::GroupOp(GroupOp::SplitMoney {
                    splitter: sp.id,
                    coin: [c, s, gd, p],
                }));
            }
            Ok(())
        },
    );
}

pub(crate) fn add_raid_methods<M: UserDataMethods<Raid>>(m: &mut M) {
    m.add_method("GetLeader", |lua, r, ()| {
        let id = if r.id == 0 {
            0
        } else {
            r.host
                .mob_get(0, "Raid:GetLeader", [f64::from(r.id), 0.0])
                .unwrap_or(0.0) as u32
        };
        mk(lua, &r.host, kind_of(&r.host, id))
    });
    m.add_method("GetLeaderName", |_, r, ()| {
        Ok(if r.id == 0 {
            String::new()
        } else {
            r.host
                .mob_get_str(0, "Raid:GetLeaderName", [f64::from(r.id), 0.0])
                .unwrap_or_default()
        })
    });
    // GetTotalRaidDamage(mob): the damage the members in the zone did to it (its hate list)
    m.add_method("GetTotalRaidDamage", |_, r, other: Option<AnyUserData>| {
        let id = other
            .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
            .filter(|e| e.kind != EntKind::Null)
            .map_or(0, |e| e.id);
        Ok(if r.id == 0 || id == 0 {
            0
        } else {
            r.host
                .mob_get(
                    0,
                    "Raid:GetTotalRaidDamage",
                    [f64::from(r.id), f64::from(id)],
                )
                .unwrap_or(0.0) as u32
        })
    });
    // GetLowestLevel: the lowest level of any member row, 1000 for a raid with none
    m.add_method("GetLowestLevel", |_, r, ()| {
        Ok(if r.id == 0 {
            1000
        } else {
            r.host
                .mob_get(0, "Raid:GetLowestLevel", [f64::from(r.id), 0.0])
                .unwrap_or(1000.0) as u32
        })
    });
    // IsLeader(name) / IsLeader(client) (lua_raid.cpp:92-102)
    m.add_method("IsLeader", |_, r, who: mlua::Value| {
        if r.id == 0 {
            return Ok(false);
        }
        let gid = [f64::from(r.id), 0.0];
        Ok(match who {
            mlua::Value::String(n) => {
                let n = n.to_str()?.to_string();
                r.host
                    .mob_get_str(0, "Raid:GetLeaderName", gid)
                    .is_some_and(|l| l.eq_ignore_ascii_case(&n))
            }
            mlua::Value::UserData(u) => ent_of(Some(u)).is_some_and(|c| {
                r.host.mob_get(0, "Raid:GetLeader", gid).unwrap_or(0.0) as u32 == c.id
            }),
            _ => false,
        })
    });
    // IsGroupLeader(name): the member is the leader of its raid group. IsGroupLeader(client) is
    // upstream's loop over `m.member == c`, true for any member of the raid (raids.cpp:491-502)
    m.add_method("IsGroupLeader", |_, r, who: mlua::Value| {
        if r.id == 0 {
            return Ok(false);
        }
        Ok(match who {
            mlua::Value::String(n) => {
                let n = n.to_str()?.to_string();
                r.host
                    .mob_get_str(0, "Raid:GetGroupLeaderNames", [f64::from(r.id), 0.0])
                    .is_some_and(|l| l.split('\n').any(|m| m.eq_ignore_ascii_case(&n)))
            }
            mlua::Value::UserData(u) => ent_of(Some(u)).is_some_and(|c| {
                r.host
                    .mob(c.id)
                    .is_some_and(|i| r.members.iter().any(|m| m.0 == i.name))
            }),
            _ => false,
        })
    });
}

pub(crate) fn add_raid_actions<M: UserDataMethods<Raid>>(m: &mut M) {
    m.add_method(
        "SplitExp",
        |_, r, (exp, mob): (u64, Option<AnyUserData>)| {
            if let (true, Some(m)) = (r.id != 0, ent_of(mob)) {
                r.host.act(HostAction::GroupOp(GroupOp::SplitExp {
                    raid: true,
                    id: r.id,
                    exp,
                    mob: m.id,
                }));
            }
            Ok(())
        },
    );
    m.add_method(
        "CastGroupSpell",
        |_, r, (caster, spell, group): (Option<AnyUserData>, u32, u32)| {
            if let (true, Some(c)) = (r.id != 0, ent_of(caster)) {
                r.host.act(HostAction::GroupOp(GroupOp::CastGroupSpell {
                    raid: true,
                    id: r.id,
                    caster: c.id,
                    spell,
                    group,
                }));
            }
            Ok(())
        },
    );
    m.add_method(
        "SplitMoney",
        |_, r, (group, c, s, g, p, _splitter): (u32, u32, u32, u32, u32, Option<AnyUserData>)| {
            if r.id != 0 {
                r.host.act(HostAction::GroupOp(GroupOp::RaidSplitMoney {
                    rid: r.id,
                    group,
                    coin: [c, s, g, p],
                }));
            }
            Ok(())
        },
    );
}
