//! The `Lua_Group` and `Lua_Raid` calls that read who leads and what role a member has, and the two that
//! act on a group (`DisbandGroup`, `GroupMessage`). The zone answers by `QuestHost::mob_get` with the
//! mob id 0, the key `Group:<name>` / `Raid:<name>` and the group or raid id as the first argument.
//! Not bound (they need the group and raid engines of the zone to take the call): `Group:CastGroupSpell`,
//! `SetLeader`, `SplitExp`, `SplitMoney`, `GetTotalGroupDamage`, and the same of `Raid` and `BalanceHP`.

use mlua::{AnyUserData, UserDataMethods};

use crate::api::{Group, Raid, kind_of, mk};
use crate::bindings::Ent;
use crate::host::{EntKind, GroupOp, HostAction};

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
    m.add_method("IsLeader", |_, g, name: String| {
        Ok(g.id != 0
            && g.host
                .mob_get_str(0, "Group:GetLeaderName", [f64::from(g.id), 0.0])
                .is_some_and(|l| l.eq_ignore_ascii_case(&name)))
    });
    m.add_method("GetMemberRole", |_, g, member: Option<AnyUserData>| {
        let id = member
            .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
            .filter(|r| r.kind != EntKind::Null)
            .map_or(0, |r| r.id);
        Ok(if g.id == 0 || id == 0 {
            0
        } else {
            g.host
                .mob_get(0, "Group:GetMemberRole", [f64::from(g.id), f64::from(id)])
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
        |_, g, (sender, msg): (Option<AnyUserData>, String)| {
            let s = sender
                .and_then(|o| o.borrow::<Ent>().ok().map(|e| e.r))
                .filter(|r| r.kind == EntKind::Client);
            if let (true, Some(s)) = (g.id != 0, s) {
                g.host
                    .act(HostAction::GroupOp(GroupOp::Message { sender: s.id, msg }));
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
    m.add_method("IsLeader", |_, r, name: String| {
        Ok(r.id != 0
            && r.host
                .mob_get_str(0, "Raid:GetLeaderName", [f64::from(r.id), 0.0])
                .is_some_and(|l| l.eq_ignore_ascii_case(&name)))
    });
    // IsGroupLeader(name): the member is the leader of its raid group
    m.add_method("IsGroupLeader", |_, r, name: String| {
        Ok(r.id != 0
            && r.host
                .mob_get_str(0, "Raid:GetGroupLeaderNames", [f64::from(r.id), 0.0])
                .is_some_and(|l| l.split('\n').any(|n| n.eq_ignore_ascii_case(&name))))
    });
}
